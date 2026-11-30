//! When the daily check-in and the weekly summary go out: at their time, once, also across a
//! restart, made up for six hours when the bot was down at their time and not after. Against
//! the mock homeserver, with the state file as the bot keeps it (the house in Berlin: UTC+1).

use chrono::{DateTime, Utc};
use mxbot_common::{
    matrix_sdk::ruma::RoomId,
    testing::{security, Homeserver},
    Bot,
};

use crate::{house::House, reminders::Reminders, store::Store};

const HOUSE: &str = "!house:example.org";
const ALICE: &str = "@alice:example.org";
const CHECK_IN: &str = "🏠 House check-in";
const SUMMARY: &str = "🏠 This week · nothing closed yet 🌱";

fn utc(at: &str) -> DateTime<Utc> {
    at.parse().unwrap()
}

/// The state file as the image before this one leaves it: one urgent task nobody took (the
/// check-in names it), its card posted, and the days of the last check-in and summary.
fn state_file(last_digest: &str, last_weekly: &str) -> String {
    format!(
        r#"{{"next_id":2,"tasks":{{"1":{{"id":1,"title":"Fix the tap","description":"","status":"open","priority":"urgent","location":null,"category":null,"assignee":null,"waiting_on":null,"due":null,"created_by":"{ALICE}","created_at":"2026-11-29T10:00:00Z","updated_at":"2026-11-29T10:00:00Z","closed_at":null,"closed_by":null,"attachments":[],"history":[],"card":{{"room_id":"{HOUSE}","event_id":"$card"}},"last_reminded":null}}}},"sessions":[],"claim_reactions":{{}},"members":{{}},"version":3,"last_digest":{last_digest},"last_weekly":{last_weekly}}}"#
    )
}

/// `"2026-11-30"` as JSON, or `null`.
fn day(date: Option<&str>) -> String {
    date.map_or_else(|| "null".to_owned(), |d| format!("\"{d}\""))
}

struct Bench {
    server: Homeserver,
    bot: Bot,
    dir: tempfile::TempDir,
    /// `[house]` as configured.
    config: String,
}

impl Bench {
    /// The bot in the house room, on a store whose state file is `state`, its house in
    /// `timezone`.
    async fn new(state: &str, timezone: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("state.json"), state).unwrap();
        let server = Homeserver::new().await;
        let bot = server
            .start_bot(dir.path(), &security("allowed_rooms = \"all\""))
            .await
            .unwrap();
        server.join(&bot, <&RoomId>::try_from(HOUSE).unwrap()).await;
        server.accept_sends().await;
        Self {
            server,
            bot,
            dir,
            config: format!("room_id = \"{HOUSE}\"\ntimezone = \"{timezone}\""),
        }
    }

    async fn in_berlin(state: &str) -> Self {
        Self::new(state, "Europe/Berlin").await
    }

    /// The bot as it starts on the store (a restart): the house and its reminders.
    async fn start(&self) -> Reminders {
        let store = Store::open(self.dir.path()).await.unwrap();
        let settings = mxbot_common::settings::Settings::load(
            self.dir.path().join("settings.json"),
            crate::config::Settings::from_config(&Default::default()),
        )
        .await
        .unwrap();
        let house = House::new(
            self.bot.clone(),
            store,
            toml::from_str(&self.config).unwrap(),
            None,
            settings,
            crate::house::cards_outbox(&self.dir.path().join("live-outbox.json")).unwrap(),
        )
        .await
        .unwrap();
        Reminders::new(house)
    }

    /// What the bot sent, first lines, oldest first.
    async fn sent(&self) -> Vec<String> {
        self.server
            .sent()
            .await
            .into_iter()
            .map(|sent| sent.first_line().to_owned())
            .collect()
    }

    fn saved(&self) -> serde_json::Value {
        serde_json::from_str(&std::fs::read_to_string(self.dir.path().join("state.json")).unwrap())
            .unwrap()
    }
}

async fn round(reminders: &mut Reminders, now: &str) {
    reminders.round(utc(now)).await;
}

#[tokio::test]
async fn the_check_in_goes_out_at_its_time_once_also_across_a_restart() {
    // Tuesday 1 December 2026, the check-in at 09:00.
    let bench = Bench::in_berlin(&state_file(&day(Some("2026-11-30")), &day(None))).await;
    let mut reminders = bench.start().await;
    round(&mut reminders, "2026-12-01T07:59:00Z").await;
    assert!(bench.sent().await.is_empty());
    round(&mut reminders, "2026-12-01T08:00:00Z").await;
    round(&mut reminders, "2026-12-01T08:01:00Z").await;
    assert_eq!(bench.sent().await, [CHECK_IN]);
    assert_eq!(bench.saved()["last_digest"], "2026-12-01");
    assert_eq!(bench.saved()["tasks"]["1"]["last_reminded"], "2026-12-01");
    let mut reminders = bench.start().await;
    round(&mut reminders, "2026-12-01T08:30:00Z").await;
    assert_eq!(bench.sent().await, [CHECK_IN]);
}

