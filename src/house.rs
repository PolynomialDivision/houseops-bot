//! The house: the database plus its Matrix presence. Matrix and the website go through the
//! same writes here ([`House::create`], [`House::change`], [`House::write`] …): each runs in
//! one transaction, then brings the item's card in the house room up to date, so both always
//! show the same thing.
//!
//! The cards are live messages (`mxbot_common::live`) on the shared SQLite outbox, rendered
//! from the database when they go out: one card per item, edited in place, quietly. Who must
//! hear of something (an item given to them, one where they are responsible) gets a direct
//! message: the write queues a notice in its transaction, the notices worker opens their
//! private chat (`mxbot_common::private::Chats`) and hands the message to the same outbox.

use std::{
    collections::BTreeSet,
    path::PathBuf,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Weak,
    },
    time::Duration,
};

use anyhow::{Context, Result};
use chrono::{NaiveDate, Utc};
use mxbot_common::{
    clock::Zone,
    format::Notify,
    live::{self, Live},
    matrix_sdk::{
        ruma::{EventId, OwnedEventId, OwnedRoomId, OwnedUserId, RoomId, UserId},
        Room,
    },
    outbox::{self, sqlite::SqliteStore, Outbox, Outgoing},
    private::{self, Book, Kept, Opened},
    settings::Settings as SettingsHandle,
    sqlite::{rusqlite::Connection, Db},
    Bot,
};
use tracing::{error, info, warn};

use crate::{
    config::{HouseConfig, Settings},
    domain::{
        invalid, CardRef, Draft, Item, ItemChange, ItemId, Mode, Photo, Place, Plan, Priority, Who,
    },
    people::People,
    places::Places,
    render::{self, Ctx, Names},
    store,
};

/// Largest photo taken (bytes), from Matrix and from the website.
pub const MAX_PHOTO_BYTES: usize = 20 * 1024 * 1024;

/// What a photo may be.
pub const PHOTO_TYPES: &[&str] = &[
    "image/jpeg",
    "image/png",
    "image/webp",
    "image/gif",
    "image/heic",
];

/// What the house is made of.
pub struct Parts {
    /// `None` without Matrix (the preview, tests of the website): no cards, no messages.
    pub bot: Option<Bot>,
    pub db: Db,
    pub config: HouseConfig,
    /// The website's address, for links on the cards.
    pub public_url: Option<String>,
    pub settings: SettingsHandle<Settings>,
    pub places: Option<Arc<Places>>,
    pub people: People,
    /// Where photos are kept (`<store>/photos`).
    pub photos: PathBuf,
    /// How the outbox retries (tests: once).
    pub outbox_policy: Option<outbox::Policy>,
}

#[derive(Clone)]
pub struct House {
    inner: Arc<Inner>,
}

struct Inner {
    bot: Option<Bot>,
    db: Db,
    config: HouseConfig,
    room_id: OwnedRoomId,
    public_url: Option<String>,
    settings: SettingsHandle<Settings>,
    cards: Option<Live<Cards, SqliteStore>>,
    chats: Option<private::Chats<ChatBook>>,
    zone: Zone,
    places: Option<Arc<Places>>,
    people: People,
    photos: PathBuf,
    /// Bumped by every write: the website asks for it to know when to reload.
    version: AtomicU64,
    /// A notice was queued.
    notices: tokio::sync::Notify,
    /// Who the history names for what the bot did itself (a plan's item, an assignment by
    /// responsibility).
    system: String,
}

