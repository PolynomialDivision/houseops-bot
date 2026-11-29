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
use serde_json::json;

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
    let server = Homeserver::new().await;
    let dir = tempfile::tempdir().unwrap();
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
    let house = House::new(bot.clone(), store, config, None, settings).unwrap();
    let inbound = matrix::inbound(&house).start().await.unwrap();
    Bench {
        server,
        bot,
        house,
        inbound,
        _dir: dir,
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

    async fn task(&self) -> (Status, Option<String>) {
        let state = self.house.store().read().await;
        let task = &state.tasks[&1];
        (task.status, task.assignee.clone())
    }

    async fn card(&self) -> String {
        let state = self.house.store().read().await;
        state.tasks[&1].card.as_ref().unwrap().event_id.clone()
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
    assert_eq!(bench.house.store().read().await.tasks.len(), 1);
}
