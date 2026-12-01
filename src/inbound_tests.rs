//! What reaches the house's tasks from Matrix and what the bot does, against the mock
//! homeserver.

use chrono::Utc;
use mxbot_common::{
    matrix_sdk::ruma::{
        event_id, events::room::member::MembershipState,
        events::room::message::RoomMessageEventContentWithoutRelation,
        events::AnySyncTimelineEvent, serde::Raw, EventId, RoomId, UserId,
    },
    testing::{deliver, events, security, wiremock, Homeserver},
    Bot,
};
use serde_json::{json, Value};

use crate::{house::House, matrix, model::Status, store::Store};

const HOUSE: &str = "!house:example.org";
const ELSEWHERE: &str = "!elsewhere:example.org";
const ADMIN_DM: &str = "!admin-dm:example.org";
const ADMIN: &str = "@admin:example.org";
const ALICE: &str = "@alice:example.org";
const CAROL: &str = "@carol:example.org";

struct Bench {
    server: Homeserver,
    bot: Bot,
    house: House,
    inbound: mxbot_common::dispatch::Inbound,
    _dir: tempfile::TempDir,
}

fn room(id: &str) -> &RoomId {
    <&RoomId>::try_from(id).unwrap()
}

/// The bot in the house room, another room and an admin's direct chat, receiving as `main`
/// does. Alice is in the house room (the server says so), Carol is not.
async fn houseops_bot() -> Bench {
    houseops_bot_in(tempfile::tempdir().unwrap()).await
}

/// [`houseops_bot`] on the store in `dir` (a state file an earlier image left there).
async fn houseops_bot_in(dir: tempfile::TempDir) -> Bench {
    houseops_bot_with(dir, None, |inbound| inbound).await
}

/// [`houseops_bot_in`] with the web app at `public_url`, its pipeline started through `start`
/// (a clock, say).
async fn houseops_bot_with(
    dir: tempfile::TempDir,
    public_url: Option<&str>,
    start: impl FnOnce(mxbot_common::dispatch::InboundBuilder) -> mxbot_common::dispatch::InboundBuilder,
) -> Bench {
    let server = Homeserver::new().await;
    let bot = server
        .start_bot(
            dir.path(),
            &security(
                "admin_users = [\"@admin:example.org\"]\nallowed_rooms = \"all\"\n[admin_dm]\nrequire_encryption = false",
            ),
        )
        .await
        .unwrap();
    server.join(&bot, room(HOUSE)).await;
    server.join(&bot, room(ELSEWHERE)).await;
    server
        .admin_dm(&bot, room(ADMIN_DM), &UserId::parse(ADMIN).unwrap())
        .await;
    server.accept_sends().await;
    wiremock::Mock::given(wiremock::matchers::method("GET"))
        .and(wiremock::matchers::path_regex(
            r"/rooms/!house:example.org/state/m\.room\.member/@alice:example\.org$",
        ))
        .respond_with(
            wiremock::ResponseTemplate::new(200).set_body_json(json!({"membership": "join"})),
        )
        .mount(server.server().server())
        .await;
    wiremock::Mock::given(wiremock::matchers::method("GET"))
        .and(wiremock::matchers::path_regex(r"/state/m\.room\.member/"))
        .respond_with(
            wiremock::ResponseTemplate::new(404)
                .set_body_json(json!({"errcode": "M_NOT_FOUND", "error": "no member"})),
        )
        .with_priority(6)
        .mount(server.server().server())
        .await;
    let store = Store::open(dir.path()).await.unwrap();
    let settings = mxbot_common::settings::Settings::load(
        dir.path().join("settings.json"),
        crate::config::Settings::from_config(&Default::default()),
    )
    .await
    .unwrap();
    let config = toml::from_str(&format!("room_id = \"{HOUSE}\"")).unwrap();
    let house = House::new(
        bot.clone(),
        store,
        config,
        public_url.map(str::to_owned),
        settings,
        fast_outbox(dir.path()),
    )
    .await
    .unwrap();
    let inbound = start(matrix::inbound(&house)).start().await.unwrap();
    Bench {
        server,
        bot,
        house,
        inbound,
        _dir: dir,
    }
}

