//! Text → intent: quick-add syntax, chat commands, places, due dates, people.

use std::collections::BTreeMap;

use chrono::{Datelike, Duration, NaiveDate, Weekday};
use mxbot_common::command::{Commands, Parsed, Spec};

use crate::{
    config::HouseConfig,
    domain::{localpart, ItemId, Place, Priority},
    places::{Found, Places},
    render::ListFilter,
};

// ── Quick add ─────────────────────────────────────────────────────────────────

/// Quick-add text read: the title, and what its tags said.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Quick {
    pub title: String,
    /// A configured kind's key (`#damage`).
    pub kind: Option<String>,
    pub priority: Option<Priority>,
    /// The words of a place tag (`#kitchen`, `#1.03`, `#roof_terrace` → "roof terrace"), to
    /// be found with [`place_from_words`].
    pub place: Option<String>,
}

/// The kind `word` names: a key, or a label in any of the page's languages, any case.
pub fn kind_from_word(word: &str, house: &HouseConfig) -> Option<String> {
    let norm = word.replace(['_', '-'], " ").trim().to_lowercase();
    house
        .kinds
        .iter()
        .find(|k| {
            k.key.to_lowercase() == norm
                || k.label.to_lowercase() == norm
                || [&k.label_de, &k.label_uk]
                    .into_iter()
                    .flatten()
                    .any(|l| l.to_lowercase() == norm)
        })
        .map(|k| k.key.clone())
}

/// Quick-add text: "Water under the sink #kitchen #damage !urgent". Tags and priority markers
/// may stand anywhere; everything else is the title. A tag that is a kind is the kind, any
/// other the place (the last one wins). `None` if no title is left.
pub fn parse_quick(text: &str, house: &HouseConfig) -> Option<Quick> {
    let mut quick = Quick::default();
    let mut title = Vec::new();
    for word in text.split_whitespace() {
        if let Some(tag) = word
            .strip_prefix('#')
            .filter(|t| !t.is_empty() && !t.chars().all(|c| c.is_ascii_digit()))
        {
            match kind_from_word(tag, house) {
                Some(kind) => quick.kind = Some(kind),
                None => quick.place = Some(tag.replace('_', " ")),
            }
        } else if let Some(p) = word.strip_prefix('!').and_then(Priority::parse) {
            quick.priority = Some(p);
        } else {
            title.push(word);
        }
    }
    quick.title = title.join(" ");
    (!quick.title.is_empty()).then_some(quick)
}

/// A place from words: with a building model, the floor or room they name
/// ([`Places::resolve`]); `Err` with the candidates' labels when several fit. A place the model
/// does not know, or any place without a model, stays words (a configured location as it is
/// written there, else with a capital first letter).
pub fn place_from_words(
    words: &str,
    places: Option<&Places>,
    locations: &[String],
) -> Result<Place, Vec<String>> {
    let words = words.trim();
    if let Some(places) = places {
        match places.resolve(words) {
            Found::One(id) => return Ok(Place::model(id, None)),
            Found::Many(ids) => {
                return Err(ids
                    .iter()
                    .filter_map(|id| places.label(id, false))
                    .collect())
            }
            Found::None => {}
        }
    }
    let norm = words.replace(['_', '-'], " ").to_lowercase();
    if let Some(l) = locations.iter().find(|l| l.to_lowercase() == norm) {
        return Ok(Place::text(l.clone()));
    }
    let mut chars = words.chars();
    let text: String = match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    };
    Ok(Place::text(text))
}

// ── Commands ──────────────────────────────────────────────────────────────────

