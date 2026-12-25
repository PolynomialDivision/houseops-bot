//! Configuration: `[house]`, `[web]`, `[building]`, `[directory]`, `[reminders]` plus the
//! shared Matrix sections.

use std::path::PathBuf;

use anyhow::{bail, Result};
use mxbot_common::{
    clock::Zone,
    config::{AllowList, MatrixConfig, SecurityConfig, TimeOfDay},
    directory::DirectoryConfig,
};
use serde::{Deserialize, Serialize};

#[derive(Deserialize)]
pub struct Config {
    pub matrix: MatrixConfig,
    #[serde(default)]
    pub security: SecurityConfig,
    pub house: HouseConfig,
    #[serde(default)]
    pub web: Option<WebConfig>,
    /// The building model; without it places are words (`[house] locations`) and there is no
    /// house view.
    #[serde(default)]
    pub building: Option<BuildingConfig>,
    /// The house directory: who is who, the working groups. Without it people are their
    /// Matrix accounts and there are no groups.
    #[serde(default)]
    pub directory: Option<DirectoryConfig>,
    #[serde(default)]
    pub reminders: ReminderConfig,
}

#[derive(Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct HouseConfig {
    /// The house room: item cards live here, and items can be reported here.
    pub room_id: String,
    /// Shown on the website.
    #[serde(default = "default_house_name")]
    pub name: String,
    /// Places in words, without a building model (free text is allowed too).
    #[serde(default = "default_locations")]
    pub locations: Vec<String>,
    /// Kinds of items. `key` is what `#tags` match (the labels work too).
    #[serde(default = "default_kinds")]
    pub kinds: Vec<Kind>,
    /// The kind of an item reported without one; else the first.
    #[serde(default = "default_kind")]
    pub default_kind: String,
    /// The house's time zone (when the check-in goes out, what "today" is); without it `TZ`,
    /// else Europe/Berlin (`Zone::or_env`).
    #[serde(default)]
    pub timezone: Option<Zone>,
}

#[derive(Deserialize, Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Kind {
    /// Short key used in `#tags` and stored on items, e.g. "damage".
    pub key: String,
    pub label: String,
    /// The label on the website in German; without it `label`.
    #[serde(default)]
    pub label_de: Option<String>,
    /// The same in Ukrainian.
    #[serde(default)]
    pub label_uk: Option<String>,
    pub emoji: String,
}

impl HouseConfig {
    pub fn kind(&self, key: &str) -> Option<&Kind> {
        self.kinds.iter().find(|c| c.key == key)
    }

    /// The kind of an item reported without one.
    pub fn fallback_kind(&self) -> String {
        if self.kind(&self.default_kind).is_some() {
            self.default_kind.clone()
        } else {
            self.kinds
                .first()
                .map_or_else(|| "task".to_owned(), |k| k.key.clone())
        }
    }

    pub fn validate(&self) -> Result<()> {
        if self.kinds.is_empty() {
            bail!("[house] kinds: at least one");
        }
        let mut keys = std::collections::HashSet::new();
        for k in &self.kinds {
            let valid = !k.key.is_empty()
                && k.key
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
            if !valid {
                bail!("[house] kinds: key {:?} (a-z, 0-9 and _ only)", k.key);
            }
            if !keys.insert(k.key.as_str()) {
                bail!("[house] kinds: key {:?} twice", k.key);
            }
        }
        Ok(())
    }
}

fn default_house_name() -> String {
    "House".to_owned()
}

fn default_kind() -> String {
    "task".to_owned()
}

fn default_locations() -> Vec<String> {
    [
        "Kitchen",
        "Bathroom",
        "Hallway",
        "Staircase",
        "Cellar",
        "Garden",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect()
}

/// Kinds about the building (cleaning, shopping and the calendar are other bots').
pub fn default_kinds() -> Vec<Kind> {
    [
        ("damage", "Damage", "Schaden", "Пошкодження", "💥"),
        ("fault", "Fault", "Störung", "Несправність", "⚠️"),
        ("repair", "Repair", "Reparatur", "Ремонт", "🔧"),
        ("task", "Task", "Aufgabe", "Завдання", "📋"),
        (
            "maintenance",
            "Maintenance",
            "Wartung",
            "Обслуговування",
            "🛠️",
        ),
    ]
    .into_iter()
    .map(|(key, label, de, uk, emoji)| Kind {
        key: key.to_owned(),
        label: label.to_owned(),
        label_de: Some(de.to_owned()),
        label_uk: Some(uk.to_owned()),
        emoji: emoji.to_owned(),
    })
    .collect()
}

/// The website, behind the house's reverse proxy with forward auth (src/web.rs).
#[derive(Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct WebConfig {
    /// Address the website listens on, e.g. "0.0.0.0:8093".
    pub bind_addr: String,
    /// Public base URL, e.g. "https://house.example.org".
    pub public_url: String,
    /// Groups (X-House-Groups) whose members may use it: `"all"` (everyone the proxy lets
    /// in) or a list; an empty list lets nobody in but `admin_groups`. Required.
    #[serde(default)]
    pub allowed_groups: AllowList<String>,
    /// Groups whose members are the website's admins (delete items, devices, maintenance,
    /// responsibilities, settings, QR codes).
    #[serde(default)]
    pub admin_groups: Vec<String>,
    /// The house's start page for the house bar; without it public_url's parent domain.
    #[serde(default)]
    pub home_url: Option<String>,
    /// Its name in the house bar; without it from its address.
    #[serde(default)]
    pub home_name: Option<String>,
}

