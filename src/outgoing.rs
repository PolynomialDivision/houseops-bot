//! What houseops-bot sends: every message it posts, built in one place.

use std::{collections::HashMap, sync::Arc};

use mxbot_common::{
    format::{Message, Text},
    matrix_sdk::ruma::{
        events::room::message::{OriginalSyncRoomMessageEvent, Relation},
        EventId, OwnedUserId,
    },
    media::{Attachment, Mime},
};

/// A task's card; `ping_room`: an urgent one that says `@room`.
pub fn card(plain: String, html: String, ping_room: bool) -> Message {
    if ping_room {
        Message::html(format!("@room {plain}"), format!("@room {html}")).mention_room()
    } else {
        Message::html(plain, html)
    }
}

/// What an edit of a card shows (without the `@room` an urgent one was posted with).
pub fn card_content(plain: String, html: String) -> Message {
    Message::html(plain, html)
}

/// A photo from the web in the thread of the card `card`, as `Room::send_attachment` with a
/// thread reply sent it.
pub fn photo(file_name: &str, mime: Mime, data: Vec<u8>, card: &EventId) -> Message {
    let file = Attachment::new(file_name, mime, data).playable();
    Message::file(Arc::new(file)).thread_fallback(card, card)
}

/// A short note in the thread of the card `root`. `text` may contain MXIDs (shown with
/// `names`); only those in `notify` are notified.
pub fn thread_note(
    text: &str,
    names: &HashMap<String, String>,
    notify: &[String],
    root: &EventId,
) -> Message {
    let notify = notify
        .iter()
        .filter_map(|u| OwnedUserId::try_from(u.as_str()).ok());
    Message::text(Text::new().trusted_markup(text).names(names))
        .notify_only(notify)
        .thread_reply(root, root)
}

/// The daily check-in: the assignees named in it are notified. That is the point.
pub fn digest(text: &str, names: &HashMap<String, String>) -> Message {
    Message::text(Text::new().trusted_markup(text).names(names))
}

/// The weekly summary: thanks by name, without a notification for everyone thanked.
pub fn weekly(text: &str, names: &HashMap<String, String>) -> Message {
    Message::text(Text::new().trusted_markup(text).names(names)).quiet()
}

/// A direct message (the web link).
pub fn direct(text: String) -> Message {
    Message::plain(text)
}

