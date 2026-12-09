use super::*;
use crate::{
    types::{plan::PlanState, project::ProjectStep, update::UpdateStep},
    ui::input::{Input, InputMode},
};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use std::{fs, path::PathBuf};

struct TestDirectory(PathBuf);

impl TestDirectory {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("trail-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn create_project_directory(&self, name: &str) -> String {
        let path = self.0.join(name);
        fs::create_dir(&path).unwrap();
        path.to_str().unwrap().to_owned()
    }
}

impl Drop for TestDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// The form saves directories canonicalized, which differs from the path typed in:
/// macOS temp folders are symlinks, and Windows expands short names like `RUNNER~1`.
fn canonical(path: &str) -> String {
    dunce::canonicalize(path)
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned()
}

fn setup() -> (App, Input, Connection) {
    (
        App {
            update_rx: std::sync::mpsc::channel().1,
            pending_release: None,
            show_project_input: true,
            show_update_input: false,
            show_update_table: false,
            show_update_popup: false,
            show_git_view: false,
            show_plan_input: false,
            install_on_exit: false,
            show_help: false,
            help_scroll: 0,
            detail_scroll: 0,
            table_pane: TablePane::default(),
            preview_scroll: 0,
            confirmation_scroll: 0,
            projects: Vec::new(),
            updates: Vec::new(),
            project_selection: ListState::default(),
            update_selection: TableState::default(),
            plan: Vec::new(),
            plan_selection: ListState::default(),
            show_closed_plan: false,
            pending_plan_delete_id: None,
            opened_project_id: None,
            opened_update_id: None,
            pending_project_delete_id: None,
            pending_update_delete_id: None,
            focused_pane: BrowserPane::Projects,
            git: GitState::default(),
            clicks: Vec::new(),
            update_click: None,
            theme: Theme::default(),
            theme_watcher: ThemeWatcher::none(),
            err: None,
            exit: false,
        },
        Input {
            input_mode: InputMode::Editing,
            ..Input::new()
        },
        {
            let conn = Connection::open_in_memory().unwrap();
            sqlite::initialize_schema(&conn).unwrap();
            conn
        },
    )
}

fn press(app: &mut App, input: &mut Input, conn: &Connection, key: KeyCode) {
    app.handle_key_event(KeyEvent::new(key, KeyModifiers::NONE), input, conn)
        .unwrap();
}

fn focus_projects(app: &mut App, input: &mut Input, conn: &Connection) {
    app.handle_key_event(
        KeyEvent::new(KeyCode::Char('h'), KeyModifiers::CONTROL),
        input,
        conn,
    )
    .unwrap();
}

/// Deletes the field's text with Backspace, like a user would.
fn clear_field(app: &mut App, input: &mut Input, conn: &Connection) {
    for _ in 0..input.input.chars().count() {
        press(app, input, conn, KeyCode::Backspace);
    }
}

fn type_text(app: &mut App, input: &mut Input, conn: &Connection, text: &str) {
    for ch in text.chars() {
        press(app, input, conn, KeyCode::Char(ch));
    }
}

fn submit(app: &mut App, input: &mut Input, conn: &Connection, text: &str) {
    type_text(app, input, conn, text);
    press(app, input, conn, KeyCode::Enter);
}

#[test]
fn blank_directory_stays_on_directory_step() {
    for name in ["", "Trail"] {
        for directory in ["", "   "] {
            let (mut app, mut input, conn) = setup();
            submit(&mut app, &mut input, &conn, name);
            submit(&mut app, &mut input, &conn, directory);

            assert!(input.project_step == ProjectStep::Directory);
            assert!(input.project.directory.is_none());
            assert!(app.err.is_some());
        }
    }
}

#[test]
fn directory_supplies_an_automatic_name() {
    let temp_dir = TestDirectory::new();
    let trail_directory = temp_dir.create_project_directory("Trail");
    let (mut app, mut input, conn) = setup();
    submit(&mut app, &mut input, &conn, "");
    submit(&mut app, &mut input, &conn, &trail_directory);

    assert_eq!(input.project.name.as_deref(), Some("Trail"));
    assert_eq!(input.project.directory, Some(canonical(&trail_directory)));
    assert!(input.project_step == ProjectStep::Confirm);
    assert!(app.err.is_none());
}

#[test]
fn tab_completes_the_only_matching_folder_and_it_can_be_saved() {
    let temp_dir = TestDirectory::new();
    let alpha = temp_dir.create_project_directory("alpha");
    temp_dir.create_project_directory(".alhidden");
    fs::write(temp_dir.0.join("alfile"), "").unwrap();
    let sep = std::path::MAIN_SEPARATOR;
    let (mut app, mut input, conn) = setup();
    submit(&mut app, &mut input, &conn, "");
    type_text(
        &mut app,
        &mut input,
        &conn,
        &format!("{}{sep}al", temp_dir.0.display()),
    );
    press(&mut app, &mut input, &conn, KeyCode::Tab);

    assert_eq!(input.input, format!("{alpha}{sep}"));
    assert!(input.completion.is_none());

    press(&mut app, &mut input, &conn, KeyCode::Enter);
    assert_eq!(input.project.directory, Some(canonical(&alpha)));
    assert!(input.project_step == ProjectStep::Confirm);
}

#[test]
fn tab_lists_several_matches_and_cycles_until_another_key_accepts() {
    let temp_dir = TestDirectory::new();
    let project_a = temp_dir.create_project_directory("project-a");
    temp_dir.create_project_directory("project-b");
    fs::create_dir(temp_dir.0.join("project-a").join("src")).unwrap();
    let sep = std::path::MAIN_SEPARATOR;
    let root = temp_dir.0.display().to_string();
    let (mut app, mut input, conn) = setup();
    submit(&mut app, &mut input, &conn, "");
    type_text(&mut app, &mut input, &conn, &format!("{root}{sep}pro"));

    press(&mut app, &mut input, &conn, KeyCode::Tab);
    assert_eq!(input.input, format!("{root}{sep}project-"));
    let listed = &input.completion.as_ref().unwrap().matches;
    assert_eq!(listed, &["project-a", "project-b"]);

    press(&mut app, &mut input, &conn, KeyCode::Tab);
    press(&mut app, &mut input, &conn, KeyCode::Tab);
    assert_eq!(input.input, format!("{root}{sep}project-b{sep}"));
    press(&mut app, &mut input, &conn, KeyCode::BackTab);
    assert_eq!(input.input, format!("{project_a}{sep}"));

    press(&mut app, &mut input, &conn, KeyCode::Right);
    assert!(input.completion.is_none());
    press(&mut app, &mut input, &conn, KeyCode::Tab);
    assert_eq!(input.input, format!("{project_a}{sep}src{sep}"));
}

#[test]
fn tab_matching_follows_the_platform_case_rules() {
    let temp_dir = TestDirectory::new();
    temp_dir.create_project_directory("Docs");
    let docker = temp_dir.create_project_directory("docker");
    let sep = std::path::MAIN_SEPARATOR;
    let root = temp_dir.0.display().to_string();
    let (mut app, mut input, conn) = setup();
    submit(&mut app, &mut input, &conn, "");
    type_text(&mut app, &mut input, &conn, &format!("{root}{sep}do"));
    press(&mut app, &mut input, &conn, KeyCode::Tab);

    if cfg!(any(windows, target_os = "macos")) {
        // Case-insensitive file systems: both match, and the shared prefix
        // takes the first folder's capitalization without losing what was typed.
        assert_eq!(input.input, format!("{root}{sep}Doc"));
        let listed = &input.completion.as_ref().unwrap().matches;
        assert_eq!(listed, &["Docs", "docker"]);
    } else {
        assert_eq!(input.input, format!("{docker}{sep}"));
    }
}

#[test]
fn relative_directory_is_saved_as_an_absolute_path() {
    let (mut app, mut input, conn) = setup();
    submit(&mut app, &mut input, &conn, "Here");
    submit(&mut app, &mut input, &conn, ".");
    press(&mut app, &mut input, &conn, KeyCode::Enter);

    let saved = &sqlite::get_projects(&conn).unwrap()[0];
    assert_eq!(saved.directory, canonical("."));
}

#[test]
fn taken_project_name_returns_to_the_name_step() {
    let temp_dir = TestDirectory::new();
    let directory = temp_dir.create_project_directory("Other");
    let (mut app, mut input, conn) = setup();
    conn.execute(
        "INSERT INTO projects (id, name, directory) VALUES ('t', 'Trail', '/trail')",
        (),
    )
    .unwrap();

    submit(&mut app, &mut input, &conn, "trail");
    submit(&mut app, &mut input, &conn, &directory);
    assert!(input.project_step == ProjectStep::Name);
    assert!(app.err.as_deref().unwrap().contains("already exists"));

    submit(&mut app, &mut input, &conn, "Other");
    assert!(input.project_step == ProjectStep::Confirm);
    assert!(app.err.is_none());
}

#[test]
fn replacement_name_must_be_nonblank() {
    let (mut app, mut input, conn) = setup();
    submit(&mut app, &mut input, &conn, "");
    submit(&mut app, &mut input, &conn, "/");
    press(&mut app, &mut input, &conn, KeyCode::Backspace);

    for blank in ["", "   "] {
        submit(&mut app, &mut input, &conn, blank);
        assert!(input.project_step == ProjectStep::Name);
        assert!(input.project.name.is_none());
        assert_eq!(input.project.directory.as_deref(), Some("/"));
        assert!(app.err.is_some());
    }

    submit(&mut app, &mut input, &conn, "Root");
    assert!(input.project_step == ProjectStep::Confirm);
    assert_eq!(input.project.name.as_deref(), Some("Root"));
    assert_eq!(input.project.directory, Some(canonical("/")));
    assert!(app.err.is_none());
}

