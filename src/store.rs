//! The database: SQL over one connection (`mxbot_common::sqlite`), as plain functions the
//! house runs in its transactions (`House::write`). Matrix and the website read and write the
//! same rows; nothing is kept in memory besides a version counter the website polls.
//!
//! Times are RFC 3339 UTC text with whole seconds, days `YYYY-MM-DD`.

use std::collections::BTreeMap;

use anyhow::{Context, Result};
use chrono::{DateTime, Duration, NaiveDate, SecondsFormat, Utc};
use mxbot_common::sqlite::{
    rusqlite::{self, params, Connection, OptionalExtension, Row},
    Db, Migrations, Options,
};

use crate::domain::{
    clean, invalid, not_found, CardRef, Device, DeviceFields, DeviceId, DeviceState, Draft, Event,
    EventType, Item, ItemChange, ItemId, Mode, Photo, Place, Plan, PlanId, Priority,
    Responsibility, Scope, Status, Who,
};

/// Migrations in order. Never edit one that has shipped: add the next.
pub const MIGRATIONS: &Migrations = &[
    (1, include_str!("../migrations/001_initial.sql")),
    // the shared outbox's table (cards, direct messages)
    (2, mxbot_common::outbox::sqlite::SCHEMA),
];

/// The database at `path`, migrated.
pub async fn open(path: &std::path::Path) -> Result<Db> {
    Db::open(path, MIGRATIONS, Options::default()).await
}

/// A migrated database in memory (tests, the preview).
pub fn memory() -> Db {
    Db::from_connection(
        mxbot_common::sqlite::memory_connection(MIGRATIONS).expect("the migrations apply"),
    )
}

pub fn ts(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Secs, true)
}

fn parse_ts(s: &str) -> rusqlite::Result<DateTime<Utc>> {
    s.parse::<DateTime<Utc>>().map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, e.into())
    })
}

fn opt_ts(s: Option<String>) -> rusqlite::Result<Option<DateTime<Utc>>> {
    s.as_deref().map(parse_ts).transpose()
}

fn opt_day(s: Option<String>) -> Option<NaiveDate> {
    s.and_then(|d| NaiveDate::parse_from_str(&d, "%Y-%m-%d").ok())
}

fn point(x: Option<f64>, y: Option<f64>) -> Option<[f64; 2]> {
    Some([x?, y?])
}

fn place_of(row: &Row, at: usize) -> rusqlite::Result<Place> {
    Ok(Place {
        place: row.get(at)?,
        point: point(row.get(at + 1)?, row.get(at + 2)?),
        place_text: row.get(at + 3)?,
    })
}

// ── Items ───────────────────────────────────────────────────────────────────

const ITEM: &str = "SELECT i.id, i.kind, i.title, i.description, i.status, i.priority, i.due,
        i.place, i.point_x, i.point_y, i.place_text, i.device_id, i.plan_id, i.reporter,
        i.assignee, i.group_name, i.created_at, i.updated_at, i.closed_at, i.closed_by,
        i.card_room, i.card_event, i.last_reminded,
        (SELECT COUNT(*) FROM photos p WHERE p.item_id = i.id),
        (SELECT COUNT(*) FROM events e WHERE e.item_id = i.id AND e.type = 'comment')
    FROM items i";

fn item_row(r: &Row) -> rusqlite::Result<Item> {
    let status: String = r.get(4)?;
    let priority: String = r.get(5)?;
    let card = match (
        r.get::<_, Option<String>>(20)?,
        r.get::<_, Option<String>>(21)?,
    ) {
        (Some(room_id), Some(event_id)) => Some(CardRef { room_id, event_id }),
        _ => None,
    };
    Ok(Item {
        id: r.get(0)?,
        kind: r.get(1)?,
        title: r.get(2)?,
        description: r.get(3)?,
        status: Status::from_key(&status).unwrap_or(Status::Open),
        priority: Priority::from_key(&priority).unwrap_or(Priority::Normal),
        due: opt_day(r.get(6)?),
        place: place_of(r, 7)?,
        device_id: r.get(11)?,
        plan_id: r.get(12)?,
        reporter: r.get(13)?,
        assignee: r.get(14)?,
        group: r.get(15)?,
        created_at: parse_ts(&r.get::<_, String>(16)?)?,
        updated_at: parse_ts(&r.get::<_, String>(17)?)?,
        closed_at: opt_ts(r.get(18)?)?,
        closed_by: r.get(19)?,
        card,
        last_reminded: opt_day(r.get(22)?),
        photos: r.get(23)?,
        comments: r.get(24)?,
    })
}

/// An item that is not deleted.
pub fn item(c: &Connection, id: ItemId) -> Result<Option<Item>> {
    Ok(c.query_row(
        &format!("{ITEM} WHERE i.id = ?1 AND i.deleted_at IS NULL"),
        [id],
        item_row,
    )
    .optional()?)
}

/// Which items a list shows.
#[derive(Debug, Clone, Default)]
pub struct ItemFilter {
    /// `None`: open ones; `Some(true)`: closed ones (done or closed) too; `Some(false)` closed
    /// ones only.
    pub open: Option<bool>,
    /// On this place: a floor (with its rooms) or a room.
    pub place: Option<String>,
    pub device: Option<DeviceId>,
    pub kind: Option<String>,
    pub assignee: Option<String>,
    /// Closed on or after this time (with `open: Some(false)`).
    pub closed_since: Option<DateTime<Utc>>,
    pub limit: Option<u32>,
}

/// Items as `filter` says, most urgent first (closed ones: last closed first).
pub fn items(c: &Connection, filter: &ItemFilter) -> Result<Vec<Item>> {
    let mut sql = format!("{ITEM} WHERE i.deleted_at IS NULL");
    let mut args: Vec<rusqlite::types::Value> = Vec::new();
    match filter.open {
        None => sql.push_str(" AND i.status IN ('open', 'in_progress')"),
        Some(true) => {}
        Some(false) => sql.push_str(" AND i.status IN ('done', 'closed')"),
    }
    if let Some(place) = &filter.place {
        sql.push_str(" AND (i.place = ? OR i.place LIKE ? ESCAPE '\\')");
        args.push(place.clone().into());
        let escaped = place
            .replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_");
        // a floor's rooms are `<floor>-…`; a room has no places inside
        args.push(if place.contains('-') {
            place.clone().into()
        } else {
            format!("{escaped}-%").into()
        });
    }
    if let Some(device) = filter.device {
        sql.push_str(" AND i.device_id = ?");
        args.push(device.into());
    }
    if let Some(kind) = &filter.kind {
        sql.push_str(" AND i.kind = ?");
        args.push(kind.clone().into());
    }
    if let Some(assignee) = &filter.assignee {
        sql.push_str(" AND i.assignee = ?");
        args.push(assignee.clone().into());
    }
    if let Some(since) = filter.closed_since {
        sql.push_str(" AND i.closed_at >= ?");
        args.push(ts(since).into());
    }
    if filter.open == Some(false) {
        sql.push_str(" ORDER BY i.closed_at DESC, i.id DESC");
    } else {
        sql.push_str(
            " ORDER BY (i.status IN ('done', 'closed')),
                CASE i.priority WHEN 'urgent' THEN 0 WHEN 'high' THEN 1 WHEN 'normal' THEN 2 ELSE 3 END,
                (i.due IS NULL), i.due, i.id",
        );
    }
    if let Some(limit) = filter.limit {
        sql.push_str(&format!(" LIMIT {limit}"));
    }
    let mut stmt = c.prepare(&sql)?;
    let rows = stmt.query_map(rusqlite::params_from_iter(args), item_row)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// What an event about `item` records of where it happened.
fn item_event(
    c: &Connection,
    item: &Item,
    at: DateTime<Utc>,
    actor: &str,
    kind: EventType,
    value: Option<&str>,
    text: Option<&str>,
) -> Result<Event> {
    insert_event(
        c,
        NewEvent {
            at,
            actor,
            kind,
            item_id: Some(item.id),
            device_id: item.device_id,
            plan_id: item.plan_id,
            place: item.place.place.as_deref(),
            value,
            text,
        },
    )
}

pub struct NewEvent<'a> {
    pub at: DateTime<Utc>,
    pub actor: &'a str,
    pub kind: EventType,
    pub item_id: Option<ItemId>,
    pub device_id: Option<DeviceId>,
    pub plan_id: Option<PlanId>,
    pub place: Option<&'a str>,
    pub value: Option<&'a str>,
    pub text: Option<&'a str>,
}

