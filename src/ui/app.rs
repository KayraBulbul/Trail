use crate::{
    core::update::git_context,
    database::sqlite,
    git::repo::{self, Branch, Commit, Diff, Head, Summary},
    types::{
        plan::{PlanItem, PlanState},
        project::Project,
        update::{Update, UpdateDraft},
    },
    ui::{
        input::Input,
        theme::{Theme, ThemeWatcher},
    },
    update::updater::Release,
};

use crossterm::event::{Event, MouseEventKind};
use ratatui::{
    DefaultTerminal,
    layout::Rect,
    widgets::{ListState, TableState},
};
use rusqlite::{Connection, Result};
use std::{
    collections::HashSet,
    io,
    path::{Path, PathBuf},
    sync::mpsc::Receiver,
    time::{Duration, Instant},
};

mod keybindings;
mod mouse;
mod render;

pub use mouse::Click;

#[cfg(test)]
mod tests;

#[derive(PartialEq)]
pub enum BrowserPane {
    Projects,
    LatestUpdate,
    Plan,
}

#[derive(PartialEq, Default)]
pub enum TablePane {
    #[default]
    Updates,
    Preview,
}

#[derive(PartialEq, Default)]
pub enum GitPane {
    #[default]
    List,
    Diff,
}

pub enum GitEntry {
    Uncommitted,
    Commit(Commit),
}

#[derive(PartialEq)]
pub enum DiffSource {
    Uncommitted,
    Commit(String),
}

#[derive(Default)]
pub struct GitState {
    /// Ids of projects whose directory is inside a git repo.
    pub repos: HashSet<String>,
    pub summary: Option<Summary>,
    pub branches: Vec<Branch>,
    pub branch_selection: ListState,
    /// When set, the list shows this branch's commits instead of the branches.
    pub opened_branch: Option<String>,
    pub entries: Vec<GitEntry>,
    pub entry_selection: ListState,
    pub diff: Option<Diff>,
    pub diff_source: Option<DiffSource>,
    pub diff_title: String,
    pub diff_scroll: u16,
    pub focused_pane: GitPane,
}

pub struct App {
    pub update_rx: Receiver<Release>,
    pub pending_release: Option<Release>,
    pub show_project_input: bool,
    pub show_update_input: bool,
    pub show_update_table: bool,
    pub show_update_popup: bool,
    pub show_git_view: bool,
    /// The form for adding or editing a plan item.
    pub show_plan_input: bool,
    pub install_on_exit: bool,
    pub show_help: bool,
    pub help_scroll: u16,
    pub detail_scroll: u16,
    pub table_pane: TablePane,
    pub preview_scroll: u16,
    pub confirmation_scroll: u16,
    pub projects: Vec<Project>,
    pub updates: Vec<Update>,
    pub update_selection: TableState,
    /// Every plan item of the opened project, open and closed, in plan order.
    pub plan: Vec<PlanItem>,
    /// Selects among the items the Plan pane shows (see `visible_plan`).
    pub plan_selection: ListState,
    pub show_closed_plan: bool,
    pub pending_plan_delete_id: Option<i64>,
    pub project_selection: ListState,
    pub opened_project_id: Option<String>,
    pub opened_update_id: Option<String>,
    pub pending_project_delete_id: Option<String>,
    pub pending_update_delete_id: Option<String>,
    pub focused_pane: BrowserPane,
    pub git: GitState,
    /// Clickable areas of the last drawn frame, topmost last.
    pub clicks: Vec<(Rect, Click)>,
    /// The update table row the last click selected. Clicking it again opens it;
    /// any key clears it, so a single click never opens a row.
    pub update_click: Option<usize>,
    pub theme: Theme,
    pub theme_watcher: ThemeWatcher,
    pub err: Option<String>,
    pub exit: bool,
}

impl App {
    /// The browser with nothing loaded yet. `update_rx` delivers a newer release
    /// if the background check finds one.
    pub fn new(update_rx: Receiver<Release>, theme_watcher: ThemeWatcher, theme: Theme) -> Self {
        Self {
            update_rx,
            pending_release: None,
            show_project_input: false,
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
            theme,
            theme_watcher,
            err: None,
            exit: false,
        }
    }