/// The cards' outbox in `dir`, one try per round.
fn fast_outbox(dir: &std::path::Path) -> crate::house::CardsOutbox {
    crate::house::cards_outbox(&dir.join("live-outbox.json"))
        .unwrap()
        .with_policy(mxbot_common::outbox::Policy {
            retry: mxbot_common::send::Retry::default().attempts(1),
            backoff: std::time::Duration::ZERO,
            ..Default::default()
        })
}

impl Bench {
    /// `events` in `room`, one sync, handled.
    async fn deliver(&self, room_id: &str, events: Vec<Raw<AnySyncTimelineEvent>>) {
        deliver(
            self.server.server(),
            &self.bot.client,
            &self.inbound,
            room(room_id),
            events,
        )
        .await;
    }

    /// The bot's messages that are no edits, as (room, first line), in order.
    async fn answers(&self) -> Vec<(String, String)> {
        self.server
            .sent()
            .await
            .into_iter()
            .filter(|sent| {
                sent.event_type == "m.room.message" && sent.rel_type() != Some("m.replace")
            })
            .map(|sent| (sent.room.to_string(), sent.first_line().to_owned()))
            .collect()
    }

    /// The 👍 the bot put on messages, by target.
    async fn acknowledged(&self) -> Vec<String> {
        self.server
            .sent()
            .await
            .into_iter()
            .filter(|sent| sent.event_type == "m.reaction" && sent.key() == Some("👍"))
            .filter_map(|sent| sent.relates_to().map(str::to_owned))
            .collect()
    }

    async fn task(&self) -> (Status, Option<String>) {
        self.house.store().read(|state| {
            let task = &state.tasks[&1];
            (task.status, task.assignee.clone())
        })
    }

    async fn card(&self) -> String {
        self.house
            .store()
            .read(|state| state.tasks[&1].card.as_ref().unwrap().event_id.clone())
    }
}

fn from(
    room_id: &str,
    sender: &str,
) -> mxbot_common::testing::sdk_test::event_factory::EventFactory {
    events(room(room_id), &UserId::parse(sender).unwrap())
}

fn id(text: &str) -> &EventId {
    <&EventId>::try_from(text).unwrap()
}

/// The edits of the card `card`, as (first line of the new text, its `m.mentions`, the edit's
/// own `m.mentions`), in order.
async fn card_edits(bench: &Bench, card: &str) -> Vec<(String, Value, Value)> {
    bench
        .server
        .sent()
        .await
        .into_iter()
        .filter(|s| s.rel_type() == Some("m.replace") && s.relates_to() == Some(card))
        .map(|s| {
            let new = &s.content["m.new_content"];
            (
                new["body"]
                    .as_str()
                    .unwrap()
                    .lines()
                    .next()
                    .unwrap()
                    .to_owned(),
                new["m.mentions"].clone(),
                s.content["m.mentions"].clone(),
            )
        })
        .collect()
}

/// A new task's card: posted once with ✋ and ✅ under it, then edited in place, quietly, on a
/// tap; a comment in its thread changes nothing the card shows: no edit (before: an edit to the
/// same text).
#[tokio::test]
async fn a_card_is_posted_with_its_buttons_and_edited_in_place() {
    let bench = houseops_bot().await;
    let alice = from(HOUSE, ALICE);
    bench
        .deliver(
            HOUSE,
            vec![alice
                .text_msg("!task Fix the tap")
                .event_id(event_id!("$create"))
                .into_raw_sync()],
        )
        .await;
    let card = bench.card().await;
    let sent = bench.server.sent().await;
    let posts: Vec<&str> = sent
        .iter()
        .filter(|s| s.event_type == "m.room.message" && s.rel_type().is_none())
        .map(|s| s.first_line())
        .collect();
    assert_eq!(posts, ["🟠 #1 Fix the tap"]);
    let buttons: Vec<(&str, &str)> = sent
        .iter()
        .filter(|s| s.event_type == "m.reaction")
        .map(|s| (s.relates_to().unwrap(), s.key().unwrap()))
        .collect();
    assert_eq!(buttons, [(card.as_str(), "✋"), (card.as_str(), "✅")]);

    // ✋: the card says who has it, notifying nobody
    bench
        .deliver(
            HOUSE,
            vec![alice
                .reaction(id(&card), "✋")
                .event_id(event_id!("$claim"))
                .into_raw_sync()],
        )
        .await;
    let quiet = (json!({}), json!({}));
    let edits = card_edits(&bench, &card).await;
    assert_eq!(edits.len(), 1);
    assert_eq!(edits[0].0, "🔵 #1 Fix the tap");
    assert_eq!((edits[0].1.clone(), edits[0].2.clone()), quiet);

    // a comment in its thread: the card shows the same, it is not edited
    bench
        .deliver(
            HOUSE,
            vec![alice
                .text_msg("on my way")
                .in_thread(id(&card), id(&card))
                .event_id(event_id!("$comment"))
                .into_raw_sync()],
        )
        .await;
    assert_eq!(card_edits(&bench, &card).await.len(), 1);
    assert_eq!(bench.house.store().read(|s| s.tasks[&1].history.len()), 3);
}

