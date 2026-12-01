//! Matrix side: commands, thread replies, photos and reactions.
//!
//! Conventions that keep the house room calm:
//! * the card itself is the confirmation for new tasks and is edited in
//!   place instead of answered;
//! * a command that worked gets a 👍 reaction, not a reply;
//! * plain replies in a task's thread are comments, photos there are
//!   attachments: nothing to learn.

use chrono::Utc;
use mxbot_common::{
    dispatch::{
        Call, Command as Called, Event, InboundBuilder, Kind, Member, Outcome, Reaction, Redaction,
        Rooms, Said,
    },
    format,
    matrix_sdk::{
        media::{MediaFormat, MediaRequestParameters},
        ruma::{
            events::room::{
                message::{MessageType, OriginalSyncRoomMessageEvent, Relation},
                MediaSource,
            },
            OwnedEventId, OwnedUserId,
        },
        Room,
    },
    private::{self, Membership, Opened, Privacy},
    send,
};
use tracing::{error, info, warn};

use crate::{
    house::{House, Origin},
    model::{Change, ClaimReaction, Status, TaskId},
    parse::{self, Action, Command, Tag},
    render,
};

/// Largest photo taken over from Matrix (bytes).
const MAX_ATTACHMENT_BYTES: usize = 20 * 1024 * 1024;

/// What the bot receives (the admin console runs in the pipeline): messages in the house room,
/// and in a direct chat from someone who is in the house room right now (asked of the server)
/// or an admin; taps, their redactions and leaves only in the house room. While the server
/// cannot say whether the sender is in the house room, a message comes again later.
pub fn inbound(house: &House) -> InboundBuilder {
    let (rooms, commands, messages, reactions, members, redactions) = (
        house.clone(),
        house.clone(),
        house.clone(),
        house.clone(),
        house.clone(),
        house.clone(),
    );
    house
        .bot()
        .inbound()
        .commands(parse::COMMANDS)
        .rooms(Rooms::check_kind(move |event: Event, kind: Kind| {
            let house = rooms.clone();
            async move {
                if event.room.room_id() == house.room_id() {
                    return true;
                }
                matches!(kind, Kind::Message | Kind::Command)
                    && sender_in_house(&house, &event).await != Membership::NotJoined
            }
        }))
        .on_command(move |event: Event, called: Called| {
            let house = commands.clone();
            async move {
                let (Some(ev), Call::Run { spec, rest, .. }) = (event.message_event(), called.call)
                else {
                    return Outcome::Done;
                };
                if let Some(outcome) = not_now(&house, &event).await {
                    return outcome;
                }
                let command = parse::command(spec.name, &rest);
                on_message(&house, &event.room, &ev, Some(command))
                    .await
                    .unwrap_or_else(|e| {
                        error!("Handling command {}: {e:#}", ev.event_id);
                        Outcome::Done
                    })
            }
        })
        .on_message(move |event: Event, _: Said| {
            let house = messages.clone();
            async move {
                let Some(ev) = event.message_event() else {
                    return Outcome::Done;
                };
                if let Some(outcome) = not_now(&house, &event).await {
                    return outcome;
                }
                on_message(&house, &event.room, &ev, None)
                    .await
                    .unwrap_or_else(|e| {
                        error!("Handling message {}: {e:#}", ev.event_id);
                        Outcome::Done
                    })
            }
        })
        .on_reaction(move |event: Event, reaction: Reaction| {
            let house = reactions.clone();
            async move { on_reaction(&house, &event, &reaction).await }
        })
        .on_member(move |_: Event, member: Member| {
            // Leaving (or being removed from) the house room ends every web sign-in of that
            // person.
            let house = members.clone();
            async move {
                if member.gone() {
                    let n = house.store().revoke_sessions(member.user.as_str()).await;
                    if n > 0 {
                        info!("Ended {n} web session(s) of someone who left the house room");
                    }
                }
            }
        })
        .on_redaction(move |_: Event, redaction: Redaction| {
            let house = redactions.clone();
            async move { on_redaction(&house, redaction).await }
        })
}

// ── Messages ──────────────────────────────────────────────────────────────────

/// Whether `event`'s sender may write to the bot where it came from: in the house room anyone;
/// elsewhere an admin, or someone in the house room right now (asked of the server: `Unknown`
/// while it cannot say).
async fn sender_in_house(house: &House, event: &Event) -> Membership {
    if event.room.room_id() == house.room_id() || house.bot().is_admin(&event.sender) {
        return Membership::Joined;
    }
    private::membership_now(&house.bot().client, house.room_id(), &event.sender).await
}

