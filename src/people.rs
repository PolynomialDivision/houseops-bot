//! Who is who: the house directory (`[directory]`, mxbot-common's reader) gives the people,
//! their Matrix accounts and the working groups; without it a person is their Matrix account
//! and there are no groups. Names come from the directory, else from the house room.
//!
//! A person is stored by the Matrix account the bots write to them at (the directory's
//! contact: their preferred account, else their house account), so an item taken on the
//! website shows the same person as one taken with ✋ in the room.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, RwLock},
};

use mxbot_common::{
    directory::{self, Directory, Snapshot},
    matrix_sdk::ruma::UserId,
    supervise::Alive,
    web::WebPerson,
};
use serde::Serialize;
use tracing::warn;

use crate::domain::localpart;

/// The last good read of the directory; `None` without one (yet).
#[derive(Clone, Default)]
pub struct People(Arc<RwLock<Option<Arc<Snapshot>>>>);

/// Someone to pick on the website.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Pick {
    /// The Matrix ID items are assigned to.
    pub id: String,
    pub name: String,
    /// Their working groups (directory only).
    pub groups: Vec<String>,
}

impl People {
    pub fn snapshot(&self) -> Option<Arc<Snapshot>> {
        self.0.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn set(&self, snapshot: Snapshot) {
        *self.0.write().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(snapshot));
    }

    /// A name for `user`: the directory's for the person owning that account, the house
    /// room's (`members`), else the localpart.
    pub fn name_of(&self, user: &str, members: &BTreeMap<String, String>) -> String {
        if let (Some(s), Ok(id)) = (self.snapshot(), UserId::parse(user)) {
            if let Some(p) = s.people.owner_of(&id).filter(|p| !p.name.is_empty()) {
                return p.name.clone();
            }
        }
        members
            .get(user)
            .cloned()
            .unwrap_or_else(|| localpart(user).to_owned())
    }

    /// Where the website's visitor is in Matrix: the directory's contact for the person with
    /// their id (and the same login, active), else their house account. `None`: neither.
    pub fn web_account(&self, person: &WebPerson) -> Option<String> {
        let snapshot = self.snapshot();
        let resident = snapshot.as_deref().and_then(|s| {
            let r = s.people.by_id(&person.uid)?;
            (r.active && r.username == person.login).then_some((s, r))
        });
        match resident.and_then(|(s, r)| s.people.contact(r).account().map(|a| a.to_string())) {
            Some(account) => Some(account),
            None => person.house_account.as_ref().map(|a| a.to_string()),
        }
    }

    /// The groups that exist (directory only).
    pub fn groups(&self) -> BTreeSet<String> {
        self.snapshot()
            .map(|s| s.groups.clone())
            .unwrap_or_default()
    }

    pub fn has_group(&self, group: &str) -> bool {
        self.snapshot().is_some_and(|s| s.has_group(group))
    }

    /// Where to write to the active members of `group`.
    pub fn group_accounts(&self, group: &str) -> Vec<String> {
        let Some(s) = self.snapshot() else {
            return Vec::new();
        };
        s.people
            .members(group)
            .filter_map(|p| s.people.contact(p).account().map(|a| a.to_string()))
            .collect()
    }

    /// Everyone to pick from: the directory's active people, else who is in the house room
    /// (`members`), by name.
    pub fn picks(&self, members: &BTreeMap<String, String>) -> Vec<Pick> {
        let mut picks: Vec<Pick> = match self.snapshot() {
            Some(s) => s
                .people
                .active()
                .filter_map(|p| {
                    let id = s.people.contact(p).account()?.to_string();
                    let name = if p.name.is_empty() {
                        p.username.clone()
                    } else {
                        p.name.clone()
                    };
                    Some(Pick {
                        id,
                        name,
                        groups: p.groups.iter().cloned().collect(),
                    })
                })
                .collect(),
            None => members
                .iter()
                .map(|(id, name)| Pick {
                    id: id.clone(),
                    name: name.clone(),
                    groups: Vec::new(),
                })
                .collect(),
        };
        picks.sort_by_key(|p| p.name.to_lowercase());
        picks
    }
}

/// Read the directory now and every `refresh_minutes` into `people`. A directory that is down
/// is another service's outage (`Alive::unavailable`); one that refuses the bot is a failure.
/// Either way the last answer stays.
pub async fn run(directory: Directory, people: People, alive: Alive) {
    let refresh = directory.config().refresh();
    alive.expect_every(refresh);
    loop {
        match directory.snapshot().await {
            Ok(snapshot) => {
                alive.ok();
                people.set(snapshot);
            }
            Err(e) => {
                warn!("Directory: {e:#}; keeping the last answer");
                if directory::is_outage(&e) {
                    alive.unavailable(format!("directory: {e:#}"));
                } else {
                    alive.failed(format!("directory: {e:#}"));
                }
            }
        }
        tokio::time::sleep(refresh).await;
    }
}