/// A card the image before the update posted, as its state file has it: a tap edits that card,
/// nothing is posted again, no button added. The file keeps its format.
#[tokio::test]
async fn a_card_from_before_an_update_is_edited_in_place() {
    let dir = tempfile::tempdir().unwrap();
    let old = format!(
        r#"{{"next_id":1,"tasks":{{"1":{{"id":1,"title":"Fix the tap","description":"","status":"open","priority":"normal","location":null,"category":null,"assignee":null,"waiting_on":null,"due":null,"created_by":"{ALICE}","created_at":"2026-11-29T10:00:00Z","updated_at":"2026-11-29T10:00:00Z","closed_at":null,"closed_by":null,"attachments":[],"history":[],"card":{{"room_id":"{HOUSE}","event_id":"$card-before"}},"last_reminded":null}}}},"sessions":[],"claim_reactions":{{}},"members":{{}},"version":3,"last_digest":null,"last_weekly":null}}"#
    );
    std::fs::write(dir.path().join("state.json"), old).unwrap();
    let path = dir.path().join("state.json");
    let bench = houseops_bot_in(dir).await;
    bench
        .deliver(
            HOUSE,
            vec![from(HOUSE, ALICE)
                .reaction(id("$card-before"), "✅")
                .event_id(event_id!("$done"))
                .into_raw_sync()],
        )
        .await;
    assert_eq!(bench.task().await.0, Status::Done);
    let edits = card_edits(&bench, "$card-before").await;
    assert_eq!(edits.len(), 1);
    assert_eq!(edits[0].0, "✅ #1 Fix the tap");
    let sent = bench.server.sent().await;
    assert!(
        sent.iter().all(|s| s.rel_type() == Some("m.replace")),
        "no new card, no new button"
    );
    let file: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    assert_eq!(
        file["tasks"]["1"]["card"],
        json!({"room_id": HOUSE, "event_id": "$card-before"})
    );
}

/// A task created while the homeserver restarts: its card is posted once the server is back,
/// once, with its buttons, also when the bot restarted meanwhile (before: no card until the
/// task changed again).
#[tokio::test]
async fn a_card_due_while_the_homeserver_is_away_is_posted_once_it_is_back() {
    let bench = houseops_bot().await;
    let away = mxbot_common::testing::Away::default();
    away.set(true);
    wiremock::Mock::given(wiremock::matchers::path_regex(r"/send/m\.room\.message/"))
        .respond_with(away.clone())
        .with_priority(1)
        .mount(bench.server.server().server())
        .await;
    bench
        .deliver(
            HOUSE,
            vec![from(HOUSE, ALICE)
                .text_msg("!task Fix the tap")
                .event_id(event_id!("$create"))
                .into_raw_sync()],
        )
        .await;
    assert!(bench.house.store().read(|s| s.tasks[&1].card.is_none()));
    let tried = bench.server.sent().await.len();
    away.set(false);

    // the bot restarts on the same store; the server is back
    let dir = bench._dir.path();
    let store = Store::open(dir).await.unwrap();
    let settings = mxbot_common::settings::Settings::load(
        dir.join("settings.json"),
        crate::config::Settings::from_config(&Default::default()),
    )
    .await
    .unwrap();
    let config = toml::from_str(&format!("room_id = \"{HOUSE}\"")).unwrap();
    let house = House::new(
        bench.bot.clone(),
        store,
        config,
        None,
        settings,
        fast_outbox(dir),
    )
    .await
    .unwrap();
    house.cards().deliver().await.unwrap();
    house.cards().deliver().await.unwrap();
    let after = bench.server.sent().await[tried..].to_vec();
    let posts: Vec<&str> = after
        .iter()
        .filter(|s| s.event_type == "m.room.message")
        .map(|s| s.first_line())
        .collect();
    assert_eq!(posts, ["🟠 #1 Fix the tap"]);
    let card = house.store().read(|s| s.tasks[&1].card.clone().unwrap());
    let buttons: Vec<(&str, &str)> = after
        .iter()
        .filter(|s| s.event_type == "m.reaction")
        .map(|s| (s.relates_to().unwrap(), s.key().unwrap()))
        .collect();
    assert_eq!(
        buttons,
        [
            (card.event_id.as_str(), "✋"),
            (card.event_id.as_str(), "✅")
        ]
    );
}

