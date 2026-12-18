use super::*;
use clap::CommandFactory;

fn parse(args: &[&str]) -> Result<Cli, clap::Error> {
    Cli::try_parse_from(std::iter::once("trail").chain(args.iter().copied()))
}

#[test]
fn definitions_are_valid() {
    Cli::command().debug_assert();
}

#[test]
fn no_command_opens_the_tui() {
    let cli = parse(&[]).unwrap();
    assert!(cli.command.is_none());
    assert!(!cli.version);
}

#[test]
fn version_flag_keeps_short_lowercase_v() {
    assert!(parse(&["-v"]).unwrap().version);
    assert!(parse(&["--version"]).unwrap().version);
}

#[test]
fn log_defaults_to_five_and_json_works_after_the_command() {
    let cli = parse(&["log", "--json"]).unwrap();
    assert!(cli.json);
    let Some(Command::Log { count, target }) = cli.command else {
        panic!("expected log");
    };
    assert_eq!(count, 5);
    assert_eq!(target.project, None);
}

#[test]
fn add_requires_a_body_and_takes_a_short_project_flag() {
    assert!(parse(&["add", "--title", "T"]).is_err());

    let cli = parse(&["add", "-p", "Trail", "--title", "T", "--body", "B"]).unwrap();
    let Some(Command::Add { target, .. }) = cli.command else {
        panic!("expected add");
    };
    assert_eq!(target.project.as_deref(), Some("Trail"));
}

struct Folder(std::path::PathBuf);

