//! The building as places: the `house-plan/1` model named in `[building] model`, read once at
//! the start (never compiled in), checked by the `house-plan` crate's validator. A place is a
//! floor (`1`) or a room (`1-a03`) of it; rooms marked `removed` are none. What the website
//! gets of the model ([`Places::model_for`]) leaves out what residents need not see.

use std::{collections::HashMap, path::Path};

use anyhow::{bail, Context, Result};
use house_plan::{geometry, Model, Point, Severity, State};
use serde_json::Value;
use tracing::{info, warn};

#[derive(Debug, Clone)]
pub struct FloorInfo {
    pub id: String,
    pub name: String,
    pub level: i64,
    /// min x, min y, max x, max y of its vertices.
    pub bbox: [f64; 4],
}

#[derive(Debug, Clone)]
pub struct RoomInfo {
    pub id: String,
    pub floor: String,
    pub number: Option<String>,
    pub name: String,
    pub kind: house_plan::Kind,
    pub private: bool,
    pub outline: Vec<Point>,
}

/// The building's floors and rooms, and the model as the website serves it.
#[derive(Debug)]
pub struct Places {
    pub building_name: String,
    /// Lowest level first.
    pub floors: Vec<FloorInfo>,
    rooms: HashMap<String, RoomInfo>,
    /// Rooms in the model's order, floor by floor.
    order: Vec<String>,
    model: Model,
}

/// What a place query found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Found {
    One(String),
    /// Several fit: their IDs, in the building's order.
    Many(Vec<String>),
    None,
}

/// What a room is called when its name is not shown: its kind, in English.
pub fn kind_label(kind: house_plan::Kind) -> &'static str {
    use house_plan::Kind::*;
    match kind {
        Room | Unknown => "Room",
        Kitchen => "Kitchen",
        Bath => "Bathroom",
        Hall => "Hall",
        Stairs => "Stairs",
        Shop => "Shop",
        Storage => "Storage",
        Shaft => "Shaft",
        Passage => "Passage",
        Outdoor => "Outdoor area",
    }
}

impl Places {
    /// Reads and checks the model at `path`: refused (with the validator's errors logged)
    /// when it does not validate; its warnings are logged.
    pub fn load(path: &Path) -> Result<Places> {
        let model = house_plan::load(path)
            .with_context(|| format!("[building] model {}", path.display()))?;
        let issues = house_plan::validate(&model);
        let errors = issues
            .iter()
            .filter(|i| i.severity == Severity::Error)
            .count();
        for issue in &issues {
            match issue.severity {
                Severity::Error => tracing::error!("Building model: {issue}"),
                Severity::Warning => warn!("Building model: {issue}"),
            }
        }
        if errors > 0 {
            bail!(
                "[building] model {} does not validate ({errors} error(s), logged above)",
                path.display()
            );
        }
        let places = Places::from_model(model);
        info!(
            floors = places.floors.len(),
            rooms = places.rooms.len(),
            "Building model loaded"
        );
        Ok(places)
    }

    pub fn from_model(model: Model) -> Places {
        let mut floors = Vec::new();
        let mut rooms = HashMap::new();
        let mut order = Vec::new();
        for f in &model.floors {
            let mut bbox = [
                f64::INFINITY,
                f64::INFINITY,
                f64::NEG_INFINITY,
                f64::NEG_INFINITY,
            ];
            for p in f.vertices.values() {
                bbox = [
                    bbox[0].min(p[0]),
                    bbox[1].min(p[1]),
                    bbox[2].max(p[0]),
                    bbox[3].max(p[1]),
                ];
            }
            if f.vertices.is_empty() {
                bbox = [0.0; 4];
            }
            floors.push(FloorInfo {
                id: f.id.clone(),
                name: f.name.clone(),
                level: f.level,
                bbox,
            });
            for r in f.rooms.iter().filter(|r| r.state != State::Removed) {
                let outline = r
                    .outline
                    .iter()
                    .filter_map(|v| f.vertices.get(v).copied())
                    .collect();
                order.push(r.id.clone());
                rooms.insert(
                    r.id.clone(),
                    RoomInfo {
                        id: r.id.clone(),
                        floor: f.id.clone(),
                        number: r
                            .number
                            .as_deref()
                            .map(str::trim)
                            .filter(|n| !n.is_empty())
                            .map(str::to_owned),
                        name: r.name.trim().to_owned(),
                        kind: r.kind,
                        private: r.private,
                        outline,
                    },
                );
            }
        }
        floors.sort_by_key(|f| f.level);
        Places {
            building_name: model.building.name.clone(),
            floors,
            rooms,
            order,
            model,
        }
    }