#[tokio::test]
async fn what_the_bot_takes_from_matrix_and_what_not() {
    let bench = houseops_bot().await;
    let own = bench.bot.user_id.to_string();
    let alice = from(HOUSE, ALICE);

    // a task from the house room: its card is the answer
    bench
        .deliver(
            HOUSE,
            vec![alice
                .text_msg("!task Fix the tap")
                .event_id(event_id!("$create"))
                .into_raw_sync()],
        )
        .await;
    let card = bench.card().await;
    assert_eq!(bench.task().await, (Status::Open, None));
    let before = bench.answers().await.len();

    bench
        .deliver(
            HOUSE,
            vec![
                from(HOUSE, &own)
                    .text_msg("!tasks")
                    .event_id(event_id!("$own"))
                    .into_raw_sync(),
                alice
                    .text_msg("* !tasks")
                    .edit(
                        event_id!("$create"),
                        RoomMessageEventContentWithoutRelation::text_plain("!tasks"),
                    )
                    .event_id(event_id!("$edit"))
                    .into_raw_sync(),
                alice
                    .notice("!tasks")
                    .event_id(event_id!("$notice"))
                    .into_raw_sync(),
                alice
                    .text_msg("just chatting")
                    .event_id(event_id!("$chat"))
                    .into_raw_sync(),
                alice
                    .reaction(id(&card), "👍")
                    .event_id(event_id!("$like"))
                    .into_raw_sync(),
            ],
        )
        .await;
    assert_eq!(bench.answers().await.len(), before, "nothing to answer");
    assert_eq!(bench.task().await, (Status::Open, None));

    // ✋ on the card claims it, its redaction gives it back
    bench
        .deliver(
            HOUSE,
            vec![alice
                .reaction(id(&card), "✋")
                .event_id(event_id!("$claim"))
                .into_raw_sync()],
        )
        .await;
    assert_eq!(bench.task().await, (Status::Doing, Some(ALICE.to_owned())));
    bench
        .deliver(
            HOUSE,
            vec![alice
                .redaction(event_id!("$claim"))
                .event_id(event_id!("$unclaim"))
                .into_raw_sync()],
        )
        .await;
    assert_eq!(bench.task().await, (Status::Open, None));

    // elsewhere taps and redactions count for nothing
    bench
        .deliver(
            HOUSE,
            vec![alice
                .reaction(id(&card), "✋")
                .event_id(event_id!("$claim2"))
                .into_raw_sync()],
        )
        .await;
    bench
        .deliver(
            ELSEWHERE,
            vec![
                from(ELSEWHERE, ALICE)
                    .redaction(event_id!("$claim2"))
                    .event_id(event_id!("$away"))
                    .into_raw_sync(),
                from(ELSEWHERE, CAROL)
                    .reaction(id(&card), "✅")
                    .event_id(event_id!("$far"))
                    .into_raw_sync(),
            ],
        )
        .await;
    assert_eq!(bench.task().await, (Status::Doing, Some(ALICE.to_owned())));

    // a command elsewhere: from someone in the house room or an admin, not from others
    let before = bench.answers().await;
    bench
        .deliver(
            ELSEWHERE,
            vec![
                from(ELSEWHERE, ALICE)
                    .text_msg("!help")
                    .event_id(event_id!("$alice-help"))
                    .into_raw_sync(),
                from(ELSEWHERE, CAROL)
                    .text_msg("!help")
                    .event_id(event_id!("$carol-help"))
                    .into_raw_sync(),
            ],
        )
        .await;
    bench
        .deliver(
            ADMIN_DM,
            vec![
                from(ADMIN_DM, ADMIN)
                    .text_msg("!admin status")
                    .event_id(event_id!("$console"))
                    .into_raw_sync(),
                from(ADMIN_DM, ADMIN)
                    .text_msg("!done 1")
                    .event_id(event_id!("$admin-done"))
                    .into_raw_sync(),
            ],
        )
        .await;
    let answers = bench.answers().await;
    let new: Vec<_> = answers[before.len()..]
        .iter()
        .map(|(room, _)| room.as_str())
        .collect();
    assert_eq!(new, [ELSEWHERE, ADMIN_DM], "help for Alice, the console");
    assert_eq!(bench.task().await.0, Status::Done);
    assert_eq!(bench.acknowledged().await, ["$admin-done"]);

    // leaving the house room ends the web sessions, leaving another room does not
    let token = bench.house.store().new_session(ALICE, Utc::now()).await;
    let left = |room_id: &str, event: &EventId| {
        from(room_id, ALICE)
            .member(&*UserId::parse(ALICE).unwrap())
            .membership(MembershipState::Leave)
            .previous(MembershipState::Join)
            .event_id(event)
            .into_raw_sync()
    };
    bench
        .deliver(ELSEWHERE, vec![left(ELSEWHERE, event_id!("$left-else"))])
        .await;
    assert!(bench
        .house
        .store()
        .session_user(&token, Utc::now())
        .await
        .is_some());
    bench
        .deliver(HOUSE, vec![left(HOUSE, event_id!("$left-house"))])
        .await;
    assert!(bench
        .house
        .store()
        .session_user(&token, Utc::now())
        .await
        .is_none());
}