#[test]
fn cancel_and_reopen_starts_a_fresh_form() {
    let (mut app, mut input, conn) = setup();
    submit(&mut app, &mut input, &conn, "");
    submit(&mut app, &mut input, &conn, "/");
    press(&mut app, &mut input, &conn, KeyCode::Esc);

    assert!(!app.show_project_input);
    assert!(input.input_mode == InputMode::Normal);
    assert!(app.err.is_none());

    press(&mut app, &mut input, &conn, KeyCode::Char('A'));
    assert!(app.show_project_input);
    assert!(input.input_mode == InputMode::Editing);
    assert!(input.project_step == ProjectStep::Name);
    assert!(input.project.name.is_none());
    assert!(input.project.directory.is_none());
    assert!(input.input.is_empty());
    assert_eq!(input.character_index, 0);
    assert!(app.err.is_none());
}

#[test]
fn typing_during_confirm_does_not_change_the_draft() {
    let temp_dir = TestDirectory::new();
    let trail_directory = temp_dir.create_project_directory("Trail");
    let (mut app, mut input, conn) = setup();
    submit(&mut app, &mut input, &conn, "Trail");
    submit(&mut app, &mut input, &conn, &trail_directory);
    for key in [
        KeyCode::Char('x'),
        KeyCode::Char('q'),
        KeyCode::Left,
        KeyCode::Backspace,
        KeyCode::Right,
    ] {
        press(&mut app, &mut input, &conn, key);
    }

    assert!(input.project_step == ProjectStep::Confirm);
    assert_eq!(input.project.name.as_deref(), Some("Trail"));
    assert_eq!(input.project.directory, Some(canonical(&trail_directory)));
    assert!(input.input.is_empty());
    assert_eq!(input.character_index, 0);
    assert!(app.show_project_input);
    assert!(!app.exit);
}

#[test]
fn sqlite_save_persists_project_and_failed_insert_preserves_draft() {
    let temp_dir = TestDirectory::new();
    let trail_directory = temp_dir.create_project_directory("Trail");
    let (mut app, mut input, conn) = setup();
    submit(&mut app, &mut input, &conn, "Trail");
    submit(&mut app, &mut input, &conn, &trail_directory);
    press(&mut app, &mut input, &conn, KeyCode::Enter);

    conn.execute_batch(
        "CREATE TRIGGER fail_insert BEFORE INSERT ON projects
         BEGIN SELECT RAISE(FAIL, 'forced insert failure'); END;",
    )
    .unwrap();
    press(&mut app, &mut input, &conn, KeyCode::Char('A'));
    let another_directory = temp_dir.create_project_directory("Another");
    submit(&mut app, &mut input, &conn, "Another");
    submit(&mut app, &mut input, &conn, &another_directory);
    press(&mut app, &mut input, &conn, KeyCode::Enter);

    assert!(
        app.err
            .as_deref()
            .unwrap()
            .contains("forced insert failure")
    );
    assert!(app.show_project_input);
    assert!(input.input_mode == InputMode::Editing);
    assert!(input.project_step == ProjectStep::Name);
    assert_eq!(input.project.name.as_deref(), Some("Another"));
    assert_eq!(input.project.directory, Some(canonical(&another_directory)));
    let count: i64 = conn
        .query_row("SELECT COUNT(*) FROM projects", [], |row| row.get(0))
        .unwrap();
    assert_eq!(count, 1);
}

fn browser() -> (App, Input, Connection) {
    let (mut app, mut input, conn) = setup();
    app.show_project_input = false;
    input.input_mode = InputMode::Normal;
    (app, input, conn)
}

fn seed_projects(conn: &Connection) {
    conn.execute_batch(
        "INSERT INTO projects (id, name, directory, created_at, updated_at) VALUES
         ('b', 'Beta', '/beta', '2026-09-19 04:00:00', '2026-09-19 04:00:00'),
         ('a', 'Alpha', '/alpha', '2026-09-19 04:00:00', '2026-09-19 04:00:00');",
    )
    .unwrap();
}

#[test]
fn empty_browser_ignores_navigation_and_enter() {
    let (mut app, mut input, conn) = browser();
    app.reload_projects(&conn).unwrap();

    for key in [
        KeyCode::Up,
        KeyCode::Down,
        KeyCode::Char('j'),
        KeyCode::Char('k'),
        KeyCode::Enter,
        KeyCode::Char('a'),
    ] {
        press(&mut app, &mut input, &conn, key);
        assert_eq!(app.project_selection.selected(), None);
        assert_eq!(app.opened_project_id, None);
    }
    assert!(!app.show_project_input);
    assert!(!app.show_update_input);
    assert!(!app.exit);
}

#[test]
fn browser_navigation_stops_at_list_boundaries() {
    let (mut app, mut input, conn) = browser();
    seed_projects(&conn);
    app.reload_projects(&conn).unwrap();

    for (key, expected) in [
        (KeyCode::Up, 0),
        (KeyCode::Char('k'), 0),
        (KeyCode::Down, 1),
        (KeyCode::Down, 1),
        (KeyCode::Char('j'), 1),
        (KeyCode::Up, 0),
        (KeyCode::Char('j'), 1),
        (KeyCode::Char('k'), 0),
        (KeyCode::Char('G'), 1),
        (KeyCode::Char('g'), 0),
    ] {
        press(&mut app, &mut input, &conn, key);
        assert_eq!(app.project_selection.selected(), Some(expected));
    }
}

#[test]
fn opened_project_survives_navigation_and_pane_switches() {
    let (mut app, mut input, conn) = browser_with_updates();
    focus_projects(&mut app, &mut input, &conn);
    press(&mut app, &mut input, &conn, KeyCode::Down);
    press(&mut app, &mut input, &conn, KeyCode::Enter);
    focus_projects(&mut app, &mut input, &conn);
    assert_eq!(app.opened_project_id.as_deref(), Some("b"));
    press(&mut app, &mut input, &conn, KeyCode::Up);
    assert_eq!(app.project_selection.selected(), Some(0));
    assert_eq!(app.opened_project_id.as_deref(), Some("b"));
}

#[test]
fn loads_saved_projects_in_order_with_their_fields() {
    let (mut app, _input, conn) = browser();
    seed_projects(&conn);
    app.reload_projects(&conn).unwrap();

    assert_eq!(
        app.projects
            .iter()
            .map(|p| p.id.as_str())
            .collect::<Vec<_>>(),
        ["a", "b"]
    );
    assert_eq!(app.projects[0].name, "Alpha");
    assert_eq!(app.projects[0].directory, "/alpha");
    assert_eq!(
        app.projects[0].created_at.to_rfc3339(),
        "2026-09-19T04:00:00+00:00"
    );
    assert_eq!(app.project_selection.selected(), Some(0));
}

#[test]
fn failed_load_preserves_browser_state_and_errors_are_visible() {
    for populated in [false, true] {
        let (mut app, mut input, conn) = browser();
        if populated {
            seed_projects(&conn);
            app.reload_projects(&conn).unwrap();
            press(&mut app, &mut input, &conn, KeyCode::Down);
            press(&mut app, &mut input, &conn, KeyCode::Enter);
        }
        conn.execute_batch("DROP TABLE projects").unwrap();
        let error = app.reload_projects(&conn).unwrap_err();
        assert!(error.to_string().contains("no such table"));
        assert_eq!(app.projects.len(), if populated { 2 } else { 0 });
        assert_eq!(
            app.project_selection.selected(),
            if populated { Some(1) } else { None }
        );
        assert_eq!(
            app.opened_project_id.as_deref(),
            if populated { Some("b") } else { None }
        );
    }
}

#[test]
fn successful_save_with_failed_refresh_keeps_error_visible() {
    let temp_dir = TestDirectory::new();
    let directory = temp_dir.create_project_directory("Trail");
    let (mut app, mut input, conn) = browser();
    conn.execute_batch(
        "CREATE TRIGGER invalid_timestamp AFTER INSERT ON projects
         BEGIN UPDATE projects SET updated_at = 'invalid' WHERE id = NEW.id; END;",
    )
    .unwrap();

    press(&mut app, &mut input, &conn, KeyCode::Char('A'));
    submit(&mut app, &mut input, &conn, "Trail");
    submit(&mut app, &mut input, &conn, &directory);
    press(&mut app, &mut input, &conn, KeyCode::Enter);

    let count: i64 = conn
        .query_row("SELECT COUNT(*) FROM projects", [], |row| row.get(0))
        .unwrap();
    assert_eq!(count, 1);
    assert!(!app.show_project_input);
    assert!(input.project.name.is_none());
    assert!(
        app.err
            .as_deref()
            .unwrap()
            .starts_with("Couldn't load projects:")
    );
}

#[test]
fn deleting_last_project_clears_browser_selection() {
    let (mut app, mut input, conn) = browser();
    seed_projects(&conn);
    conn.execute("DELETE FROM projects WHERE id = 'a'", [])
        .unwrap();
    app.reload_projects(&conn).unwrap();
    press(&mut app, &mut input, &conn, KeyCode::Enter);
    focus_projects(&mut app, &mut input, &conn);

    press(&mut app, &mut input, &conn, KeyCode::Char('d'));
    press(&mut app, &mut input, &conn, KeyCode::Enter);

    assert!(sqlite::get_projects(&conn).unwrap().is_empty());
    assert!(app.projects.is_empty());
    assert_eq!(app.project_selection.selected(), None);
    assert_eq!(app.opened_project_id, None);
    assert!(app.err.is_none());

    press(&mut app, &mut input, &conn, KeyCode::Char('d'));
    press(&mut app, &mut input, &conn, KeyCode::Enter);
    assert_eq!(app.project_selection.selected(), None);
    assert!(app.err.is_none());
}