impl WebConfig {
    pub fn validate(&self) -> Result<()> {
        if !(self.public_url.starts_with("https://") || self.public_url.starts_with("http://")) {
            bail!("[web] public_url must be the website's http(s) address");
        }
        if self.bind_addr.parse::<std::net::SocketAddr>().is_err() {
            bail!("[web] bind_addr {:?} is not ip:port", self.bind_addr);
        }
        if !self.allowed_groups.is_set() {
            bail!(
                "[web] allowed_groups is not set: the groups that may use the website, or \"all\""
            );
        }
        Ok(())
    }

    pub fn public_url(&self) -> String {
        self.public_url.trim_end_matches('/').to_owned()
    }
}

#[derive(Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct BuildingConfig {
    /// The `house-plan/1` model, read at the start (a read-only volume).
    pub model: PathBuf,
}

/// Defaults for the runtime reminder settings.
#[derive(Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct ReminderConfig {
    #[serde(default = "yes")]
    pub digest_enabled: bool,
    #[serde(default = "default_digest_time")]
    pub digest_time: TimeOfDay,
    /// An item someone has taken, untouched this many days, counts as stuck.
    #[serde(default = "default_stale_days")]
    pub stale_days: u32,
    #[serde(default = "yes")]
    pub weekly_enabled: bool,
    #[serde(default = "default_weekly_day")]
    pub weekly_day: String,
    #[serde(default = "default_weekly_time")]
    pub weekly_time: TimeOfDay,
    /// Notify the whole room when an urgent item is reported.
    #[serde(default = "yes")]
    pub urgent_pings_room: bool,
}

impl Default for ReminderConfig {
    fn default() -> Self {
        Self {
            digest_enabled: true,
            digest_time: default_digest_time(),
            stale_days: default_stale_days(),
            weekly_enabled: true,
            weekly_day: default_weekly_day(),
            weekly_time: default_weekly_time(),
            urgent_pings_room: true,
        }
    }
}

fn yes() -> bool {
    true
}
fn default_digest_time() -> TimeOfDay {
    TimeOfDay::new(9, 0)
}
fn default_stale_days() -> u32 {
    7
}
fn default_weekly_day() -> String {
    "sunday".to_owned()
}
fn default_weekly_time() -> TimeOfDay {
    TimeOfDay::new(18, 0)
}

/// Runtime settings (`!admin set <key> <value>`, the website's settings), persisted in
/// `store/settings.json`; `[reminders]` provides the defaults.
#[derive(Serialize, Deserialize, Clone)]
pub struct Settings {
    pub digest_enabled: bool,
    pub digest_time: TimeOfDay,
    pub stale_days: u32,
    pub weekly_enabled: bool,
    pub weekly_day: String,
    pub weekly_time: TimeOfDay,
    pub urgent_pings_room: bool,
}

impl Settings {
    pub fn from_config(c: &ReminderConfig) -> Self {
        Self {
            digest_enabled: c.digest_enabled,
            digest_time: c.digest_time,
            stale_days: c.stale_days,
            weekly_enabled: c.weekly_enabled,
            weekly_day: c.weekly_day.clone(),
            weekly_time: c.weekly_time,
            urgent_pings_room: c.urgent_pings_room,
        }
    }
}

pub const ADMIN_HELP: &str = "Settings: digest_enabled, digest_time (HH:MM), stale_days, \
weekly_enabled, weekly_day, weekly_time, urgent_pings_room";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_minimal_house_gets_building_kinds() {
        let house: HouseConfig = toml::from_str("room_id = \"!r:x\"").unwrap();
        assert_eq!(house.name, "House");
        assert_eq!(house.kind("damage").unwrap().emoji, "💥");
        assert_eq!(house.fallback_kind(), "task");
        assert!(house.validate().is_ok());
        let odd: HouseConfig = toml::from_str(
            "room_id = \"!r:x\"\n[[kinds]]\nkey = \"Bad Key\"\nlabel = \"x\"\nemoji = \"x\"",
        )
        .unwrap();
        assert!(odd.validate().is_err());
        assert!(toml::from_str::<HouseConfig>("room_id = \"!r:x\"\ncategories = []").is_err());

        let settings = Settings::from_config(&toml::from_str("").unwrap());
        assert!(settings.digest_enabled);
        assert_eq!(settings.stale_days, 7);
    }

    #[test]
    fn the_example_config_parses_and_the_website_needs_its_groups() {
        let config: Config = toml::from_str(include_str!("../config.example.toml")).unwrap();
        assert_eq!(config.house.kinds.len(), 5);
        let web = config.web.unwrap();
        web.validate().unwrap();
        assert_eq!(web.admin_groups, ["house-admins"]);
        assert!(config.building.is_none() && config.directory.is_none());
        let full = include_str!("../config.example.toml")
            .replace("# [building]\n# model", "[building]\nmodel")
            .replace("# [directory]\n# url", "[directory]\nurl");
        let config: Config = toml::from_str(&full).unwrap();
        assert!(config.building.is_some() && config.directory.is_some());

        let mut open = web.clone();
        open.allowed_groups = AllowList::Unset;
        assert!(open.validate().is_err());
        open.allowed_groups = AllowList::All;
        open.public_url = "house.example.org".into();
        assert!(open.validate().is_err());
    }
}
