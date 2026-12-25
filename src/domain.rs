//! The building's things and how they are written: items (damage, faults, repairs, tasks,
//! maintenance), devices, maintenance plans, responsibilities, and the typed events that are
//! an item's history and a room's or a device's journal. Matrix and the website describe an
//! edit as an [`ItemChange`] and apply it with `store::change_item`, so both behave the same
//! by construction.

use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};

pub type ItemId = i64;
pub type DeviceId = i64;
pub type PlanId = i64;

macro_rules! keyed {
    ($name:ident { $($variant:ident = $key:literal),+ $(,)? }) => {
        impl $name {
            #[allow(dead_code)] // not every enum is listed somewhere
            pub const ALL: &'static [$name] = &[$($name::$variant),+];
            pub fn key(self) -> &'static str {
                match self { $($name::$variant => $key),+ }
            }
            /// Its key exactly ([`Self::key`]).
            pub fn from_key(key: &str) -> Option<$name> {
                match key { $($key => Some($name::$variant),)+ _ => None }
            }
        }
        impl Serialize for $name {
            fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                s.serialize_str(self.key())
            }
        }
        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                let key = String::deserialize(d)?;
                $name::from_key(&key)
                    .ok_or_else(|| serde::de::Error::custom(format!("unknown value {key:?}")))
            }
        }
    };
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Status {
    /// Nobody is on it yet.
    Open,
    InProgress,
    Done,
    /// Closed without doing it (not needed, a duplicate, won't be done).
    Closed,
}
keyed!(Status { Open = "open", InProgress = "in_progress", Done = "done", Closed = "closed" });

impl Status {
    pub fn is_open(self) -> bool {
        matches!(self, Status::Open | Status::InProgress)
    }