#[test]
fn failed_delete_preserves_browser_and_displays_error() {
    let (mut app, mut input, conn) = browser_with_updates();
    focus_projects(&mut app, &mut input, &conn);
    press(&mut app, &mut input, &conn, KeyCode::Down);
    press(&mut app, &mut input, &conn, KeyCode::Enter);
    focus_projects(&mut app, &mut input, &conn);
    conn.execute_batch(
        "CREATE TRIGGER fail_delete BEFORE DELETE ON projects
         BEGIN SELECT RAISE(FAIL, 'forced delete failure'); END;",
    )
    .unwrap();

    press(&mut app, &mut input, &conn, KeyCode::Char('d'));
    press(&mut app, &mut input, &conn, KeyCode::Enter);

    assert_eq!(sqlite::get_projects(&conn).unwrap().len(), 2);
    assert_eq!(
        app.projects
            .iter()
            .map(|p| p.id.as_str())
            .collect::<Vec<_>>(),
        ["a", "b"]
    );
    assert_eq!(app.project_selection.selected(), Some(1));
    assert_eq!(app.opened_project_id.as_deref(), Some("b"));
    assert_eq!(app.updates.len(), 1);
    assert_eq!(
        app.err.as_deref(),
        Some("Unable to delete project: forced delete failure")
    );
}

#[test]
fn delete_confirmation_blocks_browser_keys_and_escape_cancels() {
    let (mut app, mut input, conn) = browser();
    seed_projects(&conn);
    app.reload_projects(&conn).unwrap();
    press(&mut app, &mut input, &conn, KeyCode::Enter);
    focus_projects(&mut app, &mut input, &conn);
    press(&mut app, &mut input, &conn, KeyCode::Char('d'));

    assert_eq!(app.pending_project_delete_id.as_deref(), Some("a"));
    assert_eq!(sqlite::get_projects(&conn).unwrap().len(), 2);
    for key in [
        KeyCode::Down,
        KeyCode::Up,
        KeyCode::Char('j'),
        KeyCode::Char('k'),
        KeyCode::Char('A'),
        KeyCode::Char('q'),
        KeyCode::Char('d'),
    ] {
        press(&mut app, &mut input, &conn, key);
    }
    app.handle_key_event(
        KeyEvent::new(KeyCode::Char('l'), KeyModifiers::CONTROL),
        &mut input,
        &conn,
    )
    .unwrap();
    assert_eq!(app.project_selection.selected(), Some(0));
    assert_eq!(app.pending_project_delete_id.as_deref(), Some("a"));
    assert_eq!(app.opened_project_id.as_deref(), Some("a"));
    assert!(app.focused_pane == BrowserPane::Projects);
    assert!(!app.show_project_input);
    assert!(!app.exit);

    press(&mut app, &mut input, &conn, KeyCode::Esc);
    assert!(app.pending_project_delete_id.is_none());
    assert_eq!(sqlite::get_projects(&conn).unwrap().len(), 2);
}

#[test]
fn delete_confirmation_uses_original_id_after_list_reorders() {
    let (mut app, mut input, conn) = browser();
    seed_projects(&conn);
    app.reload_projects(&conn).unwrap();
    press(&mut app, &mut input, &conn, KeyCode::Char('d'));
    app.projects.swap(0, 1);
    press(&mut app, &mut input, &conn, KeyCode::Enter);

    let saved = sqlite::get_projects(&conn).unwrap();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].id, "b");
    assert!(app.pending_project_delete_id.is_none());
}

fn browser_with_updates() -> (App, Input, Connection) {
    let (mut app, mut input, conn) = browser();
    seed_projects(&conn);
    conn.execute_batch(
        "INSERT INTO updates (id, project_id, title, body, next, updated_at) VALUES
        ('latest', 'a', 'Latest', 'Latest body', 'Next', '2026-09-20 00:00:00'),
        ('older', 'a', 'Older', 'Older body', 'Next', '2026-09-19 00:00:00'),
        ('beta', 'b', 'Beta progress', 'Beta body', 'Next', '2026-09-19 00:00:00');",
    )
    .unwrap();
    app.reload_projects(&conn).unwrap();
    press(&mut app, &mut input, &conn, KeyCode::Enter);
    (app, input, conn)
}

#[test]
fn opening_selected_update_displays_its_body_without_switching_projects() {
    let (mut app, mut input, conn) = browser_with_updates();
    app.project_selection.select(Some(1));
    app.update_selection.select(Some(1));
    press(&mut app, &mut input, &conn, KeyCode::Char('u'));

    press(&mut app, &mut input, &conn, KeyCode::Enter);

    assert_eq!(app.opened_project_id.as_deref(), Some("a"));
    assert_eq!(app.opened_update_id.as_deref(), Some("older"));
    assert_eq!(app.update_selection.selected(), Some(1));
    assert!(app.focused_pane == BrowserPane::LatestUpdate);

    app.focused_pane = BrowserPane::Projects;
    press(&mut app, &mut input, &conn, KeyCode::Enter);
    assert_eq!(app.opened_project_id.as_deref(), Some("b"));
    assert!(app.opened_update_id.is_none());
    assert_eq!(app.updates.len(), 1);
    assert_eq!(app.updates[0].id, "beta");
}

#[test]
fn opening_update_without_selection_does_nothing() {
    let (mut app, mut input, conn) = browser_with_updates();
    press(&mut app, &mut input, &conn, KeyCode::Char('u'));
    for selected in [None, Some(10)] {
        app.update_selection.select(selected);
        press(&mut app, &mut input, &conn, KeyCode::Enter);
        assert!(app.opened_update_id.is_none());
        assert!(app.show_update_table);
        assert_eq!(app.opened_project_id.as_deref(), Some("a"));
    }
}

#[test]
fn project_deletion_clears_updates_only_after_deleting_opened_project() {
    for (delete_opened, cancel) in [(true, true), (false, false), (true, false)] {
        let (mut app, mut input, conn) = browser_with_updates();
        focus_projects(&mut app, &mut input, &conn);
        app.opened_update_id = Some("older".into());
        app.update_selection.select(Some(1));
        if !delete_opened {
            app.project_selection.select(Some(1));
        }
        press(&mut app, &mut input, &conn, KeyCode::Char('d'));
        press(
            &mut app,
            &mut input,
            &conn,
            if cancel { KeyCode::Esc } else { KeyCode::Enter },
        );

        if delete_opened && !cancel {
            assert!(app.opened_project_id.is_none());
            assert!(app.opened_update_id.is_none());
            assert!(app.updates.is_empty());
            assert_eq!(app.update_selection.selected(), None);
            assert!(sqlite::get_updates(&conn, "a").unwrap().is_empty());
        } else {
            assert_eq!(app.opened_project_id.as_deref(), Some("a"));
            assert_eq!(app.opened_update_id.as_deref(), Some("older"));
            assert_eq!(app.updates.len(), 2);
            assert_eq!(app.update_selection.selected(), Some(1));
        }
        assert!(app.err.is_none());
    }
}

#[test]
fn creating_project_clears_previous_update_state() {
    let temp = TestDirectory::new();
    let directory = temp.create_project_directory("New project");
    let (mut app, mut input, conn) = browser_with_updates();
    app.opened_update_id = Some("older".into());
    app.update_selection.select(Some(1));

    press(&mut app, &mut input, &conn, KeyCode::Char('A'));
    submit(&mut app, &mut input, &conn, "New project");
    submit(&mut app, &mut input, &conn, &directory);
    press(&mut app, &mut input, &conn, KeyCode::Enter);

    assert!(app.err.is_none());
    let created = app
        .projects
        .iter()
        .find(|p| p.name == "New project")
        .unwrap();
    assert_eq!(app.opened_project_id.as_deref(), Some(created.id.as_str()));
    assert!(app.updates.is_empty());
    assert!(app.opened_update_id.is_none());
    assert_eq!(app.update_selection.selected(), None);
    assert_eq!(sqlite::get_updates(&conn, "a").unwrap().len(), 2);
}

#[test]
fn create_update_validates_required_fields_and_saves_to_opened_project() {
    for next in ["", "Write tests"] {
        let (mut app, mut input, conn) = browser_with_updates();
        press(&mut app, &mut input, &conn, KeyCode::Down);
        press(&mut app, &mut input, &conn, KeyCode::Char('a'));

        for (step, value) in [
            (UpdateStep::Title, "Progress"),
            (UpdateStep::Body, "Fixed a bug"),
        ] {
            submit(&mut app, &mut input, &conn, "   ");
            assert!(input.update_step == step);
            assert!(app.err.is_some());
            submit(&mut app, &mut input, &conn, value);
            assert!(app.err.is_none());
        }
        submit(&mut app, &mut input, &conn, next);
        assert!(input.update_step == UpdateStep::Confirm);
        assert_eq!(sqlite::get_updates(&conn, "a").unwrap().len(), 2);

        for key in [KeyCode::Char('q'), KeyCode::Backspace] {
            press(&mut app, &mut input, &conn, key);
        }
        press(&mut app, &mut input, &conn, KeyCode::Enter);

        let saved = sqlite::get_updates(&conn, "a").unwrap();
        assert_eq!(saved.len(), 3);
        let update = saved.iter().find(|u| u.title == "Progress").unwrap();
        assert_eq!(update.body, "Fixed a bug");
        assert_eq!(update.next, if next.is_empty() { "None" } else { next });
        assert_eq!(update.branch, None);
        assert_eq!(update.commit_sha, None);
        assert_eq!(sqlite::get_updates(&conn, "b").unwrap().len(), 1);
        assert_eq!(app.opened_update_id.as_deref(), Some(update.id.as_str()));
        assert_eq!(
            app.updates[app.update_selection.selected().unwrap()].id,
            update.id
        );
        assert!(!app.show_update_input);
        assert!(!app.exit);
        assert!(app.err.is_none());
    }
}

