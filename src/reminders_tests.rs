//! When the daily check-in and the weekly summary go out: at their time, once, also across a
//! restart, made up for six hours when the bot was down at their time and not after. Against
//! the mock homeserver, with the database as the bot keeps it (the house in Berlin: UTC+1).

use chrono::{DateTime, Utc};
use mxbot_common::{
    matrix_sdk::ruma::RoomId,
    testing::{security, Homeserver},
    Bot,
};

use crate::{
    domain::{CardRef, Draft, Priority},
    house::{House, Parts},
    people::People,
    reminders::Reminders,
    store,
};

const HOUSE: &str = "!house:example.org";
const ALICE: &str = "@alice:example.org";
const CHECK_IN: &str = "🏠 House check-in";
const SUMMARY: &str = "🏠 This week · nothing finished yet 🌱";

fn utc(at: &str) -> DateTime<Utc> {
    at.parse().unwrap()
}

/// The database as an earlier run leaves it: one urgent item nobody took (the check-in names
/// it), its card posted, and the days of the last check-in and summary.
async fn database(dir: &std::path::Path, last_digest: Option<&str>, last_weekly: Option<&str>) {
    let db = store::open(&dir.join("houseops.sqlite3")).await.unwrap();
    let (last_digest, last_weekly) = (
        last_digest.map(str::to_owned),
        last_weekly.map(str::to_owned),
    );
    db.run(move |c| {
        let draft = Draft {
            title: "Fix the tap".into(),
            priority: Some(Priority::Urgent),
            ..Default::default()
        };
        let item = store::create_item(
            c,
            &draft,
            "repair",
            ALICE,
            None,
            utc("2026-11-29T10:00:00Z"),
        )?;
        store::set_card(
            c,
            item.id,
            &CardRef {
                room_id: HOUSE.into(),
                event_id: "$card".into(),
            },
        )?;
        if let Some(day) = last_digest {
            store::set_meta(c, "last_digest", &day)?;
        }
        if let Some(day) = last_weekly {
            store::set_meta(c, "last_weekly", &day)?;
        }
        Ok(())
    })
    .await
    .unwrap();
}

struct Bench {
    server: Homeserver,
    bot: Bot,
    dir: tempfile::TempDir,
    /// `[house]` as configured.
    config: String,
}

