//! What reaches the house's items from Matrix and what the bot does, against the mock
//! homeserver.

use std::sync::Arc;

use mxbot_common::{
    matrix_sdk::ruma::{
        event_id, events::room::message::RoomMessageEventContentWithoutRelation,
        events::AnySyncTimelineEvent, serde::Raw, EventId, RoomId, UserId,
    },
    testing::{deliver, events, security, wiremock, Homeserver},
    Bot,
};
use serde_json::{json, Value};

use crate::{
    domain::{EventType, Status},
    house::{House, Parts},
    matrix,
    people::People,
    places::Places,
    store,
};

const HOUSE: &str = "!house:example.org";
const ELSEWHERE: &str = "!elsewhere:example.org";
const ADMIN_DM: &str = "!admin-dm:example.org";
/// Alice's direct chat with the bot: in the bot's `m.direct`, the two of them joined.
const ALICE_DM: &str = "!alice-dm:example.org";
const ADMIN: &str = "@admin:example.org";
const ALICE: &str = "@alice:example.org";
const BOB: &str = "@bob:example.org";
const CAROL: &str = "@carol:example.org";

struct Bench {
    server: Homeserver,
    bot: Bot,
    house: House,
    inbound: mxbot_common::dispatch::Inbound,
    dir: tempfile::TempDir,
}

fn room(id: &str) -> &RoomId {
    <&RoomId>::try_from(id).unwrap()
}

/// The house on the database in `dir`, as `main` starts it (a restart: again), on the test
/// building; its outbox tries once per round.
async fn start_house(bot: &Bot, dir: &std::path::Path, public_url: Option<&str>) -> House {
    let db = store::open(&dir.join("houseops.sqlite3")).await.unwrap();
    let settings = mxbot_common::settings::Settings::load(
        dir.join("settings.json"),
        crate::config::Settings::from_config(&Default::default()),
    )
    .await
    .unwrap();
    House::new(Parts {
        bot: Some(bot.clone()),
        db,
        config: toml::from_str(&format!("room_id = \"{HOUSE}\"")).unwrap(),
        public_url: public_url.map(str::to_owned),
        settings,
        places: Some(Arc::new(crate::places::tests::places())),
        people: People::default(),
        photos: dir.join("photos"),
        outbox_policy: Some(mxbot_common::outbox::Policy {
            retry: mxbot_common::send::Retry::default().attempts(1),
            backoff: std::time::Duration::ZERO,
            ..Default::default()
        }),
    })
    .await
    .unwrap()
}