#[test]
fn cancel_update_at_each_step_leaves_saved_updates_and_reopens_empty() {
    for completed_fields in 0..=3 {
        let (mut app, mut input, conn) = browser_with_updates();
        press(&mut app, &mut input, &conn, KeyCode::Char('a'));
        for field in ["Draft title", "Draft body", "Draft next"]
            .iter()
            .take(completed_fields)
        {
            submit(&mut app, &mut input, &conn, field);
        }
        press(&mut app, &mut input, &conn, KeyCode::Char('x'));
        press(&mut app, &mut input, &conn, KeyCode::Esc);

        assert!(!app.show_update_input);
        assert_eq!(sqlite::get_updates(&conn, "a").unwrap().len(), 2);
        press(&mut app, &mut input, &conn, KeyCode::Char('a'));
        assert!(input.update_step == UpdateStep::Title);
        assert!(input.input.is_empty());
        assert_eq!(input.character_index, 0);
        assert!(input.update.title.is_none());
        assert!(input.update.body.is_none());
        assert!(input.update.next.is_none());
        assert!(app.err.is_none());
    }
}

#[test]
fn failed_update_save_preserves_draft_for_retry_without_duplicate_insert() {
    let (mut app, mut input, conn) = browser_with_updates();
    conn.execute_batch(
        "CREATE TRIGGER fail_update BEFORE INSERT ON updates
         BEGIN SELECT RAISE(FAIL, 'forced save failure'); END;",
    )
    .unwrap();
    press(&mut app, &mut input, &conn, KeyCode::Char('a'));
    for field in ["Retry title", "Retry body", "Retry next"] {
        submit(&mut app, &mut input, &conn, field);
    }
    press(&mut app, &mut input, &conn, KeyCode::Enter);

    assert!(app.show_update_input);
    assert_eq!(input.update.title.as_deref(), Some("Retry title"));
    assert_eq!(input.update.body.as_deref(), Some("Retry body"));
    assert_eq!(input.update.next.as_deref(), Some("Retry next"));
    assert_eq!(sqlite::get_updates(&conn, "a").unwrap().len(), 2);

    conn.execute_batch("DROP TRIGGER fail_update").unwrap();
    assert!(input.update_step == UpdateStep::Confirm);
    press(&mut app, &mut input, &conn, KeyCode::Enter);
    assert!(app.err.is_none());
    assert!(!app.show_update_input);
    let saved = sqlite::get_updates(&conn, "a").unwrap();
    assert_eq!(saved.len(), 3);
    let update = saved.iter().find(|u| u.title == "Retry title").unwrap();
    assert_eq!(update.body, "Retry body");
    assert_eq!(update.next, "Retry next");
}

#[test]
fn update_navigation_uses_update_count_and_stops_at_boundaries() {
    let (mut app, mut input, conn) = browser_with_updates();
    conn.execute("DELETE FROM projects WHERE id = 'b'", [])
        .unwrap();
    app.reload_projects(&conn).unwrap();
    press(&mut app, &mut input, &conn, KeyCode::Char('u'));
    for (key, expected) in [
        (KeyCode::Up, 0),
        (KeyCode::Down, 1),
        (KeyCode::Down, 1),
        (KeyCode::Char('k'), 0),
        (KeyCode::Char('j'), 1),
        (KeyCode::Char('g'), 0),
        (KeyCode::Char('G'), 1),
    ] {
        press(&mut app, &mut input, &conn, key);
        assert_eq!(app.update_selection.selected(), Some(expected));
        assert_eq!(app.project_selection.selected(), Some(0));
    }
}

#[test]
fn update_table_previews_the_selected_update() {
    let (mut app, mut input, conn) = browser_with_updates();
    app.updates[1].body = "Older body\nOLDER_SECOND_LINE".into();
    press(&mut app, &mut input, &conn, KeyCode::Char('u'));
    assert!(!rendered_text(&mut app, &mut input, 120, 24).contains("OLDER_SECOND_LINE"));

    press(&mut app, &mut input, &conn, KeyCode::Down);

    let text = rendered_text(&mut app, &mut input, 120, 24);
    assert!(text.contains("Preview"));
    assert!(text.contains("OLDER_SECOND_LINE"));
}

#[test]
fn ctrl_j_focuses_the_preview_to_scroll_it_and_ctrl_k_returns_to_the_table() {
    let (mut app, mut input, conn) = browser_with_updates();
    app.updates[0].body = format!("{}PREVIEW_END", "line\n".repeat(40));
    let ctrl = |c| KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL);
    press(&mut app, &mut input, &conn, KeyCode::Char('u'));
    assert!(!rendered_text(&mut app, &mut input, 120, 24).contains("PREVIEW_END"));

    app.handle_key_event(ctrl('j'), &mut input, &conn).unwrap();
    press(&mut app, &mut input, &conn, KeyCode::Char('G'));
    assert!(rendered_text(&mut app, &mut input, 120, 24).contains("PREVIEW_END"));
    press(&mut app, &mut input, &conn, KeyCode::Char('j'));
    assert_eq!(app.update_selection.selected(), Some(0));

    // Back on the table, j moves the selection and the next preview starts at the top.
    app.handle_key_event(ctrl('k'), &mut input, &conn).unwrap();
    press(&mut app, &mut input, &conn, KeyCode::Char('j'));
    assert_eq!(app.update_selection.selected(), Some(1));
    assert_eq!(app.preview_scroll, 0);

    // Scrolling over the preview focuses and scrolls it.
    press(&mut app, &mut input, &conn, KeyCode::Char('k'));
    let at = find_on_screen(&mut app, &mut input, "Preview");
    mouse(&mut app, &mut input, &conn, MouseEventKind::ScrollDown, at);
    assert!(app.table_pane == TablePane::Preview);
    assert_eq!(app.preview_scroll, 1);
    assert_eq!(app.update_selection.selected(), Some(0));
}

#[test]
fn update_table_empty_navigation_and_quit() {
    let (mut app, mut input, conn) = browser();
    seed_projects(&conn);
    app.reload_projects(&conn).unwrap();
    press(&mut app, &mut input, &conn, KeyCode::Enter);
    press(&mut app, &mut input, &conn, KeyCode::Char('u'));
    for key in [KeyCode::Up, KeyCode::Down, KeyCode::Enter] {
        press(&mut app, &mut input, &conn, key);
        assert!(app.show_update_table);
        assert_eq!(app.update_selection.selected(), None);
        assert!(app.opened_update_id.is_none());
    }
    press(&mut app, &mut input, &conn, KeyCode::Char('q'));
    assert!(app.exit);
}

#[test]
fn browser_focus_stays_on_visible_panes() {
    let (mut app, mut input, conn) = browser_with_updates();
    let selected = app.update_selection.selected();
    for _ in 0..2 {
        app.handle_key_event(
            KeyEvent::new(KeyCode::Char('l'), KeyModifiers::CONTROL),
            &mut input,
            &conn,
        )
        .unwrap();
        assert!(app.focused_pane == BrowserPane::LatestUpdate);
    }
    press(&mut app, &mut input, &conn, KeyCode::Char('j'));
    assert_eq!(app.update_selection.selected(), selected);
    press(&mut app, &mut input, &conn, KeyCode::Char('u'));
    press(&mut app, &mut input, &conn, KeyCode::Backspace);
    assert!(app.focused_pane == BrowserPane::LatestUpdate);
    for _ in 0..2 {
        focus_projects(&mut app, &mut input, &conn);
        assert!(app.focused_pane == BrowserPane::Projects);
    }
}

#[test]
fn help_blocks_browser_actions_until_closed() {
    let (mut app, mut input, conn) = browser_with_updates();
    press(&mut app, &mut input, &conn, KeyCode::Char('?'));
    for key in [
        KeyCode::Char('A'),
        KeyCode::Char('a'),
        KeyCode::Char('u'),
        KeyCode::Down,
        KeyCode::Enter,
    ] {
        press(&mut app, &mut input, &conn, key);
    }
    assert!(app.show_help);
    assert!(!app.show_project_input);
    assert!(!app.show_update_input);
    assert!(!app.show_update_table);
    assert!(app.pending_project_delete_id.is_none());
    assert_eq!(app.project_selection.selected(), Some(0));
    for close in [KeyCode::Backspace, KeyCode::Char('?')] {
        app.show_help = true;
        press(&mut app, &mut input, &conn, close);
        assert!(!app.show_help);
        assert!(!app.exit);
        assert_eq!(app.opened_project_id.as_deref(), Some("a"));
    }
    app.show_help = true;
    press(&mut app, &mut input, &conn, KeyCode::Char('q'));
    assert!(app.exit);
}

#[test]
fn shift_enter_adds_newlines_only_to_body_and_next_and_saves_them() {
    let (mut app, mut input, conn) = browser_with_updates();
    press(&mut app, &mut input, &conn, KeyCode::Char('a'));
    input.input = "Multiline".into();
    input.character_index = input.input.chars().count();
    app.handle_key_event(
        KeyEvent::new(KeyCode::Enter, KeyModifiers::SHIFT),
        &mut input,
        &conn,
    )
    .unwrap();
    assert!(input.update_step == UpdateStep::Body);
    for step in [UpdateStep::Body, UpdateStep::Next] {
        input.input = "firstsecond".into();
        input.character_index = 5;
        app.handle_key_event(
            KeyEvent::new(KeyCode::Enter, KeyModifiers::SHIFT),
            &mut input,
            &conn,
        )
        .unwrap();
        assert!(input.update_step == step);
        assert_eq!(input.input, "first\nsecond");
        assert_eq!(input.character_index, 6);
        press(&mut app, &mut input, &conn, KeyCode::Enter);
    }
    press(&mut app, &mut input, &conn, KeyCode::Enter);
    let updates = sqlite::get_updates(&conn, "a").unwrap();
    let saved = updates.iter().find(|u| u.title == "Multiline").unwrap();
    assert_eq!(saved.body, "first\nsecond");
    assert_eq!(saved.next, "first\nsecond");

    press(&mut app, &mut input, &conn, KeyCode::Char('A'));
    app.handle_key_event(
        KeyEvent::new(KeyCode::Enter, KeyModifiers::SHIFT),
        &mut input,
        &conn,
    )
    .unwrap();
    assert!(input.project_step == ProjectStep::Directory);
    assert!(input.input.is_empty());
}