    pub fn label(self) -> &'static str {
        match self {
            Status::Open => "Open",
            Status::InProgress => "In progress",
            Status::Done => "Done",
            Status::Closed => "Closed",
        }
    }

    pub fn emoji(self) -> &'static str {
        match self {
            Status::Open => "🟠",
            Status::InProgress => "🔵",
            Status::Done => "✅",
            Status::Closed => "⚪",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Priority {
    Low,
    Normal,
    High,
    Urgent,
}
keyed!(Priority { Low = "low", Normal = "normal", High = "high", Urgent = "urgent" });

impl Priority {
    pub fn label(self) -> &'static str {
        match self {
            Priority::Low => "Low",
            Priority::Normal => "Normal",
            Priority::High => "High",
            Priority::Urgent => "Urgent",
        }
    }

    /// Shown next to a title; normal stays unmarked.
    pub fn emoji(self) -> &'static str {
        match self {
            Priority::Low => "💤",
            Priority::Normal => "",
            Priority::High => "❗",
            Priority::Urgent => "🔥",
        }
    }

    /// As people type it (`!urgent`, `!prio soon`).
    pub fn parse(s: &str) -> Option<Priority> {
        Some(match s.trim().to_ascii_lowercase().as_str() {
            "low" | "later" | "someday" => Priority::Low,
            "normal" | "medium" | "default" => Priority::Normal,
            "high" | "important" | "soon" => Priority::High,
            "urgent" | "asap" | "emergency" => Priority::Urgent,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DeviceState {
    Ok,
    Faulty,
    OutOfService,
}
keyed!(DeviceState { Ok = "ok", Faulty = "faulty", OutOfService = "out_of_service" });

impl DeviceState {
    pub fn label(self) -> &'static str {
        match self {
            DeviceState::Ok => "OK",
            DeviceState::Faulty => "Faulty",
            DeviceState::OutOfService => "Out of service",
        }
    }
}

/// Where something is: a floor or a room of the building model (`place`, with an optional
/// point in that floor's metres), or, without a model, a place in words (`text`). At most one of
/// `place` and `text`; a point only with a place.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Place {
    pub place: Option<String>,
    pub point: Option<[f64; 2]>,
    pub place_text: Option<String>,
}

impl Place {
    pub fn model(id: impl Into<String>, point: Option<[f64; 2]>) -> Place {
        Place {
            place: Some(id.into()),
            point,
            place_text: None,
        }
    }

    pub fn text(text: impl Into<String>) -> Place {
        Place {
            place_text: Some(text.into()),
            ..Place::default()
        }
    }

    pub fn is_none(&self) -> bool {
        self.place.is_none() && self.place_text.is_none()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Photo {
    /// Random hex; the file is `<store>/photos/<id>`.
    pub id: String,
    pub item_id: ItemId,
    pub file_name: String,
    pub mime: String,
    pub size: u64,
    pub added_by: String,
    pub added_at: DateTime<Utc>,
}

/// Where an item's card is in Matrix.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CardRef {
    pub room_id: String,
    pub event_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Item {
    pub id: ItemId,
    /// A configured kind's key (`[[house.kinds]]`).
    pub kind: String,
    pub title: String,
    pub description: String,
    pub status: Status,
    pub priority: Priority,
    pub due: Option<NaiveDate>,
    #[serde(flatten)]
    pub place: Place,
    pub device_id: Option<DeviceId>,
    pub plan_id: Option<PlanId>,
    pub reporter: String,
    pub assignee: Option<String>,
    /// The working group responsible (a directory group).
    pub group: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub closed_at: Option<DateTime<Utc>>,
    pub closed_by: Option<String>,
    #[serde(skip)]
    pub card: Option<CardRef>,
    #[serde(skip)]
    pub last_reminded: Option<NaiveDate>,
    /// Photos and comments, for lists.
    pub photos: u32,
    pub comments: u32,
}

impl Item {
    pub fn is_open(&self) -> bool {
        self.status.is_open()
    }
}

/// What happened, as `events` keeps it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EventType {
    Created,
    Comment,
    Status,
    Priority,
    Title,
    Description,
    Kind,
    Place,
    Device,
    Assigned,
    Unassigned,
    Group,
    Due,
    Photo,
    PhotoRemoved,
    Deleted,
    DeviceAdded,
    DeviceState,
    DeviceEdited,
    DeviceRetired,
    PlanAdded,
    PlanEdited,
    PlanRemoved,
    MaintenanceDone,
    MaintenanceSkipped,
}
keyed!(EventType {
    Created = "created",
    Comment = "comment",
    Status = "status",
    Priority = "priority",
    Title = "title",
    Description = "description",
    Kind = "kind",
    Place = "place",
    Device = "device",
    Assigned = "assigned",
    Unassigned = "unassigned",
    Group = "group",
    Due = "due",
    Photo = "photo",
    PhotoRemoved = "photo_removed",
    Deleted = "deleted",
    DeviceAdded = "device_added",
    DeviceState = "device_state",
    DeviceEdited = "device_edited",
    DeviceRetired = "device_retired",
    PlanAdded = "plan_added",
    PlanEdited = "plan_edited",
    PlanRemoved = "plan_removed",
    MaintenanceDone = "maintenance_done",
    MaintenanceSkipped = "maintenance_skipped",
});

/// One event: `value` is the new value in its key form (a status, a Matrix ID, a place ID, a
/// day, a device's ID), `text` what was said or named (a comment, a title, a file name).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Event {
    pub id: i64,
    pub at: DateTime<Utc>,
    pub actor: String,
    #[serde(rename = "type")]
    pub kind: EventType,
    pub item_id: Option<ItemId>,
    pub device_id: Option<DeviceId>,
    pub plan_id: Option<PlanId>,
    pub place: Option<String>,
    pub value: Option<String>,
    pub text: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Device {
    pub id: DeviceId,
    pub name: String,
    pub kind: String,
    #[serde(flatten)]
    pub place: Place,
    pub maker: String,
    pub model: String,
    pub serial: String,
    pub installed: Option<NaiveDate>,
    pub notes: String,
    pub state: DeviceState,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub retired_at: Option<DateTime<Utc>>,
}

/// A device as it is added or edited (every field; `None` keeps or clears as the caller says).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeviceFields {
    pub name: Option<String>,
    pub kind: Option<String>,
    pub maker: Option<String>,
    pub model: Option<String>,
    pub serial: Option<String>,
    #[serde(default, deserialize_with = "nullable")]
    pub installed: Option<Option<NaiveDate>>,
    pub notes: Option<String>,
}

/// For a field that may be missing (keep it: `None`), `null` (clear it: `Some(None)`) or set.
pub fn nullable<'de, D, T>(d: D) -> Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(d).map(Some)
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Plan {
    pub id: PlanId,
    pub title: String,
    pub device_id: Option<DeviceId>,
    pub place: Option<String>,
    pub interval_days: u32,
    pub lead_days: u32,
    pub next_due: NaiveDate,
    pub last_done: Option<NaiveDate>,
    pub assignee: Option<String>,
    pub group: Option<String>,
    pub priority: Priority,
    pub notes: String,
    pub active: bool,
    /// Its open item, if one is raised.
    pub open_item: Option<ItemId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Scope {
    Place,
    Device,
    Kind,
}
keyed!(Scope { Place = "place", Device = "device", Kind = "kind" });

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Mode {
    /// New items there are theirs.
    Assign,
    /// They are told about new items there.
    Notify,
}
keyed!(Mode { Assign = "assign", Notify = "notify" });

/// Someone who is responsible: a person (Matrix ID) or a working group (directory group).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Who {
    Person(String),
    Group(String),
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Responsibility {
    pub id: i64,
    pub scope: Scope,
    /// A place ID, a device's ID, or a kind's key.
    pub target: String,
    pub who: Who,
    pub mode: Mode,
}

/// An item as it is reported.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Draft {
    pub title: String,
    pub kind: Option<String>,
    pub priority: Option<Priority>,
    pub description: String,
    pub place: Place,
    pub device_id: Option<DeviceId>,
    pub due: Option<NaiveDate>,
}

/// One edit to an item.
#[derive(Debug, Clone, PartialEq)]
pub enum ItemChange {
    Title(String),
    Description(String),
    Kind(String),
    Status(Status),
    Priority(Priority),
    Place(Place),
    Device(Option<DeviceId>),
    Assignee(Option<String>),
    Group(Option<String>),
    Due(Option<NaiveDate>),
    Comment(String),
}

/// Why a request cannot be done, in words for the person who asked (the website answers 404
/// or 400 with it, Matrix replies with it), after a short code that never changes: the page's
/// own words for it are `err.<code>` in assets/js/strings.js.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
    NotFound(&'static str, String),
    Invalid(&'static str, String),
}

impl std::fmt::Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Problem::NotFound(_, s) | Problem::Invalid(_, s) => f.write_str(s),
        }
    }
}

