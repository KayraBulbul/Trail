use std::{fs, path::PathBuf, process::Command};

use rusqlite::Connection;

use super::*;
use crate::{
    core::{
        plan::{PlanEdit, edit_plan},
        project::init_project,
        update::add_update,
    },
    database::sqlite,
};

struct TempDir(PathBuf);

impl TempDir {
    fn new(prefix: &str) -> Self {
        let path = std::env::temp_dir().join(format!("trail-{prefix}-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&path).unwrap();
        TempDir(path)
    }

    fn git(&self, args: &[&str]) {
        let status = Command::new("git")
            .arg("-C")
            .arg(&self.0)
            .args([
                "-c",
                "user.name=Trail Test",
                "-c",
                "user.email=test@trail.invalid",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .status()
            .unwrap();
        assert!(status.success(), "git {:?} failed", args);
    }

    fn init_repo(&self) {
        self.git(&["init", "-q", "-b", "main"]);
    }

    fn commit(&self, file: &str, contents: &str, msg: &str) {
        fs::write(self.0.join(file), contents).unwrap();
        self.git(&["add", file]);
        self.git(&["commit", "-q", "-m", msg]);
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn db() -> Connection {
    let conn = Connection::open_in_memory().unwrap();
    sqlite::initialize_schema(&conn).unwrap();
    conn
}

fn payload(event: &str, cwd: &Path, session_id: Option<&str>, active: bool) -> HookPayload {
    HookPayload {
        session_id: session_id.map(str::to_string),
        cwd: Some(cwd.to_string_lossy().into_owned()),
        hook_event_name: Some(event.to_string()),
        source: None,
        stop_hook_active: Some(active),
    }
}

#[test]
fn non_trail_folder_is_silent_for_both_events() {
    let conn = db();
    let repo = TempDir::new("hook-outside");
    let state = TempDir::new("hook-state");
    repo.init_repo();
    repo.commit("a.txt", "1", "init");

    let start = handle_hook(
        &conn,
        &repo.0,
        Some(&state.0),
        None,
        &payload("SessionStart", &repo.0, Some("s1"), false),
    );
    assert!(matches!(start, HookResult::Silent));

    fs::write(repo.0.join("a.txt"), "2").unwrap();
    let stop = handle_hook(
        &conn,
        &repo.0,
        Some(&state.0),
        None,
        &payload("Stop", &repo.0, Some("s1"), false),
    );
    assert!(matches!(stop, HookResult::Silent));
}

#[test]
fn session_start_returns_context_and_read_only_stop_is_silent() {
    let conn = db();
    let repo = TempDir::new("hook-readonly");
    let state = TempDir::new("hook-state");
    repo.init_repo();
    repo.commit("a.txt", "1", "init");
    init_project(&conn, &repo.0, Some("Demo")).unwrap();

    let start = handle_hook(
        &conn,
        &repo.0,
        Some(&state.0),
        None,
        &payload("SessionStart", &repo.0, Some("s1"), false),
    );
    match start {
        HookResult::SessionContext(status) => assert_eq!(status.project.name, "Demo"),
        _ => panic!("expected SessionContext"),
    }

    let stop = handle_hook(
        &conn,
        &repo.0,
        Some(&state.0),
        None,
        &payload("Stop", &repo.0, Some("s1"), false),
    );
    assert!(matches!(stop, HookResult::Silent));
}

#[test]
fn pre_existing_dirty_tree_untouched_during_session_stays_silent() {
    let conn = db();
    let repo = TempDir::new("hook-predirty");
    let state = TempDir::new("hook-state");
    repo.init_repo();
    repo.commit("a.txt", "1", "init");
    fs::write(repo.0.join("a.txt"), "dirty before start").unwrap();
    init_project(&conn, &repo.0, Some("Demo")).unwrap();

    handle_hook(
        &conn,
        &repo.0,
        Some(&state.0),
        None,
        &payload("SessionStart", &repo.0, Some("s1"), false),
    );

    let stop = handle_hook(
        &conn,
        &repo.0,
        Some(&state.0),
        None,
        &payload("Stop", &repo.0, Some("s1"), false),
    );
    assert!(matches!(stop, HookResult::Silent));
}

#[test]
fn stop_blocks_on_edits_respects_active_guard_and_advances_after_trail_add() {
    let conn = db();
    let repo = TempDir::new("hook-edits");
    let state = TempDir::new("hook-state");
    repo.init_repo();
    repo.commit("a.txt", "1", "init");
    init_project(&conn, &repo.0, Some("Demo")).unwrap();
    let project = resolve_project(&conn, &repo.0, None).unwrap();
    let items = edit_plan(
        &conn,
        &project,
        &PlanEdit {
            add: &["Ship hooks".to_string()],
            ..Default::default()
        },
    )
    .unwrap();

    handle_hook(
        &conn,
        &repo.0,
        Some(&state.0),
        None,
        &payload("SessionStart", &repo.0, Some("s1"), false),
    );

    // Agent edits a file -> first Stop blocks with project name and open plan id.
    fs::write(repo.0.join("a.txt"), "2").unwrap();
    let stop1 = handle_hook(
        &conn,
        &repo.0,
        Some(&state.0),
        None,
        &payload("Stop", &repo.0, Some("s1"), false),
    );
    match stop1 {
        HookResult::Block {
            project_name,
            open_plan_ids,
        } => {
            assert_eq!(project_name, "Demo");
            assert_eq!(open_plan_ids, vec![items[0].id]);
        }
        _ => panic!("expected Block"),
    }

    // Continuation Stop with stop_hook_active=true never loops.
    let active_stop = handle_hook(
        &conn,
        &repo.0,
        Some(&state.0),
        None,
        &payload("Stop", &repo.0, Some("s1"), true),
    );
    assert!(matches!(active_stop, HookResult::Silent));

    // Follow-up read-only turn without new edits does not re-nag on the same fingerprint.
    let followup = handle_hook(
        &conn,
        &repo.0,
        Some(&state.0),
        None,
        &payload("Stop", &repo.0, Some("s1"), false),
    );
    assert!(matches!(followup, HookResult::Silent));

    // Agent records a Trail update, then finishes continuation -> baseline advances.
    add_update(&conn, &project, "Edited a.txt", "Changed 1 to 2", None, &[]).unwrap();
    let after_add = handle_hook(
        &conn,
        &repo.0,
        Some(&state.0),
        None,
        &payload("Stop", &repo.0, Some("s1"), true),
    );
    assert!(matches!(after_add, HookResult::Silent));

    // Subsequent read-only turn stays silent even though a.txt is still uncommitted.
    let readonly = handle_hook(
        &conn,
        &repo.0,
        Some(&state.0),
        None,
        &payload("Stop", &repo.0, Some("s1"), false),
    );
    assert!(matches!(readonly, HookResult::Silent));

    // Making a new commit in the same session triggers Stop again.
    repo.commit("b.txt", "new", "second");
    let new_work = handle_hook(
        &conn,
        &repo.0,
        Some(&state.0),
        None,
        &payload("Stop", &repo.0, Some("s1"), false),
    );
    assert!(matches!(new_work, HookResult::Block { .. }));
}

#[test]
fn stop_without_session_start_falls_back_to_latest_update_and_dirty_tree() {
    let conn = db();
    let repo = TempDir::new("hook-fallback");
    let state = TempDir::new("hook-state");
    repo.init_repo();
    repo.commit("a.txt", "1", "init");
    init_project(&conn, &repo.0, Some("Demo")).unwrap();
    let project = resolve_project(&conn, &repo.0, None).unwrap();
    add_update(&conn, &project, "Init", "Baseline", None, &[]).unwrap();

    // Clean repo at latest update's commit -> silent.
    let clean = handle_hook(
        &conn,
        &repo.0,
        Some(&state.0),
        None,
        &payload("Stop", &repo.0, Some("s2"), false),
    );
    assert!(matches!(clean, HookResult::Silent));

    // New commit ahead of latest update -> blocks once.
    repo.commit("b.txt", "2", "work");
    let ahead = handle_hook(
        &conn,
        &repo.0,
        Some(&state.0),
        None,
        &payload("Stop", &repo.0, Some("s2"), false),
    );
    assert!(matches!(ahead, HookResult::Block { .. }));

    // Next turn with same state does not nag again.
    let again = handle_hook(
        &conn,
        &repo.0,
        Some(&state.0),
        None,
        &payload("Stop", &repo.0, Some("s2"), false),
    );
    assert!(matches!(again, HookResult::Silent));
}

#[test]
fn non_git_project_stays_silent_on_stop() {
    let conn = db();
    let dir = TempDir::new("hook-nongit");
    let state = TempDir::new("hook-state");
    init_project(&conn, &dir.0, Some("Notes")).unwrap();

    let start = handle_hook(
        &conn,
        &dir.0,
        Some(&state.0),
        None,
        &payload("SessionStart", &dir.0, Some("s3"), false),
    );
    assert!(matches!(start, HookResult::SessionContext(_)));

    fs::write(dir.0.join("notes.txt"), "hello").unwrap();
    let stop = handle_hook(
        &conn,
        &dir.0,
        Some(&state.0),
        None,
        &payload("Stop", &dir.0, Some("s3"), false),
    );
    assert!(matches!(stop, HookResult::Silent));
}

#[test]
fn session_start_compact_and_resume_preserve_existing_baseline() {
    let conn = db();
    let repo = TempDir::new("hook-compact");
    let state = TempDir::new("hook-state");
    repo.init_repo();
    repo.commit("a.txt", "1", "init");
    init_project(&conn, &repo.0, Some("Demo")).unwrap();

    handle_hook(
        &conn,
        &repo.0,
        Some(&state.0),
        None,
        &payload("SessionStart", &repo.0, Some("s-compact"), false),
    );

    fs::write(repo.0.join("a.txt"), "edited before compact").unwrap();

    for source in ["compact", "resume"] {
        let mut p = payload("SessionStart", &repo.0, Some("s-compact"), false);
        p.source = Some(source.to_string());
        let res = handle_hook(&conn, &repo.0, Some(&state.0), None, &p);
        assert!(matches!(res, HookResult::SessionContext(_)));
    }

    // Baseline was preserved, so Stop still detects the edits made before compaction.
    let stop = handle_hook(
        &conn,
        &repo.0,
        Some(&state.0),
        None,
        &payload("Stop", &repo.0, Some("s-compact"), false),
    );
    assert!(matches!(stop, HookResult::Block { .. }));
}

#[test]
fn nested_projects_keep_independent_session_baselines() {
    let conn = db();
    let repo = TempDir::new("hook-nested");
    let state = TempDir::new("hook-state");
    let sub = repo.0.join("sub");
    fs::create_dir_all(&sub).unwrap();
    repo.init_repo();
    repo.commit("root.txt", "1", "init");
    repo.commit("sub/child.txt", "1", "init child");
    // Root has pre-existing dirty edit before session starts.
    fs::write(repo.0.join("root.txt"), "pre-dirty").unwrap();

    init_project(&conn, &repo.0, Some("Root")).unwrap();
    init_project(&conn, &sub, Some("Child")).unwrap();

    handle_hook(
        &conn,
        &repo.0,
        Some(&state.0),
        None,
        &payload("SessionStart", &repo.0, Some("shared-sess"), false),
    );
    // Stop in Child must not overwrite Root's baseline.
    fs::write(sub.join("child.txt"), "edited child").unwrap();
    let child_stop = handle_hook(
        &conn,
        &sub,
        Some(&state.0),
        None,
        &payload("Stop", &sub, Some("shared-sess"), false),
    );
    assert!(matches!(child_stop, HookResult::Block { .. }));

    // Root still has its baseline; no new edits happened in Root outside sub?
    // Actually Root's directory contains sub/, so test two sibling repos sharing one session_id.
    let sibling = TempDir::new("hook-sibling");
    sibling.init_repo();
    sibling.commit("s.txt", "1", "init");
    init_project(&conn, &sibling.0, Some("Sibling")).unwrap();
    fs::write(sibling.0.join("s.txt"), "pre-dirty-sibling").unwrap();
    handle_hook(
        &conn,
        &sibling.0,
        Some(&state.0),
        None,
        &payload("SessionStart", &sibling.0, Some("shared-sess"), false),
    );
    // Activity in Child leaves Sibling's baseline intact.
    fs::write(sub.join("child.txt"), "edited child again").unwrap();
    handle_hook(
        &conn,
        &sub,
        Some(&state.0),
        None,
        &payload("Stop", &sub, Some("shared-sess"), false),
    );
    let sibling_stop = handle_hook(
        &conn,
        &sibling.0,
        Some(&state.0),
        None,
        &payload("Stop", &sibling.0, Some("shared-sess"), false),
    );
    assert!(matches!(sibling_stop, HookResult::Silent));
}