#[test]
fn update_delete_confirmation_blocks_keys_and_cancel_preserves_data() {
    let (mut app, mut input, conn) = browser_with_updates();
    press(&mut app, &mut input, &conn, KeyCode::Char('u'));
    press(&mut app, &mut input, &conn, KeyCode::Char('d'));
    assert_eq!(app.pending_update_delete_id.as_deref(), Some("latest"));
    for key in [
        KeyCode::Down,
        KeyCode::Right,
        KeyCode::Char('d'),
        KeyCode::Char('q'),
    ] {
        press(&mut app, &mut input, &conn, key);
    }
    assert_eq!(app.update_selection.selected(), Some(0));
    assert_eq!(app.pending_update_delete_id.as_deref(), Some("latest"));
    assert!(!app.exit);
    assert_eq!(sqlite::get_updates(&conn, "a").unwrap().len(), 2);
    press(&mut app, &mut input, &conn, KeyCode::Esc);
    assert!(app.pending_update_delete_id.is_none());
    assert!(app.show_update_table);
    assert_eq!(app.updates.len(), 2);
    assert_eq!(sqlite::get_updates(&conn, "a").unwrap().len(), 2);
}

#[test]
fn confirmed_update_delete_uses_original_id_and_handles_last_update() {
    let (mut app, mut input, conn) = browser_with_updates();
    app.opened_update_id = Some("latest".into());
    press(&mut app, &mut input, &conn, KeyCode::Char('u'));
    press(&mut app, &mut input, &conn, KeyCode::Char('d'));
    app.updates.swap(0, 1);
    press(&mut app, &mut input, &conn, KeyCode::Enter);
    assert!(app.pending_update_delete_id.is_none());
    assert!(app.opened_update_id.is_none());
    assert!(app.show_update_table);
    assert_eq!(app.updates.len(), 1);
    assert_eq!(app.updates[0].id, "older");
    assert_eq!(sqlite::get_updates(&conn, "a").unwrap()[0].id, "older");
    assert_eq!(sqlite::get_updates(&conn, "b").unwrap().len(), 1);
    assert_eq!(app.update_selection.selected(), Some(0));
    press(&mut app, &mut input, &conn, KeyCode::Char('d'));
    press(&mut app, &mut input, &conn, KeyCode::Enter);
    assert!(app.updates.is_empty());
    assert!(sqlite::get_updates(&conn, "a").unwrap().is_empty());
    assert_eq!(app.update_selection.selected(), None);
    assert_eq!(app.opened_project_id.as_deref(), Some("a"));
    press(&mut app, &mut input, &conn, KeyCode::Char('d'));
    assert!(app.pending_update_delete_id.is_none());
}

#[test]
fn update_delete_ignores_missing_selection_and_preserves_data_on_failure() {
    let (mut app, mut input, conn) = browser_with_updates();
    press(&mut app, &mut input, &conn, KeyCode::Char('u'));
    for selection in [None, Some(10)] {
        app.update_selection.select(selection);
        press(&mut app, &mut input, &conn, KeyCode::Char('d'));
        assert!(app.pending_update_delete_id.is_none());
    }
    conn.execute_batch(
        "CREATE TRIGGER fail_delete_update BEFORE DELETE ON updates
         BEGIN SELECT RAISE(FAIL, 'forced delete failure'); END;",
    )
    .unwrap();
    app.update_selection.select(Some(1));
    app.opened_update_id = Some("older".into());
    press(&mut app, &mut input, &conn, KeyCode::Char('d'));
    press(&mut app, &mut input, &conn, KeyCode::Enter);
    assert!(app.pending_update_delete_id.is_none());
    assert!(
        app.err
            .as_deref()
            .unwrap()
            .contains("forced delete failure")
    );
    assert_eq!(app.opened_update_id.as_deref(), Some("older"));
    assert_eq!(app.update_selection.selected(), Some(1));
    assert_eq!(app.updates.len(), 2);
    assert_eq!(sqlite::get_updates(&conn, "a").unwrap().len(), 2);
}

#[test]
fn edit_prefills_each_field_and_updates_the_target_without_inserting() {
    for (table, opened, id) in [
        (false, None, "latest"),
        (false, Some("older"), "older"),
        (true, None, "older"),
    ] {
        let (mut app, mut input, conn) = browser_with_updates();
        app.opened_update_id = opened.map(String::from);
        if table {
            press(&mut app, &mut input, &conn, KeyCode::Char('u'));
            app.update_selection.select(Some(1));
        }
        let original = sqlite::get_update(&conn, id).unwrap();
        press(&mut app, &mut input, &conn, KeyCode::Char('e'));
        assert_eq!(input.editing_update.as_ref().unwrap().id, id);
        for value in [&original.title, &original.body, &original.next] {
            assert_eq!(&input.input, value);
            submit(&mut app, &mut input, &conn, " edited");
        }
        press(&mut app, &mut input, &conn, KeyCode::Enter);
        let saved = sqlite::get_update(&conn, id).unwrap();
        assert_eq!(saved.title, format!("{} edited", original.title));
        assert_eq!(saved.body, format!("{} edited", original.body));
        assert_eq!(saved.next, format!("{} edited", original.next));
        assert_eq!(saved.created_at, original.created_at);
        assert!(saved.updated_at > original.updated_at);
        assert_eq!(sqlite::get_updates(&conn, "a").unwrap().len(), 2);
        assert_eq!(
            sqlite::get_update(&conn, "beta").unwrap().title,
            "Beta progress"
        );
        assert_eq!(app.opened_update_id.as_deref(), Some(id));
        assert_eq!(app.updates[app.update_selection.selected().unwrap()].id, id);
        assert!(!app.show_update_input);
        assert_eq!(app.show_update_table, table);
        assert!(input.editing_update.is_none());
    }
}

#[test]
fn cancelling_edit_at_each_step_leaves_data_unchanged_and_clears_edit_mode() {
    for completed in 0..=3 {
        let (mut app, mut input, conn) = browser_with_updates();
        press(&mut app, &mut input, &conn, KeyCode::Char('u'));
        press(&mut app, &mut input, &conn, KeyCode::Char('e'));
        for _ in 0..completed {
            submit(&mut app, &mut input, &conn, " changed");
        }
        press(&mut app, &mut input, &conn, KeyCode::Esc);
        assert!(app.show_update_table);
        assert!(!app.show_update_input);
        assert!(input.editing_update.is_none());
        let saved = sqlite::get_update(&conn, "latest").unwrap();
        assert_eq!(
            (
                saved.title.as_str(),
                saved.body.as_str(),
                saved.next.as_str()
            ),
            ("Latest", "Latest body", "Next")
        );
        press(&mut app, &mut input, &conn, KeyCode::Esc);
        press(&mut app, &mut input, &conn, KeyCode::Char('a'));
        assert!(input.input.is_empty());
        assert!(input.update.title.is_none());
    }
}

#[test]
fn edit_validates_cleared_fields_and_preserves_changes_for_save_retry() {
    let (mut app, mut input, conn) = browser_with_updates();
    press(&mut app, &mut input, &conn, KeyCode::Char('e'));
    for (step, replacement) in [
        (UpdateStep::Title, "Renamed"),
        (UpdateStep::Body, "first\nsecond"),
    ] {
        clear_field(&mut app, &mut input, &conn);
        press(&mut app, &mut input, &conn, KeyCode::Enter);
        assert!(input.update_step == step);
        assert!(app.err.is_some());
        submit(&mut app, &mut input, &conn, replacement);
    }
    clear_field(&mut app, &mut input, &conn);
    press(&mut app, &mut input, &conn, KeyCode::Enter);
    conn.execute_batch("CREATE TRIGGER fail_edit BEFORE UPDATE ON updates BEGIN SELECT RAISE(FAIL, 'edit failed'); END;").unwrap();
    press(&mut app, &mut input, &conn, KeyCode::Enter);
    assert!(app.err.is_some());
    assert!(input.update_step == UpdateStep::Confirm);
    assert_eq!(input.update.body.as_deref(), Some("first\nsecond"));
    assert_eq!(sqlite::get_update(&conn, "latest").unwrap().title, "Latest");
    conn.execute_batch("DROP TRIGGER fail_edit").unwrap();
    press(&mut app, &mut input, &conn, KeyCode::Enter);
    assert!(app.err.is_none());
    let saved = sqlite::get_update(&conn, "latest").unwrap();
    assert_eq!(saved.title, "Renamed");
    assert_eq!(saved.body, "first\nsecond");
    assert_eq!(saved.next, "None");
    assert_eq!(sqlite::get_updates(&conn, "a").unwrap().len(), 2);
}

#[test]
fn edit_requires_an_update_and_reports_missing_records() {
    let (mut app, mut input, conn) = browser_with_updates();
    focus_projects(&mut app, &mut input, &conn);
    press(&mut app, &mut input, &conn, KeyCode::Char('e'));
    assert!(!app.show_update_input);
    press(&mut app, &mut input, &conn, KeyCode::Char('u'));
    for selected in [None, Some(10)] {
        app.update_selection.select(selected);
        press(&mut app, &mut input, &conn, KeyCode::Char('e'));
        assert!(!app.show_update_input);
    }
    app.update_selection.select(Some(0));
    sqlite::delete_update(&conn, "latest").unwrap();
    press(&mut app, &mut input, &conn, KeyCode::Char('e'));
    assert!(!app.show_update_input);
    assert!(app.err.is_some());
    app.update_selection.select(Some(1));
    press(&mut app, &mut input, &conn, KeyCode::Char('e'));
    sqlite::delete_update(&conn, "older").unwrap();
    for _ in 0..4 {
        press(&mut app, &mut input, &conn, KeyCode::Enter);
    }
    assert!(app.show_update_input);
    assert!(app.err.is_some());
    assert!(sqlite::get_updates(&conn, "a").unwrap().is_empty());
}

