use std::{
    fmt::Write,
    fs,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use chrono::{DateTime, Utc};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{
    core::{
        plan::plan,
        project::resolve_project,
        status::{self, Status},
    },
    database::sqlite,
    git::repo::{self, WorkingTreeSnapshot},
};

const SESSION_MAX_AGE: Duration = Duration::from_secs(7 * 24 * 60 * 60);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HookEvent {
    SessionStart,
    Stop,
}

impl HookEvent {
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "SessionStart" | "session-start" => Some(Self::SessionStart),
            "Stop" | "stop" => Some(Self::Stop),
            _ => None,
        }
    }
}

/// JSON payload sent on stdin by Claude Code and Codex hooks.
#[derive(Debug, Default, Deserialize)]
pub struct HookPayload {
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub hook_event_name: Option<String>,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub stop_hook_active: Option<bool>,
}

pub enum HookResult {
    /// Exit quietly with no output.
    Silent,
    /// Inject this project's status at session start.
    SessionContext(Box<Status>),
    /// Block the stop once and remind the agent to log an update.
    Block {
        project_name: String,
        open_plan_ids: Vec<i64>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SessionBaseline {
    project_id: String,
    started_at: DateTime<Utc>,
    latest_update_id: Option<String>,
    head: Option<String>,
    dirty_hash: Option<String>,
    #[serde(default)]
    prompted_fingerprint: Option<String>,
}

/// Default folder for per-session hook baselines: `<data_local_dir>/trail/hook-sessions`.
pub fn default_state_dir() -> Option<PathBuf> {
    dirs::data_local_dir().map(|dir| dir.join("trail").join("hook-sessions"))
}

/// Evaluates a Claude Code or Codex hook payload and returns what Trail should emit.
/// Never returns an error to the caller: unknown events, missing projects, or bad
/// session files degrade to `HookResult::Silent` so hooks never break an agent session.
pub fn handle_hook(
    conn: &Connection,
    fallback_cwd: &Path,
    state_dir: Option<&Path>,
    event_override: Option<HookEvent>,
    payload: &HookPayload,
) -> HookResult {
    let event = event_override.or_else(|| {
        payload
            .hook_event_name
            .as_deref()
            .and_then(HookEvent::parse)
    });
    let Some(event) = event else {
        return HookResult::Silent;
    };

    let cwd = payload
        .cwd
        .as_deref()
        .filter(|path| !path.trim().is_empty())
        .map(Path::new)
        .unwrap_or(fallback_cwd);

    let Ok(project) = resolve_project(conn, cwd, None) else {
        return HookResult::Silent;
    };

    let session_id = payload
        .session_id
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty());

    match event {
        HookEvent::SessionStart => handle_session_start(
            conn,
            &project,
            state_dir,
            session_id,
            payload.source.as_deref(),
        ),
        HookEvent::Stop => handle_stop(
            conn,
            &project,
            state_dir,
            session_id,
            payload.stop_hook_active.unwrap_or(false),
        ),
    }
}

fn handle_session_start(
    conn: &Connection,
    project: &crate::types::project::Project,
    state_dir: Option<&Path>,
    session_id: Option<&str>,
    source: Option<&str>,
) -> HookResult {
    let Ok(status) = status::status(conn, project) else {
        return HookResult::Silent;
    };

    if let (Some(dir), Some(session_id)) = (state_dir, session_id) {
        prune_old_sessions(dir);
        let preserve_existing = matches!(source, Some("compact" | "resume"))
            && load_baseline(dir, session_id, &project.id).is_some();
        if !preserve_existing
            && let Some(snapshot) = repo::working_tree_snapshot(Path::new(&project.directory))
        {
            let baseline = SessionBaseline {
                project_id: project.id.clone(),
                started_at: Utc::now(),
                latest_update_id: status.latest_update.as_ref().map(|u| u.id.clone()),
                head: snapshot.head,
                dirty_hash: snapshot.dirty_hash,
                prompted_fingerprint: None,
            };
            save_baseline(dir, session_id, &project.id, &baseline);
        }
    }

    HookResult::SessionContext(Box::new(status))
}

fn handle_stop(
    conn: &Connection,
    project: &crate::types::project::Project,
    state_dir: Option<&Path>,
    session_id: Option<&str>,
    stop_hook_active: bool,
) -> HookResult {
    let project_dir = Path::new(&project.directory);
    let Some(snapshot) = repo::working_tree_snapshot(project_dir) else {
        return HookResult::Silent;
    };

    let Ok(updates) = sqlite::get_updates(conn, &project.id) else {
        return HookResult::Silent;
    };
    let latest_update = updates.into_iter().next();

    let baseline = state_dir
        .zip(session_id)
        .and_then(|(dir, id)| load_baseline(dir, id, &project.id))
        .filter(|base| base.project_id == project.id);

    // If a new update was logged since the baseline, advance the baseline to the
    // current tree so follow-up read-only turns stay quiet while later edits still trigger.
    if let (Some(base), Some(latest)) = (&baseline, &latest_update) {
        let is_new = base.latest_update_id.as_deref() != Some(latest.id.as_str())
            && latest.created_at + chrono::Duration::seconds(2) >= base.started_at;
        if is_new {
            if let (Some(dir), Some(id)) = (state_dir, session_id) {
                let updated = SessionBaseline {
                    project_id: project.id.clone(),
                    started_at: Utc::now(),
                    latest_update_id: Some(latest.id.clone()),
                    head: snapshot.head.clone(),
                    dirty_hash: snapshot.dirty_hash.clone(),
                    prompted_fingerprint: None,
                };
                save_baseline(dir, id, &project.id, &updated);
            }
            return HookResult::Silent;
        }
    }

    if stop_hook_active {
        return HookResult::Silent;
    }

    let current_fp = fingerprint_key(&snapshot);

    let changed = match &baseline {
        Some(base) => {
            if base.prompted_fingerprint.as_deref() == Some(current_fp.as_str()) {
                return HookResult::Silent;
            }
            let head_changed = snapshot.head != base.head;
            let dirty_changed =
                snapshot.dirty_hash != base.dirty_hash && snapshot.dirty_hash.is_some();
            head_changed || dirty_changed
        }
        None => {
            let commits_ahead = latest_update
                .as_ref()
                .and_then(|u| u.commit_sha.as_deref())
                .and_then(|sha| repo::commits_since(project_dir, sha))
                .is_some_and(|count| count > 0);
            commits_ahead || snapshot.dirty_hash.is_some()
        }
    };

    if !changed {
        return HookResult::Silent;
    }

    // Record that we prompted on this fingerprint so a follow-up Q&A turn won't re-nag.
    if let (Some(dir), Some(id)) = (state_dir, session_id) {
        let updated = match baseline {
            Some(mut base) => {
                base.prompted_fingerprint = Some(current_fp);
                base
            }
            None => SessionBaseline {
                project_id: project.id.clone(),
                started_at: Utc::now(),
                latest_update_id: latest_update.as_ref().map(|u| u.id.clone()),
                head: snapshot.head.clone(),
                dirty_hash: snapshot.dirty_hash.clone(),
                prompted_fingerprint: Some(current_fp),
            },
        };
        save_baseline(dir, id, &project.id, &updated);
    }

    let open_plan_ids = plan(conn, project, false)
        .unwrap_or_default()
        .into_iter()
        .map(|item| item.id)
        .collect();

    HookResult::Block {
        project_name: project.name.clone(),
        open_plan_ids,
    }
}

fn fingerprint_key(snapshot: &WorkingTreeSnapshot) -> String {
    format!(
        "{}:{}",
        snapshot.head.as_deref().unwrap_or(""),
        snapshot.dirty_hash.as_deref().unwrap_or("")
    )
}

fn session_file_path(state_dir: &Path, session_id: &str, project_id: &str) -> PathBuf {
    let mut hasher = Sha256::new();
    hasher.update((session_id.len() as u64).to_le_bytes());
    hasher.update(session_id.as_bytes());
    hasher.update((project_id.len() as u64).to_le_bytes());
    hasher.update(project_id.as_bytes());
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        let _ = write!(&mut hex, "{byte:02x}");
    }
    state_dir.join(format!("{hex}.json"))
}