impl Folder {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("trail-cli-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(path.join("sub")).unwrap();
        Folder(path)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn database() -> Connection {
    let conn = Connection::open_in_memory().unwrap();
    sqlite::initialize_schema(&conn).unwrap();
    conn
}

/// Parses `args` like the real binary and runs them from `cwd` with `stdin`.
fn trail(conn: &Connection, cwd: &Path, args: &[&str], stdin: &str) -> Result<String, String> {
    let cli = parse(args).unwrap();
    execute(
        conn,
        cwd,
        cli.command.unwrap(),
        cli.json,
        &mut stdin.as_bytes(),
    )
    .map_err(|error| error_message(&error))
}

#[test]
fn commands_without_a_project_point_to_init() {
    let (conn, folder) = (database(), Folder::new());

    for args in [
        &["status"][..],
        &["log"],
        &["add", "--title", "T", "--body", "B"],
    ] {
        let error = trail(&conn, &folder.0, args, "").unwrap_err();
        assert!(error.contains("Run `trail init`"), "{error}");
    }
    let error = trail(&conn, &folder.0, &["status", "-p", "nope"], "").unwrap_err();
    assert!(error.contains("trail projects"), "{error}");
}

#[test]
fn init_add_status_and_log_from_a_subfolder() {
    let (conn, folder) = (database(), Folder::new());
    let sub = folder.0.join("sub");

    let created = trail(&conn, &folder.0, &["init", "--name", "Demo"], "").unwrap();
    assert!(created.starts_with("Created project Demo at "));
    assert!(
        trail(&conn, &sub, &["status"], "")
            .unwrap()
            .contains("No updates yet")
    );

    let added = trail(
        &conn,
        &sub,
        &["add", "--title", "First", "--body", "-"],
        "Line one\n\nLine two\n\n",
    )
    .unwrap();
    assert_eq!(added, "Added to Demo: First");
    trail(
        &conn,
        &sub,
        &[
            "add", "--title", "Second", "--body", "B", "--next", "Ship it",
        ],
        "",
    )
    .unwrap();

    let status = trail(&conn, &sub, &["status"], "").unwrap();
    assert!(status.starts_with("Demo  "), "{status}");
    assert!(!status.contains("Git"), "{status}");
    assert!(status.contains("Latest update  (just now)\n  Second\n  B\nNext\n  Ship it"));

    let log = trail(&conn, &sub, &["log", "-n", "1"], "").unwrap();
    assert!(log.starts_with("Second  (just now)"), "{log}");
    assert!(!log.contains("First"), "{log}");
    let log = trail(&conn, &sub, &["log"], "").unwrap();
    assert!(
        log.contains("First  (just now)\n  Line one\n\n  Line two\n  Next: None"),
        "{log}"
    );
}

#[test]
fn json_flag_switches_each_command_to_json() {
    let (conn, folder) = (database(), Folder::new());
    trail(&conn, &folder.0, &["init", "--name", "Demo"], "").unwrap();

    let status: serde_json::Value =
        serde_json::from_str(&trail(&conn, &folder.0, &["status", "--json"], "").unwrap()).unwrap();
    assert_eq!(status["project"]["name"], "Demo");

    let added: serde_json::Value = serde_json::from_str(
        &trail(
            &conn,
            &folder.0,
            &["add", "--json", "--title", "T", "--body", "B"],
            "",
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(added["title"], "T");

    let projects: serde_json::Value =
        serde_json::from_str(&trail(&conn, &folder.0, &["projects", "--json"], "").unwrap())
            .unwrap();
    assert_eq!(projects[0]["update_count"], 1);
    assert_eq!(projects[0]["is_git"], false);
    assert!(projects[0]["last_update_at"].is_string());
}

#[test]
fn init_inside_a_project_prints_a_note() {
    let (conn, folder) = (database(), Folder::new());
    trail(&conn, &folder.0, &["init", "--name", "Outer"], "").unwrap();

    let created = trail(&conn, &folder.0.join("sub"), &["init"], "").unwrap();

    assert!(
        created.ends_with("Note: this folder is inside Outer. Commands run here will now use sub.")
    );
}

#[test]
fn agents_snippet_covers_the_session_workflow() {
    for text in [
        "trail status",
        "trail add",
        "--body -",
        "--json",
        "Never edit or delete",
        "trail plan add",
        "--done",
    ] {
        assert!(AGENTS_SNIPPET.contains(text), "missing {text}");
    }
}

#[test]
fn projects_line_up_the_last_update_column() {
    let (conn, folder) = (database(), Folder::new());
    let sub = folder.0.join("sub");
    trail(&conn, &folder.0, &["init", "--name", "One"], "").unwrap();
    trail(&conn, &sub, &["init", "--name", "Two"], "").unwrap();
    trail(
        &conn,
        &folder.0,
        &["add", "--title", "T", "--body", "B"],
        "",
    )
    .unwrap();
    for _ in 0..2 {
        trail(&conn, &sub, &["add", "--title", "T", "--body", "B"], "").unwrap();
    }

    let projects = trail(&conn, &folder.0, &["projects"], "").unwrap();

    let columns: Vec<usize> = projects
        .lines()
        .map(|line| line.find("last update").unwrap())
        .collect();
    assert_eq!(columns.len(), 2, "{projects}");
    assert_eq!(columns[0], columns[1], "{projects}");
}

#[test]
fn zero_commits_since_is_left_out() {
    let update = |commits_since| crate::core::status::UpdateInfo {
        id: "1".to_string(),
        title: "T".to_string(),
        body: "B".to_string(),
        next: "None".to_string(),
        created_at: chrono::Utc::now(),
        branch: Some("main".to_string()),
        commit_sha: Some("94bd07e0".to_string()),
        commits_since,
    };

    assert!(
        output::log(&[update(Some(0))]).starts_with("T  (just now · written on main @ 94bd07e)\n")
    );
    assert!(output::log(&[update(Some(1))]).contains("@ 94bd07e · 1 commit since)"));
}

#[test]
fn plan_takes_the_project_flag_anywhere_and_ids_with_commas() {
    let cli = parse(&["plan", "done", "3,5", "7", "-p", "Trail"]).unwrap();
    let Some(Command::Plan {
        project,
        action: Some(PlanAction::Done { ids }),
        ..
    }) = cli.command
    else {
        panic!("expected plan done");
    };
    assert_eq!(project.as_deref(), Some("Trail"));
    assert_eq!(ids, [3, 5, 7]);

    assert!(parse(&["plan", "add"]).is_err());
    let Some(Command::Add { done, .. }) =
        parse(&["add", "--title", "T", "--body", "B", "--done", "1,2"])
            .unwrap()
            .command
    else {
        panic!("expected add");
    };
    assert_eq!(done, [1, 2]);
}

#[test]
fn status_lists_the_open_plan_and_plan_all_marks_closed_items() {
    let (conn, folder) = (database(), Folder::new());
    trail(&conn, &folder.0, &["init", "--name", "Demo"], "").unwrap();
    assert!(
        trail(&conn, &folder.0, &["status"], "")
            .unwrap()
            .ends_with("\n\nNo plan yet. Add items with: trail plan add \"<item>\" ...")
    );

    let added = trail(
        &conn,
        &folder.0,
        &["plan", "add", "One", "Two", "Three"],
        "",
    )
    .unwrap();
    assert_eq!(added, "Added #1: One\nAdded #2: Two\nAdded #3: Three");
    assert_eq!(
        trail(&conn, &folder.0, &["plan", "drop", "2"], "").unwrap(),
        "Dropped #2: Two"
    );
    let update = trail(
        &conn,
        &folder.0,
        &["add", "--title", "T", "--body", "B", "--done", "1"],
        "",
    )
    .unwrap();
    assert_eq!(update, "Added to Demo: T\nMarked done: #1");

    let status = trail(&conn, &folder.0, &["status"], "").unwrap();
    assert!(
        status.ends_with("\n\nPlan  (1 open)\n  #3  Three"),
        "{status}"
    );
    assert_eq!(
        trail(&conn, &folder.0, &["plan", "--all"], "").unwrap(),
        "#1  ✓ One  (done just now)\n#2  ✗ Two  (dropped just now)\n#3  Three"
    );
    let error = trail(&conn, &folder.0, &["plan", "done", "1"], "").unwrap_err();
    assert_eq!(error, "plan item 1 is already done");
}

#[test]
fn hook_command_formats_session_start_and_stop_block_json() {
    let (conn, folder) = (database(), Folder::new());
    let state = Folder::new();

    let git = |args: &[&str]| {
        let status = std::process::Command::new("git")
            .arg("-C")
            .arg(&folder.0)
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
        assert!(status.success());
    };
    git(&["init", "-q", "-b", "main"]);
    std::fs::write(folder.0.join("app.rs"), "fn main() {}\n").unwrap();
    git(&["add", "app.rs"]);
    git(&["commit", "-q", "-m", "init"]);

    trail(&conn, &folder.0, &["init", "--name", "Demo"], "").unwrap();
    trail(&conn, &folder.0, &["plan", "add", "Add tests"], "").unwrap();

    let start_in = serde_json::json!({
        "session_id": "sess-1",
        "cwd": folder.0,
        "hook_event_name": "SessionStart"
    })
    .to_string();
    let start_out = execute_hook(
        &conn,
        &folder.0,
        Some(&state.0),
        None,
        &mut start_in.as_bytes(),
    )
    .expect("SessionStart should emit context");
    assert!(start_out.contains("Trail project context:"), "{start_out}");
    assert!(start_out.contains("Demo  "), "{start_out}");
    assert!(start_out.contains("Add tests"), "{start_out}");

    std::fs::write(folder.0.join("app.rs"), "fn main() { println!(\"hi\"); }\n").unwrap();

    let stop_in = serde_json::json!({
        "session_id": "sess-1",
        "cwd": folder.0,
        "hook_event_name": "Stop",
        "stop_hook_active": false
    })
    .to_string();
    let stop_out = execute_hook(
        &conn,
        &folder.0,
        Some(&state.0),
        None,
        &mut stop_in.as_bytes(),
    )
    .expect("Stop should block after edits");
    let parsed: serde_json::Value = serde_json::from_str(&stop_out).unwrap();
    assert_eq!(parsed["decision"], "block");
    let reason = parsed["reason"].as_str().unwrap();
    assert!(reason.contains("Demo"), "{reason}");
    assert!(reason.contains("#1"), "{reason}");
    assert!(reason.contains("trail add"), "{reason}");

    // Bad JSON degrades cleanly to silent even with an explicit event override.
    assert!(
        execute_hook(
            &conn,
            &folder.0,
            Some(&state.0),
            Some(HookEvent::Stop),
            &mut b"not json".as_slice(),
        )
        .is_none()
    );

    // Explicit PascalCase and kebab-case event names both parse cleanly.
    for arg in ["session-start", "SessionStart", "stop", "Stop"] {
        assert!(parse(&["hook", arg]).is_ok(), "failed to parse {arg}");
    }

    // Null stop_hook_active deserializes cleanly without failing.
    let null_active = serde_json::json!({
        "session_id": "sess-null",
        "cwd": folder.0,
        "hook_event_name": "Stop",
        "stop_hook_active": null
    })
    .to_string();
    assert!(
        execute_hook(
            &conn,
            &folder.0,
            Some(&state.0),
            None,
            &mut null_active.as_bytes(),
        )
        .is_some()
    );
}

#[test]
fn hooks_subcommands_parse_and_print_valid_json() {
    for args in [
        &["hooks", "install"][..],
        &["hooks", "install", "claude"],
        &["hooks", "install", "codex"],
        &["hooks", "uninstall"],
        &["hooks", "uninstall", "claude"],
        &["hooks", "print"],
        &["hooks", "print", "codex", "--json"],
    ] {
        assert!(parse(args).is_ok(), "failed to parse {args:?}");
    }

    let (raw, had_error) = run_hooks_action(
        HooksAction::Print {
            target: HooksTargetArg::All,
        },
        true,
    );
    assert!(!had_error);
    let parsed: serde_json::Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(
        parsed["hooks"]["SessionStart"][0]["hooks"][0]["command"],
        "trail hook"
    );
    assert_eq!(
        parsed["hooks"]["Stop"][0]["hooks"][0]["command"],
        "trail hook"
    );
}