fn rendered_text(app: &mut App, input: &mut Input, width: u16, height: u16) -> String {
    let mut terminal =
        ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, height)).unwrap();
    terminal.draw(|frame| app.render(frame, input)).unwrap();
    terminal
        .backend()
        .buffer()
        .content
        .iter()
        .map(|cell| cell.symbol())
        .collect()
}

/// Opens help with `key`, then closes it with Backspace.
fn open_and_close_help(app: &mut App, input: &mut Input, conn: &Connection, key: KeyCode) {
    press(app, input, conn, key);
    assert!(app.show_help);
    assert!(rendered_text(app, input, 120, 24).contains("Trail keybindings"));
    press(app, input, conn, KeyCode::Backspace);
    assert!(!app.show_help);
}

#[test]
fn help_opens_over_pages_and_popups_but_not_forms() {
    let (mut app, mut input, conn) = browser_with_updates();

    press(&mut app, &mut input, &conn, KeyCode::Char('u'));
    open_and_close_help(&mut app, &mut input, &conn, KeyCode::Char('?'));
    assert!(app.show_update_table);

    press(&mut app, &mut input, &conn, KeyCode::Char('d'));
    open_and_close_help(&mut app, &mut input, &conn, KeyCode::Char('?'));
    assert!(app.pending_update_delete_id.is_some());
    assert!(rendered_text(&mut app, &mut input, 120, 24).contains("Delete update?"));
    press(&mut app, &mut input, &conn, KeyCode::Esc);
    press(&mut app, &mut input, &conn, KeyCode::Backspace);

    // Forms take ? as text and never open help, from a field or the confirmation.
    press(&mut app, &mut input, &conn, KeyCode::Char('a'));
    type_text(&mut app, &mut input, &conn, "Why?");
    assert_eq!(input.input, "Why?");
    for field in ["", "body", ""] {
        submit(&mut app, &mut input, &conn, field);
    }
    assert!(input.update_step == UpdateStep::Confirm);
    press(&mut app, &mut input, &conn, KeyCode::Char('?'));
    assert!(!app.show_help);
}

#[test]
fn help_is_visible_without_projects_and_its_contents_are_reachable() {
    let (mut app, mut input, conn) = browser();
    press(&mut app, &mut input, &conn, KeyCode::Char('?'));
    assert!(rendered_text(&mut app, &mut input, 80, 16).contains("Trail keybindings"));
    press(&mut app, &mut input, &conn, KeyCode::End);
    assert!(rendered_text(&mut app, &mut input, 80, 16).contains("Backspace / ?: close"));
    press(&mut app, &mut input, &conn, KeyCode::Down);
    assert!(rendered_text(&mut app, &mut input, 80, 16).contains("Backspace / ?: close"));
    press(&mut app, &mut input, &conn, KeyCode::Home);
    assert!(rendered_text(&mut app, &mut input, 80, 16).contains("Browser"));
    press(&mut app, &mut input, &conn, KeyCode::Char('G'));
    assert!(rendered_text(&mut app, &mut input, 80, 16).contains("Backspace / ?: close"));
    press(&mut app, &mut input, &conn, KeyCode::Char('g'));
    assert!(rendered_text(&mut app, &mut input, 80, 16).contains("Browser"));
    press(&mut app, &mut input, &conn, KeyCode::Backspace);
    press(&mut app, &mut input, &conn, KeyCode::Char('A'));
    assert!(app.show_project_input);
}

#[test]
fn scrolling_reaches_long_update_text_and_resets_when_opening_another_update() {
    let (mut app, mut input, conn) = browser_with_updates();
    app.updates[0].title = "TOP_TITLE".into();
    app.updates[0].body = format!("{}\nBODY_END", "界abc".repeat(300));
    app.updates[0].next = "NEXT_STEP".into();
    for (width, height) in [(80, 24), (40, 12)] {
        press(&mut app, &mut input, &conn, KeyCode::End);
        let text = rendered_text(&mut app, &mut input, width, height);
        assert!(text.contains("BODY_END"));
        assert!(text.contains("NEXT_STEP"));
        assert!(!text.contains("TOP_TITLE"));
        press(&mut app, &mut input, &conn, KeyCode::PageDown);
        assert!(rendered_text(&mut app, &mut input, width, height).contains("NEXT_STEP"));
        press(&mut app, &mut input, &conn, KeyCode::Home);
        assert!(rendered_text(&mut app, &mut input, width, height).contains("TOP_TITLE"));
    }
    press(&mut app, &mut input, &conn, KeyCode::Char('j'));
    assert!(app.detail_scroll > 0);
    press(&mut app, &mut input, &conn, KeyCode::Char('u'));
    press(&mut app, &mut input, &conn, KeyCode::Down);
    press(&mut app, &mut input, &conn, KeyCode::Enter);
    assert_eq!(app.detail_scroll, 0);
    assert!(rendered_text(&mut app, &mut input, 80, 24).contains("Older body"));
}

#[test]
fn confirmation_scrolling_preserves_the_draft_and_allows_saving() {
    let (mut app, mut input, conn) = browser_with_updates();
    press(&mut app, &mut input, &conn, KeyCode::Char('a'));
    let body = format!("{}\nBODY_END", "line\n".repeat(40));
    for field in ["Scrollable", body.as_str(), "NEXT_STEP"] {
        submit(&mut app, &mut input, &conn, field);
    }
    for key in [KeyCode::Char('j'), KeyCode::PageDown, KeyCode::End] {
        press(&mut app, &mut input, &conn, key);
    }
    assert!(rendered_text(&mut app, &mut input, 80, 16).contains("NEXT_STEP"));
    press(&mut app, &mut input, &conn, KeyCode::Home);
    press(&mut app, &mut input, &conn, KeyCode::Up);
    assert!(rendered_text(&mut app, &mut input, 80, 16).contains("Scrollable"));
    assert_eq!(input.update.body.as_deref(), Some(body.as_str()));
    press(&mut app, &mut input, &conn, KeyCode::Enter);
    let updates = sqlite::get_updates(&conn, "a").unwrap();
    let saved = updates
        .iter()
        .find(|update| update.title == "Scrollable")
        .unwrap();
    assert_eq!(saved.body, body);
    assert_eq!(saved.next, "NEXT_STEP");
    assert_eq!(app.detail_scroll, 0);
}

fn git(dir: &std::path::Path, args: &[&str]) {
    let status = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args([
            "-c",
            "user.name=Trail Test",
            "-c",
            "user.email=test@trail.invalid",
        ])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .status()
        .unwrap();
    assert!(status.success());
}

/// Opens a project whose directory is a fresh git repo on `main`.
fn browser_with_git_project(temp_dir: &TestDirectory) -> (App, Input, Connection, PathBuf) {
    let (mut app, mut input, conn) = browser();
    let dir = PathBuf::from(temp_dir.create_project_directory("repo"));
    git(&dir, &["init", "-q", "-b", "main"]);
    conn.execute(
        "INSERT INTO projects (id, name, directory, created_at, updated_at)
         VALUES ('git', 'Repo', ?1, '2026-09-19 04:00:00', '2026-09-19 04:00:00')",
        [dir.to_str().unwrap()],
    )
    .unwrap();
    app.reload_projects(&conn).unwrap();
    press(&mut app, &mut input, &conn, KeyCode::Enter);
    (app, input, conn, dir)
}

fn commit(dir: &std::path::Path, name: &str, contents: &str, message: &str) {
    fs::write(dir.join(name), contents).unwrap();
    git(dir, &["add", name]);
    git(dir, &["commit", "-q", "-m", message]);
}

#[test]
fn git_view_needs_an_opened_git_project() {
    let (mut app, mut input, conn) = browser_with_updates();
    assert!(app.git.repos.is_empty());

    press(&mut app, &mut input, &conn, KeyCode::Char('g'));

    assert!(!app.show_git_view);
    let text = rendered_text(&mut app, &mut input, 120, 24);
    assert!(!text.contains("(g) git"));
    assert!(!text.contains("Alpha git"));
}

#[test]
fn opened_git_project_shows_marker_summary_and_git_hint() {
    let temp_dir = TestDirectory::new();
    let (mut app, mut input, conn, dir) = browser_with_git_project(&temp_dir);
    commit(&dir, "a.txt", "a\n", "first");
    fs::write(dir.join("new.txt"), "new").unwrap();
    focus_projects(&mut app, &mut input, &conn);
    press(&mut app, &mut input, &conn, KeyCode::Enter);

    let text = rendered_text(&mut app, &mut input, 160, 24);

    assert!(text.contains("Repo git"));
    assert!(text.contains("main · 1 file changed · last commit just now"));
    assert!(text.contains("(g) git"));
}