#[tokio::test]
async fn a_task_the_server_sends_twice_is_created_once() {
    let bench = houseops_bot().await;
    let asked = || {
        from(HOUSE, ALICE)
            .text_msg("!task Fix the tap")
            .event_id(event_id!("$create"))
            .into_raw_sync()
    };
    bench.deliver(HOUSE, vec![asked()]).await;
    bench.deliver(HOUSE, vec![asked()]).await;
    assert_eq!(bench.house.store().read(|s| s.tasks.len()), 1);
}

// ── The sign-in link (`!web`) ─────────────────────────────────────────────────

/// Alice's direct chat with the bot: in the bot's `m.direct`, the two of them joined.
const ALICE_DM: &str = "!alice-dm:example.org";
/// The chat a `createRoom` makes.
const SECOND: &str = "!second:example.org";
const LINK: &str = "🔑 Your personal link to the house tasks:";
const SENT_DIRECTLY: &str = "📬 Sent you a direct message with your link.";

/// [`houseops_bot`] with the web app, Alice's direct chat (what the server says of it is the
/// test's) and a server that makes `SECOND` when the bot creates a room; the pipeline's clock
/// goes with tokio's (for a test that waits for a retry).
async fn with_web() -> Bench {
    let (base, start) = (std::time::SystemTime::now(), tokio::time::Instant::now());
    let bench = houseops_bot_with(
        tempfile::tempdir().unwrap(),
        Some("https://tasks.example.org"),
        move |inbound| inbound.clock(move || base + start.elapsed()),
    )
    .await;
    bench
        .server
        .admin_dm(&bench.bot, room(ALICE_DM), &UserId::parse(ALICE).unwrap())
        .await;
    wiremock::Mock::given(wiremock::matchers::method("POST"))
        .and(wiremock::matchers::path_regex(r"/createRoom$"))
        .respond_with(
            wiremock::ResponseTemplate::new(200).set_body_json(json!({"room_id": SECOND})),
        )
        .mount(bench.server.server().server())
        .await;
    bench
}