/// The bot in the house room, another room and an admin's direct chat, receiving as `main`
/// does. Alice is in the house room (the server says so), Carol is not. The pipeline's clock
/// goes with tokio's (for a test that waits for a retry).
async fn houseops_bot() -> Bench {
    let dir = tempfile::tempdir().unwrap();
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
    let house = start_house(&bot, dir.path(), Some("https://house.example.org")).await;
    let (base, start) = (std::time::SystemTime::now(), tokio::time::Instant::now());
    let inbound = matrix::inbound(&house)
        .clock(move || base + start.elapsed())
        .start()
        .await
        .unwrap();
    Bench {
        server,
        bot,
        house,
        inbound,
        dir,
    }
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

    /// Item #1's status and who has it.
    async fn item(&self) -> (Status, Option<String>) {
        let item = self
            .house
            .read(|c| store::item(c, 1))
            .await
            .unwrap()
            .unwrap();
        (item.status, item.assignee)
    }

    async fn card(&self) -> String {
        let item = self
            .house
            .read(|c| store::item(c, 1))
            .await
            .unwrap()
            .unwrap();
        item.card.unwrap().event_id
    }

    async fn count(&self) -> usize {
        self.house
            .read(|c| {
                store::items(
                    c,
                    &store::ItemFilter {
                        open: Some(true),
                        ..Default::default()
                    },
                )
            })
            .await
            .unwrap()
            .len()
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

/// A new item's card: posted once with ✋ and ✅ under it, then edited in place, quietly, on a
/// tap and on a comment in its thread (the card counts them); no message in the room for
/// either.
#[tokio::test]
async fn a_card_is_posted_with_its_buttons_and_edited_in_place() {
    let bench = houseops_bot().await;
    let alice = from(HOUSE, ALICE);
    bench
        .deliver(
            HOUSE,
            vec![alice
                .text_msg("!task Fix the tap #1.01")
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
    let body = sent[0].content["body"].as_str().unwrap();
    assert!(body.contains("📍 1.01 Kitchen · First floor"), "{body}");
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

    // a comment in its thread: the card counts it, quietly; nothing posted
    let answers = bench.answers().await.len();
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
    let edits = card_edits(&bench, &card).await;
    assert_eq!(edits.len(), 2);
    assert_eq!((edits[1].1.clone(), edits[1].2.clone()), quiet);
    assert_eq!(bench.answers().await.len(), answers);
    let history = bench
        .house
        .read(|c| store::item_events(c, 1))
        .await
        .unwrap();
    let kinds: Vec<EventType> = history.iter().map(|e| e.kind).collect();
    assert_eq!(
        kinds,
        [EventType::Created, EventType::Assigned, EventType::Comment]
    );
}

/// An item reported while the homeserver restarts: its card is posted once the server is back,
/// once, with its buttons, also when the bot restarted meanwhile.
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
    let item = bench
        .house
        .read(|c| store::item(c, 1))
        .await
        .unwrap()
        .unwrap();
    assert!(item.card.is_none());
    let tried = bench.server.sent().await.len();
    away.set(false);

    // the bot restarts on the same database; the server is back
    let house = start_house(&bench.bot, bench.dir.path(), None).await;
    let cards = house.cards().unwrap();
    cards.deliver().await.unwrap();
    cards.deliver().await.unwrap();
    let after = bench.server.sent().await[tried..].to_vec();
    let posts: Vec<&str> = after
        .iter()
        .filter(|s| s.event_type == "m.room.message")
        .map(|s| s.first_line())
        .collect();
    assert_eq!(posts, ["🟠 #1 Fix the tap"]);
    let card = house
        .read(|c| store::item(c, 1))
        .await
        .unwrap()
        .unwrap()
        .card
        .unwrap();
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

    // an item from the house room: its card is the answer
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
    assert_eq!(bench.item().await, (Status::Open, None));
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
    assert_eq!(bench.item().await, (Status::Open, None));

    // ✋ on the card takes it, its redaction gives it back
    bench
        .deliver(
            HOUSE,
            vec![alice
                .reaction(id(&card), "✋")
                .event_id(event_id!("$claim"))
                .into_raw_sync()],
        )
        .await;
    assert_eq!(
        bench.item().await,
        (Status::InProgress, Some(ALICE.to_owned()))
    );
    bench
        .deliver(
            HOUSE,
            vec![alice
                .redaction(event_id!("$claim"))
                .event_id(event_id!("$unclaim"))
                .into_raw_sync()],
        )
        .await;
    assert_eq!(bench.item().await, (Status::Open, None));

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
    assert_eq!(
        bench.item().await,
        (Status::InProgress, Some(ALICE.to_owned()))
    );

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
    assert_eq!(bench.item().await.0, Status::Done);
    assert_eq!(bench.acknowledged().await, ["$admin-done"]);
}

#[tokio::test]
async fn an_item_the_server_sends_twice_is_reported_once() {
    let bench = houseops_bot().await;
    let asked = || {
        from(HOUSE, ALICE)
            .text_msg("!task Fix the tap")
            .event_id(event_id!("$create"))
            .into_raw_sync()
    };
    bench.deliver(HOUSE, vec![asked()]).await;
    bench.deliver(HOUSE, vec![asked()]).await;
    assert_eq!(bench.count().await, 1);
}

/// A place tag several rooms fit is asked about, and nothing is reported; `!loc` with one of
/// them places it; `!web` answers where the website is.
#[tokio::test]
async fn an_ambiguous_place_is_asked_about() {
    let bench = houseops_bot().await;
    let alice = from(HOUSE, ALICE);
    bench
        .deliver(
            HOUSE,
            vec![alice
                .text_msg("!task Leak #kitchen")
                .event_id(event_id!("$which"))
                .into_raw_sync()],
        )
        .await;
    assert_eq!(bench.count().await, 0);
    let answers = bench.answers().await;
    assert_eq!(answers, [(HOUSE.to_owned(), "🤔 Which place?".to_owned())]);
    let asked = &bench.server.sent().await[0].content["body"];
    assert!(
        asked
            .as_str()
            .unwrap()
            .contains("• 1.01 Kitchen · First floor"),
        "{asked}"
    );

    bench
        .deliver(
            HOUSE,
            vec![
                alice
                    .text_msg("!task Leak")
                    .event_id(event_id!("$leak"))
                    .into_raw_sync(),
                alice
                    .text_msg("!loc 1 1.01")
                    .event_id(event_id!("$there"))
                    .into_raw_sync(),
                alice
                    .text_msg("!web")
                    .event_id(event_id!("$web"))
                    .into_raw_sync(),
            ],
        )
        .await;
    let item = bench
        .house
        .read(|c| store::item(c, 1))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(item.place.place.as_deref(), Some("1-k"));
    assert_eq!(bench.acknowledged().await, ["$there"]);
    assert_eq!(
        bench.answers().await.last().unwrap().1,
        "🌐 The house on the web: https://house.example.org"
    );
}

/// `!assign` to someone: they hear of it in their private chat, nobody in the room; whoever
/// takes an item themselves is not told.
#[tokio::test]
async fn someone_given_an_item_hears_of_it_privately() {
    let bench = houseops_bot().await;
    bench
        .server
        .admin_dm(&bench.bot, room(ALICE_DM), &UserId::parse(ALICE).unwrap())
        .await;
    let _state = bench
        .server
        .private_state(room(ALICE_DM), &UserId::parse(ALICE).unwrap())
        .await;
    let bob = from(HOUSE, BOB);
    bench
        .deliver(
            HOUSE,
            vec![
                bob.text_msg("!task Fix the tap")
                    .event_id(event_id!("$create"))
                    .into_raw_sync(),
                bob.text_msg("!assign 1 @alice:example.org")
                    .event_id(event_id!("$give"))
                    .into_raw_sync(),
            ],
        )
        .await;
    bench.house.deliver_notices().await.unwrap();
    bench.house.cards().unwrap().deliver().await.unwrap();
    let private: Vec<(String, String)> = bench
        .answers()
        .await
        .into_iter()
        .filter(|(room, _)| room != HOUSE)
        .collect();
    assert_eq!(
        private,
        [(
            ALICE_DM.to_owned(),
            "📌 #1 Fix the tap was given to you.".to_owned()
        )]
    );
    assert_eq!(
        bench.item().await,
        (Status::InProgress, Some(ALICE.to_owned()))
    );
    let waiting = bench.house.read(store::waiting_notices).await.unwrap();
    assert!(waiting.is_empty());

    // Alice gives it back and takes it again herself: no message to anyone
    bench
        .deliver(
            HOUSE,
            vec![
                from(HOUSE, ALICE)
                    .text_msg("!unclaim 1")
                    .event_id(event_id!("$back"))
                    .into_raw_sync(),
                from(HOUSE, ALICE)
                    .text_msg("!claim 1")
                    .event_id(event_id!("$mine"))
                    .into_raw_sync(),
            ],
        )
        .await;
    assert!(bench
        .house
        .read(store::waiting_notices)
        .await
        .unwrap()
        .is_empty());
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

/// A command in a direct chat while the server cannot say whether its sender is in the house
/// room: answered once it can.
#[tokio::test]
async fn a_command_while_the_server_cannot_say_whether_she_is_in_the_house_is_answered_later() {
    let bench = houseops_bot().await;
    let away = Arc::new(std::sync::atomic::AtomicBool::new(true));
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

/// The building's model is what the house knows of places (also after a restart).
#[test]
fn the_test_building_validates() {
    let model = house_plan::parse(crate::places::tests::MODEL).unwrap();
    assert!(house_plan::validate(&model)
        .iter()
        .all(|i| i.severity != house_plan::Severity::Error));
    let _ = Places::from_model(model);
}