    pub fn floor(&self, id: &str) -> Option<&FloorInfo> {
        self.floors.iter().find(|f| f.id == id)
    }

    pub fn room(&self, id: &str) -> Option<&RoomInfo> {
        self.rooms.get(id)
    }

    /// The rooms in the building's order.
    pub fn rooms(&self) -> impl Iterator<Item = &RoomInfo> {
        self.order.iter().filter_map(|id| self.rooms.get(id))
    }

    /// A floor or a room that is a place now.
    pub fn exists(&self, id: &str) -> bool {
        self.rooms.contains_key(id) || self.floor(id).is_some()
    }

    /// Whether `point` (metres) lies in the place: inside a room's outline, on a floor within
    /// half a metre of its outermost walls.
    pub fn fits(&self, id: &str, point: [f64; 2]) -> bool {
        if !(point[0].is_finite() && point[1].is_finite()) {
            return false;
        }
        if let Some(room) = self.room(id) {
            return geometry::point_in_polygon(point, &room.outline);
        }
        self.floor(id).is_some_and(|f| {
            let m = 0.5;
            point[0] >= f.bbox[0] - m
                && point[1] >= f.bbox[1] - m
                && point[0] <= f.bbox[2] + m
                && point[1] <= f.bbox[3] + m
        })
    }

    /// A room's own name as people see it: its number and name; a private room's name only
    /// for `reveal` ("Private room" instead), its number always. A numbered room without a
    /// name is its number; the kind stands in only when there is neither.
    pub fn room_name(&self, room: &RoomInfo, reveal: bool) -> String {
        let name = if room.private && !reveal {
            "Private room"
        } else if !room.name.is_empty() {
            &room.name
        } else if room.number.is_some() {
            ""
        } else {
            kind_label(room.kind)
        };
        match &room.number {
            Some(number) if name.is_empty() => number.clone(),
            Some(number) => format!("{number} {name}"),
            None => name.to_owned(),
        }
    }

    /// "1.03 Kitchen · 1st floor", "1st floor"; `None` for an ID that is no place (any more).
    pub fn label(&self, id: &str, reveal: bool) -> Option<String> {
        if let Some(room) = self.room(id) {
            let floor = self.floor(&room.floor).map_or("", |f| f.name.as_str());
            let name = self.room_name(room, reveal);
            return Some(if floor.is_empty() {
                name
            } else {
                format!("{name} · {floor}")
            });
        }
        self.floor(id).map(|f| f.name.clone())
    }