/// A message from outside the house room whose sender is not in it (dropped) or of whom the
/// server cannot say now (handed back, it comes again); `None`: handle it.
async fn not_now(house: &House, event: &Event) -> Option<Outcome> {
    match sender_in_house(house, event).await {
        Membership::Joined => None,
        Membership::NotJoined => Some(Outcome::Done),
        Membership::Unknown => Some(Outcome::RetryIn(private::ASK_AGAIN)),
    }
}

/// The task whose thread `ev` is in, if any.
async fn thread_task(house: &House, ev: &OriginalSyncRoomMessageEvent) -> Option<TaskId> {
    let Some(Relation::Thread(thread)) = &ev.content.relates_to else {
        return None;
    };
    house
        .store()
        .read(|state| state.task_by_card(thread.event_id.as_str()))
}

async fn remember_sender(house: &House, room: &Room, sender: &OwnedUserId) {
    if let Ok(Some(member)) = room.get_member(sender).await {
        if let Some(name) = member
            .display_name()
            .and_then(format::sanitize_display_name)
        {
            house
                .store()
                .remember_names([(sender.to_string(), name)])
                .await;
        }
    }
}

/// A message, or a command of [`parse::COMMANDS`] (`command`).
async fn on_message(
    house: &House,
    room: &Room,
    ev: &OriginalSyncRoomMessageEvent,
    command: Option<Command>,
) -> anyhow::Result<Outcome> {
    // An edit is no message (the pipeline hands it to no one here); outside the house room
    // only people in it and admins reach this (the pipeline's room check).
    let in_house = room.room_id() == house.room_id();
    if in_house {
        remember_sender(house, room, &ev.sender).await;
    }
    let thread = if in_house {
        thread_task(house, ev).await
    } else {
        None
    };
    let sender = ev.sender.as_str();

    let (body, html) = match &ev.content.msgtype {
        MessageType::Text(t) => (
            t.body.as_str(),
            t.formatted.as_ref().map(|f| f.body.as_str()),
        ),
        MessageType::Notice(_) => return Ok(Outcome::Done),
        MessageType::Image(img) => {
            if !in_house {
                return Ok(Outcome::Done);
            }
            let name = img.filename().to_owned();
            let caption = img.caption().map(str::to_owned);
            return on_media(
                house,
                room,
                ev,
                thread,
                img.source.clone(),
                &name,
                image_mime(img),
                caption,
            )
            .await
            .map(|()| Outcome::Done);
        }
        MessageType::File(file) => {
            if !in_house {
                return Ok(Outcome::Done);
            }
            let mime = file
                .info
                .as_ref()
                .and_then(|i| i.mimetype.clone())
                .unwrap_or_else(|| "application/octet-stream".to_owned());
            let name = file.filename().to_owned();
            let caption = file.caption().map(str::to_owned);
            return on_media(
                house,
                room,
                ev,
                thread,
                file.source.clone(),
                &name,
                mime,
                caption,
            )
            .await
            .map(|()| Outcome::Done);
        }
        _ => return Ok(Outcome::Done),
    };

    let Some(command) = command else {
        // Anything else said in a task's thread is a comment on it.
        if let Some(id) = thread {
            let text = strip_reply_fallback(body);
            house
                .change(id, sender, vec![Change::Comment(text)], Origin::Matrix)
                .await?;
        }
        return Ok(Outcome::Done);
    };

    match command {
        Command::Create(text) => {
            if !in_house {
                reply(
                    house,
                    room,
                    ev,
                    "🏠 Create tasks in the house room, so everyone sees them.",
                )
                .await;
                return Ok(Outcome::Done);
            }
            match parse::parse_draft(&text, house.config()) {
                Some(draft) => {
                    house.create(draft, sender).await;
                }
                None => {
                    reply(
                        house,
                        room,
                        ev,
                        "🤔 What needs doing?\n💡 e.g. !task Fix the kitchen tap #kitchen",
                    )
                    .await
                }
            }
        }
        Command::List(filter) => {
            let (plain, html) = house.store().read(|state| {
                render::list(state, house.config(), filter, sender, house.public_url())
            });
            reply_html(room, ev, plain, html).await;
        }
        Command::Help => {
            let (plain, html) = render::help(house.public_url());
            reply_html(room, ev, plain, html).await;
        }
        Command::Usage(text) => reply(house, room, ev, &format!("💡 Usage: {text}")).await,
        Command::Web { logout } => return Ok(web_link(house, room, ev, logout).await),
        Command::Act { id, action } => {
            let Some(id) = id.or(thread) else {
                reply(
                    house,
                    room,
                    ev,
                    "🤔 Which task?\n💡 Add its number (!done 12) or reply in its thread.",
                )
                .await;
                return Ok(Outcome::Done);
            };
            act(house, room, ev, id, action, html).await?;
        }
    }
    Ok(Outcome::Done)
}