async fn asked(bench: &Bench, verb: &str, part: &str) -> usize {
    bench
        .server
        .requests_to(part)
        .await
        .iter()
        .filter(|r| r.method.as_str() == verb)
        .count()
}

fn web(room_id: &str, event: &EventId) -> Raw<AnySyncTimelineEvent> {
    from(room_id, ALICE)
        .text_msg("!web")
        .event_id(event)
        .into_raw_sync()
}

/// `!web` where her direct chat from before the update is private: the link goes there (from
/// the house room with a note there); no chat is opened, nobody invited, nothing left.
#[tokio::test]
async fn a_sign_in_link_goes_into_her_private_chat_and_opens_none() {
    let bench = with_web().await;
    let _state = bench
        .server
        .private_state(room(ALICE_DM), &UserId::parse(ALICE).unwrap())
        .await;
    bench
        .deliver(ALICE_DM, vec![web(ALICE_DM, event_id!("$web-dm"))])
        .await;
    assert_eq!(
        bench.answers().await,
        [(ALICE_DM.to_owned(), LINK.to_owned())]
    );
    bench
        .deliver(HOUSE, vec![web(HOUSE, event_id!("$web-house"))])
        .await;
    assert_eq!(
        bench.answers().await[1..],
        [
            (ALICE_DM.to_owned(), LINK.to_owned()),
            (HOUSE.to_owned(), SENT_DIRECTLY.to_owned())
        ]
    );
    assert_eq!(asked(&bench, "POST", "/createRoom").await, 0);
    assert_eq!(asked(&bench, "POST", "/invite").await, 0);
    assert_eq!(asked(&bench, "POST", "/leave").await, 0);
}

/// The server gives `event` (in `room_id`) out again when asked (a retry fetches it).
async fn serves(bench: &Bench, room_id: &str, event: &Raw<AnySyncTimelineEvent>) {
    let mut body: Value = serde_json::from_str(event.json().get()).unwrap();
    body["room_id"] = json!(room_id);
    let id = body["event_id"]
        .as_str()
        .unwrap()
        .trim_start_matches('$')
        .to_owned();
    wiremock::Mock::given(wiremock::matchers::method("GET"))
        .and(wiremock::matchers::path_regex(format!(
            r"/event/(%24|\$){id}$"
        )))
        .respond_with(wiremock::ResponseTemplate::new(200).set_body_json(body))
        .mount(bench.server.server().server())
        .await;
}

/// Let `secs` seconds pass on tokio's clock at once, and the tasks they wake run.
async fn pass(secs: u64) {
    tokio::time::pause();
    tokio::time::advance(std::time::Duration::from_secs(secs)).await;
    for _ in 0..20 {
        tokio::task::yield_now().await;
    }
    tokio::time::resume();
}