pub fn insert_event(c: &Connection, e: NewEvent) -> Result<Event> {
    c.execute(
        "INSERT INTO events (at, actor, type, item_id, device_id, plan_id, place, value, text)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            ts(e.at),
            e.actor,
            e.kind.key(),
            e.item_id,
            e.device_id,
            e.plan_id,
            e.place,
            e.value,
            e.text
        ],
    )?;
    Ok(Event {
        id: c.last_insert_rowid(),
        at: e.at,
        actor: e.actor.to_owned(),
        kind: e.kind,
        item_id: e.item_id,
        device_id: e.device_id,
        plan_id: e.plan_id,
        place: e.place.map(str::to_owned),
        value: e.value.map(str::to_owned),
        text: e.text.map(str::to_owned),
    })
}

/// A new item from `draft` (its kind already checked), reported by `reporter`.
pub fn create_item(
    c: &Connection,
    draft: &Draft,
    kind: &str,
    reporter: &str,
    plan: Option<PlanId>,
    now: DateTime<Utc>,
) -> Result<Item> {
    let title = clean(&draft.title);
    if title.is_empty() {
        return Err(invalid("item_title", "an item needs a title"));
    }
    let place = &draft.place;
    c.execute(
        "INSERT INTO items (kind, title, description, priority, due, place, point_x, point_y,
             place_text, device_id, plan_id, reporter, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?13)",
        params![
            kind,
            title,
            draft.description.trim(),
            draft.priority.unwrap_or(Priority::Normal).key(),
            draft.due.map(|d| d.to_string()),
            place.place,
            place.point.map(|p| p[0]),
            place.point.map(|p| p[1]),
            place
                .place_text
                .as_deref()
                .map(clean)
                .filter(|t| !t.is_empty()),
            draft.device_id,
            plan,
            reporter,
            ts(now)
        ],
    )?;
    let id = c.last_insert_rowid();
    let item = item(c, id)?.context("the new item")?;
    item_event(
        c,
        &item,
        now,
        reporter,
        EventType::Created,
        Some(kind),
        Some(&item.title),
    )?;
    Ok(item)
}

/// Applies `change` to item `id` by `actor`: the event it wrote, `None` when nothing changed
/// (a repeated tap is harmless). `today` is the house's date (maintenance bookkeeping).
pub fn change_item(
    c: &Connection,
    id: ItemId,
    actor: &str,
    change: &ItemChange,
    now: DateTime<Utc>,
    today: NaiveDate,
) -> Result<Option<Event>> {
    let before =
        item(c, id)?.ok_or_else(|| not_found("no_item", format!("There is no item #{id}.")))?;
    let set = |sql: &str, value: rusqlite::types::Value| -> Result<()> {
        c.execute(
            &format!("UPDATE items SET {sql} = ?1, updated_at = ?2 WHERE id = ?3"),
            params![value, ts(now), id],
        )?;
        Ok(())
    };
    let text = |s: &str| rusqlite::types::Value::Text(s.to_owned());
    let opt =
        |s: Option<String>| s.map_or(rusqlite::types::Value::Null, rusqlite::types::Value::Text);
    let (kind, value, said): (EventType, Option<String>, Option<String>) = match change {
        ItemChange::Title(title) => {
            let title = clean(title);
            if title.is_empty() || title == before.title {
                return Ok(None);
            }
            set("title", text(&title))?;
            (EventType::Title, None, Some(title))
        }
        ItemChange::Description(d) => {
            let d = d.trim();
            if d == before.description {
                return Ok(None);
            }
            set("description", text(d))?;
            (EventType::Description, None, Some(d.to_owned()))
        }
        ItemChange::Kind(k) => {
            if *k == before.kind {
                return Ok(None);
            }
            set("kind", text(k))?;
            (EventType::Kind, Some(k.clone()), None)
        }
        ItemChange::Priority(p) => {
            if *p == before.priority {
                return Ok(None);
            }
            set("priority", text(p.key()))?;
            (EventType::Priority, Some(p.key().to_owned()), None)
        }
        ItemChange::Due(d) => {
            if *d == before.due {
                return Ok(None);
            }
            set("due", opt(d.map(|d| d.to_string())))?;
            (EventType::Due, d.map(|d| d.to_string()), None)
        }
        ItemChange::Place(place) => {
            if *place == before.place {
                return Ok(None);
            }
            c.execute(
                "UPDATE items SET place = ?1, point_x = ?2, point_y = ?3, place_text = ?4,
                     updated_at = ?5 WHERE id = ?6",
                params![
                    place.place,
                    place.point.map(|p| p[0]),
                    place.point.map(|p| p[1]),
                    place.place_text,
                    ts(now),
                    id
                ],
            )?;
            (
                EventType::Place,
                place.place.clone(),
                place.place_text.clone(),
            )
        }
        ItemChange::Device(d) => {
            if *d == before.device_id {
                return Ok(None);
            }
            c.execute(
                "UPDATE items SET device_id = ?1, updated_at = ?2 WHERE id = ?3",
                params![d, ts(now), id],
            )?;
            (EventType::Device, d.map(|d| d.to_string()), None)
        }
        ItemChange::Group(g) => {
            if *g == before.group {
                return Ok(None);
            }
            set("group_name", opt(g.clone()))?;
            (EventType::Group, g.clone(), None)
        }
        ItemChange::Assignee(a) => {
            if *a == before.assignee {
                return Ok(None);
            }
            // Taking an item starts it; giving it back reopens it.
            let status = match (a, before.status) {
                (Some(_), Status::Open) => Status::InProgress,
                (None, Status::InProgress) => Status::Open,
                (_, s) => s,
            };
            c.execute(
                "UPDATE items SET assignee = ?1, status = ?2, updated_at = ?3 WHERE id = ?4",
                params![a, status.key(), ts(now), id],
            )?;
            match a {
                Some(user) => (EventType::Assigned, Some(user.clone()), None),
                None => (EventType::Unassigned, before.assignee.clone(), None),
            }
        }
        ItemChange::Comment(t) => {
            let t = t.trim();
            if t.is_empty() {
                return Ok(None);
            }
            c.execute(
                "UPDATE items SET updated_at = ?1 WHERE id = ?2",
                params![ts(now), id],
            )?;
            (EventType::Comment, None, Some(t.to_owned()))
        }
        ItemChange::Status(s) => {
            if *s == before.status {
                return Ok(None);
            }
            let (closed_at, closed_by) = if s.is_open() {
                (None, None)
            } else {
                (Some(ts(now)), Some(actor.to_owned()))
            };
            c.execute(
                "UPDATE items SET status = ?1, closed_at = ?2, closed_by = ?3, updated_at = ?4
                 WHERE id = ?5",
                params![s.key(), closed_at, closed_by, ts(now), id],
            )
            .map_err(|e| match e {
                rusqlite::Error::SqliteFailure(f, _)
                    if f.code == rusqlite::ErrorCode::ConstraintViolation =>
                {
                    invalid("plan_busy", "Its maintenance plan has another open item.")
                }
                e => e.into(),
            })?;
            (EventType::Status, Some(s.key().to_owned()), None)
        }
    };
    let after = item(c, id)?.context("the changed item")?;
    let event = item_event(
        c,
        &after,
        now,
        actor,
        kind,
        value.as_deref(),
        said.as_deref(),
    )?;
    if let (ItemChange::Status(s), Some(plan)) = (change, after.plan_id) {
        if before.is_open() && !s.is_open() {
            maintenance_finished(c, plan, &after, *s == Status::Done, actor, now, today)?;
        }
    }
    Ok(Some(event))
}