#[tokio::test]
async fn a_check_in_missed_while_down_is_made_up_for_six_hours_and_not_after() {
    let bench = Bench::in_berlin(&state_file(&day(Some("2026-11-30")), &day(None))).await;
    let mut reminders = bench.start().await;
    round(&mut reminders, "2026-12-01T14:00:00Z").await;
    round(&mut reminders, "2026-12-01T14:01:00Z").await;
    assert_eq!(bench.sent().await, [CHECK_IN]);

    // Up at 15:01: too late to be of use; not recorded either.
    let late = Bench::in_berlin(&state_file(&day(Some("2026-11-30")), &day(None))).await;
    let mut reminders = late.start().await;
    round(&mut reminders, "2026-12-01T14:01:00Z").await;
    assert!(late.sent().await.is_empty());
    assert_eq!(late.saved()["last_digest"], "2026-11-30");
}

#[tokio::test]
async fn the_summary_goes_out_on_sunday_evening_once_and_is_made_up_that_evening_only() {
    // Sunday 6 December 2026 at 18:00; that day's check-in is out.
    let state = state_file(&day(Some("2026-12-06")), &day(Some("2026-11-29")));
    let bench = Bench::in_berlin(&state).await;
    let mut reminders = bench.start().await;
    round(&mut reminders, "2026-12-06T16:59:00Z").await;
    assert!(bench.sent().await.is_empty());
    round(&mut reminders, "2026-12-06T17:00:00Z").await;
    round(&mut reminders, "2026-12-06T17:01:00Z").await;
    assert_eq!(bench.sent().await, [SUMMARY]);
    assert_eq!(bench.saved()["last_weekly"], "2026-12-06");
    let mut reminders = bench.start().await;
    round(&mut reminders, "2026-12-06T20:00:00Z").await;
    assert_eq!(bench.sent().await, [SUMMARY]);

    // Down until 23:59: made up.
    let late = Bench::in_berlin(&state).await;
    let mut reminders = late.start().await;
    round(&mut reminders, "2026-12-06T22:59:00Z").await;
    assert_eq!(late.sent().await, [SUMMARY]);
    // Down until Monday: not.
    let missed = Bench::in_berlin(&state).await;
    let mut reminders = missed.start().await;
    round(&mut reminders, "2026-12-06T23:00:00Z").await;
    assert!(missed.sent().await.is_empty());
    assert_eq!(missed.saved()["last_weekly"], "2026-11-29");
}

/// The house's zone is the configured one (else TZ, else Berlin), not the container's: a house
/// far east gets its check-in at its own 09:00, once that day.
#[tokio::test]
async fn the_check_in_follows_the_houses_zone_not_the_containers() {
    // Pacific/Kiritimati is UTC+14: 09:00 on 1 December there is 19:00 UTC on 30 November.
    let state = state_file(&day(Some("2026-11-30")), &day(None));
    let bench = Bench::new(&state, "Pacific/Kiritimati").await;
    let mut reminders = bench.start().await;
    round(&mut reminders, "2026-11-30T18:59:00Z").await;
    assert!(bench.sent().await.is_empty());
    round(&mut reminders, "2026-11-30T19:00:00Z").await;
    assert_eq!(bench.sent().await, [CHECK_IN]);
    assert_eq!(bench.saved()["last_digest"], "2026-12-01");
    // 09:00 in Berlin that day is 22:00 there: nothing more.
    round(&mut reminders, "2026-12-01T08:00:00Z").await;
    assert_eq!(bench.sent().await, [CHECK_IN]);
}

/// The status file: the check-in on the reminders' task, the summary on a record of its own,
/// each with its interval and when it is due next.
#[tokio::test]
async fn the_status_file_shows_when_each_posting_is_due() {
    use mxbot_common::supervise;
    let bench = Bench::in_berlin(&state_file(&day(Some("2026-11-30")), &day(None))).await;
    let alive = supervise::report("reminders under test");
    let mut reminders = bench.start().await.report_to(&alive);
    round(&mut reminders, "2026-12-01T08:00:00Z").await;
    let task = |name: &str| {
        supervise::snapshot()
            .into_iter()
            .find(|t| t.name == name)
            .unwrap()
    };
    let day = std::time::Duration::from_secs(24 * 60 * 60);
    let check_in = task("reminders under test");
    assert_eq!(check_in.expected, Some(day));
    assert_eq!(
        check_in.next_due,
        Some(utc("2026-12-02T08:00:00Z").into()),
        "tomorrow at nine"
    );
    assert_eq!(check_in.ok_total, 1);
    let summary = task("weekly summary");
    assert_eq!(summary.expected, Some(7 * day));
    assert_eq!(summary.next_due, Some(utc("2026-12-06T17:00:00Z").into()));
}