    pub fn run(&mut self, terminal: &mut DefaultTerminal, conn: &Connection) -> io::Result<()> {
        let mut text_in = Input::new();

        if let Err(err) = self.reload_projects(conn) {
            self.err = Some(format!("Couldn't load projects: {err}"));
        }

        while !self.exit {
            if let Ok(release) = self.update_rx.try_recv() {
                self.pending_release = Some(release);
            }
            if self.pending_release.is_some() && self.is_idle() {
                self.show_update_popup = true;
            }
            self.theme_watcher.refresh(&mut self.theme);

            terminal.draw(|frame| self.render(frame, &mut text_in))?;

            // Redraw after an event, or every 250ms without one. Moving the mouse
            // changes nothing on screen, and a terminal reports every cell it
            // crosses, so those events are dropped rather than each drawing a frame.
            let next_draw = Instant::now() + Duration::from_millis(250);
            while crossterm::event::poll(next_draw.saturating_duration_since(Instant::now()))? {
                match crossterm::event::read()? {
                    Event::Mouse(mouse_event)
                        if matches!(
                            mouse_event.kind,
                            MouseEventKind::Moved | MouseEventKind::Drag(_)
                        ) =>
                    {
                        continue;
                    }
                    Event::Key(key_event) => {
                        self.handle_key_event(key_event, &mut text_in, conn)?
                    }
                    Event::Mouse(mouse_event) => {
                        self.handle_mouse_event(mouse_event, &mut text_in, conn)?
                    }
                    _ => {}
                }
                break;
            }
        }

        Ok(())
    }

    fn is_idle(&self) -> bool {
        !self.show_update_table
            && !self.show_update_input
            && !self.show_project_input
            && !self.show_help
            && !self.show_git_view
            && !self.show_plan_input
            && self.pending_project_delete_id.is_none()
            && self.pending_update_delete_id.is_none()
            && self.pending_plan_delete_id.is_none()
    }

    /// The update selected in the updates table.
    fn selected_update(&self) -> Option<&Update> {
        self.updates.get(self.update_selection.selected()?)
    }

    /// Selects a row of the updates table and shows its preview from the top.
    fn select_update(&mut self, index: usize) {
        if self.update_selection.selected() != Some(index) {
            self.preview_scroll = 0;
        }
        self.update_selection.select(Some(index));
    }

    fn start_update_edit(&mut self, conn: &Connection, text_in: &mut Input, id: &str) {
        match sqlite::get_update(conn, id) {
            Ok(update) => {
                text_in.edit_update(update);
                self.show_update_input = true;
                self.err = None;
            }
            Err(error) => self.err = Some(format!("Couldn't load update: {error}")),
        }
    }

    /// The opened update, or the opened project's latest one.
    fn displayed_update(&self) -> Option<&Update> {
        let in_project = |update: &&Update| {
            self.opened_project_id.as_deref() == Some(update.project_id.as_str())
        };
        let opened =
            |update: &&Update| self.opened_update_id.as_deref() == Some(update.id.as_str());
        let mut updates = self.updates.iter().filter(in_project);
        updates.clone().find(opened).or_else(|| updates.next())
    }

    fn delete_project(&mut self, conn: &Connection, id: &str) {
        if let Err(error) = sqlite::delete_project(conn, id) {
            self.err = Some(format!("Unable to delete project: {error}"));
            return;
        }

        self.err = None;
        if self.opened_project_id.as_deref() == Some(id) {
            self.opened_project_id = None;
            self.git.summary = None;
            self.clear_updates();
            self.clear_plan();
        }
        let previous_index = self.project_selection.selected().unwrap_or(0);
        if let Err(error) = self.reload_projects(conn) {
            self.err = Some(format!("Unable to reload projects: {error}"));
        } else {
            let selection = clamped(previous_index, self.projects.len());
            self.project_selection.select(selection);
        }
    }

    fn delete_update(&mut self, conn: &Connection, id: &str) {
        if let Err(error) = sqlite::delete_update(conn, id) {
            self.err = Some(format!("Couldn't delete update: {error}"));
            return;
        }

        self.err = None;
        if self.opened_update_id.as_deref() == Some(id) {
            self.opened_update_id = None;
        }
        let previous_index = self.update_selection.selected().unwrap_or(0);
        if let Err(error) = self.reload_plan(conn) {
            self.err = Some(format!("Couldn't reload the plan: {error}"));
        }
        if let Err(error) = self.reload_updates(conn) {
            self.err = Some(format!("Couldn't reload updates: {error}"));
        } else if self.updates.is_empty() {
            self.update_selection = TableState::default();
        } else {
            let selection = clamped(previous_index, self.updates.len());
            self.update_selection.select(selection);
        }
    }

