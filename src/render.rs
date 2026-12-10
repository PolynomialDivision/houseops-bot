//! Matrix messages: item cards, lists, the check-in and the summary. Short lines for phones;
//! names instead of pills wherever a mention would notify for no reason. A private room is
//! named neutrally here (its number and "Private room"): the house room is shared.

use std::collections::BTreeMap;

use chrono::{DateTime, NaiveDate, Utc};
use mxbot_common::format::html_escape;

use crate::{
    config::HouseConfig,
    domain::{Device, DeviceId, DeviceState, Item, ItemId, Place, Plan, Priority, Status},
    people::People,
    places::Places,
};

/// Plain body and HTML of one message.
pub type Message = (String, String);

/// Lines in a `!tasks` list before it points to the website.
const LIST_LIMIT: usize = 15;
const DESCRIPTION_PREVIEW: usize = 100;

/// An item is mentioned in a check-in at most this often.
pub const REMIND_EVERY_DAYS: i64 = 3;

/// Who and what the texts name: people (the directory, else the house room), devices.
#[derive(Clone, Default)]
pub struct Names {
    pub people: People,
    /// Display names seen in the house room.
    pub members: BTreeMap<String, String>,
    pub devices: BTreeMap<DeviceId, String>,
}

impl Names {
    pub fn person(&self, user: &str) -> String {
        self.people.name_of(user, &self.members)
    }

    pub fn device(&self, id: DeviceId) -> String {
        self.devices
            .get(&id)
            .cloned()
            .unwrap_or_else(|| format!("device {id}"))
    }

    /// Matrix ID → name, for the pills of a message (`format::Text::names`).
    pub fn pills(
        &self,
        users: impl IntoIterator<Item = String>,
    ) -> std::collections::HashMap<String, String> {
        users
            .into_iter()
            .map(|u| {
                let name = self.person(&u);
                (u, name)
            })
            .collect()
    }
}

/// What a text needs besides the item.
pub struct Ctx<'a> {
    pub house: &'a HouseConfig,
    pub places: Option<&'a Places>,
    pub names: &'a Names,
    pub public_url: Option<&'a str>,
    pub today: NaiveDate,
}

fn truncate(s: &str, max: usize) -> String {
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() <= max {
        return s;
    }
    let cut: String = s.chars().take(max - 1).collect();
    format!("{}…", cut.trim_end())
}

pub fn short_date(d: NaiveDate) -> String {
    d.format("%a %-d %b").to_string()
}

pub fn item_url(public_url: Option<&str>, id: ItemId) -> Option<String> {
    public_url.map(|u| format!("{}/#/item/{id}", u.trim_end_matches('/')))
}

/// Where something is, in words: its place in the building (neutral for a private room unless
/// `reveal`; "place unknown" for one the model no longer has), else the words it was given.
pub fn place_label(place: &Place, places: Option<&Places>, reveal: bool) -> Option<String> {
    match &place.place {
        Some(id) => Some(
            places
                .and_then(|p| p.label(id, reveal))
                .unwrap_or_else(|| "place unknown".to_owned()),
        ),
        None => place.place_text.clone(),
    }
}

/// The kind's emoji and label, or the key of one no longer configured.
pub fn kind_label(house: &HouseConfig, key: &str) -> String {
    match house.kind(key) {
        Some(k) => format!("{} {}", k.emoji, k.label),
        None => format!("🏷️ {key}"),
    }
}

/// "🔥 Urgent · 🔧 Repair · 📍 1.01 Kitchen · 📅 Fri 2 Oct": only what is set.
fn meta_parts(item: &Item, ctx: &Ctx) -> Vec<String> {
    let mut parts = Vec::new();
    if item.priority != Priority::Normal {
        parts.push(format!(
            "{} {}",
            item.priority.emoji(),
            item.priority.label()
        ));
    }
    parts.push(kind_label(ctx.house, &item.kind));
    if let Some(place) = place_label(&item.place, ctx.places, false) {
        parts.push(format!("📍 {place}"));
    }
    if let (Some(due), true) = (item.due, item.is_open()) {
        if due < ctx.today {
            parts.push(format!("⚠️ overdue since {}", short_date(due)));
        } else if due == ctx.today {
            parts.push("📅 due today".to_owned());
        } else {
            parts.push(format!("📅 {}", short_date(due)));
        }
    }
    parts
}