impl House {
    pub async fn new(parts: Parts) -> Result<House> {
        let room_id = OwnedRoomId::try_from(parts.config.room_id.as_str()).with_context(|| {
            format!(
                "[house] room_id {:?} is not a room ID",
                parts.config.room_id
            )
        })?;
        let zone = Zone::or_env(parts.config.timezone)?;
        std::fs::create_dir_all(&parts.photos)
            .with_context(|| format!("creating {}", parts.photos.display()))?;
        let system = parts.bot.as_ref().map_or_else(
            || "@houseops:localhost".to_owned(),
            |b| b.user_id.to_string(),
        );
        let mut outbox = Outbox::new("cards and messages", SqliteStore(parts.db.clone()));
        if let Some(policy) = parts.outbox_policy {
            outbox = outbox.with_policy(policy);
        }
        let started = Utc::now().timestamp().max(1) as u64;
        let inner = Arc::new_cyclic(|weak: &Weak<Inner>| Inner {
            cards: parts
                .bot
                .as_ref()
                .map(|bot| Live::new(bot.client.clone(), Cards(weak.clone()), outbox)),
            chats: parts.bot.as_ref().map(|bot| {
                private::Chats::new(
                    bot.client.clone(),
                    bot.privacy(),
                    ChatBook(parts.db.clone()),
                )
                .finding_direct_chats()
            }),
            bot: parts.bot,
            db: parts.db,
            config: parts.config,
            room_id,
            public_url: parts.public_url,
            settings: parts.settings,
            zone,
            places: parts.places,
            people: parts.people,
            photos: parts.photos,
            version: AtomicU64::new(started),
            notices: tokio::sync::Notify::new(),
            system,
        });
        let house = House { inner };
        if let Some(cards) = house.cards() {
            cards.outbox().reconcile().await?;
        }
        Ok(house)
    }

    /// The Matrix bot. Only the Matrix handlers use this, and they only run with one.
    pub fn bot(&self) -> &Bot {
        self.inner.bot.as_ref().expect("House without Matrix")
    }

    /// The cards as live messages, with Matrix.
    pub fn cards(&self) -> Option<&Live<Cards, SqliteStore>> {
        self.inner.cards.as_ref()
    }

    pub fn chats(&self) -> Option<&private::Chats<ChatBook>> {
        self.inner.chats.as_ref()
    }

    pub fn config(&self) -> &HouseConfig {
        &self.inner.config
    }
    pub fn places(&self) -> Option<&Places> {
        self.inner.places.as_deref()
    }
    pub fn people(&self) -> &People {
        &self.inner.people
    }
    pub fn public_url(&self) -> Option<&str> {
        self.inner.public_url.as_deref()
    }
    pub fn settings(&self) -> Settings {
        self.inner.settings.get()
    }
    pub fn settings_handle(&self) -> &SettingsHandle<Settings> {
        &self.inner.settings
    }
    /// Changes of the runtime settings.
    pub fn settings_changes(&self) -> tokio::sync::watch::Receiver<u64> {
        self.inner.settings.store().subscribe()
    }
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
    /// Changes with every write.
    pub fn version(&self) -> u64 {
        self.inner.version.load(Ordering::SeqCst)
    }

    pub fn room(&self) -> Option<Room> {
        self.inner
            .bot
            .as_ref()?
            .client
            .get_room(&self.inner.room_id)
    }