#[test]
fn git_view_walks_branches_commits_and_diff_then_steps_back() {
    let temp_dir = TestDirectory::new();
    let (mut app, mut input, conn, dir) = browser_with_git_project(&temp_dir);
    commit(
        &dir,
        "a.txt",
        "a\n",
        "first: a subject far too long to fit in half of a 120 column screen",
    );
    commit(&dir, "b.txt", "second line\n", "second: a longer subject");
    git(&dir, &["branch", "feature"]);
    fs::write(dir.join("a.txt"), "changed\n").unwrap();

    // g opens the git view only from the Latest Update pane; on Projects it goes to the top.
    focus_projects(&mut app, &mut input, &conn);
    press(&mut app, &mut input, &conn, KeyCode::Char('g'));
    assert!(!app.show_git_view);
    app.handle_key_event(
        KeyEvent::new(KeyCode::Char('l'), KeyModifiers::CONTROL),
        &mut input,
        &conn,
    )
    .unwrap();
    press(&mut app, &mut input, &conn, KeyCode::Char('g'));
    assert!(app.show_git_view);
    let selected = app.git.branch_selection.selected().unwrap();
    assert_eq!(app.git.branches[selected].name, "main");
    let text = rendered_text(&mut app, &mut input, 120, 24);
    assert!(text.contains("Branches"));
    assert!(text.contains("* main"));
    assert!(text.contains("Choose a branch, then a commit"));

    press(&mut app, &mut input, &conn, KeyCode::Enter);
    assert_eq!(app.git.opened_branch.as_deref(), Some("main"));
    assert!(matches!(app.git.entries[0], GitEntry::Uncommitted));
    assert_eq!(app.git.entries.len(), 3);
    let text = rendered_text(&mut app, &mut input, 120, 24);
    assert!(text.contains("second: a longer subject · just now"));
    assert!(text.contains("first: a subject far too long to fit… · just now"));
    press(&mut app, &mut input, &conn, KeyCode::Char('G'));
    assert_eq!(app.git.entry_selection.selected(), Some(2));
    press(&mut app, &mut input, &conn, KeyCode::Char('g'));
    assert_eq!(app.git.entry_selection.selected(), Some(0));

    press(&mut app, &mut input, &conn, KeyCode::Down);
    press(&mut app, &mut input, &conn, KeyCode::Enter);
    assert!(app.git.focused_pane == GitPane::Diff);
    let text = rendered_text(&mut app, &mut input, 120, 24);
    assert!(text.contains("second"));
    assert!(text.contains("+second line"));

    press(&mut app, &mut input, &conn, KeyCode::Backspace);
    assert!(app.git.focused_pane == GitPane::List);
    press(&mut app, &mut input, &conn, KeyCode::Backspace);
    assert!(app.git.opened_branch.is_none());
    assert_eq!(app.git.branch_selection.selected(), Some(selected));
    press(&mut app, &mut input, &conn, KeyCode::Backspace);
    assert!(!app.show_git_view);
    assert!(!app.exit);
}

#[test]
fn git_view_without_commits_shows_uncommitted_changes() {
    let temp_dir = TestDirectory::new();
    let (mut app, mut input, conn, dir) = browser_with_git_project(&temp_dir);
    fs::write(dir.join("new.txt"), "new").unwrap();

    press(&mut app, &mut input, &conn, KeyCode::Char('g'));
    assert!(app.err.is_none());
    assert_eq!(app.git.opened_branch.as_deref(), Some("main"));

    press(&mut app, &mut input, &conn, KeyCode::Enter);
    let text = rendered_text(&mut app, &mut input, 120, 24);
    assert!(text.contains("Untracked:"));
    assert!(text.contains("new.txt"));

    press(&mut app, &mut input, &conn, KeyCode::Backspace);
    press(&mut app, &mut input, &conn, KeyCode::Backspace);
    assert!(!app.show_git_view);
}

#[test]
fn git_view_refresh_picks_up_new_commits() {
    let temp_dir = TestDirectory::new();
    let (mut app, mut input, conn, dir) = browser_with_git_project(&temp_dir);
    commit(&dir, "a.txt", "a\n", "first");
    press(&mut app, &mut input, &conn, KeyCode::Char('g'));
    press(&mut app, &mut input, &conn, KeyCode::Enter);
    assert_eq!(app.git.entries.len(), 1);

    commit(&dir, "b.txt", "b\n", "second");
    press(&mut app, &mut input, &conn, KeyCode::Char('r'));

    assert_eq!(app.git.entries.len(), 2);
    assert!(app.err.is_none());
}

#[test]
fn new_updates_record_branch_and_commit_and_edits_keep_them() {
    let temp_dir = TestDirectory::new();
    let (mut app, mut input, conn, dir) = browser_with_git_project(&temp_dir);
    commit(&dir, "a.txt", "a\n", "first");
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(&dir)
        .args(["rev-parse", "HEAD"])
        .output()
        .unwrap();
    let first = String::from_utf8(output.stdout).unwrap().trim().to_string();

    press(&mut app, &mut input, &conn, KeyCode::Char('a'));
    submit(&mut app, &mut input, &conn, "Progress");
    submit(&mut app, &mut input, &conn, "Did things");
    submit(&mut app, &mut input, &conn, "");
    press(&mut app, &mut input, &conn, KeyCode::Enter);

    let saved = &sqlite::get_updates(&conn, "git").unwrap()[0];
    assert_eq!(saved.branch.as_deref(), Some("main"));
    assert_eq!(saved.commit_sha.as_deref(), Some(first.as_str()));
    let text = rendered_text(&mut app, &mut input, 160, 24);
    assert!(text.contains(&format!("written on main @ {}", &first[..7])));

    commit(&dir, "b.txt", "b\n", "second");
    press(&mut app, &mut input, &conn, KeyCode::Char('e'));
    assert!(input.editing_update.is_some());
    submit(&mut app, &mut input, &conn, " edited");
    for _ in 0..3 {
        press(&mut app, &mut input, &conn, KeyCode::Enter);
    }

    let edited = sqlite::get_update(&conn, &saved.id).unwrap();
    assert_eq!(edited.title, "Progress edited");
    assert_eq!(edited.commit_sha.as_deref(), Some(first.as_str()));
}

const SCREEN: (u16, u16) = (120, 24);

/// Draws a frame and returns the cell where `text` first appears.
fn find_on_screen(app: &mut App, input: &mut Input, text: &str) -> (u16, u16) {
    find_on_screen_of_size(app, input, text, SCREEN)
}

fn find_on_screen_of_size(
    app: &mut App,
    input: &mut Input,
    text: &str,
    (width, height): (u16, u16),
) -> (u16, u16) {
    let mut terminal =
        ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, height)).unwrap();
    terminal.draw(|frame| app.render(frame, input)).unwrap();
    let buffer = terminal.backend().buffer();
    for y in 0..height {
        let row: String = (0..width).map(|x| buffer[(x, y)].symbol()).collect();
        if let Some(index) = row.find(text) {
            return (row[..index].chars().count() as u16, y);
        }
    }
    panic!("{text:?} is not on screen");
}

fn mouse(
    app: &mut App,
    input: &mut Input,
    conn: &Connection,
    kind: MouseEventKind,
    at: (u16, u16),
) {
    let event = MouseEvent {
        kind,
        column: at.0,
        row: at.1,
        modifiers: KeyModifiers::NONE,
    };
    app.handle_mouse_event(event, input, conn).unwrap();
}

/// Left-clicks the first place `text` appears on screen.
fn click(app: &mut App, input: &mut Input, conn: &Connection, text: &str) {
    let at = find_on_screen(app, input, text);
    mouse(
        app,
        input,
        conn,
        MouseEventKind::Down(MouseButton::Left),
        at,
    );
}

#[test]
fn clicking_a_project_opens_it_and_clicking_a_pane_focuses_it() {
    let (mut app, mut input, conn) = browser();
    seed_projects(&conn);
    app.reload_projects(&conn).unwrap();

    click(&mut app, &mut input, &conn, "Beta");
    assert_eq!(app.opened_project_id.as_deref(), Some("b"));
    assert!(app.focused_pane == BrowserPane::LatestUpdate);

    click(&mut app, &mut input, &conn, "Projects");
    assert!(app.focused_pane == BrowserPane::Projects);
}

#[test]
fn clicking_a_hint_presses_its_key_but_multi_key_hints_do_nothing() {
    let (mut app, mut input, conn) = browser();
    seed_projects(&conn);
    app.reload_projects(&conn).unwrap();

    click(&mut app, &mut input, &conn, "(j/k) select");
    assert_eq!(app.project_selection.selected(), Some(0));

    click(&mut app, &mut input, &conn, "(A) new");
    assert!(app.show_project_input);
    click(&mut app, &mut input, &conn, "(Esc) cancel");
    assert!(!app.show_project_input);

    press(&mut app, &mut input, &conn, KeyCode::Char('?'));
    click(&mut app, &mut input, &conn, "(Backspace) close");
    assert!(!app.show_help);

    press(&mut app, &mut input, &conn, KeyCode::Enter);
    press(&mut app, &mut input, &conn, KeyCode::Char('u'));
    click(&mut app, &mut input, &conn, "(Backspace) back");
    assert!(!app.show_update_table);
}

#[test]
fn help_rows_wrap_on_narrow_screens_and_keep_every_hint_clickable() {
    let (mut app, mut input, conn) = browser();
    seed_projects(&conn);
    app.reload_projects(&conn).unwrap();

    let at = find_on_screen_of_size(&mut app, &mut input, "(q) quit", (40, 12));
    mouse(
        &mut app,
        &mut input,
        &conn,
        MouseEventKind::Down(MouseButton::Left),
        at,
    );

    assert!(app.exit);
}

#[test]
fn popup_keys_are_clickable_and_the_screen_behind_it_is_not() {
    let (mut app, mut input, conn) = browser_with_updates();
    focus_projects(&mut app, &mut input, &conn);
    press(&mut app, &mut input, &conn, KeyCode::Char('d'));

    click(&mut app, &mut input, &conn, "Beta");
    assert_eq!(app.opened_project_id.as_deref(), Some("a"));
    click(&mut app, &mut input, &conn, "(Esc) cancel");
    assert!(app.pending_project_delete_id.is_none());

    press(&mut app, &mut input, &conn, KeyCode::Char('d'));
    click(&mut app, &mut input, &conn, "(Enter) delete");
    assert_eq!(sqlite::get_projects(&conn).unwrap().len(), 1);
}

