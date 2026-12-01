//! The single source of truth both interfaces read and write.
//!
//! State lives in memory and in `store/state.json` (a `persist::JsonFile`: every change is
//! saved under its lock); attachment files sit next to it in `store/attachments/`. Every
//! change bumps `State::version`, which the web interface polls and the Matrix side uses to
//! refresh task cards.

use std::path::{Path, PathBuf};

use anyhow::{anyhow, Context, Result};
use chrono::{DateTime, Utc};
use mxbot_common::persist::{self, IfDamaged, JsonFile, NotSaved};
use rand::RngCore;
use sha2::{Digest, Sha256};

use crate::model::{
    Attachment, CardRef, Change, ClaimReaction, Draft, HistoryKind, Session, State, Task, TaskId,
};

/// Browsers per person that stay signed in; older sessions are dropped.
const MAX_SESSIONS_PER_USER: usize = 8;
/// A web sign-in ends after this long, like its cookie (`Max-Age`).
pub const SESSION_DAYS: i64 = 400;

pub struct Store {
    state: JsonFile<State>,
    attachments_dir: PathBuf,
}

/// What an update did.
pub struct Updated {
    pub task: Task,
    /// History entries it added (empty: nothing changed).
    pub changes: Vec<(Change, HistoryKind)>,
}

pub fn random_hex(bytes: usize) -> String {
    let mut buf = vec![0u8; bytes];
    rand::thread_rng().fill_bytes(&mut buf);
    hex::encode(buf)
}