fn load_baseline(state_dir: &Path, session_id: &str, project_id: &str) -> Option<SessionBaseline> {
    let bytes = fs::read(session_file_path(state_dir, session_id, project_id)).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn save_baseline(state_dir: &Path, session_id: &str, project_id: &str, baseline: &SessionBaseline) {
    if fs::create_dir_all(state_dir).is_err() {
        return;
    }
    let Ok(bytes) = serde_json::to_vec(baseline) else {
        return;
    };
    let final_path = session_file_path(state_dir, session_id, project_id);
    let tmp_path = state_dir.join(format!(".tmp-{}", uuid::Uuid::new_v4()));
    if fs::write(&tmp_path, bytes).is_ok() && fs::rename(&tmp_path, &final_path).is_err() {
        let _ = fs::remove_file(&tmp_path);
    }
}

fn prune_old_sessions(state_dir: &Path) {
    let Ok(entries) = fs::read_dir(state_dir) else {
        return;
    };
    let now = SystemTime::now();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
            continue;
        }
        let Ok(modified) = entry.metadata().and_then(|m| m.modified()) else {
            continue;
        };
        if now
            .duration_since(modified)
            .is_ok_and(|age| age > SESSION_MAX_AGE)
        {
            let _ = fs::remove_file(path);
        }
    }
}

#[cfg(test)]
mod tests;