/// Replies quote the original in their plain body ("> <@a:x> …"); a comment
/// is only the new text.
fn strip_reply_fallback(body: &str) -> String {
    let lines: Vec<&str> = body.lines().collect();
    let start = lines
        .iter()
        .position(|l| !l.starts_with('>'))
        .unwrap_or(lines.len());
    lines[start..].join("\n").trim().to_owned()
}

fn image_mime(
    img: &mxbot_common::matrix_sdk::ruma::events::room::message::ImageMessageEventContent,
) -> String {
    img.info
        .as_ref()
        .and_then(|i| i.mimetype.clone())
        .unwrap_or_else(|| "image/jpeg".to_owned())
}

#[allow(clippy::too_many_arguments)]
async fn on_media(
    house: &House,
    room: &Room,
    ev: &OriginalSyncRoomMessageEvent,
    thread: Option<TaskId>,
    source: MediaSource,
    file_name: &str,
    mime: String,
    caption: Option<String>,
) -> anyhow::Result<()> {
    let sender = ev.sender.as_str();
    // A photo captioned "!task …" in the room creates a task with it.
    let task_id = match (thread, caption.as_deref().and_then(parse::parse_command)) {
        (Some(id), _) => id,
        (None, Some(Command::Create(text))) => match parse::parse_draft(&text, house.config()) {
            Some(draft) => house.create(draft, sender).await.id,
            None => return Ok(()),
        },
        _ => return Ok(()),
    };
    let data = house
        .bot()
        .client
        .media()
        .get_media_content(
            &MediaRequestParameters {
                source,
                format: MediaFormat::File,
            },
            true,
        )
        .await?;
    if data.len() > MAX_ATTACHMENT_BYTES {
        reply(
            house,
            room,
            ev,
            "📦 That file is too big to attach (max 20 MB).",
        )
        .await;
        return Ok(());
    }
    let attachment = house
        .store()
        .save_attachment(file_name, &mime, &data, sender, Utc::now())
        .await?;
    house
        .change(
            task_id,
            sender,
            vec![Change::AddAttachment(attachment)],
            Origin::Matrix,
        )
        .await?;
    info!("Photo attached to #{task_id} from Matrix");
    Ok(())
}

