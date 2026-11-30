//! The house: the task store plus its Matrix presence. Both interfaces go
//! through [`House::create`] and [`House::change`], which update the store,
//! then bring the task's card in the house room up to date, so Matrix and
//! the web always show the same thing. The cards are live messages
//! (`mxbot_common::live`): posted and edited through an outbox, rendered from
//! the store when they go out.

use std::{
    path::Path,
    sync::{Arc, Weak},
};

use anyhow::{Context, Result};
use chrono::{NaiveDate, Utc};
use mxbot_common::{
    clock::Zone,
    format::Notify,
    live::{self, Live},
    matrix_sdk::{
        ruma::{EventId, OwnedEventId, OwnedRoomId, RoomId},
        Room,
    },
    outbox::{json::JsonStore, Outbox},
    send::{self, SendKey},
    Bot,
};
use tracing::{error, info, warn};

use crate::{
    config::{HouseConfig, Settings},
    model::{CardRef, Change, Draft, HistoryKind, Priority, Task, TaskId},
    render,
    store::Store,
};

/// Where a change came from. Changes made on the web are announced in the
/// task's thread; in Matrix, the command or reaction itself is visible.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Matrix,
    Web,
}

#[derive(Clone)]
pub struct House {
    inner: Arc<Inner>,
}

struct Inner {
    /// `None` only in tests, which exercise the web interface without Matrix.
    bot: Option<Bot>,
    store: Store,
    config: HouseConfig,
    room_id: OwnedRoomId,
    public_url: Option<String>,
    settings: mxbot_common::settings::Settings<Settings>,
    /// The cards in the house room; `None` without Matrix (tests).
    cards: Option<Live<Cards>>,
    /// The house's zone (`[house] timezone`, else `TZ`, else Berlin).
    zone: Zone,
}

/// The outbox the cards go out through.
pub type CardsOutbox = Outbox<JsonStore>;

/// The cards' outbox in the file `path`, as `main` opens it.
pub fn cards_outbox(path: &Path) -> Result<CardsOutbox> {
    Ok(Outbox::new(
        "card updates",
        JsonStore::open(path).context("Opening the cards' outbox")?,
    ))
}

impl House {
    /// The house on `store`, its cards going out through `cards_outbox` ([`cards_outbox`]).
    pub async fn new(
        bot: Bot,
        store: Store,
        config: HouseConfig,
        public_url: Option<String>,
        settings: mxbot_common::settings::Settings<Settings>,
        cards_outbox: CardsOutbox,
    ) -> Result<House> {
        let room_id = OwnedRoomId::try_from(config.room_id.as_str())
            .with_context(|| format!("[house] room_id {:?} is not a room ID", config.room_id))?;
        let zone = Zone::or_env(config.timezone)?;
        let client = bot.client.clone();
        let outbox = cards_outbox;
        let inner = Arc::new_cyclic(|weak: &Weak<Inner>| Inner {
            bot: Some(bot),
            store,
            config,
            room_id,
            public_url,
            settings,
            cards: Some(Live::new(client, Cards(weak.clone()), outbox)),
            zone,
        });
        let house = House { inner };
        house.cards().outbox().reconcile().await?;
        Ok(house)
    }

    /// Without Matrix (tests): the web interface works, cards are skipped.
    #[cfg(test)]
    pub async fn offline(store: Store, config: HouseConfig, public_url: Option<String>) -> House {
        let dir = tempfile::tempdir().unwrap().keep();
        let settings = mxbot_common::settings::Settings::load(
            dir.join("settings.json"),
            Settings::from_config(&Default::default()),
        )
        .await
        .unwrap();
        House {
            inner: Arc::new(Inner {
                bot: None,
                room_id: OwnedRoomId::try_from(config.room_id.as_str()).unwrap(),
                zone: Zone::or_env(config.timezone).unwrap(),
                store,
                config,
                public_url,
                settings,
                cards: None,
            }),
        }
    }

    /// The Matrix bot. Only the Matrix handlers use this, and they only run
    /// with one.
    pub fn bot(&self) -> &Bot {
        self.inner.bot.as_ref().expect("House without Matrix")
    }

    /// The cards as live messages. With Matrix only.
    pub fn cards(&self) -> &Live<Cards> {
        self.inner.cards.as_ref().expect("House without Matrix")
    }