    /// The place `query` names (`#kitchen` in quick-add, `!loc 1.03`), case-insensitive: a
    /// floor's or a room's ID, a room number, then a whole name, then the start of a name. A
    /// private room is found by its ID and number only. Several at the first level that finds
    /// any: [`Found::Many`].
    pub fn resolve(&self, query: &str) -> Found {
        let q = query.trim().to_lowercase();
        if q.is_empty() {
            return Found::None;
        }
        let words = q.replace(['_', '-'], " ");
        let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
        let floor_ids = self.floors.iter().map(|f| f.id.as_str());
        let ids: Vec<String> = floor_ids
            .chain(self.order.iter().map(String::as_str))
            .filter(|id| id.to_lowercase() == q)
            .map(str::to_owned)
            .collect();
        let numbers =
            self.rooms_where(|r| r.number.as_deref().map(str::to_lowercase) == Some(q.clone()));
        let named = |name: &str| name.to_lowercase();
        let exact = {
            let mut found = self.floors_where(|f| !f.name.is_empty() && named(&f.name) == words);
            found.extend(
                self.rooms_where(|r| !r.private && !r.name.is_empty() && named(&r.name) == words),
            );
            found
        };
        let prefix = {
            let mut found =
                self.floors_where(|f| !f.name.is_empty() && named(&f.name).starts_with(&words));
            found.extend(self.rooms_where(|r| {
                !r.private && !r.name.is_empty() && named(&r.name).starts_with(&words)
            }));
            found
        };
        for found in [ids, numbers, exact, prefix] {
            match found.len() {
                0 => continue,
                1 => return Found::One(found.into_iter().next().unwrap_or_default()),
                _ => return Found::Many(found),
            }
        }
        Found::None
    }

    fn rooms_where(&self, keep: impl Fn(&RoomInfo) -> bool) -> Vec<String> {
        self.rooms()
            .filter(|r| keep(r))
            .map(|r| r.id.clone())
            .collect()
    }

    fn floors_where(&self, keep: impl Fn(&FloorInfo) -> bool) -> Vec<String> {
        self.floors
            .iter()
            .filter(|f| keep(f))
            .map(|f| f.id.clone())
            .collect()
    }

    /// The model for the website: the plan without what the house keeps for itself (underlays,
    /// notes, history, retired IDs, sources), without removed rooms, with every room existing
    /// and of probable shape (residents see no uncertainty). Private rooms keep their names for
    /// `admin` only.
    pub fn model_for(&self, admin: bool) -> Value {
        let mut model = self.model.clone();
        model.building.note.clear();
        model.history.clear();
        model.retired.clear();
        for f in &mut model.floors {
            f.underlays.clear();
            f.note.clear();
            f.rooms.retain(|r| r.state != State::Removed);
            for r in &mut f.rooms {
                r.note.clear();
                r.state = State::Existing;
                r.confidence = house_plan::Confidence::Probable;
                r.source = house_plan::Source::Inferred;
                if r.private && !admin {
                    r.name.clear();
                }
                r.extra.clear();
            }
            if let Some(edges) = &mut f.edges {
                for e in edges.values_mut() {
                    e.confidence = None;
                }
            }
            for o in &mut f.openings {
                o.note.clear();
                o.confidence = house_plan::Confidence::Probable;
            }
        }
        let mut value = serde_json::to_value(&model).unwrap_or(Value::Null);
        if let Some(doc) = value.as_object_mut() {
            for key in ["history", "retired"] {
                doc.remove(key);
            }
        }
        value
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A made-up two-floor house: a kitchen on each floor, a private bedroom, a hall; a removed
    /// shed. Room numbers on the first floor.
    pub(crate) const MODEL: &str = r#"{
  "schema": "house-plan/1",
  "building": { "id": "t", "name": "Test house", "variant": "current", "note": "secret note" },
  "floors": [
    { "id": "0", "name": "Ground floor", "level": 0,
      "vertices": { "a": [0, 0], "b": [4, 0], "c": [8, 0], "d": [0, 4], "e": [4, 4], "f": [8, 4], "g": [12, 0], "h": [12, 4] },
      "rooms": [
        { "id": "0-k", "stack": "k", "name": "Kitchen", "kind": "kitchen", "outline": ["a", "b", "e", "d"], "note": "keys under the mat" },
        { "id": "0-h", "stack": "h", "name": "Hall", "kind": "hall", "outline": ["b", "c", "f", "e"], "confidence": "unknown" },
        { "id": "0-s", "stack": "s", "name": "Shed", "kind": "outdoor", "outline": ["c", "g", "h", "f"], "state": "removed" }
      ] },
    { "id": "1", "name": "First floor", "level": 1,
      "vertices": { "a": [0, 0], "b": [4, 0], "c": [8, 0], "d": [0, 4], "e": [4, 4], "f": [8, 4] },
      "rooms": [
        { "id": "1-k", "stack": "k", "number": "1.01", "name": "Kitchen", "kind": "kitchen", "outline": ["a", "b", "e", "d"] },
        { "id": "1-b", "stack": "b", "number": "1.02", "name": "Kim's room", "kind": "room", "private": true, "outline": ["b", "c", "f", "e"] }
      ] }
  ]
}"#;