impl Bench {
    /// The bot in the house room, on a database with the days of the last check-in and
    /// summary, its house in `timezone`.
    async fn new(last: (Option<&str>, Option<&str>), timezone: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        database(dir.path(), last.0, last.1).await;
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

    async fn in_berlin(last: (Option<&str>, Option<&str>)) -> Self {
        Self::new(last, "Europe/Berlin").await
    }

    /// The bot as it starts on the database (a restart): the house and its reminders.
    async fn start(&self) -> Reminders {
        let db = store::open(&self.dir.path().join("houseops.sqlite3"))
            .await
            .unwrap();
        let settings = mxbot_common::settings::Settings::load(
            self.dir.path().join("settings.json"),
            crate::config::Settings::from_config(&Default::default()),
        )
        .await
        .unwrap();
        let house = House::new(Parts {
            bot: Some(self.bot.clone()),
            db,
            config: toml::from_str(&self.config).unwrap(),
            public_url: None,
            settings,
            places: None,
            people: People::default(),
            photos: self.dir.path().join("photos"),
            outbox_policy: None,
        })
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

    /// What the database says of `key` (`last_digest`, `last_weekly`, or `reminded` for the
    /// item's last reminder).
    async fn saved(&self, key: &str) -> Option<String> {
        let db = store::open(&self.dir.path().join("houseops.sqlite3"))
            .await
            .unwrap();
        let key = key.to_owned();
        db.run(move |c| {
            if key == "reminded" {
                return Ok(store::item(c, 1)?
                    .and_then(|i| i.last_reminded)
                    .map(|d| d.to_string()));
            }
            store::meta(c, &key)
        })
        .await
        .unwrap()
    }
}

async fn round(reminders: &mut Reminders, now: &str) {
    reminders.round(utc(now)).await;
}

#[tokio::test]
async fn the_check_in_goes_out_at_its_time_once_also_across_a_restart() {
    // Tuesday 1 December 2026, the check-in at 09:00.
    let bench = Bench::in_berlin((Some("2026-11-30"), None)).await;
    let mut reminders = bench.start().await;
    round(&mut reminders, "2026-12-01T07:59:00Z").await;
    assert!(bench.sent().await.is_empty());
    round(&mut reminders, "2026-12-01T08:00:00Z").await;
    round(&mut reminders, "2026-12-01T08:01:00Z").await;
    assert_eq!(bench.sent().await, [CHECK_IN]);
    assert_eq!(
        bench.saved("last_digest").await.as_deref(),
        Some("2026-12-01")
    );
    assert_eq!(bench.saved("reminded").await.as_deref(), Some("2026-12-01"));
    let mut reminders = bench.start().await;
    round(&mut reminders, "2026-12-01T08:30:00Z").await;
    assert_eq!(bench.sent().await, [CHECK_IN]);
}

#[tokio::test]
async fn a_check_in_missed_while_down_is_made_up_for_six_hours_and_not_after() {
    let bench = Bench::in_berlin((Some("2026-11-30"), None)).await;
    let mut reminders = bench.start().await;
    round(&mut reminders, "2026-12-01T14:00:00Z").await;
    round(&mut reminders, "2026-12-01T14:01:00Z").await;
    assert_eq!(bench.sent().await, [CHECK_IN]);

    // Up at 15:01: too late to be of use; not recorded either.
    let late = Bench::in_berlin((Some("2026-11-30"), None)).await;
    let mut reminders = late.start().await;
    round(&mut reminders, "2026-12-01T14:01:00Z").await;
    assert!(late.sent().await.is_empty());
    assert_eq!(
        late.saved("last_digest").await.as_deref(),
        Some("2026-11-30")
    );
}

#[tokio::test]
async fn the_summary_goes_out_on_sunday_evening_once_and_is_made_up_that_evening_only() {
    // Sunday 6 December 2026 at 18:00; that day's check-in is out.
    let state = (Some("2026-12-06"), Some("2026-11-29"));
    let bench = Bench::in_berlin(state).await;
    let mut reminders = bench.start().await;
    round(&mut reminders, "2026-12-06T16:59:00Z").await;
    assert!(bench.sent().await.is_empty());
    round(&mut reminders, "2026-12-06T17:00:00Z").await;
    round(&mut reminders, "2026-12-06T17:01:00Z").await;
    assert_eq!(bench.sent().await, [SUMMARY]);
    assert_eq!(
        bench.saved("last_weekly").await.as_deref(),
        Some("2026-12-06")
    );
    let mut reminders = bench.start().await;
    round(&mut reminders, "2026-12-06T20:00:00Z").await;
    assert_eq!(bench.sent().await, [SUMMARY]);

    // Down until 23:59: made up.
    let late = Bench::in_berlin(state).await;
    let mut reminders = late.start().await;
    round(&mut reminders, "2026-12-06T22:59:00Z").await;
    assert_eq!(late.sent().await, [SUMMARY]);
    // Down until Monday: not.
    let missed = Bench::in_berlin(state).await;
    let mut reminders = missed.start().await;
    round(&mut reminders, "2026-12-06T23:00:00Z").await;
    assert!(missed.sent().await.is_empty());
    assert_eq!(
        missed.saved("last_weekly").await.as_deref(),
        Some("2026-11-29")
    );
}

/// The house's zone is the configured one (else TZ, else Berlin), not the container's: a house
/// far east gets its check-in at its own 09:00, once that day.
#[tokio::test]
async fn the_check_in_follows_the_houses_zone_not_the_containers() {
    // Pacific/Kiritimati is UTC+14: 09:00 on 1 December there is 19:00 UTC on 30 November.
    let state = (Some("2026-11-30"), None);
    let bench = Bench::new(state, "Pacific/Kiritimati").await;
    let mut reminders = bench.start().await;
    round(&mut reminders, "2026-11-30T18:59:00Z").await;
    assert!(bench.sent().await.is_empty());
    round(&mut reminders, "2026-11-30T19:00:00Z").await;
    assert_eq!(bench.sent().await, [CHECK_IN]);
    assert_eq!(
        bench.saved("last_digest").await.as_deref(),
        Some("2026-12-01")
    );
    // 09:00 in Berlin that day is 22:00 there: nothing more.
    round(&mut reminders, "2026-12-01T08:00:00Z").await;
    assert_eq!(bench.sent().await, [CHECK_IN]);
}

/// The status file: the check-in on the reminders' task, the summary on a record of its own,
/// each with its interval and when it is due next.
#[tokio::test]
async fn the_status_file_shows_when_each_posting_is_due() {
    use mxbot_common::supervise;
    let bench = Bench::in_berlin((Some("2026-11-30"), None)).await;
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