fn plural(n: u32, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// Who has it: a person, else a working group, else nobody yet.
fn who_line(item: &Item, names: &Names) -> String {
    match (&item.assignee, &item.group) {
        (Some(u), _) => format!("👤 {}", names.person(u)),
        (None, Some(g)) => format!("👥 {g}"),
        (None, None) => "🙋 Up for grabs".to_owned(),
    }
}

/// The item's card: the thread root in the house room, edited in place on every change.
pub fn card(item: &Item, ctx: &Ctx) -> Message {
    let mut plain = Vec::new();
    let mut html = Vec::new();
    let mut line = |p: String, h: String| {
        plain.push(p);
        html.push(h);
    };
    line(
        format!("{} #{} {}", item.status.emoji(), item.id, item.title),
        format!(
            "{} <strong>#{} {}</strong>",
            item.status.emoji(),
            item.id,
            html_escape(&item.title)
        ),
    );

    if !item.is_open() {
        let by = item.closed_by.as_deref().map(|u| ctx.names.person(u));
        let when = item.closed_at.map(|t| short_date(t.date_naive()));
        let text = match (item.status, by, when) {
            (Status::Done, Some(by), Some(when)) => format!("🙌 Done by {by} · {when}"),
            (Status::Closed, Some(by), Some(when)) => format!("⚪ Closed by {by} · {when}"),
            (status, ..) => status.label().to_owned(),
        };
        line(text.clone(), format!("<em>{}</em>", html_escape(&text)));
        return (plain.join("\n"), html.join("<br>"));
    }

    let meta = meta_parts(item, ctx).join(" · ");
    line(meta.clone(), html_escape(&meta));
    if let Some(device) = item.device_id {
        let text = format!("⚙️ {}", ctx.names.device(device));
        line(text.clone(), html_escape(&text));
    }
    let text = format!(
        "{} · ✍️ by {}",
        who_line(item, ctx.names),
        ctx.names.person(&item.reporter)
    );
    line(text.clone(), html_escape(&text));
    if !item.description.is_empty() {
        let text = format!("📝 {}", truncate(&item.description, DESCRIPTION_PREVIEW));
        line(text.clone(), html_escape(&text));
    }
    let mut counts = Vec::new();
    if item.photos > 0 {
        counts.push(format!("📎 {}", plural(item.photos, "photo", "photos")));
    }
    if item.comments > 0 {
        counts.push(format!(
            "💬 {}",
            plural(item.comments, "comment", "comments")
        ));
    }
    if !counts.is_empty() {
        let text = counts.join(" · ");
        line(text.clone(), html_escape(&text));
    }

    let hint = if item.assignee.is_some() {
        "✅ done · 💬 details in thread"
    } else {
        "✋ take it · ✅ done · 💬 details in thread"
    };
    match item_url(ctx.public_url, item.id) {
        Some(url) => line(
            format!("{hint} · {url}"),
            format!(
                "<sub>{hint} · <a href=\"{}\">open</a></sub>",
                html_escape(&url)
            ),
        ),
        None => line(hint.to_owned(), format!("<sub>{hint}</sub>")),
    }
    (plain.join("\n"), html.join("<br>"))
}

/// The card of an item an admin deleted: nothing of what it said is left.
pub fn deleted_card(id: ItemId, by: &str, names: &Names) -> Message {
    let text = format!("🗑️ #{id} was removed by {}", names.person(by));
    (text.clone(), format!("<em>{}</em>", html_escape(&text)))
}

fn list_line(item: &Item, ctx: &Ctx) -> String {
    let mut line = String::new();
    let marker = if item.is_open() {
        item.priority.emoji()
    } else {
        item.status.emoji()
    };
    if !marker.is_empty() {
        line.push_str(marker);
        line.push(' ');
    }
    line.push_str(&format!("#{} {}", item.id, truncate(&item.title, 60)));
    if let Some(k) = ctx.house.kind(&item.kind) {
        line.push_str(&format!(" {}", k.emoji));
    }
    if let Some(place) = place_label(&item.place, ctx.places, false) {
        line.push_str(&format!(" · {place}"));
    }
    match (&item.assignee, &item.group) {
        (Some(u), _) => line.push_str(&format!(" · {}", ctx.names.person(u))),
        (None, Some(g)) if item.is_open() => line.push_str(&format!(" · 👥 {g}")),
        (None, None) if item.is_open() => line.push_str(" · up for grabs"),
        _ => {}
    }
    line
}

/// Which list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListFilter {
    Open,
    Mine,
    Done,
}

