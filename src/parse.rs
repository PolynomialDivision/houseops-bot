//! Text → intent: quick-add syntax, chat commands, due dates, people.

use std::collections::BTreeMap;

use chrono::{Datelike, Duration, NaiveDate, Weekday};
use mxbot_common::command::{Commands, Parsed, Spec};

use crate::{
    config::HouseConfig,
    model::{Draft, Priority, TaskId},
};

// ── Quick add ─────────────────────────────────────────────────────────────────

/// A `#tag` in quick-add text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Tag {
    Category(String),
    Location(String),
}

/// `#repair` → a configured category (by key or label), `#kitchen` → a
/// configured location, anything else → a new location ("#roof_terrace" →
/// "Roof terrace").
pub fn resolve_tag(tag: &str, house: &HouseConfig) -> Tag {
    let words = tag.replace(['_', '-'], " ");
    let norm = words.trim().to_lowercase();
    if let Some(c) = house
        .categories
        .iter()
        .find(|c| c.key.to_lowercase() == norm || c.label.to_lowercase() == norm)
    {
        return Tag::Category(c.key.clone());
    }
    if let Some(l) = house.locations.iter().find(|l| l.to_lowercase() == norm) {
        return Tag::Location(l.clone());
    }
    let mut chars = words.trim().chars();
    let name = match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    };
    Tag::Location(name)
}

/// Quick-add text: "Fix the tap #kitchen #repair !high". Tags and priority
/// markers may appear anywhere; everything else is the title. `None` if no
/// title is left.
pub fn parse_draft(text: &str, house: &HouseConfig) -> Option<Draft> {
    let mut draft = Draft::default();
    let mut title = Vec::new();
    for word in text.split_whitespace() {
        if let Some(tag) = word
            .strip_prefix('#')
            .filter(|t| !t.is_empty() && !t.chars().all(|c| c.is_ascii_digit()))
        {
            match resolve_tag(tag, house) {
                Tag::Category(key) => draft.category = Some(key),
                Tag::Location(name) if !name.is_empty() => draft.location = Some(name),
                Tag::Location(_) => {}
            }
        } else if let Some(p) = word.strip_prefix('!').and_then(Priority::parse) {
            draft.priority = Some(p);
        } else {
            title.push(word);
        }
    }
    draft.title = title.join(" ");
    (!draft.title.is_empty()).then_some(draft)
}

// ── Commands ──────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListFilter {
    Open,
    Mine,
    Waiting,
    Done,
}