#[test]
fn clicking_an_update_row_selects_it_and_only_a_second_click_opens_it() {
    let (mut app, mut input, conn) = browser_with_updates();
    press(&mut app, &mut input, &conn, KeyCode::Char('u'));

    // The first row starts out selected, but one click still only selects it.
    click(&mut app, &mut input, &conn, "Latest body");
    assert!(app.show_update_table);

    click(&mut app, &mut input, &conn, "Older body");
    assert_eq!(app.update_selection.selected(), Some(1));
    assert!(app.show_update_table);

    click(&mut app, &mut input, &conn, "Older body");
    assert!(!app.show_update_table);
    assert_eq!(app.opened_update_id.as_deref(), Some("older"));
}

#[test]
fn scrolling_over_a_pane_focuses_and_scrolls_it() {
    let (mut app, mut input, conn) = browser_with_updates();
    app.updates[0].body = "line\n".repeat(100);
    focus_projects(&mut app, &mut input, &conn);

    let at = find_on_screen(&mut app, &mut input, "Latest Update");
    mouse(&mut app, &mut input, &conn, MouseEventKind::ScrollDown, at);

    assert!(app.focused_pane == BrowserPane::LatestUpdate);
    assert_eq!(app.detail_scroll, 1);
}

#[test]
fn clicking_a_branch_then_a_commit_opens_its_diff() {
    let temp_dir = TestDirectory::new();
    let (mut app, mut input, conn, dir) = browser_with_git_project(&temp_dir);
    commit(&dir, "a.txt", "a\n", "first");
    commit(&dir, "b.txt", "b\n", "second");
    press(&mut app, &mut input, &conn, KeyCode::Char('g'));

    click(&mut app, &mut input, &conn, "* main");
    assert_eq!(app.git.opened_branch.as_deref(), Some("main"));

    click(&mut app, &mut input, &conn, " first");
    assert!(app.git.focused_pane == GitPane::Diff);
    assert!(app.git.diff_title.ends_with("first"));
}

#[test]
fn clicking_prompt_keys_in_the_latest_update_pane_does_what_they_say() {
    let (mut app, mut input, conn) = browser();
    seed_projects(&conn);
    app.reload_projects(&conn).unwrap();
    let first = app.projects[0].id.clone();

    let (x, y) = find_on_screen(&mut app, &mut input, "press Enter");
    mouse(
        &mut app,
        &mut input,
        &conn,
        MouseEventKind::Down(MouseButton::Left),
        (x + 6, y),
    );
    assert_eq!(app.opened_project_id, Some(first));

    let (x, y) = find_on_screen(&mut app, &mut input, "Press a");
    mouse(
        &mut app,
        &mut input,
        &conn,
        MouseEventKind::Down(MouseButton::Left),
        (x + 6, y),
    );
    assert!(app.show_update_input);
}

#[test]
fn scrolling_over_the_git_diff_pane_before_a_diff_leaves_the_list_alone() {
    let temp_dir = TestDirectory::new();
    let (mut app, mut input, conn, dir) = browser_with_git_project(&temp_dir);
    commit(&dir, "a.txt", "a\n", "first");
    git(&dir, &["branch", "feature"]);
    press(&mut app, &mut input, &conn, KeyCode::Char('g'));
    let selected = app.git.branch_selection.selected();

    let at = find_on_screen(&mut app, &mut input, "Choose a branch");
    for kind in [MouseEventKind::ScrollDown, MouseEventKind::ScrollUp] {
        mouse(&mut app, &mut input, &conn, kind, at);
        assert_eq!(app.git.branch_selection.selected(), selected);
    }
    assert!(app.git.focused_pane == GitPane::List);
}

fn ctrl_key(app: &mut App, input: &mut Input, conn: &Connection, c: char) {
    app.handle_key_event(
        KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL),
        input,
        conn,
    )
    .unwrap();
}

fn plan_texts(conn: &Connection) -> Vec<(String, PlanState)> {
    sqlite::get_plan_items(conn, "a")
        .unwrap()
        .into_iter()
        .map(|item| (item.text, item.state))
        .collect()
}

fn selected_plan_text(app: &App) -> Option<String> {
    app.selected_plan_item().map(|item| item.text.clone())
}

#[test]
fn plan_pane_adds_edits_moves_and_deletes_items() {
    let (mut app, mut input, conn) = browser_with_updates();
    ctrl_key(&mut app, &mut input, &conn, 'j');
    assert!(app.focused_pane == BrowserPane::Plan);
    assert!(
        rendered_text(&mut app, &mut input, 120, 24).contains("No plan yet. Press a to add one.")
    );

    press(&mut app, &mut input, &conn, KeyCode::Char('a'));
    press(&mut app, &mut input, &conn, KeyCode::Enter);
    assert_eq!(app.err.as_deref(), Some("Must enter a plan item."));
    assert!(app.show_plan_input);
    submit(&mut app, &mut input, &conn, "One");
    for text in ["Two", "Three"] {
        press(&mut app, &mut input, &conn, KeyCode::Char('a'));
        submit(&mut app, &mut input, &conn, text);
    }
    assert!(!app.show_plan_input && app.err.is_none());
    assert_eq!(selected_plan_text(&app).as_deref(), Some("Three"));

    press(&mut app, &mut input, &conn, KeyCode::Char('K'));
    assert_eq!(selected_plan_text(&app).as_deref(), Some("Three"));
    press(&mut app, &mut input, &conn, KeyCode::Char('g'));
    press(&mut app, &mut input, &conn, KeyCode::Char('e'));
    assert_eq!(input.input, "One");
    submit(&mut app, &mut input, &conn, "!");
    let open = |text: &str| (text.to_string(), PlanState::Open);
    assert_eq!(
        plan_texts(&conn),
        [open("One!"), open("Three"), open("Two")]
    );

    press(&mut app, &mut input, &conn, KeyCode::Char('d'));
    press(&mut app, &mut input, &conn, KeyCode::Esc);
    assert_eq!(plan_texts(&conn).len(), 3);
    press(&mut app, &mut input, &conn, KeyCode::Char('d'));
    press(&mut app, &mut input, &conn, KeyCode::Enter);
    assert_eq!(plan_texts(&conn), [open("Three"), open("Two")]);
    assert_eq!(selected_plan_text(&app).as_deref(), Some("Three"));
}

#[test]
fn closed_plan_items_hide_until_shown_and_can_be_reopened() {
    let (mut app, mut input, conn) = browser_with_updates();
    for text in ["One", "Two", "Three"] {
        sqlite::insert_plan_item(&conn, "a", text).unwrap();
    }
    sqlite::close_plan_item(&conn, 1, PlanState::Done, Some("latest")).unwrap();
    focus_projects(&mut app, &mut input, &conn);
    press(&mut app, &mut input, &conn, KeyCode::Enter);
    ctrl_key(&mut app, &mut input, &conn, 'j');
    assert_eq!(selected_plan_text(&app).as_deref(), Some("Two"));

    press(&mut app, &mut input, &conn, KeyCode::Char('X'));
    assert_eq!(selected_plan_text(&app).as_deref(), Some("Three"));
    let text = rendered_text(&mut app, &mut input, 120, 24);
    assert!(text.contains("1 open · 2 closed hidden"), "{text}");
    assert!(!text.contains("One"));

    press(&mut app, &mut input, &conn, KeyCode::Char('c'));
    let text = rendered_text(&mut app, &mut input, 120, 24);
    assert!(text.contains("✓ One  done just now · in: Latest"), "{text}");
    assert!(text.contains("✗ Two  dropped just now"), "{text}");
    assert_eq!(selected_plan_text(&app).as_deref(), Some("Three"));

    press(&mut app, &mut input, &conn, KeyCode::Char('g'));
    press(&mut app, &mut input, &conn, KeyCode::Char('x'));
    press(&mut app, &mut input, &conn, KeyCode::Char('r'));
    let states: Vec<PlanState> = plan_texts(&conn)
        .into_iter()
        .map(|(_, state)| state)
        .collect();
    assert_eq!(
        states,
        [PlanState::Open, PlanState::Dropped, PlanState::Open]
    );
}

#[test]
fn clicking_a_prompt_key_in_a_pane_focuses_that_pane_first() {
    let (mut app, mut input, conn) = browser_with_updates();
    assert!(app.focused_pane == BrowserPane::LatestUpdate);

    let (x, y) = find_on_screen(&mut app, &mut input, "No plan yet. Press a");
    let at = (x + "No plan yet. Press ".len() as u16, y);
    mouse(
        &mut app,
        &mut input,
        &conn,
        MouseEventKind::Down(MouseButton::Left),
        at,
    );

    assert!(app.focused_pane == BrowserPane::Plan);
    assert!(app.show_plan_input);
    assert!(!app.show_update_input);
}

#[test]
fn render_uses_active_theme_colors() {
    let (mut app, mut input, _conn) = browser_with_updates();
    let custom = Theme::from_omarchy_str(
        r##"
        background = "#1e1e2e"
        foreground = "#cdd6f4"
        accent = "#89b4fa"
        muted = "#585b70"
        dark_foreground = "#6c7086"
        selection = "#45475a"
        "##,
    )
    .unwrap();
    app.theme = custom;

    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(100, 24)).unwrap();
    terminal
        .draw(|frame| app.render(frame, &mut input))
        .unwrap();
    let buffer = terminal.backend().buffer();

    // Unfocused Projects border at (0, 0) uses the theme's border and background.
    let corner = &buffer[(0, 0)];
    assert_eq!(corner.bg, custom.background);
    assert_eq!(corner.fg, custom.border);

    // Focused Latest Update border at (20, 0) uses the theme's accent.
    let focused_corner = &buffer[(20, 0)];
    assert_eq!(focused_corner.fg, custom.accent);
}