/// An admin deletes an item: it is gone from every list and its photos with it; its history
/// stays (with who deleted it). Returns the photos' IDs (their files go too).
pub fn delete_item(
    c: &Connection,
    id: ItemId,
    actor: &str,
    now: DateTime<Utc>,
) -> Result<Vec<String>> {
    let it =
        item(c, id)?.ok_or_else(|| not_found("no_item", format!("There is no item #{id}.")))?;
    let photos: Vec<String> = photos_of(c, id)?.into_iter().map(|p| p.id).collect();
    c.execute("DELETE FROM photos WHERE item_id = ?1", [id])?;
    c.execute("DELETE FROM claims WHERE item_id = ?1", [id])?;
    c.execute(
        "UPDATE items SET deleted_at = ?1, deleted_by = ?2, updated_at = ?1 WHERE id = ?3",
        params![ts(now), actor, id],
    )?;
    item_event(c, &it, now, actor, EventType::Deleted, None, None)?;
    Ok(photos)
}

/// A deleted item that has a card: (card, who deleted it).
pub fn deleted_card(c: &Connection, id: ItemId) -> Result<Option<(CardRef, String)>> {
    Ok(c.query_row(
        "SELECT card_room, card_event, deleted_by FROM items
         WHERE id = ?1 AND deleted_at IS NOT NULL AND card_event IS NOT NULL",
        [id],
        |r| {
            Ok((
                CardRef {
                    room_id: r.get(0)?,
                    event_id: r.get(1)?,
                },
                r.get(2)?,
            ))
        },
    )
    .optional()?)
}

/// Every item with a card, deleted ones too: (item, card).
pub fn cards(c: &Connection) -> Result<Vec<(ItemId, CardRef)>> {
    let mut stmt = c.prepare(
        "SELECT id, card_room, card_event FROM items WHERE card_event IS NOT NULL ORDER BY id",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get(0)?,
            CardRef {
                room_id: r.get(1)?,
                event_id: r.get(2)?,
            },
        ))
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn set_card(c: &Connection, id: ItemId, card: &CardRef) -> Result<()> {
    c.execute(
        "UPDATE items SET card_room = ?1, card_event = ?2 WHERE id = ?3",
        params![card.room_id, card.event_id, id],
    )?;
    Ok(())
}

/// The (not deleted) item whose card is `event_id`.
pub fn item_by_card(c: &Connection, event_id: &str) -> Result<Option<ItemId>> {
    Ok(c.query_row(
        "SELECT id FROM items WHERE card_event = ?1 AND deleted_at IS NULL",
        [event_id],
        |r| r.get(0),
    )
    .optional()?)
}

pub fn mark_reminded(c: &Connection, ids: &[ItemId], day: NaiveDate) -> Result<()> {
    for id in ids {
        c.execute(
            "UPDATE items SET last_reminded = ?1 WHERE id = ?2",
            params![day.to_string(), id],
        )?;
    }
    Ok(())
}

// ── Photos ──────────────────────────────────────────────────────────────────

fn photo_row(r: &Row) -> rusqlite::Result<Photo> {
    Ok(Photo {
        id: r.get(0)?,
        item_id: r.get(1)?,
        file_name: r.get(2)?,
        mime: r.get(3)?,
        size: r.get(4)?,
        added_by: r.get(5)?,
        added_at: parse_ts(&r.get::<_, String>(6)?)?,
    })
}

const PHOTO: &str = "SELECT id, item_id, file_name, mime, size, added_by, added_at FROM photos";

pub fn add_photo(c: &Connection, photo: &Photo) -> Result<Event> {
    let it = item(c, photo.item_id)?
        .ok_or_else(|| not_found("no_item", format!("There is no item #{}.", photo.item_id)))?;
    c.execute(
        "INSERT INTO photos (id, item_id, file_name, mime, size, added_by, added_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            photo.id,
            photo.item_id,
            photo.file_name,
            photo.mime,
            photo.size,
            photo.added_by,
            ts(photo.added_at)
        ],
    )?;
    item_event(
        c,
        &it,
        photo.added_at,
        &photo.added_by,
        EventType::Photo,
        Some(&photo.id),
        Some(&photo.file_name),
    )
}

/// Removes photo `photo_id` of item `id`: whether it was there.
pub fn remove_photo(
    c: &Connection,
    id: ItemId,
    photo_id: &str,
    actor: &str,
    now: DateTime<Utc>,
) -> Result<bool> {
    let it =
        item(c, id)?.ok_or_else(|| not_found("no_item", format!("There is no item #{id}.")))?;
    let gone = c.execute(
        "DELETE FROM photos WHERE id = ?1 AND item_id = ?2",
        params![photo_id, id],
    )? > 0;
    if gone {
        item_event(
            c,
            &it,
            now,
            actor,
            EventType::PhotoRemoved,
            Some(photo_id),
            None,
        )?;
    }
    Ok(gone)
}

pub fn photo(c: &Connection, id: &str) -> Result<Option<Photo>> {
    Ok(c.query_row(
        &format!(
            "{PHOTO} WHERE id = ?1 AND item_id IN (SELECT id FROM items WHERE deleted_at IS NULL)"
        ),
        [id],
        photo_row,
    )
    .optional()?)
}