/// Something to do to one item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Show,
    Done,
    Claim,
    Unclaim,
    /// Closed without doing it.
    Close,
    Reopen,
    Priority(Priority),
    /// Place words (`None` = clear).
    Place(Option<String>),
    /// A kind as typed.
    Kind(String),
    /// Raw due text, read against the house's date later.
    Due(String),
    /// Raw person reference ("me", a name, an MXID or a pill).
    Assign(String),
    /// A working group (`None` = clear).
    Group(Option<String>),
    /// A device's number or name (`None` = clear).
    Device(Option<String>),
    Describe(String),
    Rename(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// `!task <quick-add text>`
    Create(String),
    List(ListFilter),
    Devices,
    Plans,
    /// An item action; `id` is `None` when it comes from the item's thread.
    Act {
        id: Option<ItemId>,
        action: Action,
    },
    /// `!web`: where the website is.
    Web,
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
    Spec::new("task", "", "").aliases(&["t", "add", "new", "report"]),
    Spec::new("tasks", "", "").aliases(&["todo", "list"]),
    Spec::new("mine", "", ""),
    Spec::new("devices", "", ""),
    Spec::new("plans", "", "").aliases(&["maintenance"]),
    Spec::new("web", "", "").aliases(&["login", "site"]),
    Spec::new("help", "", "").aliases(&["house", "houseops"]),
    Spec::new("show", "", "").aliases(&["info"]),
    Spec::new("done", "", "").aliases(&["fixed", "finish"]),
    Spec::new("claim", "", "").aliases(&["take"]),
    Spec::new("unclaim", "", "").aliases(&["release"]),
    Spec::new("close", "", "").aliases(&["drop", "cancel", "wontfix"]),
    Spec::new("reopen", "", "").aliases(&["open"]),
    Spec::new("prio", "", "").aliases(&["priority"]),
    Spec::new("loc", "", "").aliases(&["location", "where", "place"]),
    Spec::new("kind", "", "").aliases(&["cat", "category"]),
    Spec::new("due", "", ""),
    Spec::new("assign", "", "").aliases(&["give"]),
    Spec::new("group", "", "").aliases(&["team"]),
    Spec::new("device", "", ""),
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
    // Commands that don't take an item.
    match name {
        "task" => {
            if let Ok(id) = args.trim_start_matches('#').parse::<ItemId>() {
                return Command::Act {
                    id: Some(id),
                    action: Action::Show,
                };
            }
            return if args.is_empty() {
                Command::Usage(
                    "!task <what needs doing>\n💡 e.g. !task Water under the sink #kitchen #damage",
                )
            } else {
                Command::Create(args.to_owned())
            };
        }
        "tasks" => {
            let filter = match args.to_lowercase().as_str() {
                "" | "open" => ListFilter::Open,
                "mine" | "me" => ListFilter::Mine,
                "done" | "closed" => ListFilter::Done,
                _ => return Command::Usage("!tasks [mine|done]"),
            };
            return Command::List(filter);
        }
        "mine" => return Command::List(ListFilter::Mine),
        "devices" => return Command::Devices,
        "plans" => return Command::Plans,
        "web" => return Command::Web,
        "help" => return Command::Help,
        _ => {}
    }

    // Item commands: `!verb [#]<id> args` or, inside an item's thread, `!verb args`. A place
    // or a device alone is no item's number (`!loc 2` is the second floor, `!device 3` the
    // third device, in a thread).
    let (id, args) = if matches!(name, "loc" | "device") && !args.contains(char::is_whitespace) {
        (None, args)
    } else {
        split_id(args)
    };
    let optional = |args: &str| (!clear_word(args)).then(|| args.to_owned());
    // a word that clears must be said: a bare `!loc` clears nothing
    let usage = match name {
        "loc" => Some("!loc <place> (or: none)\n💡 e.g. !loc kitchen, !loc 1.03"),
        "group" => Some("!group <working group> (or: none)"),
        "device" => Some("!device <number or name> (or: none)\n💡 !devices lists them"),
        _ => None,
    };
    if let (Some(usage), true) = (usage, args.is_empty()) {
        return Command::Usage(usage);
    }
    let action = match name {
        "show" => Action::Show,
        "done" => Action::Done,
        "claim" => Action::Claim,
        "unclaim" => Action::Unclaim,
        "close" => Action::Close,
        "reopen" => Action::Reopen,
        "prio" => match Priority::parse(args) {
            Some(p) => Action::Priority(p),
            None => return Command::Usage("!prio low|normal|high|urgent"),
        },
        "loc" => Action::Place(optional(args)),
        "kind" => {
            if args.is_empty() {
                return Command::Usage("!kind <kind>, e.g. !kind repair");
            }
            Action::Kind(args.to_owned())
        }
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
        "group" => Action::Group(optional(args)),
        "device" => Action::Device(optional(args)),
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

/// Leading `12` or `#12` → the item's number and the rest.
fn split_id(args: &str) -> (Option<ItemId>, &str) {
    let (first, rest) = match args.split_once(char::is_whitespace) {
        Some((f, r)) => (f, r.trim()),
        None => (args, ""),
    };
    match first.trim_start_matches('#').parse::<ItemId>() {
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
                || localpart(id).to_lowercase() == t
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
        let q = parse_quick("Water under the sink #kitchen #damage !high", &house()).unwrap();
        assert_eq!(q.title, "Water under the sink");
        assert_eq!(q.place.as_deref(), Some("kitchen"));
        assert_eq!(q.kind.as_deref(), Some("damage"));
        assert_eq!(q.priority, Some(Priority::High));

        // a German label is a kind too; "#roof_terrace" is words
        let q = parse_quick(
            "#roof_terrace Leaves in the gutter #Wartung !urgent",
            &house(),
        )
        .unwrap();
        assert_eq!(q.title, "Leaves in the gutter");
        assert_eq!(q.place.as_deref(), Some("roof terrace"));
        assert_eq!(q.kind.as_deref(), Some("maintenance"));

        // and so is a Ukrainian one
        let q = parse_quick("Котел шумить #обслуговування", &house()).unwrap();
        assert_eq!(q.title, "Котел шумить");
        assert_eq!(q.kind.as_deref(), Some("maintenance"));

        // "#3" and exclamation marks in prose stay in the title.
        let q = parse_quick("Buy #3 batteries now!", &house()).unwrap();
        assert_eq!(q.title, "Buy #3 batteries now!");
        assert!(parse_quick("#kitchen !high", &house()).is_none());
    }

    #[test]
    fn place_tags_find_the_building_or_stay_words() {
        let places = crate::places::tests::places();
        let locations = house().locations;
        let find = |w: &str| place_from_words(w, Some(&places), &locations);
        assert_eq!(find("1.01"), Ok(Place::model("1-k", None)));
        assert_eq!(find("hall"), Ok(Place::model("0-h", None)));
        assert_eq!(
            find("kitchen"),
            Err(vec![
                "Kitchen · Ground floor".to_owned(),
                "1.01 Kitchen · First floor".to_owned()
            ])
        );
        assert_eq!(find("roof terrace"), Ok(Place::text("Roof terrace")));
        // without a model: the configured spelling, else words
        assert_eq!(
            place_from_words("cellar", None, &locations),
            Ok(Place::text("Cellar"))
        );
        assert_eq!(
            place_from_words("kitchen", None, &locations),
            Ok(Place::text("Kitchen"))
        );
    }

    #[test]
    fn commands_with_and_without_item_numbers() {
        assert_eq!(
            parse_command("!task Fix the tap"),
            Some(Command::Create("Fix the tap".into()))
        );
        assert_eq!(
            parse_command("!done 12"),
            Some(Command::Act {
                id: Some(12),
                action: Action::Done
            })
        );
        assert_eq!(
            parse_command("!loc none"),
            Some(Command::Act {
                id: None,
                action: Action::Place(None)
            })
        );
        assert_eq!(
            parse_command("!device #4 3"),
            Some(Command::Act {
                id: Some(4),
                action: Action::Device(Some("3".into()))
            })
        );
        assert_eq!(parse_command("!devices"), Some(Command::Devices));
        assert_eq!(parse_command("!web logout"), Some(Command::Web));
        assert!(matches!(
            parse_command("!prio whenever"),
            Some(Command::Usage(_))
        ));
        // Not ours: left to other bots.
        assert_eq!(parse_command("!garbage week"), None);
        assert_eq!(parse_command("hello"), None);
    }

    /// What each command and alias is read as, with every kind of argument (the golden file
    /// testdata/commands.golden).
    #[test]
    fn every_command_and_alias_is_read_the_same() {
        let names = [
            "task",
            "t",
            "add",
            "new",
            "report",
            "tasks",
            "todo",
            "list",
            "mine",
            "devices",
            "plans",
            "maintenance",
            "web",
            "login",
            "site",
            "help",
            "house",
            "houseops",
            "show",
            "info",
            "done",
            "fixed",
            "finish",
            "claim",
            "take",
            "unclaim",
            "release",
            "close",
            "drop",
            "cancel",
            "wontfix",
            "reopen",
            "open",
            "prio",
            "priority",
            "loc",
            "location",
            "where",
            "place",
            "kind",
            "cat",
            "category",
            "due",
            "assign",
            "give",
            "group",
            "team",
            "device",
            "desc",
            "describe",
            "details",
            "note",
            "rename",
            "title",
        ];
        let mut corpus: Vec<String> = Vec::new();
        for name in names {
            for args in ["", " 12", " #12 extra words", " none", " x"] {
                corpus.push(format!("!{name}{args}"));
            }
        }
        corpus.extend(
            [
                "!TASK Fix it",
                "  !tasks   mine  ",
                "hello",
                "task x",
                "> <@a:x> hi\n\n!done 3",
            ]
            .map(str::to_owned),
        );
        let got: String = corpus
            .iter()
            .map(|body| format!("{body:?} => {:?}\n", parse_command(body)))
            .collect();
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/testdata/commands.golden");
        if std::env::var_os("UPDATE_GOLDEN").is_some() {
            std::fs::write(path, &got).unwrap();
        }
        assert_eq!(got, std::fs::read_to_string(path).unwrap());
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