/// An answer to `ev`: a notice, in its thread if it is in one.
pub fn reply(ev: &OriginalSyncRoomMessageEvent, plain: String, html: String) -> Message {
    let message = Message::html(plain, html).notice();
    match &ev.content.relates_to {
        Some(Relation::Thread(thread)) => message.thread_reply(&thread.event_id, &ev.event_id),
        _ => message,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{json, Value};

    use mxbot_common::format::Notify;

    use super::*;

    /// The card `event_id` re-rendered, as the live cards send it ([`crate::house::Cards`]).
    /// An urgent card mentioned @room when posted; saying so keeps the edit from notifying
    /// anyone again.
    fn card_edit(plain: String, html: String, event_id: &EventId) -> Message {
        let notify = Notify::OnlyNew {
            before: Default::default(),
            room: true,
        };
        card_content(plain, html).edit(event_id, notify)
    }

    fn sent(message: Message) -> Value {
        message.to_json(None)
    }

    fn html(plain: &str, html: &str) -> Value {
        json!({"msgtype": "m.text", "body": plain, "format": "org.matrix.custom.html",
               "formatted_body": html})
    }

    fn event(id: &str) -> &EventId {
        <&EventId>::try_from(id).unwrap()
    }

    fn incoming(relates_to: Value) -> OriginalSyncRoomMessageEvent {
        let mut content = json!({"msgtype": "m.text", "body": "!x"});
        if !relates_to.is_null() {
            content["m.relates_to"] = relates_to;
        }
        serde_json::from_value(json!({
            "type": "m.room.message", "event_id": "$asked:example.org",
            "sender": "@a:example.org", "origin_server_ts": 1, "content": content,
        }))
        .unwrap()
    }

    #[test]
    fn what_a_card_and_its_edit_send() {
        let mut quiet = html("#1 Tap", "<b>#1</b> Tap");
        quiet["m.mentions"] = json!({});
        assert_eq!(
            sent(card("#1 Tap".into(), "<b>#1</b> Tap".into(), false)),
            quiet
        );
        let mut urgent = html("@room #1 Tap", "@room <b>#1</b> Tap");
        urgent["m.mentions"] = json!({"room": true});
        assert_eq!(
            sent(card("#1 Tap".into(), "<b>#1</b> Tap".into(), true)),
            urgent
        );

        // the edit now says it notifies nobody, in m.new_content too
        let mut edit = html("* #1 Tap ✅", "* <b>#1</b> Tap ✅");
        edit["m.mentions"] = json!({});
        edit["m.new_content"] = html("#1 Tap ✅", "<b>#1</b> Tap ✅");
        edit["m.new_content"]["m.mentions"] = json!({});
        edit["m.relates_to"] = json!({"rel_type": "m.replace", "event_id": "$card:example.org"});
        assert_eq!(
            sent(card_edit(
                "#1 Tap ✅".into(),
                "<b>#1</b> Tap ✅".into(),
                event("$card:example.org")
            )),
            edit
        );
    }

    #[test]
    fn what_notes_digests_and_answers_send() {
        let names = HashMap::from([("@bob:example.org".to_owned(), "Bob".to_owned())]);
        let pill = r#"<a href="https://matrix.to/#/@bob:example.org">Bob</a>"#;
        let mut note = html(
            "👋 Bob, Ann assigned this to you.",
            &format!("👋 {pill}, Ann assigned this to you."),
        );
        note["m.mentions"] = json!({"user_ids": ["@bob:example.org"]});
        note["m.relates_to"] = json!({"rel_type": "m.thread", "event_id": "$card:example.org",
                                      "m.in_reply_to": {"event_id": "$card:example.org"}});
        assert_eq!(
            sent(thread_note(
                "👋 @bob:example.org, Ann assigned this to you.",
                &names,
                &["@bob:example.org".to_owned()],
                event("$card:example.org")
            )),
            note
        );
        let mut web = html("🌐 Ann closed it", "🌐 Ann closed it");
        web = json!({"msgtype": "m.text", "body": web["body"], "m.mentions": {}});
        web["m.relates_to"] = note["m.relates_to"].clone();
        assert_eq!(
            sent(thread_note(
                "🌐 Ann closed it",
                &names,
                &[],
                event("$card:example.org")
            )),
            web
        );

        let mut digest_json = html("⏰ Bob #1", &format!("⏰ {pill} #1"));
        digest_json["m.mentions"] = json!({"user_ids": ["@bob:example.org"]});
        assert_eq!(sent(digest("⏰ @bob:example.org #1", &names)), digest_json);
        let mut thanks = html("🙏 Bob", &format!("🙏 {pill}"));
        thanks["m.mentions"] = json!({});
        assert_eq!(sent(weekly("🙏 @bob:example.org", &names)), thanks);

        assert_eq!(
            sent(direct("🔗 link".into())),
            json!({"msgtype": "m.text", "body": "🔗 link", "m.mentions": {}})
        );

        let notice = json!({"msgtype": "m.notice", "body": "ok", "format": "org.matrix.custom.html",
                            "formatted_body": "<b>ok</b>", "m.mentions": {}});
        assert_eq!(
            sent(reply(
                &incoming(Value::Null),
                "ok".into(),
                "<b>ok</b>".into()
            )),
            notice
        );
        let mut threaded = notice.clone();
        threaded["m.relates_to"] = json!({"rel_type": "m.thread", "event_id": "$root:example.org",
                                          "m.in_reply_to": {"event_id": "$asked:example.org"}});
        let in_thread = incoming(
            json!({"rel_type": "m.thread", "event_id": "$root:example.org",
                                        "is_falling_back": true,
                                        "m.in_reply_to": {"event_id": "$root:example.org"}}),
        );
        assert_eq!(
            sent(reply(&in_thread, "ok".into(), "<b>ok</b>".into())),
            threaded
        );
    }

    #[test]
    fn what_a_photo_from_the_web_sends() {
        use mxbot_common::matrix_sdk::ruma::{events::room::MediaSource, OwnedMxcUri};
        let source = MediaSource::Plain(OwnedMxcUri::from("mxc://example.org/p"));
        let card = event("$card:example.org");
        let message = photo("p.jpg", "image/jpeg".parse().unwrap(), vec![0; 4], card);
        // as send_attachment with a thread reply sent it; `info.size` and `m.mentions` added
        assert_eq!(
            message.to_json(Some(source)),
            json!({"msgtype": "m.image", "body": "p.jpg", "url": "mxc://example.org/p",
                   "info": {"mimetype": "image/jpeg", "size": 4},
                   "m.relates_to": {"rel_type": "m.thread", "event_id": "$card:example.org",
                                    "is_falling_back": true,
                                    "m.in_reply_to": {"event_id": "$card:example.org"}},
                   "m.mentions": {}})
        );
    }
}
