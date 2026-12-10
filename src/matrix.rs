//! Matrix side: commands, thread replies, photos and reactions.
//!
//! Conventions that keep the house room calm:
//! * the card itself is the confirmation for a new item and is edited in place instead of
//!   answered;
//! * a command that worked gets a 👍 reaction, not a reply;
//! * plain replies in an item's thread are comments, photos there are its photos: nothing to
//!   learn;
//! * someone given an item hears of it in their private chat, not in the room.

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
    private::{self, Membership},
    send,
};
use tracing::{error, info, warn};

use crate::{
    domain::{Draft, ItemChange, ItemId, Problem, Status},
    house::{House, MAX_PHOTO_BYTES},
    parse::{self, Action, Command},
    render::{self, ListFilter},
    store::{self, ItemFilter},
};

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
                match kind {
                    Kind::Message | Kind::Command => {
                        sender_in_house(&house, &event).await != Membership::NotJoined
                    }
                    // someone joining the private chat the bot keeps for them
                    Kind::Member => true,
                    _ => false,
                }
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
        .on_member(move |event: Event, member: Member| {
            // someone joined the private chat the bot opened for them: it is theirs now
            let house = members.clone();
            async move {
                if let Some(chats) = house.chats() {
                    if let Err(e) = chats.joined(&event.room, &member).await {
                        warn!("A member event in {}: {e:#}", event.room.room_id());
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

/// The item whose thread `ev` is in, if any.
async fn thread_item(
    house: &House,
    ev: &OriginalSyncRoomMessageEvent,
) -> anyhow::Result<Option<ItemId>> {
    let Some(Relation::Thread(thread)) = &ev.content.relates_to else {
        return Ok(None);
    };
    let root = thread.event_id.to_string();
    house.read(move |c| store::item_by_card(c, &root)).await
}

async fn remember_sender(house: &House, room: &Room, sender: &OwnedUserId) {
    if let Ok(Some(member)) = room.get_member(sender).await {
        if let Some(name) = member
            .display_name()
            .and_then(format::sanitize_display_name)
        {
            let user = sender.to_string();
            if let Err(e) = house
                .read(move |c| store::remember_name(c, &user, &name))
                .await
            {
                warn!("Keeping a name: {e:#}");
            }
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
        thread_item(house, ev).await?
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
            let mime = img
                .info
                .as_ref()
                .and_then(|i| i.mimetype.clone())
                .unwrap_or_else(|| "image/jpeg".to_owned());
            let photo = Media {
                source: img.source.clone(),
                file_name: img.filename().to_owned(),
                mime,
                caption: img.caption().map(str::to_owned),
            };
            on_media(house, room, ev, thread, photo).await?;
            return Ok(Outcome::Done);
        }
        _ => return Ok(Outcome::Done),
    };

    let Some(command) = command else {
        // Anything else said in an item's thread is a comment on it.
        if let Some(id) = thread {
            let text = strip_reply_fallback(body);
            house
                .change(id, sender, vec![ItemChange::Comment(text)])
                .await?;
        }
        return Ok(Outcome::Done);
    };

    match command {
        Command::Create(text) => {
            if !in_house {
                reply(
                    room,
                    ev,
                    "🏠 Report things in the house room, so everyone sees them.",
                )
                .await;
                return Ok(Outcome::Done);
            }
            create(house, room, ev, &text).await?;
        }
        Command::List(filter) => {
            let viewer = sender.to_owned();
            let items = house
                .read(move |c| {
                    store::items(
                        c,
                        &match filter {
                            ListFilter::Open => ItemFilter::default(),
                            ListFilter::Mine => ItemFilter {
                                assignee: Some(viewer),
                                ..Default::default()
                            },
                            ListFilter::Done => ItemFilter {
                                open: Some(false),
                                limit: Some(30),
                                ..Default::default()
                            },
                        },
                    )
                })
                .await?;
            let names = house.names().await?;
            let (plain, html) = render::list(&items, filter, &house.ctx(&names));
            reply_html(room, ev, plain, html).await;
        }
        Command::Devices => {
            let devices = house.read(|c| store::devices(c, false)).await?;
            let names = house.names().await?;
            let (plain, html) = render::devices(&devices, &house.ctx(&names));
            reply_html(room, ev, plain, html).await;
        }
        Command::Plans => {
            let plans = house.read(|c| store::plans(c, false)).await?;
            let names = house.names().await?;
            let (plain, html) = render::plans(&plans, &house.ctx(&names));
            reply_html(room, ev, plain, html).await;
        }
        Command::Help => {
            let (plain, html) = render::help(house.public_url());
            reply_html(room, ev, plain, html).await;
        }
        Command::Usage(text) => reply(room, ev, &format!("💡 Usage: {text}")).await,
        Command::Web => {
            let text = match house.public_url() {
                Some(url) => {
                    format!("🌐 The house on the web: {url}\n🔑 Sign in with your house login.")
                }
                None => "🌐 The website is not set up for this house.".to_owned(),
            };
            reply(room, ev, &text).await;
        }
        Command::Act { id, action } => {
            let Some(id) = id.or(thread) else {
                reply(
                    room,
                    ev,
                    "🤔 Which one?\n💡 Add its number (!done 12) or reply in its thread.",
                )
                .await;
                return Ok(Outcome::Done);
            };
            act(house, room, ev, id, action, html).await?;
        }
    }
    Ok(Outcome::Done)
}

/// `!task …`: the item, its card the answer; a place several rooms fit is asked about.
async fn create(
    house: &House,
    room: &Room,
    ev: &OriginalSyncRoomMessageEvent,
    text: &str,
) -> anyhow::Result<Option<ItemId>> {
    let Some(draft) = draft_from(house, room, ev, text).await else {
        return Ok(None);
    };
    match house.create(draft, ev.sender.as_str()).await {
        Ok(item) => Ok(Some(item.id)),
        Err(e) => match e.downcast_ref::<Problem>() {
            Some(problem) => {
                reply(room, ev, &format!("🤔 {problem}")).await;
                Ok(None)
            }
            None => Err(e),
        },
    }
}

/// Quick-add text as a draft; `None` (answered) when there is no title or the place is
/// ambiguous.
async fn draft_from(
    house: &House,
    room: &Room,
    ev: &OriginalSyncRoomMessageEvent,
    text: &str,
) -> Option<Draft> {
    let Some(quick) = parse::parse_quick(text, house.config()) else {
        reply(
            room,
            ev,
            "🤔 What needs doing?\n💡 e.g. !task Water under the sink #kitchen #damage",
        )
        .await;
        return None;
    };
    let place = match quick.place.as_deref() {
        None => Default::default(),
        Some(words) => {
            match parse::place_from_words(words, house.places(), &house.config().locations) {
                Ok(place) => place,
                Err(candidates) => {
                    ask_which_place(room, ev, &candidates).await;
                    return None;
                }
            }
        }
    };
    Some(Draft {
        title: quick.title,
        kind: quick.kind,
        priority: quick.priority,
        place,
        ..Default::default()
    })
}

async fn ask_which_place(room: &Room, ev: &OriginalSyncRoomMessageEvent, candidates: &[String]) {
    let list: String = candidates.iter().map(|c| format!("\n• {c}")).collect();
    reply(
        room,
        ev,
        &format!("🤔 Which place?{list}\n💡 Use its number, or more of its name."),
    )
    .await;
}

/// Replies quote the original in their plain body ("> <@a:x> …"); a comment is only the new
/// text.
fn strip_reply_fallback(body: &str) -> String {
    let lines: Vec<&str> = body.lines().collect();
    let start = lines
        .iter()
        .position(|l| !l.starts_with('>'))
        .unwrap_or(lines.len());
    lines[start..].join("\n").trim().to_owned()
}

/// A photo sent in Matrix.
struct Media {
    source: MediaSource,
    file_name: String,
    mime: String,
    caption: Option<String>,
}

/// A photo in an item's thread is one of its photos; one captioned "!task …" in the room
/// reports an item with it.
async fn on_media(
    house: &House,
    room: &Room,
    ev: &OriginalSyncRoomMessageEvent,
    thread: Option<ItemId>,
    media: Media,
) -> anyhow::Result<()> {
    let sender = ev.sender.as_str();
    let id = match (
        thread,
        media.caption.as_deref().and_then(parse::parse_command),
    ) {
        (Some(id), _) => id,
        (None, Some(Command::Create(text))) => match create(house, room, ev, &text).await? {
            Some(id) => id,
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
                source: media.source,
                format: MediaFormat::File,
            },
            true,
        )
        .await?;
    if data.len() > MAX_PHOTO_BYTES {
        reply(
            room,
            ev,
            "📦 That photo is too big to keep (at most 20 MB).",
        )
        .await;
        return Ok(());
    }
    match house
        .add_photo(id, sender, &media.file_name, &media.mime, data)
        .await
    {
        Ok(_) => info!("A photo for #{id} from Matrix"),
        Err(e) => match e.downcast_ref::<Problem>() {
            Some(problem) => reply(room, ev, &format!("📦 {problem}")).await,
            None => return Err(e),
        },
    }
    Ok(())
}

/// The device `words` names: its number, else its name (whole, or the start of one name).
async fn find_device(house: &House, words: &str) -> anyhow::Result<Result<i64, String>> {
    let devices = house.read(|c| store::devices(c, false)).await?;
    let words = words.trim().trim_start_matches('#');
    if let Ok(id) = words.parse::<i64>() {
        return Ok(devices
            .iter()
            .find(|d| d.id == id)
            .map(|d| d.id)
            .ok_or_else(|| format!("🔍 There is no device {id}.\n💡 !devices lists them.")));
    }
    let norm = words.to_lowercase();
    let exact: Vec<_> = devices
        .iter()
        .filter(|d| d.name.to_lowercase() == norm)
        .collect();
    let found: Vec<_> = if exact.is_empty() {
        devices
            .iter()
            .filter(|d| d.name.to_lowercase().starts_with(&norm))
            .collect()
    } else {
        exact
    };
    Ok(match found.as_slice() {
        [one] => Ok(one.id),
        [] => Err("🔍 No such device.\n💡 !devices lists them.".to_owned()),
        many => Err(format!(
            "🤔 Which device?{}",
            many.iter()
                .map(|d| format!("\n• {} · {}", d.id, d.name))
                .collect::<String>()
        )),
    })
}

async fn act(
    house: &House,
    room: &Room,
    ev: &OriginalSyncRoomMessageEvent,
    id: ItemId,
    action: Action,
    html: Option<&str>,
) -> anyhow::Result<()> {
    let sender = ev.sender.as_str();
    let Some(item) = house.read(move |c| store::item(c, id)).await? else {
        reply(room, ev, &format!("🔍 There is no #{id}.")).await;
        return Ok(());
    };
    let change = match action {
        Action::Show => {
            let names = house.names().await?;
            let (plain, html) = render::card(&item, &house.ctx(&names));
            reply_html(room, ev, plain, html).await;
            return Ok(());
        }
        Action::Done => ItemChange::Status(Status::Done),
        Action::Claim => ItemChange::Assignee(Some(sender.to_owned())),
        Action::Unclaim => ItemChange::Assignee(None),
        Action::Close => ItemChange::Status(Status::Closed),
        Action::Reopen => ItemChange::Status(Status::Open),
        Action::Priority(p) => ItemChange::Priority(p),
        Action::Rename(title) => ItemChange::Title(title),
        Action::Describe(text) => ItemChange::Description(text),
        Action::Place(None) => ItemChange::Place(Default::default()),
        Action::Place(Some(words)) => {
            match parse::place_from_words(&words, house.places(), &house.config().locations) {
                Ok(place) => ItemChange::Place(place),
                Err(candidates) => {
                    ask_which_place(room, ev, &candidates).await;
                    return Ok(());
                }
            }
        }
        Action::Kind(text) => match parse::kind_from_word(&text, house.config()) {
            Some(key) => ItemChange::Kind(key),
            None => {
                let kinds: Vec<&str> = house
                    .config()
                    .kinds
                    .iter()
                    .map(|k| k.key.as_str())
                    .collect();
                reply(room, ev, &format!("🏷️ Kinds: {}", kinds.join(", "))).await;
                return Ok(());
            }
        },
        Action::Due(text) => match parse::parse_due(&text, house.today()) {
            Ok(due) => ItemChange::Due(due),
            Err(()) => {
                reply(room, ev, "📅 I couldn't read that date.\n💡 Try: fri, tomorrow, in 3 days, 3.10., 2026-10-03, none").await;
                return Ok(());
            }
        },
        Action::Assign(text) => {
            let names = house.names().await?;
            let mut known = names.members.clone();
            for pick in house.people().picks(&names.members) {
                known.insert(pick.id, pick.name);
            }
            match parse::resolve_person(&text, html, sender, &known) {
                Ok(person) => ItemChange::Assignee(person),
                Err(()) => {
                    reply(
                        room,
                        ev,
                        "🤔 Who's that?\n💡 Mention them (@name), or use me or none.",
                    )
                    .await;
                    return Ok(());
                }
            }
        }
        Action::Group(group) => ItemChange::Group(group.map(|g| g.trim().to_owned())),
        Action::Device(None) => ItemChange::Device(None),
        Action::Device(Some(words)) => match find_device(house, &words).await? {
            Ok(device) => ItemChange::Device(Some(device)),
            Err(text) => {
                reply(room, ev, &text).await;
                return Ok(());
            }
        },
    };
    match house.change(id, sender, vec![change]).await {
        Ok(_) => acknowledge(room, &ev.event_id).await,
        Err(e) => match e.downcast_ref::<Problem>() {
            Some(problem) => reply(room, ev, &format!("🤔 {problem}")).await,
            None => return Err(e),
        },
    }
    Ok(())
}

async fn acknowledge(room: &Room, event_id: &OwnedEventId) {
    let key = send::SendKey::new("houseops:ack", event_id);
    if let Err(e) = mxbot_common::reaction::react(room, event_id, "👍", &key).await {
        warn!("Could not acknowledge {event_id}: {e}");
    }
}

/// Answer in the same place: the thread the message is in, else the room.
async fn reply(room: &Room, ev: &OriginalSyncRoomMessageEvent, text: &str) {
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
    let target = reaction.target.to_string();
    let Ok(Some(id)) = house.read(move |c| store::item_by_card(c, &target)).await else {
        return;
    };
    let sender = event.sender.to_string();
    let result = if is_claim(&reaction.key) {
        let reaction_id = event.event_id.to_string();
        let user = sender.clone();
        // Taking over someone else's item goes through !assign, deliberately.
        let taken = house
            .read(move |c| {
                let item = store::item(c, id)?;
                let theirs = item
                    .as_ref()
                    .and_then(|i| i.assignee.as_deref())
                    .is_some_and(|a| a != user);
                if !theirs {
                    store::remember_claim(c, &reaction_id, id, &user)?;
                }
                Ok(theirs)
            })
            .await;
        if !matches!(taken, Ok(false)) {
            return;
        }
        house
            .change(
                id,
                &sender,
                vec![ItemChange::Assignee(Some(sender.clone()))],
            )
            .await
    } else if is_done(&reaction.key) {
        house
            .change(id, &sender, vec![ItemChange::Status(Status::Done)])
            .await
    } else {
        return;
    };
    if let Err(e) = result {
        warn!("Reaction on #{id}: {e:#}");
    }
}

/// A retracted ✋ gives the item back, if that person still has it.
async fn on_redaction(house: &House, redaction: Redaction) {
    let Some(redacted) = redaction.target else {
        return;
    };
    let redacted = redacted.to_string();
    let claim = house
        .read(move |c| {
            let Some((id, user)) = store::take_claim(c, &redacted)? else {
                return Ok(None);
            };
            let still_theirs = store::item(c, id)?
                .is_some_and(|t| t.is_open() && t.assignee.as_deref() == Some(user.as_str()));
            Ok(still_theirs.then_some((id, user)))
        })
        .await;
    if let Ok(Some((id, user))) = claim {
        if let Err(e) = house
            .change(id, &user, vec![ItemChange::Assignee(None)])
            .await
        {
            warn!("Giving back #{id}: {e:#}");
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