impl std::error::Error for Problem {}

pub fn not_found(code: &'static str, what: impl Into<String>) -> anyhow::Error {
    Problem::NotFound(code, what.into()).into()
}

pub fn invalid(code: &'static str, what: impl Into<String>) -> anyhow::Error {
    Problem::Invalid(code, what.into()).into()
}

/// Whitespace runs as one space, trimmed.
pub fn clean(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn localpart(user_id: &str) -> &str {
    user_id
        .strip_prefix('@')
        .and_then(|u| u.split(':').next())
        .unwrap_or(user_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_round_trip_and_unknown_ones_are_refused() {
        for s in Status::ALL {
            assert_eq!(Status::from_key(s.key()), Some(*s));
        }
        assert_eq!(
            serde_json::to_value(Status::InProgress).unwrap(),
            "in_progress"
        );
        assert!(serde_json::from_value::<Status>("waiting".into()).is_err());
        assert_eq!(Priority::parse(" ASAP "), Some(Priority::Urgent));
        assert_eq!(
            EventType::from_key("maintenance_done"),
            Some(EventType::MaintenanceDone)
        );
    }

    #[test]
    fn an_item_place_is_flat_in_json() {
        let place = Place::model("1-a03", Some([2.5, 4.0]));
        let json = serde_json::to_value(&place).unwrap();
        assert_eq!(
            json,
            serde_json::json!({"place": "1-a03", "point": [2.5, 4.0], "place_text": null})
        );
        assert!(Place::default().is_none() && !Place::text("Garden").is_none());
    }
}