/// A list of `items` (already filtered and in order) under its title.
pub fn list(items: &[Item], filter: ListFilter, ctx: &Ctx) -> Message {
    let title = match filter {
        ListFilter::Open => "📋 Open",
        ListFilter::Mine => "📋 Yours",
        ListFilter::Done => "✅ Recently done",
    };
    if items.is_empty() {
        let text = match filter {
            ListFilter::Open => "📋 Nothing open. The house is in order! 🎉".to_owned(),
            ListFilter::Mine => "📋 You have nothing open.".to_owned(),
            ListFilter::Done => format!("{title}: none yet."),
        };
        return (text.clone(), html_escape(&text));
    }
    let mut lines = vec![format!("{title} ({})", items.len())];
    lines.extend(items.iter().take(LIST_LIMIT).map(|t| list_line(t, ctx)));
    let hidden = items.len().saturating_sub(LIST_LIMIT);
    let more = match (hidden, ctx.public_url) {
        (0, _) => None,
        (n, Some(url)) => Some((
            format!("… and {n} more: {url}"),
            format!(
                "… and {n} more: <a href=\"{}\">open the list</a>",
                html_escape(url)
            ),
        )),
        (n, None) => Some((format!("… and {n} more"), format!("… and {n} more"))),
    };
    let (mut plain, mut html) = titled(&lines);
    if let Some((p, h)) = more {
        plain.push('\n');
        plain.push_str(&p);
        html.push_str("<br>");
        html.push_str(&h);
    }
    (plain, html)
}

/// The first line bold, the rest as it is.
fn titled(lines: &[String]) -> Message {
    let plain = lines.join("\n");
    let html = format!(
        "<strong>{}</strong><br>{}",
        html_escape(&lines[0]),
        lines[1..]
            .iter()
            .map(|l| html_escape(l))
            .collect::<Vec<_>>()
            .join("<br>")
    );
    (plain, html)
}

pub fn device_state_emoji(state: DeviceState) -> &'static str {
    match state {
        DeviceState::Ok => "🟢",
        DeviceState::Faulty => "🟠",
        DeviceState::OutOfService => "🔴",
    }
}

/// `!devices`: the devices in service, with their state and place.
pub fn devices(devices: &[Device], ctx: &Ctx) -> Message {
    if devices.is_empty() {
        let text = "⚙️ No devices recorded yet.".to_owned();
        return (text.clone(), html_escape(&text));
    }
    let mut lines = vec![format!("⚙️ Devices ({})", devices.len())];
    for d in devices.iter().take(LIST_LIMIT * 2) {
        let mut line = format!("{} {} · {}", device_state_emoji(d.state), d.id, d.name);
        if d.state != DeviceState::Ok {
            line.push_str(&format!(" · {}", d.state.label()));
        }
        if let Some(place) = place_label(&d.place, ctx.places, false) {
            line.push_str(&format!(" · {place}"));
        }
        lines.push(line);
    }
    lines.push("💡 !device <number> on an item links it".to_owned());
    titled(&lines)
}

/// `!plans`: recurring maintenance, next due first.
pub fn plans(plans: &[Plan], ctx: &Ctx) -> Message {
    if plans.is_empty() {
        let text = "🛠️ No maintenance plans yet.".to_owned();
        return (text.clone(), html_escape(&text));
    }
    let mut lines = vec![format!("🛠️ Maintenance ({})", plans.len())];
    for p in plans.iter().take(LIST_LIMIT * 2) {
        let mut line = format!(
            "• {} · every {} · next {}",
            p.title,
            plural(p.interval_days, "day", "days"),
            short_date(p.next_due)
        );
        if let Some(d) = p.device_id {
            line.push_str(&format!(" · ⚙️ {}", ctx.names.device(d)));
        }
        if let Some(id) = p.open_item {
            line.push_str(&format!(" · open as #{id}"));
        }
        lines.push(line);
    }
    titled(&lines)
}