async fn act(
    house: &House,
    room: &Room,
    ev: &OriginalSyncRoomMessageEvent,
    id: TaskId,
    action: Action,
    html: Option<&str>,
) -> anyhow::Result<()> {
    let sender = ev.sender.as_str();
    let exists = house.store().read(|state| state.tasks.contains_key(&id));
    if !exists {
        reply(house, room, ev, &format!("🔍 There is no task #{id}.")).await;
        return Ok(());
    }
    let change = match action {
        Action::Show => {
            let (plain, html) = house.store().read(|state| {
                let task = &state.tasks[&id];
                render::card(
                    task,
                    state,
                    house.config(),
                    house.public_url(),
                    house.today(),
                )
            });
            reply_html(room, ev, plain, html).await;
            return Ok(());
        }
        Action::Done => Change::Status(Status::Done, None),
        Action::Claim => Change::Assignee(Some(sender.to_owned())),
        Action::Unclaim => Change::Assignee(None),
        Action::Drop => Change::Status(Status::Dropped, None),
        Action::Reopen => Change::Status(Status::Open, None),
        Action::Wait(reason) => Change::Status(Status::Waiting, reason),
        Action::Priority(p) => Change::Priority(p),
        Action::Rename(title) => Change::Title(title),
        Action::Describe(text) => Change::Description(text),
        Action::Location(None) => Change::Location(None),
        Action::Location(Some(text)) => match parse::resolve_tag(&text, house.config()) {
            Tag::Location(name) => Change::Location(Some(name)),
            // "!loc repair" is almost certainly a slip; take it literally.
            Tag::Category(_) => Change::Location(Some(text)),
        },
        Action::Category(None) => Change::Category(None),
        Action::Category(Some(text)) => match parse::resolve_tag(&text, house.config()) {
            Tag::Category(key) => Change::Category(Some(key)),
            Tag::Location(_) => {
                let keys: Vec<&str> = house
                    .config()
                    .categories
                    .iter()
                    .map(|c| c.key.as_str())
                    .collect();
                reply(
                    house,
                    room,
                    ev,
                    &format!("🏷️ Categories: {}", keys.join(", ")),
                )
                .await;
                return Ok(());
            }
        },
        Action::Due(text) => match parse::parse_due(&text, house.today()) {
            Ok(due) => Change::Due(due),
            Err(()) => {
                reply(house, room, ev, "📅 I couldn't read that date.\n💡 Try: fri, tomorrow, in 3 days, 3.10., 2026-10-03, none").await;
                return Ok(());
            }
        },
        Action::Assign(text) => {
            let members = house.store().read(|state| state.members.clone());
            match parse::resolve_person(&text, html, sender, &members) {
                Ok(person) => Change::Assignee(person),
                Err(()) => {
                    reply(
                        house,
                        room,
                        ev,
                        "🤔 Who's that?\n💡 Mention them (@name), or use me or none.",
                    )
                    .await;
                    return Ok(());
                }
            }
        }
    };
    house
        .change(id, sender, vec![change], Origin::Matrix)
        .await?;
    acknowledge(room, &ev.event_id).await;
    Ok(())
}

async fn web_link(
    house: &House,
    room: &Room,
    ev: &OriginalSyncRoomMessageEvent,
    logout: bool,
) -> Outcome {
    let sender = ev.sender.as_str();
    let Some(public_url) = house.public_url() else {
        reply(
            house,
            room,
            ev,
            "🌐 The web app is not set up for this house.",
        )
        .await;
        return Outcome::Done;
    };
    if logout {
        let n = house.store().revoke_sessions(sender).await;
        reply(
            house,
            room,
            ev,
            &format!("👋 Signed you out of the web app on {n} device(s)."),
        )
        .await;
        return Outcome::Done;
    }
    // Never post the link in a shared room: only in her private chat with the bot (the one
    // verdict: just the bot and this person, encrypted), this one or another, or one the bot
    // opened that waits for her to join; while the server cannot say, nowhere: the command
    // comes again.
    let chats = private::Chats::new(
        house.bot().client.clone(),
        house.bot().privacy(),
        private::NoBook,
    )
    .finding_direct_chats();
    let (dm, direct) = match chats.check(room, &ev.sender).await {
        Privacy::Private => (Some(room.clone()), true),
        Privacy::Unknown => return Outcome::RetryIn(private::ASK_AGAIN),
        Privacy::NotPrivate(_) => match chats.open(&ev.sender).await {
            Ok(
                Opened::Existing(dm)
                | Opened::Reinvited(dm)
                | Opened::Waiting(dm)
                | Opened::Created(dm),
            ) => (Some(dm), false),
            Ok(Opened::Unsure) => return Outcome::RetryIn(private::ASK_AGAIN),
            Err(e) => {
                warn!("Could not open a direct chat with {sender}: {e:#}");
                (None, false)
            }
        },
    };
    let Some(dm) = dm else {
        reply(
            house,
            room,
            ev,
            "😕 I couldn't open a direct chat.\n💬 Start one with me and send !web there.",
        )
        .await;
        return Outcome::Done;
    };
    let token = house.store().new_session(sender, Utc::now()).await;
    let link = format!("{public_url}/login#{token}");
    let text = format!(
        "🔑 Your personal link to the house tasks:\n{link}\n\n🤫 Don't share it. It keeps you signed in on that device.\n🚪 !web logout signs you out everywhere."
    );
    if let Err(e) = send::post(&dm, &crate::outgoing::direct(text), &send::SendKey::fresh()).await {
        warn!("Could not send web link to {sender}: {e}");
        reply(house, room, ev, "😕 I couldn't message you directly.\n💬 Open a direct chat with me and send !web there.").await;
    } else if !direct {
        reply(
            house,
            room,
            ev,
            "📬 Sent you a direct message with your link.",
        )
        .await;
    }
    Outcome::Done
}