/// Something to do to one task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Show,
    Done,
    Claim,
    Unclaim,
    Drop,
    Reopen,
    Wait(Option<String>),
    Priority(Priority),
    /// Raw location text (`None` = clear).
    Location(Option<String>),
    /// Raw category text (`None` = clear).
    Category(Option<String>),
    /// Raw due text, parsed against the local date later.
    Due(String),
    /// Raw person reference ("me", a name, an MXID or a pill).
    Assign(String),
    Describe(String),
    Rename(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// `!task <quick-add text>`
    Create(String),
    List(ListFilter),
    /// A task action; `id` is `None` when it comes from the task's thread.
    Act {
        id: Option<TaskId>,
        action: Action,
    },
    /// `!web`: send a personal sign-in link. `logout`: revoke all.
    Web {
        logout: bool,
    },
    Help,
    /// A known command used wrongly; the text says how to use it.
    Usage(&'static str),
}

fn clear_word(s: &str) -> bool {
    matches!(
        s.trim().to_lowercase().as_str(),
        "" | "none" | "clear" | "-"
    )
}

/// The chat commands, flat (`!task`, `!done` …), ASCII letters in any case. A reply's quoted
/// fallback at the top makes a message no command. The help is written by hand
/// ([`crate::render::help`]); the table only reads.
pub const COMMANDS: Commands = Commands::flat(&[
    Spec::new("task", "", "").aliases(&["t", "add", "new"]),
    Spec::new("tasks", "", "").aliases(&["todo", "list"]),
    Spec::new("mine", "", ""),
    Spec::new("web", "", "").aliases(&["login"]),
    Spec::new("help", "", "").aliases(&["house", "houseops"]),
    Spec::new("show", "", "").aliases(&["info"]),
    Spec::new("done", "", "").aliases(&["fixed", "finish"]),
    Spec::new("claim", "", "").aliases(&["take"]),
    Spec::new("unclaim", "", "").aliases(&["release"]),
    Spec::new("drop", "", "").aliases(&["cancel", "wontfix"]),
    Spec::new("reopen", "", "").aliases(&["open"]),
    Spec::new("wait", "", "").aliases(&["waiting", "blocked"]),
    Spec::new("prio", "", "").aliases(&["priority"]),
    Spec::new("loc", "", "").aliases(&["location", "where"]),
    Spec::new("cat", "", "").aliases(&["category"]),
    Spec::new("due", "", ""),
    Spec::new("assign", "", "").aliases(&["give"]),
    Spec::new("desc", "", "").aliases(&["describe", "details", "note"]),
    Spec::new("rename", "", "").aliases(&["title"]),
])
.raw_body();

/// Parse a message starting with `!` (a photo's caption). `None` for anything that is not
/// ours (other bots' commands pass through untouched).
pub fn parse_command(body: &str) -> Option<Command> {
    match COMMANDS.parse(body) {
        Parsed::Run(invocation) => Some(command(invocation.spec.name, invocation.rest)),
        _ => None,
    }
}

/// The command the table found: its name in [`COMMANDS`] and the words after it (trimmed).
pub fn command(name: &str, args: &str) -> Command {
    // Commands that don't take a task.
    match name {
        "task" => {
            if let Ok(id) = args.trim_start_matches('#').parse::<TaskId>() {
                return Command::Act {
                    id: Some(id),
                    action: Action::Show,
                };
            }
            return if args.is_empty() {
                Command::Usage(
                    "!task <what needs doing>\n💡 e.g. !task Fix the kitchen tap #kitchen !high",
                )
            } else {
                Command::Create(args.to_owned())
            };
        }
        "tasks" => {
            let filter = match args.to_lowercase().as_str() {
                "" | "open" => ListFilter::Open,
                "mine" | "me" => ListFilter::Mine,
                "waiting" => ListFilter::Waiting,
                "done" | "closed" => ListFilter::Done,
                _ => return Command::Usage("!tasks [mine|waiting|done]"),
            };
            return Command::List(filter);
        }
        "mine" => return Command::List(ListFilter::Mine),
        "web" => {
            return Command::Web {
                logout: matches!(args.to_lowercase().as_str(), "logout" | "revoke" | "off"),
            }
        }
        "help" => return Command::Help,
        _ => {}
    }

    // Task commands: `!verb [#]<id> args` or, inside a task thread, `!verb args`.
    let (id, args) = split_id(args);
    let action = match name {
        "show" => Action::Show,
        "done" => Action::Done,
        "claim" => Action::Claim,
        "unclaim" => Action::Unclaim,
        "drop" => Action::Drop,
        "reopen" => Action::Reopen,
        "wait" => Action::Wait((!args.is_empty()).then(|| args.to_owned())),
        "prio" => match Priority::parse(args) {
            Some(p) => Action::Priority(p),
            None => return Command::Usage("!prio low|normal|high|urgent"),
        },
        "loc" => Action::Location((!clear_word(args)).then(|| args.to_owned())),
        "cat" => Action::Category((!clear_word(args)).then(|| args.to_owned())),
        "due" => {
            if args.is_empty() {
                return Command::Usage("!due fri | tomorrow | in 3 days | 2026-10-03 | none");
            }
            Action::Due(args.to_owned())
        }
        "assign" => {
            if args.is_empty() {
                return Command::Usage("!assign @someone (or: me, none)");
            }
            Action::Assign(args.to_owned())
        }
        "desc" => Action::Describe(args.to_owned()),
        "rename" => {
            if args.is_empty() {
                return Command::Usage("!rename <new title>");
            }
            Action::Rename(args.to_owned())
        }
        other => unreachable!("{other} is in the table but not here"),
    };
    Command::Act { id, action }
}

/// Leading `12` or `#12` → the task ID and the rest.
fn split_id(args: &str) -> (Option<TaskId>, &str) {
    let (first, rest) = match args.split_once(char::is_whitespace) {
        Some((f, r)) => (f, r.trim()),
        None => (args, ""),
    };
    match first.trim_start_matches('#').parse::<TaskId>() {
        Ok(id) => (Some(id), rest),
        Err(_) => (None, args),
    }
}

// ── Due dates ─────────────────────────────────────────────────────────────────

fn weekday_from(s: &str) -> Option<Weekday> {
    Some(match s {
        "mon" | "monday" => Weekday::Mon,
        "tue" | "tues" | "tuesday" => Weekday::Tue,
        "wed" | "wednesday" => Weekday::Wed,
        "thu" | "thur" | "thurs" | "thursday" => Weekday::Thu,
        "fri" | "friday" => Weekday::Fri,
        "sat" | "saturday" => Weekday::Sat,
        "sun" | "sunday" => Weekday::Sun,
        _ => return None,
    })
}

/// A due date as people type it, relative to `today`. `Ok(None)` clears it;
/// `Err` means it could not be read.
pub fn parse_due(text: &str, today: NaiveDate) -> Result<Option<NaiveDate>, ()> {
    let t = text.trim().to_lowercase();
    if clear_word(&t) {
        return Ok(None);
    }
    let date = match t.as_str() {
        "today" | "tonight" => today,
        "tomorrow" | "tmrw" => today + Duration::days(1),
        "weekend" | "this weekend" => {
            let until_sat = (Weekday::Sat.num_days_from_monday() as i64
                - today.weekday().num_days_from_monday() as i64)
                .rem_euclid(7);
            today + Duration::days(until_sat)
        }
        "next week" => today + Duration::days(7 - today.weekday().num_days_from_monday() as i64),
        _ => {
            let t = t.strip_prefix("next ").unwrap_or(&t);
            if let Some(wd) = weekday_from(t) {
                // The coming such day, never today.
                let ahead = (wd.num_days_from_monday() as i64
                    - today.weekday().num_days_from_monday() as i64)
                    .rem_euclid(7);
                today + Duration::days(if ahead == 0 { 7 } else { ahead })
            } else if let Some(n) = relative_days(t) {
                today + Duration::days(n)
            } else if let Ok(d) = NaiveDate::parse_from_str(t, "%Y-%m-%d") {
                d
            } else {
                day_month(t, today).ok_or(())?
            }
        }
    };
    Ok(Some(date))
}

/// "in 3 days", "3d", "2 weeks", "in 1w".
fn relative_days(t: &str) -> Option<i64> {
    let t = t.strip_prefix("in ").unwrap_or(t).replace(' ', "");
    let digits: String = t.chars().take_while(|c| c.is_ascii_digit()).collect();
    let n: i64 = digits.parse().ok()?;
    match &t[digits.len()..] {
        "d" | "day" | "days" => Some(n),
        "w" | "wk" | "week" | "weeks" => Some(n * 7),
        _ => None,
    }
}

/// "3.10." / "3.10" / "3.10.2026" / "03/10": the next such day.
fn day_month(t: &str, today: NaiveDate) -> Option<NaiveDate> {
    let parts: Vec<&str> = t.split(['.', '/']).filter(|p| !p.is_empty()).collect();
    let (day, month): (u32, u32) = (parts.first()?.parse().ok()?, parts.get(1)?.parse().ok()?);
    if let Some(year) = parts.get(2) {
        let mut year: i32 = year.parse().ok()?;
        if year < 100 {
            year += 2000;
        }
        return NaiveDate::from_ymd_opt(year, month, day);
    }
    let this_year = NaiveDate::from_ymd_opt(today.year(), month, day)?;
    if this_year >= today {
        Some(this_year)
    } else {
        NaiveDate::from_ymd_opt(today.year() + 1, month, day)
    }
}

// ── People ────────────────────────────────────────────────────────────────────

/// First Matrix user ID in `text` (plain "@user:server" or a matrix.to link).
pub fn find_mxid(text: &str) -> Option<String> {
    let text = text
        .replace("https://matrix.to/#/", " ")
        .replace("%40", "@")
        .replace("%3A", ":");
    text.split(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | '(' | ')' | ','))
        .map(|w| w.trim_end_matches(['.', '!', '?', ';']))
        .find(|w| {
            w.starts_with('@')
                && w[1..].split_once(':').is_some_and(|(local, server)| {
                    !local.is_empty() && server.contains('.') || server == "localhost"
                })
        })
        .map(str::to_owned)
}