    /// The items the Plan pane lists: the open ones, plus closed ones when shown.
    fn visible_plan(&self) -> Vec<&PlanItem> {
        self.plan
            .iter()
            .filter(|item| self.show_closed_plan || item.state == PlanState::Open)
            .collect()
    }

    fn selected_plan_item(&self) -> Option<&PlanItem> {
        let index = self.plan_selection.selected()?;
        self.visible_plan().get(index).copied()
    }

    fn clear_plan(&mut self) {
        self.plan.clear();
        self.plan_selection = ListState::default();
    }

    fn reload_plan(&mut self, conn: &Connection) -> Result<()> {
        let id = self.opened_project_id.as_deref();
        self.plan = sqlite::get_plan_items(conn, id.expect("a project is open"))?;
        self.clamp_plan_selection(self.plan_selection.selected().unwrap_or(0));
        Ok(())
    }

    /// Selects the visible item at `index`, or the last one if there are fewer.
    fn clamp_plan_selection(&mut self, index: usize) {
        let selection = clamped(index, self.visible_plan().len());
        self.plan_selection.select(selection);
    }

    /// Reloads the plan after a change to it, keeping `keep` selected when it's
    /// still shown and otherwise staying at the same row.
    fn after_plan_change(
        &mut self,
        conn: &Connection,
        result: Result<()>,
        action: &str,
        keep: Option<i64>,
    ) {
        if let Err(error) = result {
            self.err = Some(format!("Couldn't {action}: {error}"));
            return;
        }
        self.err = None;
        let previous_index = self.plan_selection.selected().unwrap_or(0);
        if let Err(error) = self.reload_plan(conn) {
            self.err = Some(format!("Couldn't reload the plan: {error}"));
            return;
        }
        let kept = keep.and_then(|id| self.visible_plan().iter().position(|item| item.id == id));
        self.clamp_plan_selection(kept.unwrap_or(previous_index));
    }

    fn clear_updates(&mut self) {
        self.detail_scroll = 0;
        self.updates.clear();
        self.update_selection = TableState::default();
        self.opened_update_id = None;
    }

    fn reload_projects(&mut self, conn: &Connection) -> Result<()> {
        let projects = sqlite::get_projects(conn)?;
        self.git.repos = projects
            .iter()
            .filter(|project| repo::is_repo(Path::new(&project.directory)))
            .map(|project| project.id.clone())
            .collect();
        self.project_selection.select(clamped(0, projects.len()));
        self.projects = projects;
        Ok(())
    }

    fn reload_updates(&mut self, conn: &Connection) -> Result<()> {
        let id = self.opened_project_id.as_deref();
        self.updates = sqlite::get_updates(conn, id.expect("a project is open"))?;
        self.detail_scroll = 0;
        let selection = clamped(0, self.updates.len());
        self.update_selection.select(selection);
        Ok(())
    }

    fn opened_git_directory(&self) -> Option<PathBuf> {
        let id = self.opened_project_id.as_deref()?;
        if !self.git.repos.contains(id) {
            return None;
        }
        self.projects
            .iter()
            .find(|project| project.id == id)
            .map(|project| PathBuf::from(&project.directory))
    }

    /// Records the branch and `HEAD` commit on a new update. Leaves both `None`
    /// for non-git projects; git trouble shouldn't block saving an update.
    fn capture_git_context(&self, draft: &mut UpdateDraft) {
        let Some(dir) = self.opened_git_directory() else {
            return;
        };
        (draft.branch, draft.commit_sha) = git_context(&dir);
    }

    fn reload_git_summary(&mut self) {
        self.git.summary = None;
        let Some(dir) = self.opened_git_directory() else {
            return;
        };

        match repo::summary(&dir) {
            Ok(summary) => self.git.summary = Some(summary),
            Err(error) => self.err = Some(format!("Couldn't read git status: {error}")),
        }
    }