async fn acknowledge(room: &Room, event_id: &OwnedEventId) {
    let key = send::SendKey::new("houseops:ack", event_id);
    if let Err(e) = mxbot_common::reaction::react(room, event_id, "👍", &key).await {
        warn!("Could not acknowledge {event_id}: {e}");
    }
}

/// Answer in the same place: the thread the message is in, else the room.
async fn reply(_house: &House, room: &Room, ev: &OriginalSyncRoomMessageEvent, text: &str) {
    let html = format::html_escape(text).replace('\n', "<br>");
    reply_html(room, ev, text.to_owned(), html).await;
}

async fn reply_html(room: &Room, ev: &OriginalSyncRoomMessageEvent, plain: String, html: String) {
    let message = crate::outgoing::reply(ev, plain, html);
    if let Err(e) = send::post(room, &message, &send::SendKey::fresh()).await {
        warn!("Could not reply in {}: {e}", room.room_id());
    }
}

// ── Reactions ─────────────────────────────────────────────────────────────────

/// Drop emoji variation selectors and skin tones: "✋🏽" counts as "✋".
fn base_emoji(key: &str) -> String {
    key.chars()
        .filter(|&c| {
            !('\u{FE00}'..='\u{FE0F}').contains(&c) && !('\u{1F3FB}'..='\u{1F3FF}').contains(&c)
        })
        .collect()
}

fn is_claim(key: &str) -> bool {
    matches!(
        base_emoji(key).as_str(),
        "✋" | "🙋" | "🙋‍♀" | "🙋‍♂" | "🖐" | "👋"
    )
}

fn is_done(key: &str) -> bool {
    matches!(base_emoji(key).as_str(), "✅" | "✔" | "☑")
}

async fn on_reaction(house: &House, event: &Event, reaction: &Reaction) {
    let (event_id, key) = (&reaction.target, &reaction.key);
    let Some(id) = house
        .store()
        .read(|state| state.task_by_card(event_id.as_str()))
    else {
        return;
    };
    let sender = event.sender.as_str();
    let result = if is_claim(key) {
        let assignee = house
            .store()
            .read(|state| state.tasks[&id].assignee.clone());
        // Taking over someone else's task goes through !assign, deliberately.
        if assignee.as_deref().is_some_and(|a| a != sender) {
            return;
        }
        house
            .store()
            .remember_claim(
                event.event_id.to_string(),
                ClaimReaction {
                    task: id,
                    user_id: sender.to_owned(),
                },
            )
            .await;
        house
            .change(
                id,
                sender,
                vec![Change::Assignee(Some(sender.to_owned()))],
                Origin::Matrix,
            )
            .await
    } else if is_done(key) {
        house
            .change(
                id,
                sender,
                vec![Change::Status(Status::Done, None)],
                Origin::Matrix,
            )
            .await
    } else {
        return;
    };
    if let Err(e) = result {
        warn!("Reaction on #{id}: {e:#}");
    }
}

/// A retracted ✋ gives the task back, if that person still has it.
async fn on_redaction(house: &House, redaction: Redaction) {
    let Some(redacted) = redaction.target else {
        return;
    };
    let Some(claim) = house.store().take_claim(redacted.as_str()).await else {
        return;
    };
    let still_theirs = house.store().read(|state| {
        state
            .tasks
            .get(&claim.task)
            .is_some_and(|t| t.is_open() && t.assignee.as_deref() == Some(claim.user_id.as_str()))
    });
    if still_theirs {
        if let Err(e) = house
            .change(
                claim.task,
                &claim.user_id,
                vec![Change::Assignee(None)],
                Origin::Matrix,
            )
            .await
        {
            warn!("Unclaim of #{}: {e:#}", claim.task);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reply_fallbacks_are_not_part_of_the_comment() {
        assert_eq!(
            strip_reply_fallback("> <@a:x> Fix the tap\n> more\n\nOrdered a washer"),
            "Ordered a washer"
        );
        assert_eq!(strip_reply_fallback("plain comment"), "plain comment");
    }

    #[test]
    fn reaction_keys_ignore_skin_tones_and_variation_selectors() {
        assert!(is_claim("✋"));
        assert!(is_claim("✋🏽"));
        assert!(is_claim("🙋\u{200D}♀\u{FE0F}"));
        assert!(is_done("✔\u{FE0F}"));
        assert!(!is_done("✋"));
        assert!(!is_claim("👍"));
    }
}