pub fn help(public_url: Option<&str>) -> Message {
    let mut lines = vec![
        "🏠 House work",
        "➕ !task <what>: report damage, a fault, a job",
        "🏷️ Tag it: #kitchen #damage !urgent",
        "📋 !tasks · !mine · !tasks done",
        "⚙️ !devices · 🛠️ !plans",
        "",
        "👆 On a card:",
        "✋ take it · ✅ done",
        "💬 Reply in its thread to comment or add photos.",
        "",
        "🧵 In a thread, or with a number (!done 12):",
        "✅ !done · 🙋 !claim · 👋 !unclaim",
        "⚪ !close · 🔄 !reopen",
        "🔥 !prio high · 📍 !loc kitchen",
        "🏷️ !kind repair · 📅 !due fri",
        "👤 !assign @name · 👥 !group <group>",
        "⚙️ !device <number> · 📝 !desc <text>",
        "✏️ !rename <title>",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect::<Vec<_>>();
    if public_url.is_some() {
        lines.push(String::new());
        lines.push("🌐 !web: the house on the web".to_owned());
    }
    titled(&lines)
}

// ── Reminders ─────────────────────────────────────────────────────────────────

/// What the daily check-in is about. Empty when nothing needs attention.
#[derive(Debug, Default, PartialEq)]
pub struct Digest {
    pub overdue: Vec<ItemId>,
    pub urgent_unclaimed: Vec<ItemId>,
    pub stuck: Vec<ItemId>,
    /// Maintenance that is due and nobody took.
    pub maintenance: Vec<ItemId>,
}

impl Digest {
    pub fn is_empty(&self) -> bool {
        self.ids().is_empty()
    }

    pub fn ids(&self) -> Vec<ItemId> {
        let mut ids: Vec<ItemId> = self
            .overdue
            .iter()
            .chain(&self.urgent_unclaimed)
            .chain(&self.stuck)
            .chain(&self.maintenance)
            .copied()
            .collect();
        ids.sort_unstable();
        ids.dedup();
        ids
    }
}

/// What needs attention among the open `items` on `today`: each item in one section, and none
/// mentioned in the last [`REMIND_EVERY_DAYS`].
pub fn digest(items: &[Item], today: NaiveDate, stale_days: u32) -> Digest {
    let mut d = Digest::default();
    let recently_reminded = |t: &Item| {
        t.last_reminded
            .is_some_and(|r| (today - r).num_days() < REMIND_EVERY_DAYS)
    };
    for t in items
        .iter()
        .filter(|t| t.is_open() && !recently_reminded(t))
    {
        let untaken = t.assignee.is_none();
        if t.due.is_some_and(|due| due < today) {
            d.overdue.push(t.id);
        } else if t.priority == Priority::Urgent && untaken {
            d.urgent_unclaimed.push(t.id);
        } else if t.plan_id.is_some() && untaken && t.due.is_some_and(|due| due <= today) {
            d.maintenance.push(t.id);
        } else if t.status == Status::InProgress
            && (today - t.updated_at.date_naive()).num_days() >= i64::from(stale_days)
        {
            d.stuck.push(t.id);
        }
    }
    d
}

/// The daily check-in. Those who have the overdue and stuck items are mentioned; the text has
/// raw Matrix IDs, made pills by `outgoing::digest`.
pub fn digest_message(d: &Digest, items: &[Item], ctx: &Ctx) -> String {
    let by_id = |id: &ItemId| items.iter().find(|t| t.id == *id);
    let who = |t: &Item| match (&t.assignee, &t.group) {
        (Some(u), _) => u.clone(),
        (None, Some(g)) => format!("👥 {g}"),
        (None, None) => "nobody yet".to_owned(),
    };
    let place = |t: &Item| {
        place_label(&t.place, ctx.places, false)
            .map(|l| format!(" · {l}"))
            .unwrap_or_default()
    };
    let mut lines = vec!["🏠 **House check-in**".to_owned()];
    if !d.overdue.is_empty() {
        lines.push("⚠️ **Overdue**".to_owned());
        for t in d.overdue.iter().filter_map(by_id) {
            let due = t.due.map(short_date).unwrap_or_default();
            lines.push(format!(
                "• #{} {} · was due {due} · {}",
                t.id,
                t.title,
                who(t)
            ));
        }
    }
    if !d.urgent_unclaimed.is_empty() {
        lines.push("🔥 **Urgent, nobody on it yet**".to_owned());
        for t in d.urgent_unclaimed.iter().filter_map(by_id) {
            lines.push(format!("• #{} {}{}", t.id, t.title, place(t)));
        }
    }
    if !d.maintenance.is_empty() {
        lines.push("🛠️ **Maintenance due**".to_owned());
        for t in d.maintenance.iter().filter_map(by_id) {
            lines.push(format!("• #{} {}{} · {}", t.id, t.title, place(t), who(t)));
        }
    }
    if !d.stuck.is_empty() {
        lines.push("💤 **No news for a while**".to_owned());
        for t in d.stuck.iter().filter_map(by_id) {
            let days = (ctx.today - t.updated_at.date_naive()).num_days();
            lines.push(format!(
                "• #{} {} · {} · {days} days",
                t.id,
                t.title,
                who(t)
            ));
        }
    }
    lines.push("👉 Reply !done <number> or update it on the web.".to_owned());
    lines.join("\n")
}

/// The weekly summary: what got done since `since` (with thanks), what is left. `None` in a
/// completely quiet week.
pub fn weekly_message(
    open: &[Item],
    done: &[Item],
    since: DateTime<Utc>,
    names: &Names,
) -> Option<String> {
    let done: Vec<&Item> = done
        .iter()
        .filter(|t| t.status == Status::Done && t.closed_at.is_some_and(|c| c >= since))
        .collect();
    let urgent = open
        .iter()
        .filter(|t| t.priority == Priority::Urgent)
        .count();
    if done.is_empty() && open.is_empty() {
        return None;
    }
    let mut lines = Vec::new();
    if done.is_empty() {
        lines.push("🏠 **This week** · nothing finished yet 🌱".to_owned());
    } else {
        let mut by_person: BTreeMap<String, usize> = BTreeMap::new();
        for t in &done {
            if let Some(u) = &t.closed_by {
                *by_person.entry(names.person(u)).or_default() += 1;
            }
        }
        let mut thanks: Vec<(String, usize)> = by_person.into_iter().collect();
        thanks.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        let thanks = thanks
            .iter()
            .map(|(name, n)| {
                if *n > 1 {
                    format!("{name} ({n})")
                } else {
                    name.clone()
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        lines.push(format!(
            "🏠 **This week** · {} done",
            plural(done.len() as u32, "thing", "things")
        ));
        lines.push(format!("🙌 Thanks {thanks}!"));
        let maintained = done.iter().filter(|t| t.plan_id.is_some()).count();
        if maintained > 0 {
            lines.push(format!("🛠️ {maintained} of it maintenance"));
        }
    }
    let mut left = vec![format!("{} open", open.len())];
    if urgent > 0 {
        left.push(format!("🔥 {urgent} urgent"));
    }
    lines.push(format!("📋 {}", left.join(" · ")));
    Some(lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn house() -> HouseConfig {
        toml::from_str("room_id = \"!r:x\"").unwrap()
    }

    fn at(day: u32) -> DateTime<Utc> {
        format!("2026-09-{day:02}T10:00:00Z").parse().unwrap()
    }

    fn names() -> Names {
        Names {
            members: BTreeMap::from([
                ("@alice:x".to_owned(), "Alice".to_owned()),
                ("@bob:x".to_owned(), "Bob".to_owned()),
            ]),
            devices: BTreeMap::from([(4, "Boiler".to_owned())]),
            ..Default::default()
        }
    }

    fn item(id: ItemId, title: &str) -> Item {
        Item {
            id,
            kind: "repair".into(),
            title: title.into(),
            description: String::new(),
            status: Status::Open,
            priority: Priority::Normal,
            due: None,
            place: Place::default(),
            device_id: None,
            plan_id: None,
            reporter: "@bob:x".into(),
            assignee: None,
            group: None,
            created_at: at(20),
            updated_at: at(20),
            closed_at: None,
            closed_by: None,
            card: None,
            last_reminded: None,
            photos: 0,
            comments: 0,
        }
    }

    #[test]
    fn an_open_card_shows_what_matters_and_how_to_act() {
        let places = crate::places::tests::places();
        let (house, names) = (house(), names());
        let ctx = Ctx {
            house: &house,
            places: Some(&places),
            names: &names,
            public_url: Some("https://h.example"),
            today: NaiveDate::from_ymd_opt(2026, 9, 27).unwrap(),
        };
        let mut t = item(12, "Fix the kitchen tap");
        t.priority = Priority::Urgent;
        t.place = Place::model("1-k", None);
        t.due = NaiveDate::from_ymd_opt(2026, 10, 2);
        t.device_id = Some(4);
        t.photos = 1;
        t.comments = 2;
        let (plain, html) = card(&t, &ctx);
        assert_eq!(
            plain,
            "🟠 #12 Fix the kitchen tap\n\
             🔥 Urgent · 🔧 Repair · 📍 1.01 Kitchen · First floor · 📅 Fri 2 Oct\n\
             ⚙️ Boiler\n\
             🙋 Up for grabs · ✍️ by Bob\n\
             📎 1 photo · 💬 2 comments\n\
             ✋ take it · ✅ done · 💬 details in thread · https://h.example/#/item/12"
        );
        assert!(html.contains("<strong>#12 Fix the kitchen tap</strong>"));

        // a private room stays neutral, a place the model lost says so, a group has it
        t.place = Place::model("1-b", None);
        t.group = Some("caretakers".into());
        let (plain, _) = card(&t, &ctx);
        assert!(
            plain.contains("📍 1.02 Private room · First floor"),
            "{plain}"
        );
        assert!(plain.contains("👥 caretakers · ✍️ by Bob"), "{plain}");
        t.place = Place::model("9-x", None);
        assert!(card(&t, &ctx).0.contains("📍 place unknown"));
    }

    #[test]
    fn a_closed_card_collapses_to_who_and_when() {
        let (house, names) = (house(), names());
        let ctx = Ctx {
            house: &house,
            places: None,
            names: &names,
            public_url: None,
            today: NaiveDate::from_ymd_opt(2026, 9, 27).unwrap(),
        };
        let mut t = item(3, "Buy bulbs");
        t.status = Status::Done;
        t.closed_by = Some("@alice:x".into());
        t.closed_at = Some(at(26));
        assert_eq!(
            card(&t, &ctx).0,
            "✅ #3 Buy bulbs\n🙌 Done by Alice · Sat 26 Sep"
        );
        assert_eq!(
            deleted_card(3, "@alice:x", &names).0,
            "🗑️ #3 was removed by Alice"
        );
    }

    #[test]
    fn the_check_in_names_each_item_once() {
        let today = NaiveDate::from_ymd_opt(2026, 9, 27).unwrap();
        let mut overdue = item(1, "Leak");
        overdue.due = NaiveDate::from_ymd_opt(2026, 9, 25);
        overdue.priority = Priority::Urgent;
        let mut urgent = item(2, "Window");
        urgent.priority = Priority::Urgent;
        let mut service = item(3, "Boiler service");
        service.plan_id = Some(1);
        service.due = Some(today);
        let mut stuck = item(4, "Paint");
        stuck.status = Status::InProgress;
        stuck.assignee = Some("@alice:x".into());
        let mut reminded = item(5, "Urgent too");
        reminded.priority = Priority::Urgent;
        reminded.last_reminded = Some(today - chrono::Duration::days(1));
        let items = vec![overdue, urgent, service, stuck, reminded];
        let d = digest(&items, today, 7);
        assert_eq!(
            d,
            Digest {
                overdue: vec![1],
                urgent_unclaimed: vec![2],
                stuck: vec![4],
                maintenance: vec![3],
            }
        );
        let (house, names) = (house(), names());
        let ctx = Ctx {
            house: &house,
            places: None,
            names: &names,
            public_url: None,
            today,
        };
        let text = digest_message(&d, &items, &ctx);
        assert!(
            text.contains("🛠️ **Maintenance due**\n• #3 Boiler service · nobody yet"),
            "{text}"
        );
        assert!(text.contains("• #4 Paint · @alice:x · 7 days"), "{text}");
        assert!(digest(&[], today, 7).is_empty());
    }

    #[test]
    fn the_summary_thanks_by_name_and_stays_quiet_in_a_quiet_week() {
        let names = names();
        let mut a = item(1, "Tap");
        a.status = Status::Done;
        a.closed_by = Some("@alice:x".into());
        a.closed_at = Some(at(26));
        let mut b = a.clone();
        b.id = 2;
        b.plan_id = Some(1);
        let text = weekly_message(&[item(3, "Open")], &[a, b], at(20), &names).unwrap();
        assert_eq!(
            text,
            "🏠 **This week** · 2 things done\n🙌 Thanks Alice (2)!\n🛠️ 1 of it maintenance\n📋 1 open"
        );
        assert_eq!(weekly_message(&[], &[], at(20), &names), None);
    }
}