    /// Read with the database's connection.
    pub async fn read<T: Send + 'static>(
        &self,
        f: impl FnOnce(&Connection) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        self.inner.db.run(move |c| f(c)).await
    }

    /// Everyone and every device by name, for texts.
    pub async fn names(&self) -> Result<Names> {
        let (members, devices) = self
            .read(|c| {
                let devices = store::devices(c, true)?
                    .into_iter()
                    .map(|d| (d.id, d.name))
                    .collect();
                Ok((store::members(c)?, devices))
            })
            .await?;
        Ok(Names {
            people: self.inner.people.clone(),
            members,
            devices,
        })
    }

    pub fn ctx<'a>(&'a self, names: &'a Names) -> Ctx<'a> {
        Ctx {
            house: &self.inner.config,
            places: self.places(),
            names,
            public_url: self.public_url(),
            today: self.today(),
        }
    }

    // ── Checks ────────────────────────────────────────────────────────────────

    /// A place as given (by the website, by a command): a floor or room of the model (a point
    /// in it), or, without a model, words.
    pub fn check_place(&self, place: &Place) -> Result<Place> {
        let text = place
            .place_text
            .as_deref()
            .map(crate::domain::clean)
            .filter(|t| !t.is_empty());
        match (&place.place, self.places()) {
            (Some(_), None) => Err(invalid(
                "no_building",
                "There is no building model: give the place in words.",
            )),
            (Some(id), Some(places)) => {
                if !places.exists(id) {
                    return Err(invalid(
                        "no_place",
                        format!("There is no place {id:?} in the building."),
                    ));
                }
                if let Some(point) = place.point {
                    if !places.fits(id, point) {
                        return Err(invalid("point_outside", "That point is not in that place."));
                    }
                }
                Ok(Place {
                    place: Some(id.clone()),
                    point: place.point,
                    place_text: None,
                })
            }
            (None, _) => {
                if place.point.is_some() {
                    return Err(invalid("point_outside", "A point needs a place."));
                }
                Ok(Place {
                    place: None,
                    point: None,
                    place_text: text,
                })
            }
        }
    }

    fn check_kind(&self, kind: &str) -> Result<()> {
        if self.inner.config.kind(kind).is_none() {
            let keys: Vec<&str> = self
                .inner
                .config
                .kinds
                .iter()
                .map(|k| k.key.as_str())
                .collect();
            return Err(invalid("no_kind", format!("Kinds: {}", keys.join(", "))));
        }
        Ok(())
    }

    /// A working group that exists in the directory.
    pub fn check_group(&self, group: &str) -> Result<()> {
        if !self.inner.people.has_group(group) {
            return Err(invalid(
                "no_group",
                format!("There is no group {group:?} in the directory."),
            ));
        }
        Ok(())
    }

    pub fn check_person(user: &str) -> Result<()> {
        UserId::parse(user)
            .map_err(|_| invalid("no_person", format!("{user:?} is no Matrix ID.")))?;
        Ok(())
    }

    fn check_change(&self, change: &ItemChange) -> Result<ItemChange> {
        Ok(match change {
            ItemChange::Kind(k) => {
                self.check_kind(k)?;
                change.clone()
            }
            ItemChange::Place(p) => ItemChange::Place(self.check_place(p)?),
            ItemChange::Group(Some(g)) => {
                self.check_group(g)?;
                change.clone()
            }
            ItemChange::Assignee(Some(u)) => {
                Self::check_person(u)?;
                change.clone()
            }
            other => other.clone(),
        })
    }

    // ── Writes ────────────────────────────────────────────────────────────────

    /// Something written: the website reloads, waiting notices go out.
    fn written(&self) {
        self.inner.version.fetch_add(1, Ordering::SeqCst);
        self.inner.notices.notify_one();
    }

    /// Any write in one transaction (devices, plans, responsibilities): `f` gets the
    /// transaction and the house's date.
    pub async fn write<T: Send + 'static>(
        &self,
        f: impl FnOnce(&Connection, NaiveDate) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let today = self.today();
        let result = self
            .inner
            .db
            .run(move |c| {
                let tx = c.transaction()?;
                let result = f(&tx, today)?;
                tx.commit()?;
                Ok(result)
            })
            .await?;
        self.written();
        Ok(result)
    }

    /// Report an item, give it to whoever is responsible, tell them, and post its card.
    pub async fn create(&self, draft: Draft, actor: &str) -> Result<Item> {
        let kind = draft
            .kind
            .clone()
            .unwrap_or_else(|| self.inner.config.fallback_kind());
        self.check_kind(&kind)?;
        let mut draft = draft;
        draft.place = self.check_place(&draft.place)?;
        if let Some(device) = draft.device_id {
            self.device_exists(device).await?;
        }
        let (house, actor_owned) = (self.clone(), actor.to_owned());
        let item = self
            .write(move |c, today| {
                let item = store::create_item(c, &draft, &kind, &actor_owned, None, Utc::now())?;
                house.hand_over(c, &item, None, &actor_owned, today)?;
                store::item(c, item.id)?.context("the new item")
            })
            .await?;
        info!("#{} reported by {actor}: {}", item.id, item.title);
        self.show_card(item.id).await;
        Ok(item)
    }

    async fn device_exists(&self, id: i64) -> Result<()> {
        let found = self.read(move |c| store::device(c, id)).await?;
        match found {
            Some(d) if d.retired_at.is_none() => Ok(()),
            _ => Err(invalid("no_device", format!("There is no device {id}."))),
        }
    }

    /// A new item goes to who is responsible for it (`plan`: the plan's own person or group
    /// first), and they hear of it; in `c`'s transaction.
    fn hand_over(
        &self,
        c: &Connection,
        item: &Item,
        plan: Option<&Plan>,
        actor: &str,
        today: NaiveDate,
    ) -> Result<()> {
        let now = Utc::now();
        let system = self.inner.system.clone();
        let mut assignee: Option<String> = None;
        let mut group: Option<String> = None;
        let mut tell: Vec<(String, &'static str)> = Vec::new();
        if let Some(p) = plan {
            assignee.clone_from(&p.assignee);
            group.clone_from(&p.group);
        }
        if assignee.is_none() && group.is_none() {
            for r in store::responsible_for(c, item)? {
                match (r.mode, r.who) {
                    (Mode::Assign, Who::Person(p)) if assignee.is_none() => assignee = Some(p),
                    (Mode::Assign, Who::Group(g)) if group.is_none() => group = Some(g),
                    (_, Who::Person(p)) => tell.push((p, "notify")),
                    (_, Who::Group(g)) => {
                        for p in self.inner.people.group_accounts(&g) {
                            tell.push((p, "notify"));
                        }
                    }
                }
            }
        }
        if let Some(g) = &group {
            store::change_item(
                c,
                item.id,
                &system,
                &ItemChange::Group(Some(g.clone())),
                now,
                today,
            )?;
            for p in self.inner.people.group_accounts(g) {
                tell.push((p, "group"));
            }
        }
        if let Some(p) = &assignee {
            store::change_item(
                c,
                item.id,
                &system,
                &ItemChange::Assignee(Some(p.clone())),
                now,
                today,
            )?;
            tell.push((p.clone(), "assigned"));
        }
        let item = store::item(c, item.id)?.context("the item")?;
        let mut told = BTreeSet::new();
        // the strongest reason first: assigned, then the group, then for their information
        tell.sort_by_key(|(_, why)| match *why {
            "assigned" => 0,
            "group" => 1,
            _ => 2,
        });
        for (user, why) in tell {
            if user == actor || !told.insert(user.clone()) {
                continue;
            }
            let text = self.notice_text(&item, why, actor);
            store::add_notice(c, &user, Some(item.id), &text, now)?;
        }
        Ok(())
    }

    /// What a direct message about `item` says.
    fn notice_text(&self, item: &Item, why: &str, actor: &str) -> String {
        let place = render::place_label(&item.place, self.places(), false)
            .map(|p| format!("\n📍 {p}"))
            .unwrap_or_default();
        let head = match why {
            "assigned" if actor == self.inner.system => {
                format!(
                    "📌 #{} {} is yours (you look after this).",
                    item.id, item.title
                )
            }
            "assigned" => format!("📌 #{} {} was given to you.", item.id, item.title),
            "group" => format!(
                "👥 #{} {} is for {} (your group).",
                item.id,
                item.title,
                item.group.as_deref().unwrap_or("your group")
            ),
            _ => format!("🔔 New: #{} {} (you look after this).", item.id, item.title),
        };
        let urgent = if item.priority == Priority::Urgent {
            "\n🔥 Urgent"
        } else {
            ""
        };
        let link = render::item_url(self.public_url(), item.id)
            .map(|u| format!("\n🌐 {u}"))
            .unwrap_or_default();
        format!("{head}{urgent}{place}{link}")
    }

    /// Apply `changes` to item `id` and bring Matrix up to date; someone given the item hears
    /// of it.
    pub async fn change(&self, id: ItemId, actor: &str, changes: Vec<ItemChange>) -> Result<Item> {
        let changes = changes
            .iter()
            .map(|c| self.check_change(c))
            .collect::<Result<Vec<_>>>()?;
        if let Some(ItemChange::Device(Some(device))) = changes
            .iter()
            .find(|c| matches!(c, ItemChange::Device(Some(_))))
        {
            self.device_exists(*device).await?;
        }
        let (house, actor_owned) = (self.clone(), actor.to_owned());
        let (item, changed) = self
            .write(move |c, today| {
                let now = Utc::now();
                let mut changed = false;
                for change in &changes {
                    if store::change_item(c, id, &actor_owned, change, now, today)?.is_none() {
                        continue;
                    }
                    changed = true;
                    let item = store::item(c, id)?.context("the item")?;
                    match change {
                        ItemChange::Assignee(Some(user)) if *user != actor_owned => {
                            let text = house.notice_text(&item, "assigned", &actor_owned);
                            store::add_notice(c, user, Some(id), &text, now)?;
                        }
                        ItemChange::Group(Some(group)) => {
                            for user in house.inner.people.group_accounts(group) {
                                if user != actor_owned {
                                    let text = house.notice_text(&item, "group", &actor_owned);
                                    store::add_notice(c, &user, Some(id), &text, now)?;
                                }
                            }
                        }
                        _ => {}
                    }
                }
                Ok((store::item(c, id)?.context("the item")?, changed))
            })
            .await?;
        if changed {
            self.show_card(id).await;
        }
        Ok(item)
    }

    /// An admin deletes item `id`: gone from every list, its photos with it, its card says it
    /// was removed.
    pub async fn delete_item(&self, id: ItemId, actor: &str) -> Result<()> {
        let actor = actor.to_owned();
        let photos = self
            .write(move |c, _| store::delete_item(c, id, &actor, Utc::now()))
            .await?;
        for photo in photos {
            self.remove_photo_file(&photo);
        }
        self.show_card(id).await;
        Ok(())
    }

    fn photo_path(&self, photo_id: &str) -> Option<PathBuf> {
        // our own hex IDs only: never a path from outside
        (photo_id.len() == 32 && photo_id.chars().all(|c| c.is_ascii_hexdigit()))
            .then(|| self.inner.photos.join(photo_id))
    }

    fn remove_photo_file(&self, photo_id: &str) {
        if let Some(path) = self.photo_path(photo_id) {
            if let Err(e) = std::fs::remove_file(&path) {
                if e.kind() != std::io::ErrorKind::NotFound {
                    warn!("Could not remove the photo {photo_id}: {e}");
                }
            }
        }
    }

    /// A photo's bytes.
    pub async fn photo_bytes(&self, photo: &Photo) -> Result<Vec<u8>> {
        let path = self
            .photo_path(&photo.id)
            .ok_or_else(|| crate::domain::not_found("no_photo", "no such photo"))?;
        Ok(tokio::fs::read(path).await?)
    }

    /// Keep a photo of item `id` (from the website or Matrix): the file in the photos
    /// directory, the row in the database.
    pub async fn add_photo(
        &self,
        id: ItemId,
        actor: &str,
        file_name: &str,
        mime: &str,
        data: Vec<u8>,
    ) -> Result<Photo> {
        if data.len() > MAX_PHOTO_BYTES {
            return Err(invalid(
                "too_large",
                "That photo is too big (at most 20 MB).",
            ));
        }
        let mime = mime
            .split(';')
            .next()
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        if !PHOTO_TYPES.contains(&mime.as_str()) {
            return Err(invalid(
                "photo_type",
                "Only photos (JPEG, PNG, WebP, GIF, HEIC).",
            ));
        }
        let photo = Photo {
            id: hex::encode(rand::random::<[u8; 16]>()),
            item_id: id,
            file_name: clean_file_name(file_name),
            mime,
            size: data.len() as u64,
            added_by: actor.to_owned(),
            added_at: Utc::now(),
        };
        let path = self.photo_path(&photo.id).context("photo path")?;
        tokio::fs::write(&path, &data)
            .await
            .with_context(|| format!("writing {}", path.display()))?;
        let row = photo.clone();
        if let Err(e) = self.write(move |c, _| store::add_photo(c, &row)).await {
            self.remove_photo_file(&photo.id);
            return Err(e);
        }
        self.show_card(id).await;
        Ok(photo)
    }

    pub async fn remove_photo(&self, id: ItemId, photo_id: &str, actor: &str) -> Result<bool> {
        let (pid, actor) = (photo_id.to_owned(), actor.to_owned());
        let gone = self
            .write(move |c, _| store::remove_photo(c, id, &pid, &actor, Utc::now()))
            .await?;
        if gone {
            self.remove_photo_file(photo_id);
            self.show_card(id).await;
        }
        Ok(gone)
    }

    /// Raise the items of the maintenance plans whose time has come (one open item per plan at
    /// most): their IDs.
    pub async fn raise_due_plans(&self) -> Result<Vec<ItemId>> {
        let kind = if self.inner.config.kind("maintenance").is_some() {
            "maintenance".to_owned()
        } else {
            self.inner.config.fallback_kind()
        };
        let house = self.clone();
        let raised = self
            .write(move |c, today| {
                let mut raised = Vec::new();
                for plan in store::plans_due(c, today)? {
                    let place = match (&plan.place, plan.device_id) {
                        (Some(p), _) => Place::model(p, None),
                        (None, Some(d)) => store::device(c, d)?
                            .map(|d| Place {
                                point: None,
                                ..d.place
                            })
                            .unwrap_or_default(),
                        (None, None) => Place::default(),
                    };
                    let draft = Draft {
                        title: plan.title.clone(),
                        kind: Some(kind.clone()),
                        priority: Some(plan.priority),
                        description: plan.notes.clone(),
                        place,
                        device_id: plan.device_id,
                        due: Some(plan.next_due),
                    };
                    let system = house.inner.system.clone();
                    let item =
                        store::create_item(c, &draft, &kind, &system, Some(plan.id), Utc::now())?;
                    house.hand_over(c, &item, Some(&plan), &system, today)?;
                    raised.push(item.id);
                }
                Ok(raised)
            })
            .await?;
        for id in &raised {
            info!("Maintenance due: #{id} raised");
            self.show_card(*id).await;
        }
        Ok(raised)
    }

    // ── Cards ─────────────────────────────────────────────────────────────────

    /// Bring item `id`'s card up to date: post it if it has none yet, else edit it.
    pub async fn show_card(&self, id: ItemId) {
        let Some(cards) = self.cards() else {
            return;
        };
        if self.room().is_none() {
            warn!(
                "Not in the house room {}: the card of #{id} waits",
                self.inner.room_id
            );
            return;
        }
        if let Err(e) = cards.show(&card_id(id), &self.inner.room_id).await {
            error!("Could not bring the card of #{id} up to date: {e:#}");
        }
    }

    // ── Direct messages ───────────────────────────────────────────────────────

    /// Hand the waiting notices to the outbox, each in its person's private chat (opened if
    /// need be). One whose chat the server cannot say about now waits for the next pass.
    pub async fn deliver_notices(&self) -> Result<()> {
        let (Some(chats), Some(cards)) = (self.chats(), self.cards()) else {
            return Ok(());
        };
        let waiting = self.read(store::waiting_notices).await?;
        let mut queued = false;
        for (id, user, text) in waiting {
            let Ok(user_id) = UserId::parse(&user) else {
                self.read(move |c| store::notice_queued(c, id, Utc::now()))
                    .await?;
                continue;
            };
            let room = match chats.open(&user_id).await {
                Ok(
                    Opened::Existing(r)
                    | Opened::Reinvited(r)
                    | Opened::Created(r)
                    | Opened::Waiting(r),
                ) => r,
                Ok(Opened::Unsure) => continue,
                Err(e) => {
                    warn!("Could not open a private chat with {user}: {e:#}");
                    continue;
                }
            };
            let message = crate::outgoing::direct(text);
            let row = Outgoing::new(format!("notice:{id}"), room.room_id(), &message);
            self.inner
                .db
                .run(move |c| {
                    let tx = c.transaction()?;
                    outbox::sqlite::enqueue(&tx, &row)?;
                    store::notice_queued(&tx, id, Utc::now())?;
                    tx.commit()?;
                    Ok(())
                })
                .await?;
            queued = true;
        }
        if queued {
            cards.outbox().wake();
        }
        Ok(())
    }

    /// The notices for the rest of the bot's life: after each write, at least every minute.
    pub async fn run_notices(self) -> Result<()> {
        loop {
            if let Err(e) = self.deliver_notices().await {
                warn!("Direct messages: {e:#}");
            }
            let _ =
                tokio::time::timeout(Duration::from_secs(60), self.inner.notices.notified()).await;
        }
    }
}