    pub(crate) fn places() -> Places {
        Places::from_model(house_plan::parse(MODEL).unwrap())
    }

    #[test]
    fn a_model_that_does_not_validate_stops_the_start() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("b.json");
        let broken = MODEL.replace(
            r#""outline": ["b", "c", "f", "e"], "confidence""#,
            r#""outline": ["b", "x", "f"], "confidence""#,
        );
        assert_ne!(broken, MODEL);
        std::fs::write(&path, broken).unwrap();
        let error = format!("{:#}", Places::load(&path).unwrap_err());
        assert!(error.contains("does not validate"), "{error}");
        std::fs::write(&path, MODEL).unwrap();
        assert_eq!(Places::load(&path).unwrap().floors.len(), 2);
    }

    #[test]
    fn places_resolve_by_id_number_name_and_prefix() {
        let p = places();
        assert_eq!(p.resolve("1-K"), Found::One("1-k".into()));
        assert_eq!(p.resolve("1.01"), Found::One("1-k".into()));
        assert_eq!(p.resolve("hall"), Found::One("0-h".into()));
        assert_eq!(p.resolve("first_floor"), Found::One("1".into()));
        assert_eq!(p.resolve("ha"), Found::One("0-h".into()));
        assert_eq!(
            p.resolve("kitchen"),
            Found::Many(vec!["0-k".into(), "1-k".into()])
        );
        // a private room by its number only; a removed room is no place
        assert_eq!(p.resolve("kim"), Found::None);
        assert_eq!(p.resolve("1.02"), Found::One("1-b".into()));
        assert_eq!(p.resolve("shed"), Found::None);
        assert!(!p.exists("0-s") && p.exists("0") && p.exists("1-b"));
    }

    #[test]
    fn labels_points_and_what_the_website_gets() {
        let p = places();
        assert_eq!(p.label("1-k", false).unwrap(), "1.01 Kitchen · First floor");
        assert_eq!(
            p.label("1-b", false).unwrap(),
            "1.02 Private room · First floor"
        );
        assert_eq!(
            p.label("1-b", true).unwrap(),
            "1.02 Kim's room · First floor"
        );
        assert_eq!(p.label("0", false).unwrap(), "Ground floor");
        assert_eq!(p.label("9-x", false), None);
        assert!(p.fits("0-k", [1.0, 1.0]) && !p.fits("0-k", [5.0, 1.0]));
        assert!(p.fits("0", [8.3, 4.2]) && !p.fits("0", [20.0, 1.0]));
        assert!(!p.fits("0-k", [f64::NAN, 1.0]));

        let resident = p.model_for(false).to_string();
        for gone in [
            "secret note",
            "keys under",
            "Kim's room",
            "Shed",
            "unknown",
            "history",
        ] {
            assert!(!resident.contains(gone), "{gone} in {resident}");
        }
        assert!(resident.contains("\"number\":\"1.02\""));
        assert!(p.model_for(true).to_string().contains("Kim's room"));
    }

    #[test]
    fn a_numbered_room_without_a_name_is_its_number() {
        let model = MODEL
            .replace(
                r#""number": "1.01", "name": "Kitchen""#,
                r#""number": "1.01", "name": """#,
            )
            .replace(r#""name": "Hall""#, r#""name": """#);
        let p = Places::from_model(house_plan::parse(&model).unwrap());
        assert_eq!(p.label("1-k", true).unwrap(), "1.01 · First floor");
        // neither number nor name: the kind
        assert_eq!(p.label("0-h", true).unwrap(), "Hall · Ground floor");
    }
}