    /// The cards, if the house has Matrix.
    pub fn live_cards(&self) -> Option<&Live<Cards>> {
        self.inner.cards.as_ref()
    }
    pub fn store(&self) -> &Store {
        &self.inner.store
    }
    pub fn config(&self) -> &HouseConfig {
        &self.inner.config
    }
    pub fn public_url(&self) -> Option<&str> {
        self.inner.public_url.as_deref()
    }
    pub fn settings(&self) -> Settings {
        self.inner.settings.get()
    }
    /// Changes of the runtime settings (`!admin set`).
    pub fn settings_changes(&self) -> tokio::sync::watch::Receiver<u64> {
        self.inner.settings.store().subscribe()
    }
    /// The house's time zone.
    pub fn zone(&self) -> Zone {
        self.inner.zone
    }
    /// The house's calendar date now.
    pub fn today(&self) -> NaiveDate {
        self.inner.zone.today()
    }
    pub fn room_id(&self) -> &OwnedRoomId {
        &self.inner.room_id
    }

    pub fn room(&self) -> Option<Room> {
        self.inner
            .bot
            .as_ref()?
            .client
            .get_room(&self.inner.room_id)
    }

    // ── Writes ────────────────────────────────────────────────────────────────

    /// Create a task and post its card.
    pub async fn create(&self, draft: Draft, actor: &str) -> Task {
        let task = self.inner.store.create(draft, actor, Utc::now()).await;
        info!("Task #{} created by {actor}: {}", task.id, task.title);
        self.publish_card(&task).await;
        task
    }

    /// Apply `changes` to task `id` and bring Matrix up to date.
    pub async fn change(
        &self,
        id: TaskId,
        actor: &str,
        changes: Vec<Change>,
        origin: Origin,
    ) -> Result<Task> {
        let updated = self
            .inner
            .store
            .update(id, actor, changes, Utc::now())
            .await?;
        if updated.changes.is_empty() {
            return Ok(updated.task);
        }
        self.refresh_card(id).await;

        // Tell a newly assigned person (unless they took it themselves).
        for (change, _) in &updated.changes {
            if let Change::Assignee(Some(user)) = change {
                if user != actor {
                    let text = format!("👋 {user}, {actor} assigned this to you.");
                    self.thread_note(&updated.task, &text, vec![user.clone()])
                        .await;
                }
            }
        }
        if origin == Origin::Web {
            let notes: Vec<String> = updated
                .changes
                .iter()
                .filter(|(change, _)| {
                    change.is_notable()
                        && !matches!(change, Change::Assignee(Some(u)) if u != actor)
                })
                .map(|(_, kind)| web_note(actor, kind))
                .collect();
            if !notes.is_empty() {
                self.thread_note(&updated.task, &notes.join("\n"), Vec::new())
                    .await;
            }
        }
        Ok(updated.task)
    }

    /// Store a photo sent from the web, post it into the task's thread (so
    /// it is visible in Matrix too) and attach it to the task.
    pub async fn add_web_attachment(
        &self,
        id: TaskId,
        actor: &str,
        file_name: &str,
        mime: &str,
        data: Vec<u8>,
    ) -> Result<Task> {
        let attachment = self
            .inner
            .store
            .save_attachment(file_name, mime, &data, actor, Utc::now())
            .await?;
        let task = self
            .change(
                id,
                actor,
                vec![Change::AddAttachment(attachment)],
                Origin::Web,
            )
            .await?;
        if let (Some(room), Some(card)) = (self.room(), task.card.as_ref()) {
            if let (Ok(event_id), Ok(content_type)) = (
                card.event_id.parse::<OwnedEventId>(),
                mime.parse::<mime::Mime>(),
            ) {
                let message = crate::outgoing::photo(file_name, content_type, data, &event_id);
                if let Err(e) = send::post(&room, &message, &SendKey::fresh()).await {
                    warn!("Could not post photo for #{id} to Matrix: {e}");
                }
            }
        }
        Ok(task)
    }

    // ── Cards ─────────────────────────────────────────────────────────────────

    fn render_card(&self, task: &Task, state: &crate::model::State) -> render::Message {
        render::card(
            task,
            state,
            &self.inner.config,
            self.public_url(),
            self.today(),
        )
    }

    /// Post a new task's card, with ✋/✅ as one-tap reactions; where it lives is kept
    /// ([`Cards`]).
    async fn publish_card(&self, task: &Task) {
        if self.room().is_none() {
            warn!(
                "Not in the house room {}: card for #{} not posted",
                self.inner.room_id, task.id
            );
            return;
        }
        self.show_card(task.id).await;
    }