pub fn hash_token(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

impl Store {
    pub async fn open(store_dir: &Path) -> Result<Store> {
        // A damaged file stops the start: it holds the house's tasks.
        let state = JsonFile::open(store_dir.join("state.json"), IfDamaged::Fail).await?;
        let attachments_dir = store_dir.join("attachments");
        tokio::fs::create_dir_all(&attachments_dir)
            .await
            .with_context(|| format!("Creating {}", attachments_dir.display()))?;
        Ok(Store {
            state,
            attachments_dir,
        })
    }

    /// Look at the state: `f` runs under the lock every change takes, keep it short.
    pub fn read<R>(&self, f: impl FnOnce(&State) -> R) -> R {
        self.state.read(f)
    }

    /// Apply `f`, which says whether it changed something; a change bumps the version and is
    /// saved. A failed save is logged: the change stays and the next one saves it.
    async fn change<R>(&self, f: impl FnOnce(&mut State) -> (R, bool)) -> R {
        self.state
            .change(|state| {
                let (value, changed) = f(state);
                if changed {
                    state.version += 1;
                }
                value
            })
            .await
            .unwrap_or_else(NotSaved::logged)
    }

    pub async fn create(&self, draft: Draft, actor: &str, now: DateTime<Utc>) -> Task {
        self.change(|state| {
            state.next_id = state
                .next_id
                .max(state.tasks.keys().max().copied().unwrap_or(0))
                + 1;
            let task = Task::new(state.next_id, draft, actor, now);
            state.tasks.insert(task.id, task.clone());
            (task, true)
        })
        .await
    }

    /// Apply `changes` in order. Changes that turn out to be no-ops are
    /// dropped from the result.
    pub async fn update(
        &self,
        id: TaskId,
        actor: &str,
        changes: Vec<Change>,
        now: DateTime<Utc>,
    ) -> Result<Updated> {
        self.change(|state| {
            let Some(task) = state.tasks.get_mut(&id) else {
                return (Err(anyhow!("There is no task #{id}.")), false);
            };
            let mut applied = Vec::new();
            for change in changes {
                if let Some(kind) = task.apply(change.clone(), actor, now) {
                    applied.push((change, kind));
                }
            }
            let changed = !applied.is_empty();
            let updated = Updated {
                task: task.clone(),
                changes: applied,
            };
            (Ok(updated), changed)
        })
        .await
    }

    pub async fn set_card(&self, id: TaskId, card: CardRef) {
        self.change(|state| match state.tasks.get_mut(&id) {
            Some(task) => {
                task.card = Some(card);
                ((), true)
            }
            None => ((), false),
        })
        .await
    }

    pub async fn remember_names(&self, names: impl IntoIterator<Item = (String, String)>) {
        self.change(|state| {
            let mut changed = false;
            for (id, name) in names {
                if state.members.get(&id) != Some(&name) {
                    state.members.insert(id, name);
                    changed = true;
                }
            }
            ((), changed)
        })
        .await
    }

    // ── Claim reactions ───────────────────────────────────────────────────────

    pub async fn remember_claim(&self, reaction_id: String, claim: ClaimReaction) {
        self.change(|state| {
            state.claim_reactions.insert(reaction_id, claim);
            // Forget reactions on closed tasks; they can no longer matter.
            let open: Vec<TaskId> = state
                .tasks
                .values()
                .filter(|t| t.is_open())
                .map(|t| t.id)
                .collect();
            state.claim_reactions.retain(|_, c| open.contains(&c.task));
            ((), true)
        })
        .await
    }

    pub async fn take_claim(&self, reaction_id: &str) -> Option<ClaimReaction> {
        self.change(|state| {
            let claim = state.claim_reactions.remove(reaction_id);
            let changed = claim.is_some();
            (claim, changed)
        })
        .await
    }

    // ── Reminder bookkeeping ──────────────────────────────────────────────────

    pub async fn mark_reminded(&self, ids: &[TaskId], day: chrono::NaiveDate) {
        self.change(|state| {
            for id in ids {
                if let Some(t) = state.tasks.get_mut(id) {
                    t.last_reminded = Some(day);
                }
            }
            state.last_digest = Some(day);
            ((), true)
        })
        .await
    }

    pub async fn mark_weekly(&self, day: chrono::NaiveDate) {
        self.change(|state| {
            state.last_weekly = Some(day);
            ((), true)
        })
        .await
    }

    // ── Web sessions ──────────────────────────────────────────────────────────

    /// A new sign-in token for `user_id`; only its hash is kept.
    pub async fn new_session(&self, user_id: &str, now: DateTime<Utc>) -> String {
        let token = random_hex(32);
        self.change(|state| {
            state.sessions.push(Session {
                token_hash: hash_token(&token),
                user_id: user_id.to_owned(),
                created_at: now,
            });
            let mine: Vec<usize> = state
                .sessions
                .iter()
                .enumerate()
                .filter(|(_, s)| s.user_id == user_id)
                .map(|(i, _)| i)
                .collect();
            if mine.len() > MAX_SESSIONS_PER_USER {
                let drop = mine[0];
                state.sessions.remove(drop);
            }
            ((), true)
        })
        .await;
        token
    }

    /// The user of a web session that hasn't expired by `now`.
    pub async fn session_user(&self, token: &str, now: DateTime<Utc>) -> Option<String> {
        let hash = hash_token(token);
        self.state.read(|state| {
            state
                .sessions
                .iter()
                .find(|s| s.token_hash == hash)
                .filter(|s| now - s.created_at < chrono::Duration::days(SESSION_DAYS))
                .map(|s| s.user_id.clone())
        })
    }

    /// Sign `user_id` out everywhere; returns how many sessions ended.
    pub async fn revoke_sessions(&self, user_id: &str) -> usize {
        self.change(|state| {
            let before = state.sessions.len();
            state.sessions.retain(|s| s.user_id != user_id);
            let n = before - state.sessions.len();
            (n, n > 0)
        })
        .await
    }

    pub async fn end_session(&self, token: &str) {
        let hash = hash_token(token);
        self.change(|state| {
            state.sessions.retain(|s| s.token_hash != hash);
            ((), true)
        })
        .await
    }

    // ── Attachments ───────────────────────────────────────────────────────────

    /// Store attachment bytes; the caller then adds it with
    /// `Change::AddAttachment`.
    pub async fn save_attachment(
        &self,
        file_name: &str,
        mime: &str,
        data: &[u8],
        added_by: &str,
        now: DateTime<Utc>,
    ) -> Result<Attachment> {
        let id = random_hex(12);
        persist::save_bytes_atomic(&self.attachments_dir.join(&id), data)
            .await
            .context("Writing attachment")?;
        Ok(Attachment {
            id,
            file_name: sanitize_file_name(file_name),
            mime: mime.to_owned(),
            size: data.len() as u64,
            added_by: added_by.to_owned(),
            added_at: now,
        })
    }

    pub async fn attachment(&self, id: &str) -> Option<(Attachment, Vec<u8>)> {
        // IDs are hex we generated; anything else never touches the disk.
        if id.is_empty() || !id.chars().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        let meta = self.state.read(|state| {
            state
                .tasks
                .values()
                .flat_map(|t| &t.attachments)
                .find(|a| a.id == id)
                .cloned()
        })?;
        let data = tokio::fs::read(self.attachments_dir.join(id)).await.ok()?;
        Some((meta, data))
    }
}

fn sanitize_file_name(name: &str) -> String {
    let name: String = name
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
        .chars()
        .filter(|c| !c.is_control())
        .take(80)
        .collect();
    if name.trim().is_empty() {
        "photo".to_owned()
    } else {
        name
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Status;

    fn now() -> DateTime<Utc> {
        Utc::now()
    }

    /// `state.json` as the image before this one leaves it, every field set.
    fn every_field() -> serde_json::Value {
        serde_json::json!({
            "next_id": 2,
            "tasks": {"1": {
                "id": 1,
                "title": "Fix the tap",
                "description": "It drips",
                "status": "waiting",
                "priority": "urgent",
                "location": "Kitchen",
                "category": "Plumbing",
                "assignee": "@alice:example.org",
                "waiting_on": "the landlord",
                "due": "2026-12-05",
                "created_by": "@bob:example.org",
                "created_at": "2026-11-29T10:00:00Z",
                "updated_at": "2026-11-30T10:00:00Z",
                "closed_at": "2026-11-30T09:00:00Z",
                "closed_by": "@bob:example.org",
                "attachments": [{
                    "id": "0a1b2c", "file_name": "tap.jpg", "mime": "image/jpeg", "size": 3,
                    "added_by": "@bob:example.org", "added_at": "2026-11-29T10:01:00Z"
                }],
                "history": [
                    {"at": "2026-11-29T10:00:00Z", "actor": "@bob:example.org", "kind": "created"},
                    {"at": "2026-11-29T10:02:00Z", "actor": "@bob:example.org", "kind": "comment", "text": "Cold water"},
                    {"at": "2026-11-29T10:03:00Z", "actor": "@alice:example.org", "kind": "changed", "what": "status → Waiting"},
                    {"at": "2026-11-29T10:01:00Z", "actor": "@bob:example.org", "kind": "attachment", "file_name": "tap.jpg"}
                ],
                "card": {"room_id": "!house:example.org", "event_id": "$card"},
                "last_reminded": "2026-11-30"
            }},
            "sessions": [{
                "token_hash": hash_token("token-of-alice"),
                "user_id": "@alice:example.org",
                "created_at": "2026-11-29T12:00:00Z"
            }],
            "claim_reactions": {"$claim": {"task": 1, "user_id": "@alice:example.org"}},
            "members": {"@alice:example.org": "Alice", "@bob:example.org": "Bob"},
            "version": 7,
            "last_digest": "2026-11-30",
            "last_weekly": "2026-11-29"
        })
    }

    #[tokio::test]
    async fn a_state_file_with_every_field_the_image_before_wrote_is_carried_on() {
        let before = every_field();
        // every field is one the image before knows
        let parsed: State = serde_json::from_value(before.clone()).unwrap();
        assert_eq!(serde_json::to_value(&parsed).unwrap(), before);

        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("state.json"), before.to_string()).unwrap();
        let store = Store::open(dir.path()).await.unwrap();
        let at = |s: &str| s.parse::<DateTime<Utc>>().unwrap();
        // the sign-in stays, the claim tap is remembered once
        assert_eq!(
            store
                .session_user("token-of-alice", at("2026-12-01T12:00:00Z"))
                .await
                .as_deref(),
            Some("@alice:example.org")
        );
        let claim = store.take_claim("$claim").await.unwrap();
        assert_eq!(
            (claim.task, claim.user_id.as_str()),
            (1, "@alice:example.org")
        );
        assert!(store.take_claim("$claim").await.is_none());
        // numbers keep counting
        let task = store
            .create(
                Draft {
                    title: "Oil the door".into(),
                    ..Default::default()
                },
                "@bob:example.org",
                at("2026-12-01T12:00:00Z"),
            )
            .await;
        assert_eq!(task.id, 3);

        // a restart: what the file has now
        drop(store);
        let saved: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(dir.path().join("state.json")).unwrap())
                .unwrap();
        assert_eq!(
            saved["tasks"]["1"], before["tasks"]["1"],
            "the task as it was"
        );
        assert_eq!(saved["claim_reactions"], serde_json::json!({}));
        assert_eq!(saved["sessions"], before["sessions"]);
        assert_eq!(saved["members"], before["members"]);
        assert_eq!(saved["version"], 9, "two changes");
        assert_eq!(saved["last_digest"], "2026-11-30");
        assert_eq!(saved["last_weekly"], "2026-11-29");
        assert_eq!(saved["next_id"], 3);
        let reopened = Store::open(dir.path()).await.unwrap();
        assert!(reopened.take_claim("$claim").await.is_none());
        // the entry is there, its bytes are not in this test's store
        assert!(reopened.attachment("0a1b2c").await.is_none());
    }

    #[tokio::test]
    async fn changes_persist_and_bump_the_version() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).await.unwrap();
        let draft = Draft {
            title: "Fix tap".into(),
            ..Default::default()
        };
        let task = store.create(draft, "@a:x", now()).await;
        assert_eq!(task.id, 1);
        let v1 = store.read(|s| s.version);

        let up = store
            .update(
                1,
                "@a:x",
                vec![
                    Change::Status(Status::Done, None),
                    Change::Status(Status::Done, None),
                ],
                now(),
            )
            .await
            .unwrap();
        assert_eq!(up.changes.len(), 1, "the repeat is a no-op");
        assert!(store.read(|s| s.version) > v1);

        let reopened = Store::open(dir.path()).await.unwrap();
        assert_eq!(reopened.read(|s| s.tasks[&1].status), Status::Done);
        assert!(store.update(99, "@a:x", vec![], now()).await.is_err());
    }

    #[tokio::test]
    async fn ids_keep_counting_after_restarts() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).await.unwrap();
        for title in ["a", "b"] {
            store
                .create(
                    Draft {
                        title: title.into(),
                        ..Default::default()
                    },
                    "@a:x",
                    now(),
                )
                .await;
        }
        let store = Store::open(dir.path()).await.unwrap();
        let t = store
            .create(
                Draft {
                    title: "c".into(),
                    ..Default::default()
                },
                "@a:x",
                now(),
            )
            .await;
        assert_eq!(t.id, 3);
    }

    #[tokio::test]
    async fn sessions_store_only_hashes_and_can_be_revoked() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).await.unwrap();
        let token = store.new_session("@a:x", now()).await;
        assert_eq!(
            store.session_user(&token, now()).await.as_deref(),
            Some("@a:x")
        );
        assert!(!std::fs::read_to_string(dir.path().join("state.json"))
            .unwrap()
            .contains(&token));
        assert_eq!(store.session_user("nope", now()).await, None);

        for _ in 0..MAX_SESSIONS_PER_USER {
            store.new_session("@a:x", now()).await;
        }
        assert_eq!(
            store.session_user(&token, now()).await,
            None,
            "oldest dropped"
        );
        assert_eq!(store.revoke_sessions("@a:x").await, MAX_SESSIONS_PER_USER);
    }

    #[tokio::test]
    async fn sessions_expire_like_their_cookie() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).await.unwrap();
        let token = store.new_session("@a:x", now()).await;
        let later = |days| now() + chrono::Duration::days(days);
        assert!(store
            .session_user(&token, later(SESSION_DAYS - 1))
            .await
            .is_some());
        assert!(store
            .session_user(&token, later(SESSION_DAYS))
            .await
            .is_none());
    }

    #[tokio::test]
    async fn attachments_round_trip_and_reject_odd_ids() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).await.unwrap();
        store
            .create(
                Draft {
                    title: "t".into(),
                    ..Default::default()
                },
                "@a:x",
                now(),
            )
            .await;
        let att = store
            .save_attachment("../../etc/passwd.jpg", "image/jpeg", b"img", "@a:x", now())
            .await
            .unwrap();
        assert_eq!(att.file_name, "passwd.jpg");
        store
            .update(1, "@a:x", vec![Change::AddAttachment(att.clone())], now())
            .await
            .unwrap();

        let (meta, data) = store.attachment(&att.id).await.unwrap();
        assert_eq!(
            (meta.mime.as_str(), data.as_slice()),
            ("image/jpeg", &b"img"[..])
        );
        assert!(store.attachment("../state.json").await.is_none());
    }
}