    fn open_git_view(&mut self) {
        self.git.opened_branch = None;
        self.git.entries.clear();
        self.git.diff = None;
        self.git.diff_source = None;
        self.git.diff_scroll = 0;
        self.git.focused_pane = GitPane::List;
        self.git.branch_selection = ListState::default();
        self.reload_git();

        let head = self.git.branches.iter().position(|branch| branch.is_head);
        let first = clamped(0, self.git.branches.len());
        self.git.branch_selection.select(head.or(first));

        // A repo without commits has no branches to pick, so go straight to its (empty) commits.
        if self.git.branches.is_empty()
            && let Some(Head::Branch(name)) = self.git.summary.as_ref().map(|summary| &summary.head)
        {
            let name = name.clone();
            self.open_git_branch(name);
        }
        self.show_git_view = true;
    }

    fn reload_git(&mut self) {
        let Some(dir) = self.opened_git_directory() else {
            return;
        };
        self.err = None;
        self.reload_git_summary();

        match repo::branches(&dir) {
            Ok(branches) => {
                let selected = self.git.branch_selection.selected().unwrap_or(0);
                let selection = clamped(selected, branches.len());
                self.git.branch_selection.select(selection);
                self.git.branches = branches;
            }
            Err(error) => self.err = Some(format!("Couldn't load branches: {error}")),
        }

        if let Some(branch) = self.git.opened_branch.clone() {
            let selected = self.git.entry_selection.selected();
            self.open_git_branch(branch);
            if let Some(index) = selected
                && let Some(index) = clamped(index, self.git.entries.len())
            {
                self.git.entry_selection.select(Some(index));
            }
        }

        if let Some(source) = self.git.diff_source.take() {
            let title = std::mem::take(&mut self.git.diff_title);
            let (scroll, focused_pane) = (
                self.git.diff_scroll,
                std::mem::take(&mut self.git.focused_pane),
            );
            self.open_git_diff(source, title);
            self.git.diff_scroll = scroll;
            self.git.focused_pane = focused_pane;
        }
    }

    fn open_git_branch(&mut self, branch: String) {
        let Some(dir) = self.opened_git_directory() else {
            return;
        };
        let commits = if self.git.branches.is_empty() {
            Ok(Vec::new())
        } else {
            repo::commits(&dir, &branch, repo::COMMIT_LIMIT)
        };

        match commits {
            Ok(commits) => {
                let is_head = self
                    .git
                    .summary
                    .as_ref()
                    .is_some_and(|summary| summary.head == Head::Branch(branch.clone()));
                let dirty = self
                    .git
                    .summary
                    .as_ref()
                    .is_some_and(|summary| summary.files_changed > 0);

                let mut entries = Vec::new();
                if is_head && dirty {
                    entries.push(GitEntry::Uncommitted);
                }
                entries.extend(commits.into_iter().map(GitEntry::Commit));

                self.git.entry_selection = ListState::default();
                self.git.entry_selection.select(clamped(0, entries.len()));
                self.git.entries = entries;
                self.git.opened_branch = Some(branch);
            }
            Err(error) => self.err = Some(format!("Couldn't load commits: {error}")),
        }
    }

    fn open_git_diff(&mut self, source: DiffSource, title: String) {
        let Some(dir) = self.opened_git_directory() else {
            return;
        };
        let diff = match &source {
            DiffSource::Uncommitted => repo::uncommitted_diff(&dir),
            DiffSource::Commit(sha) => repo::commit_diff(&dir, sha),
        };

        match diff {
            Ok(diff) => {
                self.git.diff = Some(diff);
                self.git.diff_source = Some(source);
                self.git.diff_title = title;
                self.git.diff_scroll = 0;
                self.git.focused_pane = GitPane::Diff;
            }
            Err(error) => self.err = Some(format!("Couldn't load diff: {error}")),
        }
    }

    fn git_list_selection(&mut self) -> (&mut ListState, usize) {
        if self.git.opened_branch.is_some() {
            (&mut self.git.entry_selection, self.git.entries.len())
        } else {
            (&mut self.git.branch_selection, self.git.branches.len())
        }
    }
}

/// `index`, or the last item of a shorter list. `None` when the list is empty.
fn clamped(index: usize, len: usize) -> Option<usize> {
    len.checked_sub(1).map(|last| index.min(last))
}