pub fn photos_of(c: &Connection, item: ItemId) -> Result<Vec<Photo>> {
    let mut stmt = c.prepare(&format!("{PHOTO} WHERE item_id = ?1 ORDER BY added_at, id"))?;
    let rows = stmt.query_map([item], photo_row)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

// ── Events and journals ─────────────────────────────────────────────────────

fn event_row(r: &Row) -> rusqlite::Result<Event> {
    let kind: String = r.get(3)?;
    Ok(Event {
        id: r.get(0)?,
        at: parse_ts(&r.get::<_, String>(1)?)?,
        actor: r.get(2)?,
        kind: EventType::from_key(&kind).unwrap_or(EventType::Comment),
        item_id: r.get(4)?,
        device_id: r.get(5)?,
        plan_id: r.get(6)?,
        place: r.get(7)?,
        value: r.get(8)?,
        text: r.get(9)?,
    })
}

const EVENT: &str =
    "SELECT id, at, actor, type, item_id, device_id, plan_id, place, value, text FROM events";

/// An item's history, oldest first.
pub fn item_events(c: &Connection, item: ItemId) -> Result<Vec<Event>> {
    let mut stmt = c.prepare(&format!("{EVENT} WHERE item_id = ?1 ORDER BY id"))?;
    let rows = stmt.query_map([item], event_row)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Whose journal.
#[derive(Debug, Clone)]
pub enum Journal {
    /// A room, or a floor with its rooms.
    Place(String),
    Device(DeviceId),
}

/// Everything that happened at a place or to a device (its items, its maintenance, its
/// state), newest first: at most `limit`, before the event `before` (paging).
pub fn journal(
    c: &Connection,
    of: &Journal,
    before: Option<i64>,
    limit: u32,
) -> Result<Vec<Event>> {
    let before = before.unwrap_or(i64::MAX);
    let (filter, arg1, arg2): (&str, rusqlite::types::Value, rusqlite::types::Value) = match of {
        Journal::Place(id) if id.contains('-') => {
            ("place = ?1", id.clone().into(), id.clone().into())
        }
        Journal::Place(id) => (
            "(place = ?1 OR place LIKE ?2 ESCAPE '\\')",
            id.clone().into(),
            format!(
                "{}-%",
                id.replace('\\', "\\\\")
                    .replace('%', "\\%")
                    .replace('_', "\\_")
            )
            .into(),
        ),
        Journal::Device(id) => ("device_id = ?1", (*id).into(), (*id).into()),
    };
    // a deleted item's events stay out of the journals, but its deletion
    let sql = format!(
        "{EVENT} WHERE {filter} AND id < ?3
           AND (item_id IS NULL OR type = 'deleted'
                OR item_id IN (SELECT id FROM items WHERE deleted_at IS NULL))
         ORDER BY id DESC LIMIT ?4"
    );
    let mut stmt = c.prepare(&sql)?;
    let rows = stmt.query_map(params![arg1, arg2, before, limit], event_row)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

// ── Devices ─────────────────────────────────────────────────────────────────

fn device_row(r: &Row) -> rusqlite::Result<Device> {
    let state: String = r.get(11)?;
    Ok(Device {
        id: r.get(0)?,
        name: r.get(1)?,
        kind: r.get(2)?,
        place: place_of(r, 3)?,
        maker: r.get(7)?,
        model: r.get(8)?,
        serial: r.get(9)?,
        installed: opt_day(r.get(10)?),
        state: DeviceState::from_key(&state).unwrap_or(DeviceState::Ok),
        notes: r.get(12)?,
        created_at: parse_ts(&r.get::<_, String>(13)?)?,
        updated_at: parse_ts(&r.get::<_, String>(14)?)?,
        retired_at: opt_ts(r.get(15)?)?,
    })
}

const DEVICE: &str = "SELECT id, name, kind, place, point_x, point_y, place_text, maker, model,
        serial, installed, state, notes, created_at, updated_at, retired_at FROM devices";

pub fn device(c: &Connection, id: DeviceId) -> Result<Option<Device>> {
    Ok(
        c.query_row(&format!("{DEVICE} WHERE id = ?1"), [id], device_row)
            .optional()?,
    )
}

/// Devices in service (retired ones with `retired`), by name.
pub fn devices(c: &Connection, retired: bool) -> Result<Vec<Device>> {
    let filter = if retired {
        ""
    } else {
        " WHERE retired_at IS NULL"
    };
    let mut stmt = c.prepare(&format!(
        "{DEVICE}{filter} ORDER BY name COLLATE NOCASE, id"
    ))?;
    let rows = stmt.query_map([], device_row)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn device_event(
    c: &Connection,
    d: &Device,
    at: DateTime<Utc>,
    actor: &str,
    kind: EventType,
    value: Option<&str>,
    text: Option<&str>,
) -> Result<Event> {
    insert_event(
        c,
        NewEvent {
            at,
            actor,
            kind,
            item_id: None,
            device_id: Some(d.id),
            plan_id: None,
            place: d.place.place.as_deref(),
            value,
            text,
        },
    )
}

pub fn add_device(
    c: &Connection,
    fields: &DeviceFields,
    place: &Place,
    actor: &str,
    now: DateTime<Utc>,
) -> Result<Device> {
    let name = clean(fields.name.as_deref().unwrap_or_default());
    if name.is_empty() {
        return Err(invalid("device_name", "a device needs a name"));
    }
    c.execute(
        "INSERT INTO devices (name, kind, place, point_x, point_y, place_text, maker, model, serial,
             installed, notes, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?12)",
        params![
            name,
            clean(fields.kind.as_deref().unwrap_or_default()),
            place.place,
            place.point.map(|p| p[0]),
            place.point.map(|p| p[1]),
            place.place_text,
            clean(fields.maker.as_deref().unwrap_or_default()),
            clean(fields.model.as_deref().unwrap_or_default()),
            clean(fields.serial.as_deref().unwrap_or_default()),
            fields.installed.flatten().map(|d| d.to_string()),
            fields.notes.as_deref().unwrap_or_default().trim(),
            ts(now)
        ],
    )?;
    let d = device(c, c.last_insert_rowid())?.context("the new device")?;
    device_event(
        c,
        &d,
        now,
        actor,
        EventType::DeviceAdded,
        None,
        Some(&d.name),
    )?;
    Ok(d)
}

/// Edits a device's fields and place (`place`: `None` keeps it): whether anything changed.
pub fn edit_device(
    c: &Connection,
    id: DeviceId,
    fields: &DeviceFields,
    place: Option<&Place>,
    actor: &str,
    now: DateTime<Utc>,
) -> Result<bool> {
    let before = device(c, id)?
        .ok_or_else(|| not_found("no_device", format!("There is no device {id}.")))?;
    let mut after = before.clone();
    let text = |new: &Option<String>, old: &str| new.as_deref().map_or(old.to_owned(), clean);
    after.name = text(&fields.name, &before.name);
    if after.name.is_empty() {
        return Err(invalid("device_name", "a device needs a name"));
    }
    after.kind = text(&fields.kind, &before.kind);
    after.maker = text(&fields.maker, &before.maker);
    after.model = text(&fields.model, &before.model);
    after.serial = text(&fields.serial, &before.serial);
    after.notes = fields
        .notes
        .as_deref()
        .map_or(before.notes.clone(), |n| n.trim().to_owned());
    if let Some(installed) = fields.installed {
        after.installed = installed;
    }
    if let Some(place) = place {
        after.place = place.clone();
    }
    if after == before {
        return Ok(false);
    }
    c.execute(
        "UPDATE devices SET name = ?1, kind = ?2, place = ?3, point_x = ?4, point_y = ?5,
             place_text = ?6, maker = ?7, model = ?8, serial = ?9, installed = ?10, notes = ?11,
             updated_at = ?12 WHERE id = ?13",
        params![
            after.name,
            after.kind,
            after.place.place,
            after.place.point.map(|p| p[0]),
            after.place.point.map(|p| p[1]),
            after.place.place_text,
            after.maker,
            after.model,
            after.serial,
            after.installed.map(|d| d.to_string()),
            after.notes,
            ts(now),
            id
        ],
    )?;
    after.updated_at = now;
    device_event(
        c,
        &after,
        now,
        actor,
        EventType::DeviceEdited,
        None,
        Some(&after.name),
    )?;
    Ok(true)
}

pub fn set_device_state(
    c: &Connection,
    id: DeviceId,
    state: DeviceState,
    note: Option<&str>,
    actor: &str,
    now: DateTime<Utc>,
) -> Result<bool> {
    let d = device(c, id)?
        .ok_or_else(|| not_found("no_device", format!("There is no device {id}.")))?;
    if d.state == state {
        return Ok(false);
    }
    c.execute(
        "UPDATE devices SET state = ?1, updated_at = ?2 WHERE id = ?3",
        params![state.key(), ts(now), id],
    )?;
    let note = note.map(str::trim).filter(|n| !n.is_empty());
    device_event(
        c,
        &d,
        now,
        actor,
        EventType::DeviceState,
        Some(state.key()),
        note,
    )?;
    Ok(true)
}

/// Takes a device out of the lists (it stays in the journals); its plans stop.
pub fn retire_device(
    c: &Connection,
    id: DeviceId,
    actor: &str,
    now: DateTime<Utc>,
) -> Result<bool> {
    let d = device(c, id)?
        .ok_or_else(|| not_found("no_device", format!("There is no device {id}.")))?;
    if d.retired_at.is_some() {
        return Ok(false);
    }
    c.execute(
        "UPDATE devices SET retired_at = ?1, updated_at = ?1 WHERE id = ?2",
        params![ts(now), id],
    )?;
    c.execute(
        "UPDATE plans SET active = 0, updated_at = ?1 WHERE device_id = ?2",
        params![ts(now), id],
    )?;
    device_event(
        c,
        &d,
        now,
        actor,
        EventType::DeviceRetired,
        None,
        Some(&d.name),
    )?;
    Ok(true)
}

// ── Maintenance plans ───────────────────────────────────────────────────────

fn plan_row(r: &Row) -> rusqlite::Result<Plan> {
    let priority: String = r.get(11)?;
    Ok(Plan {
        id: r.get(0)?,
        title: r.get(1)?,
        device_id: r.get(2)?,
        place: r.get(3)?,
        interval_days: r.get(4)?,
        lead_days: r.get(5)?,
        next_due: opt_day(r.get(6)?).unwrap_or_default(),
        last_done: opt_day(r.get(7)?),
        assignee: r.get(8)?,
        group: r.get(9)?,
        notes: r.get(10)?,
        priority: Priority::from_key(&priority).unwrap_or(Priority::Normal),
        active: r.get(12)?,
        open_item: r.get(13)?,
    })
}

const PLAN: &str = "SELECT p.id, p.title, p.device_id, p.place, p.interval_days, p.lead_days,
        p.next_due, p.last_done, p.assignee, p.group_name, p.notes, p.priority, p.active,
        (SELECT i.id FROM items i WHERE i.plan_id = p.id AND i.deleted_at IS NULL
            AND i.status IN ('open', 'in_progress'))
    FROM plans p";

pub fn plan(c: &Connection, id: PlanId) -> Result<Option<Plan>> {
    Ok(
        c.query_row(&format!("{PLAN} WHERE p.id = ?1"), [id], plan_row)
            .optional()?,
    )
}

/// Active plans (stopped ones with `all`), next due first.
pub fn plans(c: &Connection, all: bool) -> Result<Vec<Plan>> {
    let filter = if all { "" } else { " WHERE p.active = 1" };
    let mut stmt = c.prepare(&format!("{PLAN}{filter} ORDER BY p.next_due, p.id"))?;
    let rows = stmt.query_map([], plan_row)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// A plan as it is added or edited.
#[derive(Debug, Clone, Default, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanFields {
    pub title: Option<String>,
    #[serde(default, deserialize_with = "crate::domain::nullable")]
    pub device_id: Option<Option<DeviceId>>,
    #[serde(default, deserialize_with = "crate::domain::nullable")]
    pub place: Option<Option<String>>,
    pub interval_days: Option<u32>,
    pub lead_days: Option<u32>,
    pub next_due: Option<NaiveDate>,
    #[serde(default, deserialize_with = "crate::domain::nullable")]
    pub assignee: Option<Option<String>>,
    #[serde(default, deserialize_with = "crate::domain::nullable")]
    pub group: Option<Option<String>>,
    pub priority: Option<Priority>,
    pub notes: Option<String>,
    pub active: Option<bool>,
}

fn plan_event(
    c: &Connection,
    p: &Plan,
    at: DateTime<Utc>,
    actor: &str,
    kind: EventType,
    value: Option<&str>,
) -> Result<Event> {
    let device_place = match (p.device_id, &p.place) {
        (Some(d), None) => device(c, d)?.and_then(|d| d.place.place),
        _ => None,
    };
    insert_event(
        c,
        NewEvent {
            at,
            actor,
            kind,
            item_id: None,
            device_id: p.device_id,
            plan_id: Some(p.id),
            place: p.place.as_deref().or(device_place.as_deref()),
            value,
            text: Some(&p.title),
        },
    )
}

pub fn add_plan(
    c: &Connection,
    f: &PlanFields,
    actor: &str,
    now: DateTime<Utc>,
    today: NaiveDate,
) -> Result<Plan> {
    let title = clean(f.title.as_deref().unwrap_or_default());
    if title.is_empty() {
        return Err(invalid("plan_title", "a maintenance plan needs a title"));
    }
    let interval = f
        .interval_days
        .ok_or_else(|| invalid("plan_interval", "a maintenance plan needs interval_days"))?;
    if interval == 0 {
        return Err(invalid("plan_interval", "interval_days: at least 1"));
    }
    c.execute(
        "INSERT INTO plans (title, device_id, place, interval_days, lead_days, next_due, assignee,
             group_name, priority, notes, active, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?12)",
        params![
            title,
            f.device_id.flatten(),
            f.place.clone().flatten(),
            interval,
            f.lead_days.unwrap_or(7),
            f.next_due.unwrap_or(today).to_string(),
            f.assignee.clone().flatten(),
            f.group.clone().flatten(),
            f.priority.unwrap_or(Priority::Normal).key(),
            f.notes.as_deref().unwrap_or_default().trim(),
            f.active.unwrap_or(true),
            ts(now)
        ],
    )?;
    let p = plan(c, c.last_insert_rowid())?.context("the new plan")?;
    plan_event(c, &p, now, actor, EventType::PlanAdded, None)?;
    Ok(p)
}

pub fn edit_plan(
    c: &Connection,
    id: PlanId,
    f: &PlanFields,
    actor: &str,
    now: DateTime<Utc>,
) -> Result<bool> {
    let before = plan(c, id)?
        .ok_or_else(|| not_found("no_plan", format!("There is no maintenance plan {id}.")))?;
    let mut p = before.clone();
    if let Some(t) = &f.title {
        p.title = clean(t);
        if p.title.is_empty() {
            return Err(invalid("plan_title", "a maintenance plan needs a title"));
        }
    }
    if let Some(d) = f.device_id {
        p.device_id = d;
    }
    if let Some(place) = &f.place {
        p.place = place.clone();
    }
    if let Some(i) = f.interval_days {
        if i == 0 {
            return Err(invalid("plan_interval", "interval_days: at least 1"));
        }
        p.interval_days = i;
    }
    if let Some(l) = f.lead_days {
        p.lead_days = l;
    }
    if let Some(d) = f.next_due {
        p.next_due = d;
    }
    if let Some(a) = &f.assignee {
        p.assignee = a.clone();
    }
    if let Some(g) = &f.group {
        p.group = g.clone();
    }
    if let Some(pr) = f.priority {
        p.priority = pr;
    }
    if let Some(n) = &f.notes {
        p.notes = n.trim().to_owned();
    }
    if let Some(a) = f.active {
        p.active = a;
    }
    if p == before {
        return Ok(false);
    }
    c.execute(
        "UPDATE plans SET title = ?1, device_id = ?2, place = ?3, interval_days = ?4,
             lead_days = ?5, next_due = ?6, assignee = ?7, group_name = ?8, priority = ?9,
             notes = ?10, active = ?11, updated_at = ?12 WHERE id = ?13",
        params![
            p.title,
            p.device_id,
            p.place,
            p.interval_days,
            p.lead_days,
            p.next_due.to_string(),
            p.assignee,
            p.group,
            p.priority.key(),
            p.notes,
            p.active,
            ts(now),
            id
        ],
    )?;
    let kind = if before.active && !p.active {
        EventType::PlanRemoved
    } else {
        EventType::PlanEdited
    };
    plan_event(c, &p, now, actor, kind, None)?;
    Ok(true)
}

/// A plan's item was finished (`done`) or closed without doing: the journal says so and the
/// next one is due an interval after today (done) or after the day it was due (skipped).
fn maintenance_finished(
    c: &Connection,
    id: PlanId,
    item: &Item,
    done: bool,
    actor: &str,
    now: DateTime<Utc>,
    today: NaiveDate,
) -> Result<()> {
    let Some(p) = plan(c, id)? else {
        return Ok(());
    };
    let interval = Duration::days(i64::from(p.interval_days));
    let (next, kind) = if done {
        (today + interval, EventType::MaintenanceDone)
    } else {
        (
            (p.next_due + interval).max(today),
            EventType::MaintenanceSkipped,
        )
    };
    c.execute(
        "UPDATE plans SET next_due = ?1, last_done = CASE WHEN ?2 THEN ?3 ELSE last_done END,
             updated_at = ?4 WHERE id = ?5",
        params![next.to_string(), done, today.to_string(), ts(now), id],
    )?;
    insert_event(
        c,
        NewEvent {
            at: now,
            actor,
            kind,
            item_id: Some(item.id),
            device_id: item.device_id.or(p.device_id),
            plan_id: Some(id),
            place: item.place.place.as_deref().or(p.place.as_deref()),
            value: Some(&next.to_string()),
            text: Some(&p.title),
        },
    )?;
    Ok(())
}

/// Active plans whose time has come (`next_due - lead_days <= today`) and that have no open
/// item: the plans, for the caller to raise their items.
pub fn plans_due(c: &Connection, today: NaiveDate) -> Result<Vec<Plan>> {
    Ok(plans(c, false)?
        .into_iter()
        .filter(|p| {
            p.open_item.is_none() && p.next_due - Duration::days(i64::from(p.lead_days)) <= today
        })
        .collect())
}

// ── Responsibilities ────────────────────────────────────────────────────────

fn responsibility_row(r: &Row) -> rusqlite::Result<Responsibility> {
    let scope: String = r.get(1)?;
    let mode: String = r.get(5)?;
    let who = match (
        r.get::<_, Option<String>>(3)?,
        r.get::<_, Option<String>>(4)?,
    ) {
        (Some(p), _) => Who::Person(p),
        (None, g) => Who::Group(g.unwrap_or_default()),
    };
    Ok(Responsibility {
        id: r.get(0)?,
        scope: Scope::from_key(&scope).unwrap_or(Scope::Kind),
        target: r.get(2)?,
        who,
        mode: Mode::from_key(&mode).unwrap_or(Mode::Notify),
    })
}

const RESPONSIBILITY: &str =
    "SELECT id, scope, target, person, group_name, mode FROM responsibilities";

pub fn responsibilities(c: &Connection) -> Result<Vec<Responsibility>> {
    let mut stmt = c.prepare(&format!("{RESPONSIBILITY} ORDER BY scope, target, id"))?;
    let rows = stmt.query_map([], responsibility_row)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn add_responsibility(
    c: &Connection,
    scope: Scope,
    target: &str,
    who: &Who,
    mode: Mode,
    now: DateTime<Utc>,
) -> Result<Responsibility> {
    let (person, group) = match who {
        Who::Person(p) => (Some(p.as_str()), None),
        Who::Group(g) => (None, Some(g.as_str())),
    };
    let existing: Option<i64> = c
        .query_row(
            "SELECT id FROM responsibilities WHERE scope = ?1 AND target = ?2
                 AND person IS ?3 AND group_name IS ?4",
            params![scope.key(), target, person, group],
            |r| r.get(0),
        )
        .optional()?;
    let id = match existing {
        Some(id) => {
            c.execute(
                "UPDATE responsibilities SET mode = ?1 WHERE id = ?2",
                params![mode.key(), id],
            )?;
            id
        }
        None => {
            c.execute(
                "INSERT INTO responsibilities (scope, target, person, group_name, mode, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![scope.key(), target, person, group, mode.key(), ts(now)],
            )?;
            c.last_insert_rowid()
        }
    };
    Ok(c.query_row(
        &format!("{RESPONSIBILITY} WHERE id = ?1"),
        [id],
        responsibility_row,
    )?)
}

pub fn remove_responsibility(c: &Connection, id: i64) -> Result<bool> {
    Ok(c.execute("DELETE FROM responsibilities WHERE id = ?1", [id])? > 0)
}

/// Who is responsible for `item`: the most specific level that names anyone — its device,
/// its room, its floor, then its kind.
pub fn responsible_for(c: &Connection, item: &Item) -> Result<Vec<Responsibility>> {
    let all = responsibilities(c)?;
    let mut levels: Vec<(Scope, String)> = Vec::new();
    if let Some(d) = item.device_id {
        levels.push((Scope::Device, d.to_string()));
    }
    if let Some(place) = &item.place.place {
        levels.push((Scope::Place, place.clone()));
        if let Some((floor, _)) = place.split_once('-') {
            levels.push((Scope::Place, floor.to_owned()));
        }
    }
    levels.push((Scope::Kind, item.kind.clone()));
    for (scope, target) in levels {
        let found: Vec<Responsibility> = all
            .iter()
            .filter(|r| r.scope == scope && r.target == target)
            .cloned()
            .collect();
        if !found.is_empty() {
            return Ok(found);
        }
    }
    Ok(Vec::new())
}

// ── Matrix bookkeeping ──────────────────────────────────────────────────────

pub fn remember_claim(c: &Connection, reaction_id: &str, item: ItemId, user: &str) -> Result<()> {
    c.execute(
        "INSERT OR REPLACE INTO claims (reaction_id, item_id, user_id) VALUES (?1, ?2, ?3)",
        params![reaction_id, item, user],
    )?;
    // claims on closed items can no longer matter
    c.execute(
        "DELETE FROM claims WHERE item_id IN (SELECT id FROM items WHERE status IN ('done', 'closed'))",
        [],
    )?;
    Ok(())
}

pub fn take_claim(c: &Connection, reaction_id: &str) -> Result<Option<(ItemId, String)>> {
    let claim = c
        .query_row(
            "SELECT item_id, user_id FROM claims WHERE reaction_id = ?1",
            [reaction_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    c.execute("DELETE FROM claims WHERE reaction_id = ?1", [reaction_id])?;
    Ok(claim)
}

pub fn remember_name(c: &Connection, user: &str, name: &str) -> Result<()> {
    c.execute(
        "INSERT INTO members (user_id, name) VALUES (?1, ?2)
         ON CONFLICT (user_id) DO UPDATE SET name = excluded.name",
        params![user, name],
    )?;
    Ok(())
}

/// Display names seen in the house room (Matrix ID → name).
pub fn members(c: &Connection) -> Result<BTreeMap<String, String>> {
    let mut stmt = c.prepare("SELECT user_id, name FROM members")?;
    let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn add_notice(
    c: &Connection,
    user: &str,
    item: Option<ItemId>,
    text: &str,
    now: DateTime<Utc>,
) -> Result<()> {
    c.execute(
        "INSERT INTO notices (user_id, item_id, text, created_at) VALUES (?1, ?2, ?3, ?4)",
        params![user, item, text, ts(now)],
    )?;
    Ok(())
}

/// Notices not handed to the outbox yet: (id, user, text).
pub fn waiting_notices(c: &Connection) -> Result<Vec<(i64, String, String)>> {
    let mut stmt =
        c.prepare("SELECT id, user_id, text FROM notices WHERE queued_at IS NULL ORDER BY id")?;
    let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn notice_queued(c: &Connection, id: i64, now: DateTime<Utc>) -> Result<()> {
    c.execute(
        "UPDATE notices SET queued_at = ?1 WHERE id = ?2",
        params![ts(now), id],
    )?;
    Ok(())
}

/// (room, joined) of `user`'s private chat.
pub fn chat_of(c: &Connection, user: &str) -> Result<Option<(String, bool)>> {
    Ok(c.query_row(
        "SELECT room_id, joined FROM private_chats WHERE user_id = ?1",
        [user],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .optional()?)
}

pub fn chat_owner(c: &Connection, room: &str) -> Result<Option<String>> {
    Ok(c.query_row(
        "SELECT user_id FROM private_chats WHERE room_id = ?1",
        [room],
        |r| r.get(0),
    )
    .optional()?)
}

pub fn keep_chat(c: &Connection, user: &str, room: &str) -> Result<()> {
    c.execute(
        "DELETE FROM private_chats WHERE room_id = ?1 AND user_id <> ?2",
        params![room, user],
    )?;
    c.execute(
        "INSERT INTO private_chats (user_id, room_id, joined) VALUES (?1, ?2, 0)
         ON CONFLICT (user_id) DO UPDATE SET room_id = excluded.room_id, joined = 0",
        params![user, room],
    )?;
    Ok(())
}

/// `user` joined their chat: whether this is the first time.
pub fn chat_joined(c: &Connection, user: &str, room: &str) -> Result<bool> {
    Ok(c.execute(
        "UPDATE private_chats SET joined = 1 WHERE user_id = ?1 AND room_id = ?2 AND joined = 0",
        params![user, room],
    )? > 0)
}

pub fn meta(c: &Connection, key: &str) -> Result<Option<String>> {
    Ok(
        c.query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| r.get(0))
            .optional()?,
    )
}

pub fn set_meta(c: &Connection, key: &str, value: &str) -> Result<()> {
    c.execute(
        "INSERT INTO meta (key, value) VALUES (?1, ?2)
         ON CONFLICT (key) DO UPDATE SET value = excluded.value",
        params![key, value],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: &str) -> DateTime<Utc> {
        s.parse().unwrap()
    }

    fn day(s: &str) -> NaiveDate {
        s.parse().unwrap()
    }

    fn draft(title: &str) -> Draft {
        Draft {
            title: title.into(),
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn an_item_round_trips_through_the_database_with_its_history() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("houseops.sqlite3");
        let db = open(&path).await.unwrap();
        let now = at("2026-12-01T10:00:00Z");
        let id = db
            .run(move |c| {
                let tx = c.transaction()?;
                let d = Draft {
                    title: "  Water   on the floor ".into(),
                    priority: Some(Priority::Urgent),
                    description: "under the sink".into(),
                    place: Place::model("1-a05", Some([2.5, 3.0])),
                    due: Some(day("2026-12-03")),
                    ..Default::default()
                };
                let it = create_item(&tx, &d, "damage", "@ann:example.org", None, now)?;
                change_item(
                    &tx,
                    it.id,
                    "@bo:example.org",
                    &ItemChange::Assignee(Some("@bo:example.org".into())),
                    now,
                    day("2026-12-01"),
                )?;
                change_item(
                    &tx,
                    it.id,
                    "@bo:example.org",
                    &ItemChange::Comment("ordered a seal".into()),
                    now,
                    day("2026-12-01"),
                )?;
                // repeated: nothing
                assert!(change_item(
                    &tx,
                    it.id,
                    "@bo:example.org",
                    &ItemChange::Priority(Priority::Urgent),
                    now,
                    day("2026-12-01")
                )?
                .is_none());
                change_item(
                    &tx,
                    it.id,
                    "@bo:example.org",
                    &ItemChange::Status(Status::Done),
                    now,
                    day("2026-12-01"),
                )?;
                tx.commit()?;
                Ok(it.id)
            })
            .await
            .unwrap();
        drop(db);

        // a restart: what the file has
        let db = open(&path).await.unwrap();
        let (it, events) = db
            .run(move |c| Ok((item(c, id)?.unwrap(), item_events(c, id)?)))
            .await
            .unwrap();
        assert_eq!(it.title, "Water on the floor");
        assert_eq!(
            (it.status, it.priority, it.kind.as_str()),
            (Status::Done, Priority::Urgent, "damage")
        );
        assert_eq!(it.place, Place::model("1-a05", Some([2.5, 3.0])));
        assert_eq!(it.assignee.as_deref(), Some("@bo:example.org"));
        assert_eq!(it.closed_by.as_deref(), Some("@bo:example.org"));
        assert_eq!((it.comments, it.due), (1, Some(day("2026-12-03"))));
        let kinds: Vec<(EventType, Option<&str>)> = events
            .iter()
            .map(|e| (e.kind, e.value.as_deref()))
            .collect();
        assert_eq!(
            kinds,
            [
                (EventType::Created, Some("damage")),
                (EventType::Assigned, Some("@bo:example.org")),
                (EventType::Comment, None),
                (EventType::Status, Some("done"))
            ]
        );
        assert!(events.iter().all(|e| e.place.as_deref() == Some("1-a05")));
        assert_eq!(events[2].text.as_deref(), Some("ordered a seal"));
    }

    #[test]
    fn taking_starts_an_item_and_giving_it_back_reopens_it() {
        let db = memory();
        db.with(|c| {
            let now = at("2026-12-01T10:00:00Z");
            let today = day("2026-12-01");
            let it = create_item(c, &draft("Fix the tap"), "repair", "@a:x", None, now)?;
            change_item(
                c,
                it.id,
                "@a:x",
                &ItemChange::Assignee(Some("@a:x".into())),
                now,
                today,
            )?;
            assert_eq!(item(c, it.id)?.unwrap().status, Status::InProgress);
            change_item(c, it.id, "@a:x", &ItemChange::Assignee(None), now, today)?;
            assert_eq!(item(c, it.id)?.unwrap().status, Status::Open);
            change_item(
                c,
                it.id,
                "@a:x",
                &ItemChange::Status(Status::Closed),
                now,
                today,
            )?;
            change_item(
                c,
                it.id,
                "@b:x",
                &ItemChange::Status(Status::Open),
                now,
                today,
            )?;
            let reopened = item(c, it.id)?.unwrap();
            assert_eq!((reopened.status, reopened.closed_at), (Status::Open, None));
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn a_plan_raises_once_and_finishing_schedules_the_next() {
        let db = memory();
        db.with(|c| {
            let now = at("2026-12-01T10:00:00Z");
            let today = day("2026-12-01");
            let boiler = add_device(
                c,
                &DeviceFields {
                    name: Some("Boiler".into()),
                    ..Default::default()
                },
                &Place::model("c-a02", None),
                "@admin:x",
                now,
            )?;
            let p = add_plan(
                c,
                &PlanFields {
                    title: Some("Service the boiler".into()),
                    device_id: Some(Some(boiler.id)),
                    interval_days: Some(365),
                    lead_days: Some(14),
                    next_due: Some(day("2026-12-10")),
                    ..Default::default()
                },
                "@admin:x",
                now,
                today,
            )?;
            assert_eq!(plans_due(c, day("2026-11-25"))?.len(), 0);
            assert_eq!(plans_due(c, today)?.len(), 1);
            let d = Draft {
                title: p.title.clone(),
                device_id: p.device_id,
                due: Some(p.next_due),
                ..Default::default()
            };
            let it = create_item(c, &d, "maintenance", "@admin:x", Some(p.id), now)?;
            assert!(plans_due(c, today)?.is_empty(), "one open item per plan");
            assert!(create_item(c, &d, "maintenance", "@admin:x", Some(p.id), now).is_err());
            change_item(
                c,
                it.id,
                "@bo:x",
                &ItemChange::Status(Status::Done),
                now,
                day("2026-12-05"),
            )?;
            let after = plan(c, p.id)?.unwrap();
            assert_eq!(
                (after.next_due, after.last_done),
                (day("2027-12-05"), Some(day("2026-12-05")))
            );
            let journal = journal(c, &Journal::Device(boiler.id), None, 50)?;
            let kinds: Vec<EventType> = journal.iter().map(|e| e.kind).collect();
            assert_eq!(kinds[0], EventType::MaintenanceDone);
            assert!(
                kinds.contains(&EventType::DeviceAdded) && kinds.contains(&EventType::PlanAdded)
            );
            // the cellar's journal has it too, the ground floor's does not
            assert!(!super::journal(c, &Journal::Place("c".into()), None, 50)?.is_empty());
            assert!(super::journal(c, &Journal::Place("0".into()), None, 50)?.is_empty());
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn the_most_specific_responsibility_wins() {
        let db = memory();
        db.with(|c| {
            let now = at("2026-12-01T10:00:00Z");
            add_responsibility(
                c,
                Scope::Kind,
                "damage",
                &Who::Group("caretakers".into()),
                Mode::Notify,
                now,
            )?;
            add_responsibility(
                c,
                Scope::Place,
                "1",
                &Who::Person("@floor1:x".into()),
                Mode::Assign,
                now,
            )?;
            let d = Draft {
                title: "Crack".into(),
                place: Place::model("1-a03", None),
                ..Default::default()
            };
            let in_room = create_item(c, &d, "damage", "@a:x", None, now)?;
            let found = responsible_for(c, &in_room)?;
            assert_eq!(found.len(), 1);
            assert_eq!(found[0].who, Who::Person("@floor1:x".into()));
            let nowhere = create_item(c, &draft("Crack"), "damage", "@a:x", None, now)?;
            assert_eq!(
                responsible_for(c, &nowhere)?[0].who,
                Who::Group("caretakers".into())
            );
            // the same again changes its mode, no second row
            add_responsibility(
                c,
                Scope::Kind,
                "damage",
                &Who::Group("caretakers".into()),
                Mode::Assign,
                now,
            )?;
            assert_eq!(responsibilities(c)?.len(), 2);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn deleting_hides_an_item_and_keeps_its_deletion_in_the_journal() {
        let db = memory();
        db.with(|c| {
            let now = at("2026-12-01T10:00:00Z");
            let d = Draft {
                title: "Graffiti".into(),
                place: Place::model("0-a02", None),
                ..Default::default()
            };
            let it = create_item(c, &d, "damage", "@a:x", None, now)?;
            set_card(
                c,
                it.id,
                &CardRef {
                    room_id: "!h:x".into(),
                    event_id: "$card".into(),
                },
            )?;
            delete_item(c, it.id, "@admin:x", now)?;
            assert!(item(c, it.id)?.is_none() && items(c, &ItemFilter::default())?.is_empty());
            assert_eq!(item_by_card(c, "$card")?, None);
            assert_eq!(deleted_card(c, it.id)?.unwrap().1, "@admin:x");
            let j = journal(c, &Journal::Place("0".into()), None, 10)?;
            assert_eq!(
                j.iter().map(|e| e.kind).collect::<Vec<_>>(),
                [EventType::Deleted]
            );
            Ok(())
        })
        .unwrap();
    }
}
