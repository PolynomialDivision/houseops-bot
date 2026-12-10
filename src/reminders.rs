//! The daily check-in and the weekly summary, as jobs of the shared schedule
//! (`mxbot_common::schedule`). Their rules come from the runtime settings every round, so a
//! changed setting applies at once; a posting the bot was down for is made up for six hours;
//! the day of the last one is stored (`meta`: `last_digest`, `last_weekly`) before it is posted,
//! so nothing is posted twice, and a failed post is not retried into a spam loop. Each round
//! also raises the maintenance plans' items whose time has come.

use std::time::Duration;

use chrono::{DateTime, NaiveDate, NaiveTime, TimeDelta, Utc, Weekday};
use mxbot_common::{
    schedule::{self, Delivery, Job, Ledger, Outcome, Rounds, Rule, Runner, Slot},
    send,
    supervise::{self, Alive},
};
use tracing::{info, warn};

use crate::{
    house::House,
    render,
    store::{self, ItemFilter},
};

/// How late a missed posting (bot was down) is still made up for, on its own day.
const CATCH_UP: Duration = Duration::from_secs(6 * 60 * 60);

/// The daily check-in's job.
const CHECK_IN: &str = "check-in";
/// The weekly summary's job, and its record in the status file.
const SUMMARY: &str = "weekly summary";

/// No round of [`run`] for this long: the task counts as hung (rounds are at most
/// [`schedule::MAX_SLEEP`] apart; a post may wait for the homeserver a while).
pub const STALLED_AFTER: Duration = Duration::from_secs(2 * 15 * 60 + 10 * 60);

pub fn parse_weekday(s: &str) -> Weekday {
    match s.trim().to_lowercase().as_str() {
        "monday" | "mon" => Weekday::Mon,
        "tuesday" | "tue" => Weekday::Tue,
        "wednesday" | "wed" => Weekday::Wed,
        "thursday" | "thu" => Weekday::Thu,
        "friday" | "fri" => Weekday::Fri,
        "saturday" | "sat" => Weekday::Sat,
        _ => Weekday::Sun,
    }
}

/// The reminders for the rest of the bot's life: a round at each posting time, at least every
/// 15 minutes, and at once when a setting changes. The check-in reports to `alive`, the summary
/// to its own record ("weekly summary").
pub async fn run(house: House, alive: Alive) {
    let changes = house.settings_changes();
    let reminders = Reminders::new(house).report_to(&alive);
    schedule::drive(reminders, Some(alive), schedule::MAX_SLEEP, Some(changes)).await
}

/// The check-in and the summary, one round at a time (`now`: when it runs).
pub(crate) struct Reminders {
    house: House,
    check_in: Runner,
    summary: Runner,
}

impl Reminders {
    pub(crate) fn new(house: House) -> Self {
        let zone = house.zone();
        let settings = house.clone();
        let check_in = Job::new(CHECK_IN, zone, Delivery::AtMostOnce, CATCH_UP, move || {
            let s = settings.settings();
            s.digest_enabled.then(|| Rule::daily(s.digest_time))
        })
        .within_its_day();
        let settings = house.clone();
        let summary = Job::new(SUMMARY, zone, Delivery::AtMostOnce, CATCH_UP, move || {
            let s = settings.settings();
            s.weekly_enabled.then(|| Rule::Weekly {
                day: parse_weekday(&s.weekly_day),
                at: s.weekly_time,
            })
        })
        .within_its_day();
        Self {
            house,
            check_in: Runner::new(check_in),
            summary: Runner::new(summary),
        }
    }

    pub(crate) fn report_to(mut self, alive: &Alive) -> Self {
        self.check_in = self.check_in.report_to(alive.clone());
        self.summary = self.summary.report_to(supervise::report(SUMMARY));
        self
    }

    /// One round at `now`: post what is due. Returns when the next is due.
    pub(crate) async fn round(&mut self, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
        let house = &self.house;
        if let Err(e) = house.raise_due_plans().await {
            warn!("Maintenance plans: {e:#}");
        }
        let ledger = Posted(house);
        let stale_days = house.settings().stale_days;
        let mut check_in = |slot: Slot| daily(house, slot.local.date(), stale_days);
        let next_check_in = self.check_in.round(&ledger, now, &mut check_in).await;
        let mut summary = |slot: Slot| weekly(house, slot.local.date());
        let next_summary = self.summary.round(&ledger, now, &mut summary).await;
        schedule::earliest([next_check_in, next_summary])
    }
}