/// A file name as people see it: no path, no control characters, not too long.
fn clean_file_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let clean: String = base.chars().filter(|c| !c.is_control()).take(100).collect();
    if clean.trim().is_empty() {
        "photo".to_owned()
    } else {
        clean.trim().to_owned()
    }
}

/// The live message name of item `id`'s card.
fn card_id(id: ItemId) -> String {
    format!("card:{id}")
}

/// The items' cards as live messages, from the database (where each one is: `items.card_*`).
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
        let cards = house.read(store::cards).await.unwrap_or_else(|e| {
            error!("Reading the cards: {e:#}");
            Vec::new()
        });
        cards
            .into_iter()
            .filter_map(|(id, card)| {
                let room = OwnedRoomId::try_from(card.room_id.as_str()).ok()?;
                let event = OwnedEventId::try_from(card.event_id.as_str()).ok()?;
                Some(live::Shown::new(card_id(id), &room, &event).taps())
            })
            .collect()
    }

    async fn render(&self, id: &str, room: &RoomId, purpose: live::Purpose) -> Option<live::View> {
        let house = self.house()?;
        let id: ItemId = id.strip_prefix("card:")?.parse().ok()?;
        if room != house.room_id() {
            return None;
        }
        let names = house.names().await.ok()?;
        let (item, deleted) = house
            .read(move |c| Ok((store::item(c, id)?, store::deleted_card(c, id)?)))
            .await
            .ok()?;
        let quiet = Notify::OnlyNew {
            before: Default::default(),
            room: true,
        };
        let Some(item) = item else {
            // deleted: what the card said goes, nothing to tap
            let (_, by) = deleted?;
            let (plain, html) = render::deleted_card(id, &by, &names);
            let none: &[&str] = &[];
            return Some(
                live::View::new(crate::outgoing::card_content(plain, html))
                    .buttons(none)
                    .notify(quiet),
            );
        };
        let (plain, html) = render::card(&item, &house.ctx(&names));
        let message = match purpose {
            live::Purpose::Post => {
                let ping_room =
                    item.priority == Priority::Urgent && house.settings().urgent_pings_room;
                crate::outgoing::card(plain, html, ping_room)
            }
            live::Purpose::Edit => crate::outgoing::card_content(plain, html),
        };
        // an urgent card mentioned @room when posted: an edit does not notify anyone again
        let buttons: &[&str] = if item.is_open() { &["✋", "✅"] } else { &[] };
        Some(live::View::new(message).buttons(buttons).notify(quiet))
    }

    async fn posted(&self, id: &str, room: &RoomId, event: &EventId) {
        let (Some(house), Some(id)) = (
            self.house(),
            id.strip_prefix("card:")
                .and_then(|id| id.parse::<ItemId>().ok()),
        ) else {
            return;
        };
        let card = CardRef {
            room_id: room.to_string(),
            event_id: event.to_string(),
        };
        if let Err(e) = house.read(move |c| store::set_card(c, id, &card)).await {
            error!("Keeping the card of #{id}: {e:#}");
        }
    }
}