/// The bot's answers within a few seconds, until there are `n` new ones.
async fn answers_until(bench: &Bench, n: usize) -> Vec<(String, String)> {
    for _ in 0..100 {
        let answers = bench.answers().await;
        if answers.len() >= n {
            return answers;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    bench.answers().await
}

/// `!web` while the server cannot say whether her direct chat is private: no chat opened and
/// the link sent nowhere (before: a new chat, the link there); once the server can say, the link
/// goes into her chat.
#[tokio::test]
async fn a_sign_in_link_while_the_server_cannot_say_whether_her_chat_is_private_waits() {
    let bench = with_web().await;
    let down = bench
        .server
        .private_state(room(ALICE_DM), &UserId::parse(ALICE).unwrap())
        .await;
    down.set(true);
    let asked_web = web(HOUSE, event_id!("$web-unsure"));
    serves(&bench, HOUSE, &asked_web).await;
    bench.deliver(HOUSE, vec![asked_web]).await;
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert_eq!(
        asked(&bench, "POST", "/createRoom").await,
        0,
        "no chat opened"
    );
    assert_eq!(bench.answers().await, [], "the link sent nowhere");

    down.set(false);
    pass(31).await;
    assert_eq!(
        answers_until(&bench, 2).await,
        [
            (ALICE_DM.to_owned(), LINK.to_owned()),
            (HOUSE.to_owned(), SENT_DIRECTLY.to_owned())
        ]
    );
    assert_eq!(asked(&bench, "POST", "/createRoom").await, 0);
}

/// A command in a direct chat while the server cannot say whether its sender is in the house
/// room: answered once it can (before: dropped).
#[tokio::test]
async fn a_command_while_the_server_cannot_say_whether_she_is_in_the_house_is_answered_later() {
    let bench = with_web().await;
    let away = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let switch = away.clone();
    wiremock::Mock::given(wiremock::matchers::method("GET"))
        .and(wiremock::matchers::path_regex(
            r"/rooms/!house:example.org/state/m\.room\.member/@alice:example\.org$",
        ))
        .respond_with(move |_: &wiremock::Request| {
            if switch.load(std::sync::atomic::Ordering::SeqCst) {
                wiremock::ResponseTemplate::new(503)
            } else {
                wiremock::ResponseTemplate::new(200).set_body_json(json!({"membership": "join"}))
            }
        })
        .with_priority(1)
        .mount(bench.server.server().server())
        .await;
    let help = from(ELSEWHERE, ALICE)
        .text_msg("!help")
        .event_id(event_id!("$help-unsure"))
        .into_raw_sync();
    serves(&bench, ELSEWHERE, &help).await;
    bench.deliver(ELSEWHERE, vec![help]).await;
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert_eq!(bench.answers().await, [], "not yet");

    away.store(false, std::sync::atomic::Ordering::SeqCst);
    pass(31).await;
    let answers = answers_until(&bench, 1).await;
    assert_eq!(answers.len(), 1, "{answers:?}");
    assert_eq!(answers[0].0, ELSEWHERE);
}

/// `!web` twice while she has not joined the chat the first one opened: both links go into that
/// chat, no second `createRoom`.
#[tokio::test]
async fn two_sign_in_links_before_she_joins_go_into_one_chat() {
    let bench = with_web().await;
    // her old chat is not encrypted (the server says so): the first `!web` opens a new one
    bench
        .deliver(HOUSE, vec![web(HOUSE, event_id!("$web-first"))])
        .await;
    assert_eq!(asked(&bench, "POST", "/createRoom").await, 1);
    // the sync brings the new chat as her direct chat; she is invited, not joined
    bench
        .server
        .direct(&bench.bot, room(SECOND), &UserId::parse(ALICE).unwrap())
        .await;
    wiremock::Mock::given(wiremock::matchers::method("GET"))
        .and(wiremock::matchers::path(format!(
            "/_matrix/client/v3/rooms/{SECOND}/state"
        )))
        .respond_with(wiremock::ResponseTemplate::new(200).set_body_json(json!([
            {"type": "m.room.member", "state_key": mxbot_common::testing::BOT_USER,
             "sender": mxbot_common::testing::BOT_USER, "content": {"membership": "join"},
             "event_id": "$m-bot", "origin_server_ts": 0},
            {"type": "m.room.member", "state_key": ALICE,
             "sender": mxbot_common::testing::BOT_USER, "content": {"membership": "invite"},
             "event_id": "$m-alice", "origin_server_ts": 0},
            {"type": "m.room.encryption", "state_key": "", "sender": mxbot_common::testing::BOT_USER,
             "content": {"algorithm": "m.megolm.v1.aes-sha2"}, "event_id": "$enc",
             "origin_server_ts": 0},
        ])))
        .with_priority(1)
        .mount(bench.server.server().server())
        .await;
    bench
        .deliver(HOUSE, vec![web(HOUSE, event_id!("$web-second"))])
        .await;
    assert_eq!(
        asked(&bench, "POST", "/createRoom").await,
        1,
        "no second chat"
    );
    assert_eq!(
        bench.answers().await,
        [
            (SECOND.to_owned(), LINK.to_owned()),
            (HOUSE.to_owned(), SENT_DIRECTLY.to_owned()),
            (SECOND.to_owned(), LINK.to_owned()),
            (HOUSE.to_owned(), SENT_DIRECTLY.to_owned()),
        ]
    );
}