impl Rounds for Reminders {
    async fn round(&mut self, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
        Reminders::round(self, now).await
    }
}

/// The day of the last check-in and summary, in the database.
struct Posted<'a>(&'a House);

fn ledger_key(entry: &str) -> &'static str {
    if entry == CHECK_IN {
        "last_digest"
    } else {
        "last_weekly"
    }
}

impl Ledger for Posted<'_> {
    async fn is_done(&self, entry: &str, slot: &Slot) -> anyhow::Result<bool> {
        let key = ledger_key(entry);
        let last = self.0.read(move |c| store::meta(c, key)).await?;
        Ok(last.as_deref() == Some(slot.local.date().to_string().as_str()))
    }

    async fn mark_done(&self, entry: &str, slot: &Slot) -> anyhow::Result<()> {
        let (key, day) = (ledger_key(entry), slot.local.date().to_string());
        self.0.read(move |c| store::set_meta(c, key, &day)).await
    }
}

/// Not posted: it runs at most once, so this is reported as given up.
const NOT_POSTED: Outcome = Outcome::RetryIn(Duration::ZERO);

async fn daily(house: &House, today: NaiveDate, stale_days: u32) -> Outcome {
    let prepared = async {
        let items = house
            .read(|c| store::items(c, &ItemFilter::default()))
            .await?;
        let names = house.names().await?;
        let digest = render::digest(&items, today, stale_days);
        let ids = digest.ids();
        // Recorded before posting: a failed post is not retried into a spam loop.
        let marked = ids.clone();
        house
            .read(move |c| store::mark_reminded(c, &marked, today))
            .await?;
        let text = (!digest.is_empty()).then(|| {
            let ctx = render::Ctx {
                today,
                ..house.ctx(&names)
            };
            render::digest_message(&digest, &items, &ctx)
        });
        let pills = names.pills(items.iter().filter_map(|t| t.assignee.clone()));
        anyhow::Ok((text, ids, pills))
    };
    let (text, ids, pills) = match prepared.await {
        Ok(prepared) => prepared,
        Err(e) => {
            warn!("Daily check-in: {e:#}");
            return NOT_POSTED;
        }
    };
    let Some(text) = text else {
        info!("Daily check-in: nothing needs attention");
        return Outcome::Skipped;
    };
    let Some(room) = house.room() else {
        return NOT_POSTED;
    };
    // Mentions notify those named in it. That is the point.
    let message = crate::outgoing::digest(&text, &pills);
    match send::post(&room, &message, &send::SendKey::fresh()).await {
        Ok(_) => {
            info!("Daily check-in posted ({} item(s))", ids.len());
            Outcome::Done
        }
        Err(e) => {
            warn!("Could not post the daily check-in: {e}");
            NOT_POSTED
        }
    }
}

async fn weekly(house: &House, today: NaiveDate) -> Outcome {
    let since = house
        .zone()
        .at((today - TimeDelta::days(7)).and_time(NaiveTime::MIN));
    let prepared = async {
        let (open, done) = house
            .read(move |c| {
                let open = store::items(c, &ItemFilter::default())?;
                let done = store::items(
                    c,
                    &ItemFilter {
                        open: Some(false),
                        closed_since: Some(since),
                        ..Default::default()
                    },
                )?;
                Ok((open, done))
            })
            .await?;
        let names = house.names().await?;
        let pills = names.pills(done.iter().filter_map(|t| t.closed_by.clone()));
        anyhow::Ok((render::weekly_message(&open, &done, since, &names), pills))
    };
    let (text, pills) = match prepared.await {
        Ok(prepared) => prepared,
        Err(e) => {
            warn!("Weekly summary: {e:#}");
            return NOT_POSTED;
        }
    };
    let Some(text) = text else {
        return Outcome::Skipped;
    };
    let Some(room) = house.room() else {
        return NOT_POSTED;
    };
    let message = crate::outgoing::weekly(&text, &pills);
    match send::post(&room, &message, &send::SendKey::fresh()).await {
        Ok(_) => Outcome::Done,
        Err(e) => {
            warn!("Could not post the weekly summary: {e}");
            NOT_POSTED
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weekday_names() {
        assert_eq!(parse_weekday("Sunday"), Weekday::Sun);
        assert_eq!(parse_weekday("fri"), Weekday::Fri);
    }
}