/// The bot's private chats, in the database (`private_chats`).
#[derive(Clone)]
pub struct ChatBook(Db);

impl Book for ChatBook {
    async fn chat_of(&self, user: &UserId) -> Result<Option<Kept>> {
        let user = user.to_string();
        let kept = self.0.run(move |c| store::chat_of(c, &user)).await?;
        Ok(kept.and_then(|(room, joined)| {
            Some(Kept {
                room: OwnedRoomId::try_from(room).ok()?,
                joined: Some(joined),
            })
        }))
    }

    async fn owner_of(&self, room: &RoomId) -> Result<Option<OwnedUserId>> {
        let room = room.to_string();
        let owner = self.0.run(move |c| store::chat_owner(c, &room)).await?;
        Ok(owner.and_then(|u| OwnedUserId::try_from(u).ok()))
    }

    async fn keep(&self, user: &UserId, room: &RoomId) -> Result<()> {
        let (user, room) = (user.to_string(), room.to_string());
        self.0.run(move |c| store::keep_chat(c, &user, &room)).await
    }

    async fn joined(&self, user: &UserId, room: &RoomId) -> Result<bool> {
        let (user, room) = (user.to_string(), room.to_string());
        // the bot does not greet: it writes when there is something to say
        self.0
            .run(move |c| store::chat_joined(c, &user, &room))
            .await
            .map(|_| false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_names_lose_their_paths() {
        assert_eq!(clean_file_name("../../etc/passwd"), "passwd");
        assert_eq!(clean_file_name("C:\\x\\leak.jpg"), "leak.jpg");
        assert_eq!(clean_file_name(" \n"), "photo");
    }
}