/// Who `raw` refers to: "me", "none", a pill/MXID (also looked for in the
/// message's HTML), or a unique display-name/localpart match among
/// `members`. `Ok(None)` = nobody; `Err` = could not tell.
pub fn resolve_person(
    raw: &str,
    html: Option<&str>,
    sender: &str,
    members: &BTreeMap<String, String>,
) -> Result<Option<String>, ()> {
    let t = raw.trim().trim_start_matches('@').to_lowercase();
    if matches!(t.as_str(), "me" | "myself" | "i") {
        return Ok(Some(sender.to_owned()));
    }
    if clear_word(&t) || t == "nobody" {
        return Ok(None);
    }
    if let Some(mxid) = html.and_then(find_mxid).or_else(|| find_mxid(raw)) {
        return Ok(Some(mxid));
    }
    let matches: Vec<&String> = members
        .iter()
        .filter(|(id, name)| {
            name.to_lowercase() == t
                || crate::model::localpart(id).to_lowercase() == t
                || name.to_lowercase().split_whitespace().next() == Some(t.as_str())
        })
        .map(|(id, _)| id)
        .collect();
    match matches.as_slice() {
        [one] => Ok(Some((*one).clone())),
        _ => Err(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn house() -> HouseConfig {
        toml::from_str("room_id = \"!r:x\"").unwrap()
    }

    fn date(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    #[test]
    fn quick_add_pulls_tags_and_priority_out_of_the_title() {
        let d = parse_draft("Fix the tap #kitchen #repair !high", &house()).unwrap();
        assert_eq!(d.title, "Fix the tap");
        assert_eq!(d.location.as_deref(), Some("Kitchen"));
        assert_eq!(d.category.as_deref(), Some("repair"));
        assert_eq!(d.priority, Some(Priority::High));

        let d = parse_draft("#roof_terrace Leaves in the gutter !urgent", &house()).unwrap();
        assert_eq!(d.title, "Leaves in the gutter");
        assert_eq!(d.location.as_deref(), Some("Roof terrace"));
        assert_eq!(d.priority, Some(Priority::Urgent));

        // "#3" and exclamation marks in prose stay in the title.
        let d = parse_draft("Buy #3 batteries now!", &house()).unwrap();
        assert_eq!(d.title, "Buy #3 batteries now!");

        assert!(parse_draft("#kitchen !high", &house()).is_none());
    }

    #[test]
    fn commands_with_and_without_task_numbers() {
        assert_eq!(
            parse_command("!task Fix the tap"),
            Some(Command::Create("Fix the tap".into()))
        );
        assert_eq!(
            parse_command("!task #12"),
            Some(Command::Act {
                id: Some(12),
                action: Action::Show
            })
        );
        assert_eq!(
            parse_command("!done 12"),
            Some(Command::Act {
                id: Some(12),
                action: Action::Done
            })
        );
        assert_eq!(
            parse_command("!done"),
            Some(Command::Act {
                id: None,
                action: Action::Done
            })
        );
        assert_eq!(
            parse_command("!wait #4 new valve ordered"),
            Some(Command::Act {
                id: Some(4),
                action: Action::Wait(Some("new valve ordered".into()))
            })
        );
        assert_eq!(
            parse_command("!prio urgent"),
            Some(Command::Act {
                id: None,
                action: Action::Priority(Priority::Urgent)
            })
        );
        assert_eq!(
            parse_command("!loc none"),
            Some(Command::Act {
                id: None,
                action: Action::Location(None)
            })
        );
        assert_eq!(
            parse_command("!tasks mine"),
            Some(Command::List(ListFilter::Mine))
        );
        assert_eq!(
            parse_command("!web logout"),
            Some(Command::Web { logout: true })
        );
        assert!(matches!(
            parse_command("!prio whenever"),
            Some(Command::Usage(_))
        ));
        assert!(matches!(parse_command("!task"), Some(Command::Usage(_))));
        // Not ours: left to other bots.
        assert_eq!(parse_command("!garbage week"), None);
        assert_eq!(parse_command("hello"), None);
    }

    /// What each command, alias and misspelling is read as.
    #[test]
    fn every_command_alias_and_misspelling_is_read_the_same() {
        let corpus: &[&str] = &[
            "!task",
            "!task 12",
            "!task #12 extra words",
            "!task none",
            "!task x",
            "!t",
            "!t 12",
            "!t #12 extra words",
            "!t none",
            "!t x",
            "!add",
            "!add 12",
            "!add #12 extra words",
            "!add none",
            "!add x",
            "!new",
            "!new 12",
            "!new #12 extra words",
            "!new none",
            "!new x",
            "!tasks",
            "!tasks 12",
            "!tasks #12 extra words",
            "!tasks none",
            "!tasks x",
            "!todo",
            "!todo 12",
            "!todo #12 extra words",
            "!todo none",
            "!todo x",
            "!list",
            "!list 12",
            "!list #12 extra words",
            "!list none",
            "!list x",
            "!mine",
            "!mine 12",
            "!mine #12 extra words",
            "!mine none",
            "!mine x",
            "!web",
            "!web 12",
            "!web #12 extra words",
            "!web none",
            "!web x",
            "!login",
            "!login 12",
            "!login #12 extra words",
            "!login none",
            "!login x",
            "!help",
            "!help 12",
            "!help #12 extra words",
            "!help none",
            "!help x",
            "!house",
            "!house 12",
            "!house #12 extra words",
            "!house none",
            "!house x",
            "!houseops",
            "!houseops 12",
            "!houseops #12 extra words",
            "!houseops none",
            "!houseops x",
            "!show",
            "!show 12",
            "!show #12 extra words",
            "!show none",
            "!show x",
            "!info",
            "!info 12",
            "!info #12 extra words",
            "!info none",
            "!info x",
            "!done",
            "!done 12",
            "!done #12 extra words",
            "!done none",
            "!done x",
            "!fixed",
            "!fixed 12",
            "!fixed #12 extra words",
            "!fixed none",
            "!fixed x",
            "!finish",
            "!finish 12",
            "!finish #12 extra words",
            "!finish none",
            "!finish x",
            "!claim",
            "!claim 12",
            "!claim #12 extra words",
            "!claim none",
            "!claim x",
            "!take",
            "!take 12",
            "!take #12 extra words",
            "!take none",
            "!take x",
            "!unclaim",
            "!unclaim 12",
            "!unclaim #12 extra words",
            "!unclaim none",
            "!unclaim x",
            "!release",
            "!release 12",
            "!release #12 extra words",
            "!release none",
            "!release x",
            "!drop",
            "!drop 12",
            "!drop #12 extra words",
            "!drop none",
            "!drop x",
            "!cancel",
            "!cancel 12",
            "!cancel #12 extra words",
            "!cancel none",
            "!cancel x",
            "!wontfix",
            "!wontfix 12",
            "!wontfix #12 extra words",
            "!wontfix none",
            "!wontfix x",
            "!reopen",
            "!reopen 12",
            "!reopen #12 extra words",
            "!reopen none",
            "!reopen x",
            "!open",
            "!open 12",
            "!open #12 extra words",
            "!open none",
            "!open x",
            "!wait",
            "!wait 12",
            "!wait #12 extra words",
            "!wait none",
            "!wait x",
            "!waiting",
            "!waiting 12",
            "!waiting #12 extra words",
            "!waiting none",
            "!waiting x",
            "!blocked",
            "!blocked 12",
            "!blocked #12 extra words",
            "!blocked none",
            "!blocked x",
            "!prio",
            "!prio 12",
            "!prio #12 extra words",
            "!prio none",
            "!prio x",
            "!priority",
            "!priority 12",
            "!priority #12 extra words",
            "!priority none",
            "!priority x",
            "!loc",
            "!loc 12",
            "!loc #12 extra words",
            "!loc none",
            "!loc x",
            "!location",
            "!location 12",
            "!location #12 extra words",
            "!location none",
            "!location x",
            "!where",
            "!where 12",
            "!where #12 extra words",
            "!where none",
            "!where x",
            "!cat",
            "!cat 12",
            "!cat #12 extra words",
            "!cat none",
            "!cat x",
            "!category",
            "!category 12",
            "!category #12 extra words",
            "!category none",
            "!category x",
            "!due",
            "!due 12",
            "!due #12 extra words",
            "!due none",
            "!due x",
            "!assign",
            "!assign 12",
            "!assign #12 extra words",
            "!assign none",
            "!assign x",
            "!give",
            "!give 12",
            "!give #12 extra words",
            "!give none",
            "!give x",
            "!desc",
            "!desc 12",
            "!desc #12 extra words",
            "!desc none",
            "!desc x",
            "!describe",
            "!describe 12",
            "!describe #12 extra words",
            "!describe none",
            "!describe x",
            "!details",
            "!details 12",
            "!details #12 extra words",
            "!details none",
            "!details x",
            "!note",
            "!note 12",
            "!note #12 extra words",
            "!note none",
            "!note x",
            "!rename",
            "!rename 12",
            "!rename #12 extra words",
            "!rename none",
            "!rename x",
            "!title",
            "!title 12",
            "!title #12 extra words",
            "!title none",
            "!title x",
            "!TASK Fix it",
            "!Done 3",
            "  !tasks   mine  ",
            "!tasks\tdone",
            "!task\nFix the tap",
            "!tasks MINE",
            "!tasks closed",
            "!tasks waiting",
            "!tasks me",
            "!tasks open",
            "!tasks bogus",
            "!web LOGOUT",
            "!web revoke",
            "!web off",
            "!prio Low",
            "!prio normal",
            "!prio high",
            "!prio urgent",
            "!prio 3 high",
            "!due #3 fri",
            "!due 3",
            "!assign 3",
            "!assign me",
            "!rename 4 New title",
            "!rename #4",
            "!wait 4",
            "!loc clear",
            "!loc -",
            "!cat Repair",
            "!desc",
            "!desc 2 long text here",
            "!task ##12",
            "!task #x",
            "!task 0",
            "!done -1",
            "!done 99999999999999999999",
            "!",
            "! task x",
            "!!task x",
            "!tasksx",
            "!garbage week",
            "!admin status",
            "hello",
            "task x",
            "> <@a:x> hi\n\n!done 3",
            "!done 3 > quote",
            "!🏠",
            "!tasK x",
        ];
        let got: Vec<String> = corpus
            .iter()
            .map(|body| format!("{body:?} => {:?}", parse_command(body)))
            .collect();
        let want: &[&str] = &[
            r##""!task" => Some(Usage("!task <what needs doing>\n💡 e.g. !task Fix the kitchen tap #kitchen !high"))"##,
            r##""!task 12" => Some(Act { id: Some(12), action: Show })"##,
            r##""!task #12 extra words" => Some(Create("#12 extra words"))"##,
            r##""!task none" => Some(Create("none"))"##,
            r##""!task x" => Some(Create("x"))"##,
            r##""!t" => Some(Usage("!task <what needs doing>\n💡 e.g. !task Fix the kitchen tap #kitchen !high"))"##,
            r##""!t 12" => Some(Act { id: Some(12), action: Show })"##,
            r##""!t #12 extra words" => Some(Create("#12 extra words"))"##,
            r##""!t none" => Some(Create("none"))"##,
            r##""!t x" => Some(Create("x"))"##,
            r##""!add" => Some(Usage("!task <what needs doing>\n💡 e.g. !task Fix the kitchen tap #kitchen !high"))"##,
            r##""!add 12" => Some(Act { id: Some(12), action: Show })"##,
            r##""!add #12 extra words" => Some(Create("#12 extra words"))"##,
            r##""!add none" => Some(Create("none"))"##,
            r##""!add x" => Some(Create("x"))"##,
            r##""!new" => Some(Usage("!task <what needs doing>\n💡 e.g. !task Fix the kitchen tap #kitchen !high"))"##,
            r##""!new 12" => Some(Act { id: Some(12), action: Show })"##,
            r##""!new #12 extra words" => Some(Create("#12 extra words"))"##,
            r##""!new none" => Some(Create("none"))"##,
            r##""!new x" => Some(Create("x"))"##,
            r##""!tasks" => Some(List(Open))"##,
            r##""!tasks 12" => Some(Usage("!tasks [mine|waiting|done]"))"##,
            r##""!tasks #12 extra words" => Some(Usage("!tasks [mine|waiting|done]"))"##,
            r##""!tasks none" => Some(Usage("!tasks [mine|waiting|done]"))"##,
            r##""!tasks x" => Some(Usage("!tasks [mine|waiting|done]"))"##,
            r##""!todo" => Some(List(Open))"##,
            r##""!todo 12" => Some(Usage("!tasks [mine|waiting|done]"))"##,
            r##""!todo #12 extra words" => Some(Usage("!tasks [mine|waiting|done]"))"##,
            r##""!todo none" => Some(Usage("!tasks [mine|waiting|done]"))"##,
            r##""!todo x" => Some(Usage("!tasks [mine|waiting|done]"))"##,
            r##""!list" => Some(List(Open))"##,
            r##""!list 12" => Some(Usage("!tasks [mine|waiting|done]"))"##,
            r##""!list #12 extra words" => Some(Usage("!tasks [mine|waiting|done]"))"##,
            r##""!list none" => Some(Usage("!tasks [mine|waiting|done]"))"##,
            r##""!list x" => Some(Usage("!tasks [mine|waiting|done]"))"##,
            r##""!mine" => Some(List(Mine))"##,
            r##""!mine 12" => Some(List(Mine))"##,
            r##""!mine #12 extra words" => Some(List(Mine))"##,
            r##""!mine none" => Some(List(Mine))"##,
            r##""!mine x" => Some(List(Mine))"##,
            r##""!web" => Some(Web { logout: false })"##,
            r##""!web 12" => Some(Web { logout: false })"##,
            r##""!web #12 extra words" => Some(Web { logout: false })"##,
            r##""!web none" => Some(Web { logout: false })"##,
            r##""!web x" => Some(Web { logout: false })"##,
            r##""!login" => Some(Web { logout: false })"##,
            r##""!login 12" => Some(Web { logout: false })"##,
            r##""!login #12 extra words" => Some(Web { logout: false })"##,
            r##""!login none" => Some(Web { logout: false })"##,
            r##""!login x" => Some(Web { logout: false })"##,
            r##""!help" => Some(Help)"##,
            r##""!help 12" => Some(Help)"##,
            r##""!help #12 extra words" => Some(Help)"##,
            r##""!help none" => Some(Help)"##,
            r##""!help x" => Some(Help)"##,
            r##""!house" => Some(Help)"##,
            r##""!house 12" => Some(Help)"##,
            r##""!house #12 extra words" => Some(Help)"##,
            r##""!house none" => Some(Help)"##,
            r##""!house x" => Some(Help)"##,
            r##""!houseops" => Some(Help)"##,
            r##""!houseops 12" => Some(Help)"##,
            r##""!houseops #12 extra words" => Some(Help)"##,
            r##""!houseops none" => Some(Help)"##,
            r##""!houseops x" => Some(Help)"##,
            r##""!show" => Some(Act { id: None, action: Show })"##,
            r##""!show 12" => Some(Act { id: Some(12), action: Show })"##,
            r##""!show #12 extra words" => Some(Act { id: Some(12), action: Show })"##,
            r##""!show none" => Some(Act { id: None, action: Show })"##,
            r##""!show x" => Some(Act { id: None, action: Show })"##,
            r##""!info" => Some(Act { id: None, action: Show })"##,
            r##""!info 12" => Some(Act { id: Some(12), action: Show })"##,
            r##""!info #12 extra words" => Some(Act { id: Some(12), action: Show })"##,
            r##""!info none" => Some(Act { id: None, action: Show })"##,
            r##""!info x" => Some(Act { id: None, action: Show })"##,
            r##""!done" => Some(Act { id: None, action: Done })"##,
            r##""!done 12" => Some(Act { id: Some(12), action: Done })"##,
            r##""!done #12 extra words" => Some(Act { id: Some(12), action: Done })"##,
            r##""!done none" => Some(Act { id: None, action: Done })"##,
            r##""!done x" => Some(Act { id: None, action: Done })"##,
            r##""!fixed" => Some(Act { id: None, action: Done })"##,
            r##""!fixed 12" => Some(Act { id: Some(12), action: Done })"##,
            r##""!fixed #12 extra words" => Some(Act { id: Some(12), action: Done })"##,
            r##""!fixed none" => Some(Act { id: None, action: Done })"##,
            r##""!fixed x" => Some(Act { id: None, action: Done })"##,
            r##""!finish" => Some(Act { id: None, action: Done })"##,
            r##""!finish 12" => Some(Act { id: Some(12), action: Done })"##,
            r##""!finish #12 extra words" => Some(Act { id: Some(12), action: Done })"##,
            r##""!finish none" => Some(Act { id: None, action: Done })"##,
            r##""!finish x" => Some(Act { id: None, action: Done })"##,
            r##""!claim" => Some(Act { id: None, action: Claim })"##,
            r##""!claim 12" => Some(Act { id: Some(12), action: Claim })"##,
            r##""!claim #12 extra words" => Some(Act { id: Some(12), action: Claim })"##,
            r##""!claim none" => Some(Act { id: None, action: Claim })"##,
            r##""!claim x" => Some(Act { id: None, action: Claim })"##,
            r##""!take" => Some(Act { id: None, action: Claim })"##,
            r##""!take 12" => Some(Act { id: Some(12), action: Claim })"##,
            r##""!take #12 extra words" => Some(Act { id: Some(12), action: Claim })"##,
            r##""!take none" => Some(Act { id: None, action: Claim })"##,
            r##""!take x" => Some(Act { id: None, action: Claim })"##,
            r##""!unclaim" => Some(Act { id: None, action: Unclaim })"##,
            r##""!unclaim 12" => Some(Act { id: Some(12), action: Unclaim })"##,
            r##""!unclaim #12 extra words" => Some(Act { id: Some(12), action: Unclaim })"##,
            r##""!unclaim none" => Some(Act { id: None, action: Unclaim })"##,
            r##""!unclaim x" => Some(Act { id: None, action: Unclaim })"##,
            r##""!release" => Some(Act { id: None, action: Unclaim })"##,
            r##""!release 12" => Some(Act { id: Some(12), action: Unclaim })"##,
            r##""!release #12 extra words" => Some(Act { id: Some(12), action: Unclaim })"##,
            r##""!release none" => Some(Act { id: None, action: Unclaim })"##,
            r##""!release x" => Some(Act { id: None, action: Unclaim })"##,
            r##""!drop" => Some(Act { id: None, action: Drop })"##,
            r##""!drop 12" => Some(Act { id: Some(12), action: Drop })"##,
            r##""!drop #12 extra words" => Some(Act { id: Some(12), action: Drop })"##,
            r##""!drop none" => Some(Act { id: None, action: Drop })"##,
            r##""!drop x" => Some(Act { id: None, action: Drop })"##,
            r##""!cancel" => Some(Act { id: None, action: Drop })"##,
            r##""!cancel 12" => Some(Act { id: Some(12), action: Drop })"##,
            r##""!cancel #12 extra words" => Some(Act { id: Some(12), action: Drop })"##,
            r##""!cancel none" => Some(Act { id: None, action: Drop })"##,
            r##""!cancel x" => Some(Act { id: None, action: Drop })"##,
            r##""!wontfix" => Some(Act { id: None, action: Drop })"##,
            r##""!wontfix 12" => Some(Act { id: Some(12), action: Drop })"##,
            r##""!wontfix #12 extra words" => Some(Act { id: Some(12), action: Drop })"##,
            r##""!wontfix none" => Some(Act { id: None, action: Drop })"##,
            r##""!wontfix x" => Some(Act { id: None, action: Drop })"##,
            r##""!reopen" => Some(Act { id: None, action: Reopen })"##,
            r##""!reopen 12" => Some(Act { id: Some(12), action: Reopen })"##,
            r##""!reopen #12 extra words" => Some(Act { id: Some(12), action: Reopen })"##,
            r##""!reopen none" => Some(Act { id: None, action: Reopen })"##,
            r##""!reopen x" => Some(Act { id: None, action: Reopen })"##,
            r##""!open" => Some(Act { id: None, action: Reopen })"##,
            r##""!open 12" => Some(Act { id: Some(12), action: Reopen })"##,
            r##""!open #12 extra words" => Some(Act { id: Some(12), action: Reopen })"##,
            r##""!open none" => Some(Act { id: None, action: Reopen })"##,
            r##""!open x" => Some(Act { id: None, action: Reopen })"##,
            r##""!wait" => Some(Act { id: None, action: Wait(None) })"##,
            r##""!wait 12" => Some(Act { id: Some(12), action: Wait(None) })"##,
            r##""!wait #12 extra words" => Some(Act { id: Some(12), action: Wait(Some("extra words")) })"##,
            r##""!wait none" => Some(Act { id: None, action: Wait(Some("none")) })"##,
            r##""!wait x" => Some(Act { id: None, action: Wait(Some("x")) })"##,
            r##""!waiting" => Some(Act { id: None, action: Wait(None) })"##,
            r##""!waiting 12" => Some(Act { id: Some(12), action: Wait(None) })"##,
            r##""!waiting #12 extra words" => Some(Act { id: Some(12), action: Wait(Some("extra words")) })"##,
            r##""!waiting none" => Some(Act { id: None, action: Wait(Some("none")) })"##,
            r##""!waiting x" => Some(Act { id: None, action: Wait(Some("x")) })"##,
            r##""!blocked" => Some(Act { id: None, action: Wait(None) })"##,
            r##""!blocked 12" => Some(Act { id: Some(12), action: Wait(None) })"##,
            r##""!blocked #12 extra words" => Some(Act { id: Some(12), action: Wait(Some("extra words")) })"##,
            r##""!blocked none" => Some(Act { id: None, action: Wait(Some("none")) })"##,
            r##""!blocked x" => Some(Act { id: None, action: Wait(Some("x")) })"##,
            r##""!prio" => Some(Usage("!prio low|normal|high|urgent"))"##,
            r##""!prio 12" => Some(Usage("!prio low|normal|high|urgent"))"##,
            r##""!prio #12 extra words" => Some(Usage("!prio low|normal|high|urgent"))"##,
            r##""!prio none" => Some(Usage("!prio low|normal|high|urgent"))"##,
            r##""!prio x" => Some(Usage("!prio low|normal|high|urgent"))"##,
            r##""!priority" => Some(Usage("!prio low|normal|high|urgent"))"##,
            r##""!priority 12" => Some(Usage("!prio low|normal|high|urgent"))"##,
            r##""!priority #12 extra words" => Some(Usage("!prio low|normal|high|urgent"))"##,
            r##""!priority none" => Some(Usage("!prio low|normal|high|urgent"))"##,
            r##""!priority x" => Some(Usage("!prio low|normal|high|urgent"))"##,
            r##""!loc" => Some(Act { id: None, action: Location(None) })"##,
            r##""!loc 12" => Some(Act { id: Some(12), action: Location(None) })"##,
            r##""!loc #12 extra words" => Some(Act { id: Some(12), action: Location(Some("extra words")) })"##,
            r##""!loc none" => Some(Act { id: None, action: Location(None) })"##,
            r##""!loc x" => Some(Act { id: None, action: Location(Some("x")) })"##,
            r##""!location" => Some(Act { id: None, action: Location(None) })"##,
            r##""!location 12" => Some(Act { id: Some(12), action: Location(None) })"##,
            r##""!location #12 extra words" => Some(Act { id: Some(12), action: Location(Some("extra words")) })"##,
            r##""!location none" => Some(Act { id: None, action: Location(None) })"##,
            r##""!location x" => Some(Act { id: None, action: Location(Some("x")) })"##,
            r##""!where" => Some(Act { id: None, action: Location(None) })"##,
            r##""!where 12" => Some(Act { id: Some(12), action: Location(None) })"##,
            r##""!where #12 extra words" => Some(Act { id: Some(12), action: Location(Some("extra words")) })"##,
            r##""!where none" => Some(Act { id: None, action: Location(None) })"##,
            r##""!where x" => Some(Act { id: None, action: Location(Some("x")) })"##,
            r##""!cat" => Some(Act { id: None, action: Category(None) })"##,
            r##""!cat 12" => Some(Act { id: Some(12), action: Category(None) })"##,
            r##""!cat #12 extra words" => Some(Act { id: Some(12), action: Category(Some("extra words")) })"##,
            r##""!cat none" => Some(Act { id: None, action: Category(None) })"##,
            r##""!cat x" => Some(Act { id: None, action: Category(Some("x")) })"##,
            r##""!category" => Some(Act { id: None, action: Category(None) })"##,
            r##""!category 12" => Some(Act { id: Some(12), action: Category(None) })"##,
            r##""!category #12 extra words" => Some(Act { id: Some(12), action: Category(Some("extra words")) })"##,
            r##""!category none" => Some(Act { id: None, action: Category(None) })"##,
            r##""!category x" => Some(Act { id: None, action: Category(Some("x")) })"##,
            r##""!due" => Some(Usage("!due fri | tomorrow | in 3 days | 2026-10-03 | none"))"##,
            r##""!due 12" => Some(Usage("!due fri | tomorrow | in 3 days | 2026-10-03 | none"))"##,
            r##""!due #12 extra words" => Some(Act { id: Some(12), action: Due("extra words") })"##,
            r##""!due none" => Some(Act { id: None, action: Due("none") })"##,
            r##""!due x" => Some(Act { id: None, action: Due("x") })"##,
            r##""!assign" => Some(Usage("!assign @someone (or: me, none)"))"##,
            r##""!assign 12" => Some(Usage("!assign @someone (or: me, none)"))"##,
            r##""!assign #12 extra words" => Some(Act { id: Some(12), action: Assign("extra words") })"##,
            r##""!assign none" => Some(Act { id: None, action: Assign("none") })"##,
            r##""!assign x" => Some(Act { id: None, action: Assign("x") })"##,
            r##""!give" => Some(Usage("!assign @someone (or: me, none)"))"##,
            r##""!give 12" => Some(Usage("!assign @someone (or: me, none)"))"##,
            r##""!give #12 extra words" => Some(Act { id: Some(12), action: Assign("extra words") })"##,
            r##""!give none" => Some(Act { id: None, action: Assign("none") })"##,
            r##""!give x" => Some(Act { id: None, action: Assign("x") })"##,
            r##""!desc" => Some(Act { id: None, action: Describe("") })"##,
            r##""!desc 12" => Some(Act { id: Some(12), action: Describe("") })"##,
            r##""!desc #12 extra words" => Some(Act { id: Some(12), action: Describe("extra words") })"##,
            r##""!desc none" => Some(Act { id: None, action: Describe("none") })"##,
            r##""!desc x" => Some(Act { id: None, action: Describe("x") })"##,
            r##""!describe" => Some(Act { id: None, action: Describe("") })"##,
            r##""!describe 12" => Some(Act { id: Some(12), action: Describe("") })"##,
            r##""!describe #12 extra words" => Some(Act { id: Some(12), action: Describe("extra words") })"##,
            r##""!describe none" => Some(Act { id: None, action: Describe("none") })"##,
            r##""!describe x" => Some(Act { id: None, action: Describe("x") })"##,
            r##""!details" => Some(Act { id: None, action: Describe("") })"##,
            r##""!details 12" => Some(Act { id: Some(12), action: Describe("") })"##,
            r##""!details #12 extra words" => Some(Act { id: Some(12), action: Describe("extra words") })"##,
            r##""!details none" => Some(Act { id: None, action: Describe("none") })"##,
            r##""!details x" => Some(Act { id: None, action: Describe("x") })"##,
            r##""!note" => Some(Act { id: None, action: Describe("") })"##,
            r##""!note 12" => Some(Act { id: Some(12), action: Describe("") })"##,
            r##""!note #12 extra words" => Some(Act { id: Some(12), action: Describe("extra words") })"##,
            r##""!note none" => Some(Act { id: None, action: Describe("none") })"##,
            r##""!note x" => Some(Act { id: None, action: Describe("x") })"##,
            r##""!rename" => Some(Usage("!rename <new title>"))"##,
            r##""!rename 12" => Some(Usage("!rename <new title>"))"##,
            r##""!rename #12 extra words" => Some(Act { id: Some(12), action: Rename("extra words") })"##,
            r##""!rename none" => Some(Act { id: None, action: Rename("none") })"##,
            r##""!rename x" => Some(Act { id: None, action: Rename("x") })"##,
            r##""!title" => Some(Usage("!rename <new title>"))"##,
            r##""!title 12" => Some(Usage("!rename <new title>"))"##,
            r##""!title #12 extra words" => Some(Act { id: Some(12), action: Rename("extra words") })"##,
            r##""!title none" => Some(Act { id: None, action: Rename("none") })"##,
            r##""!title x" => Some(Act { id: None, action: Rename("x") })"##,
            r##""!TASK Fix it" => Some(Create("Fix it"))"##,
            r##""!Done 3" => Some(Act { id: Some(3), action: Done })"##,
            r##""  !tasks   mine  " => Some(List(Mine))"##,
            r##""!tasks\tdone" => Some(List(Done))"##,
            r##""!task\nFix the tap" => Some(Create("Fix the tap"))"##,
            r##""!tasks MINE" => Some(List(Mine))"##,
            r##""!tasks closed" => Some(List(Done))"##,
            r##""!tasks waiting" => Some(List(Waiting))"##,
            r##""!tasks me" => Some(List(Mine))"##,
            r##""!tasks open" => Some(List(Open))"##,
            r##""!tasks bogus" => Some(Usage("!tasks [mine|waiting|done]"))"##,
            r##""!web LOGOUT" => Some(Web { logout: true })"##,
            r##""!web revoke" => Some(Web { logout: true })"##,
            r##""!web off" => Some(Web { logout: true })"##,
            r##""!prio Low" => Some(Act { id: None, action: Priority(Low) })"##,
            r##""!prio normal" => Some(Act { id: None, action: Priority(Normal) })"##,
            r##""!prio high" => Some(Act { id: None, action: Priority(High) })"##,
            r##""!prio urgent" => Some(Act { id: None, action: Priority(Urgent) })"##,
            r##""!prio 3 high" => Some(Act { id: Some(3), action: Priority(High) })"##,
            r##""!due #3 fri" => Some(Act { id: Some(3), action: Due("fri") })"##,
            r##""!due 3" => Some(Usage("!due fri | tomorrow | in 3 days | 2026-10-03 | none"))"##,
            r##""!assign 3" => Some(Usage("!assign @someone (or: me, none)"))"##,
            r##""!assign me" => Some(Act { id: None, action: Assign("me") })"##,
            r##""!rename 4 New title" => Some(Act { id: Some(4), action: Rename("New title") })"##,
            r##""!rename #4" => Some(Usage("!rename <new title>"))"##,
            r##""!wait 4" => Some(Act { id: Some(4), action: Wait(None) })"##,
            r##""!loc clear" => Some(Act { id: None, action: Location(None) })"##,
            r##""!loc -" => Some(Act { id: None, action: Location(None) })"##,
            r##""!cat Repair" => Some(Act { id: None, action: Category(Some("Repair")) })"##,
            r##""!desc" => Some(Act { id: None, action: Describe("") })"##,
            r##""!desc 2 long text here" => Some(Act { id: Some(2), action: Describe("long text here") })"##,
            r##""!task ##12" => Some(Act { id: Some(12), action: Show })"##,
            r##""!task #x" => Some(Create("#x"))"##,
            r##""!task 0" => Some(Act { id: Some(0), action: Show })"##,
            r##""!done -1" => Some(Act { id: None, action: Done })"##,
            r##""!done 99999999999999999999" => Some(Act { id: None, action: Done })"##,
            r##""!" => None"##,
            r##""! task x" => None"##,
            r##""!!task x" => None"##,
            r##""!tasksx" => None"##,
            r##""!garbage week" => None"##,
            r##""!admin status" => None"##,
            r##""hello" => None"##,
            r##""task x" => None"##,
            r##""> <@a:x> hi\n\n!done 3" => None"##,
            r##""!done 3 > quote" => Some(Act { id: Some(3), action: Done })"##,
            r##""!🏠" => None"##,
            r##""!tasK x" => None"##,
        ];
        assert_eq!(got, want);
    }

    #[test]
    fn due_dates_read_like_people_write_them() {
        let sat = date(2026, 9, 26); // a Saturday
        assert_eq!(parse_due("today", sat), Ok(Some(sat)));
        assert_eq!(parse_due("tomorrow", sat), Ok(Some(date(2026, 9, 27))));
        assert_eq!(parse_due("fri", sat), Ok(Some(date(2026, 10, 2))));
        assert_eq!(
            parse_due("sat", sat),
            Ok(Some(date(2026, 10, 3))),
            "never today"
        );
        assert_eq!(parse_due("weekend", sat), Ok(Some(sat)));
        assert_eq!(parse_due("next week", sat), Ok(Some(date(2026, 9, 28))));
        assert_eq!(parse_due("in 3 days", sat), Ok(Some(date(2026, 9, 29))));
        assert_eq!(parse_due("2w", sat), Ok(Some(date(2026, 10, 10))));
        assert_eq!(parse_due("3.10.", sat), Ok(Some(date(2026, 10, 3))));
        assert_eq!(
            parse_due("1.2.", sat),
            Ok(Some(date(2027, 2, 1))),
            "rolls to next year"
        );
        assert_eq!(parse_due("2026-12-24", sat), Ok(Some(date(2026, 12, 24))));
        assert_eq!(parse_due("none", sat), Ok(None));
        assert_eq!(parse_due("whenever", sat), Err(()));
    }

    #[test]
    fn people_are_found_by_pill_mxid_name_or_me() {
        let members = BTreeMap::from([
            ("@alice:example.org".to_owned(), "Alice Smith".to_owned()),
            ("@bob:example.org".to_owned(), "Bob".to_owned()),
        ]);
        let r =
            |raw: &str, html: Option<&str>| resolve_person(raw, html, "@me:example.org", &members);

        assert_eq!(r("me", None), Ok(Some("@me:example.org".into())));
        assert_eq!(r("none", None), Ok(None));
        assert_eq!(
            r("@carol:example.org", None),
            Ok(Some("@carol:example.org".into()))
        );
        assert_eq!(
            r(
                "Alice",
                Some(r#"!assign <a href="https://matrix.to/#/@alice:example.org">Alice</a>"#)
            ),
            Ok(Some("@alice:example.org".into()))
        );
        assert_eq!(r("alice", None), Ok(Some("@alice:example.org".into())));
        assert_eq!(r("bob", None), Ok(Some("@bob:example.org".into())));
        assert_eq!(r("zed", None), Err(()));
    }
}