    /// Re-render task `id`'s card in place; post it if it has none yet (created while the
    /// house room was unreachable).
    pub async fn refresh_card(&self, id: TaskId) {
        self.show_card(id).await;
    }

    async fn show_card(&self, id: TaskId) {
        let Some(cards) = self.live_cards() else {
            return;
        };
        if let Err(e) = cards.show(&card_id(id), &self.inner.room_id).await {
            error!("Could not bring the card of #{id} up to date: {e:#}");
        }
    }

    /// A short message in the task's thread. `text` may contain MXIDs; only
    /// those in `notify` are notified.
    pub async fn thread_note(&self, task: &Task, text: &str, notify: Vec<String>) {
        let (Some(room), Some(card)) = (self.room(), task.card.as_ref()) else {
            return;
        };
        let Ok(root) = card.event_id.parse::<OwnedEventId>() else {
            return;
        };
        let names = self
            .inner
            .store
            .read()
            .await
            .members
            .clone()
            .into_iter()
            .collect();
        let note = crate::outgoing::thread_note(text, &names, &notify, &root);
        if let Err(e) = send::post(&room, &note, &SendKey::fresh()).await {
            warn!("Could not post a note on #{}: {e}", task.id);
        }
    }
}

/// The live message name of task `id`'s card.
fn card_id(id: TaskId) -> String {
    format!("card:{id}")
}

/// The tasks' cards as live messages, from the store (where each one is: `Task::card`).
pub struct Cards(Weak<Inner>);

impl Cards {
    fn house(&self) -> Option<House> {
        self.0.upgrade().map(|inner| House { inner })
    }
}

impl live::Source for Cards {
    async fn shown(&self) -> Vec<live::Shown> {
        let Some(house) = self.house() else {
            return Vec::new();
        };
        let state = house.store().read().await;
        state
            .tasks
            .values()
            .filter_map(|task| {
                let card = task.card.as_ref()?;
                let room = OwnedRoomId::try_from(card.room_id.as_str()).ok()?;
                let event = OwnedEventId::try_from(card.event_id.as_str()).ok()?;
                Some(live::Shown::new(card_id(task.id), &room, &event).taps())
            })
            .collect()
    }

    async fn render(&self, id: &str, room: &RoomId, purpose: live::Purpose) -> Option<live::View> {
        let house = self.house()?;
        let id: TaskId = id.strip_prefix("card:")?.parse().ok()?;
        if room != house.room_id() {
            return None;
        }
        let (plain, html, priority) = {
            let state = house.store().read().await;
            let task = state.tasks.get(&id)?;
            let (plain, html) = house.render_card(task, &state);
            (plain, html, task.priority)
        };
        let message = match purpose {
            live::Purpose::Post => {
                let ping_room = priority == Priority::Urgent && house.settings().urgent_pings_room;
                crate::outgoing::card(plain, html, ping_room)
            }
            live::Purpose::Edit => crate::outgoing::card_content(plain, html),
        };
        // an urgent card mentioned @room when posted: an edit does not notify anyone again
        let quiet = Notify::OnlyNew {
            before: Default::default(),
            room: true,
        };
        Some(
            live::View::new(message)
                .buttons(&["✋", "✅"])
                .notify(quiet),
        )
    }

    async fn posted(&self, id: &str, room: &RoomId, event: &EventId) {
        let (Some(house), Some(id)) = (
            self.house(),
            id.strip_prefix("card:")
                .and_then(|id| id.parse::<TaskId>().ok()),
        ) else {
            return;
        };
        house
            .store()
            .set_card(
                id,
                CardRef {
                    room_id: room.to_string(),
                    event_id: event.to_string(),
                },
            )
            .await;
    }
}

/// How a web change reads in the task's thread.
fn web_note(actor: &str, kind: &HistoryKind) -> String {
    match kind {
        HistoryKind::Comment { text } => format!("💬 {actor}: {text}"),
        HistoryKind::Changed { what } => format!("🌐 {actor} {what}"),
        HistoryKind::Attachment { file_name } => format!("📎 {actor} added {file_name}"),
        HistoryKind::Created => format!("🌐 {actor} created this"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_notes_name_the_person_and_what_they_did() {
        assert_eq!(
            web_note(
                "@a:x",
                &HistoryKind::Changed {
                    what: "marked done".into()
                }
            ),
            "🌐 @a:x marked done"
        );
        assert_eq!(
            web_note(
                "@a:x",
                &HistoryKind::Comment {
                    text: "on it".into()
                }
            ),
            "💬 @a:x: on it"
        );
    }
}
