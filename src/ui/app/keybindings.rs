use super::{App, BrowserPane, DiffSource, GitEntry, GitPane, TablePane};
use crate::{
    database::sqlite,
    types::{plan::PlanState, project::ProjectStep, update::UpdateStep},
    ui::input::{self, InputMode},
    update::updater,
};
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use rusqlite::Connection;
use std::io;

impl App {
    pub(super) fn handle_key_event(
        &mut self,
        key_event: KeyEvent,
        text_in: &mut input::Input,
        conn: &Connection,
    ) -> io::Result<()> {
        if key_event.kind != KeyEventKind::Press {
            return Ok(());
        }
        let code = key_event.code;
        let ctrl = key_event.modifiers.contains(KeyModifiers::CONTROL);
        self.update_click = None;

        // Help opens over whatever is on screen, so closing it returns there.
        if self.show_help {
            match code {
                KeyCode::Backspace | KeyCode::Char('?') => self.show_help = false,
                KeyCode::Char('q') => self.exit = true,
                KeyCode::Char('g') => self.help_scroll = 0,
                _ => {
                    self.help_scroll = scrolled(self.help_scroll, code).unwrap_or(self.help_scroll)
                }
            }
            return Ok(());
        }
        // Help is for browsing pages; forms take ? as text.
        if code == KeyCode::Char('?')
            && !self.show_project_input
            && !self.show_update_input
            && !self.show_plan_input
        {
            self.help_scroll = 0;
            self.show_help = true;
            return Ok(());
        }

        // A delete confirmation takes every key. Only one is ever open.
        if self.pending_project_delete_id.is_some()
            || self.pending_update_delete_id.is_some()
            || self.pending_plan_delete_id.is_some()
        {
            match code {
                KeyCode::Enter => {
                    if let Some(id) = self.pending_project_delete_id.take() {
                        self.delete_project(conn, &id);
                    } else if let Some(id) = self.pending_update_delete_id.take() {
                        self.delete_update(conn, &id);
                    } else if let Some(id) = self.pending_plan_delete_id.take() {
                        let result = sqlite::delete_plan_item(conn, id);
                        self.after_plan_change(conn, result, "delete the plan item", None);
                    }
                }
                KeyCode::Esc => {
                    self.pending_project_delete_id = None;
                    self.pending_update_delete_id = None;
                    self.pending_plan_delete_id = None;
                }
                _ => {}
            }
            return Ok(());
        }

        if self.show_update_popup {
            match code {
                KeyCode::Char('i') if updater::current_package_manager().is_none() => {
                    self.show_update_popup = false;
                    self.install_on_exit = true;
                    self.exit = true;
                }
                KeyCode::Char('n') => {
                    self.show_update_popup = false;
                    if let Some(release) = self.pending_release.take()
                        && let Err(error) = updater::ignore_version(&release)
                    {
                        self.err = Some(format!("Couldn't save ignored version: {error}"));
                    }
                }
                KeyCode::Esc => {
                    self.show_update_popup = false;
                    self.pending_release = None;
                }
                _ => {}
            }
            return Ok(());
        }

        // The text the scroll keys move, if one is focused. `g` scrolls to its
        // top everywhere but the Latest Update pane, where it opens the git view.
        let mut g_scrolls = true;
        let scroll = if ctrl {
            None
        } else if self.show_update_input && text_in.update_step == UpdateStep::Confirm {
            Some(&mut self.confirmation_scroll)
        } else if self.show_update_table && self.table_pane == TablePane::Preview {
            Some(&mut self.preview_scroll)
        } else if self.show_git_view {
            (self.git.focused_pane == GitPane::Diff).then_some(&mut self.git.diff_scroll)
        } else if !self.show_update_input
            && !self.show_project_input
            && !self.show_plan_input
            && !self.show_update_table
            && self.focused_pane == BrowserPane::LatestUpdate
        {
            g_scrolls = false;
            Some(&mut self.detail_scroll)
        } else {
            None
        };
        if let Some(scroll) = scroll {
            let next = match code {
                KeyCode::Char('g') if g_scrolls => Some(0),
                _ => scrolled(*scroll, code),
            };
            if let Some(next) = next {
                *scroll = next;
                return Ok(());
            }
        }

        if self.show_project_input && text_in.input_mode == InputMode::Editing {
            if !matches!(code, KeyCode::Tab | KeyCode::BackTab) {
                text_in.completion = None;
            }
            match code {
                KeyCode::Enter if text_in.project_step == ProjectStep::Name => {
                    text_in.submit_name();
                    if text_in.project.name.is_some() {
                        self.err = None;
                    }
                    if self.err.is_none() && text_in.project.directory.is_none() {
                        text_in.project_step = ProjectStep::Directory;
                    } else if self.err.is_none() {
                        self.confirm_project_form(text_in, conn);
                    }
                }
                KeyCode::Enter if text_in.project_step == ProjectStep::Directory => {
                    text_in.submit_directory();
                    if text_in.project.directory.is_none() {
                        self.err = Some("Directory field needs to be filled.".to_string());
                    } else if text_in.project.name.is_none() {
                        text_in.project_step = ProjectStep::Name;
                        self.err =
                            Some("Couldn't derive a project name. Please enter one.".to_string())
                    } else {
                        self.confirm_project_form(text_in, conn);
                    }
                }
                KeyCode::Enter => match text_in.submit_project(conn) {
                    Ok(project_id) => {
                        self.err = None;
                        if let Err(err) = self.reload_projects(conn) {
                            self.err = Some(format!("Couldn't load projects: {err}"));
                        }

                        text_in.reset_all();
                        self.show_project_input = false;

                        let idx = self.projects.iter().position(|p| p.id == project_id);
                        self.project_selection.select(idx);

                        self.opened_project_id = Some(project_id);
                        self.clear_updates();
                        self.clear_plan();
                        self.reload_git_summary();
                        self.focused_pane = BrowserPane::LatestUpdate;
                    }
                    Err(error) => {
                        self.err = Some(format!("{error}. Please try again."));
                        text_in.project_step = ProjectStep::Name;
                    }
                },
                KeyCode::Esc => {
                    text_in.reset_all();
                    self.err = None;
                    text_in.input_mode = InputMode::Normal;
                    self.show_project_input = false;
                }
                KeyCode::Tab | KeyCode::BackTab
                    if text_in.project_step == ProjectStep::Directory =>
                {
                    text_in.complete_directory(code == KeyCode::BackTab);
                }
                _ if text_in.project_step != ProjectStep::Confirm => text_in.edit(code),
                _ => {}
            }
        } else if self.show_update_input && text_in.input_mode == InputMode::Editing {
            match code {
                KeyCode::Enter
                    if key_event.modifiers.contains(KeyModifiers::SHIFT)
                        && matches!(text_in.update_step, UpdateStep::Body | UpdateStep::Next) =>
                {
                    text_in.enter_char('\n');
                }
                KeyCode::Enter if text_in.update_step == UpdateStep::Title => {
                    text_in.submit_title();
                    if text_in.update.title.is_none() {
                        self.err = Some("Must enter an update name.".to_string());
                    } else {
                        self.err = None;
                        text_in.update_step = UpdateStep::Body;
                        text_in.prefill_update_field();
                    }
                }
                KeyCode::Enter if text_in.update_step == UpdateStep::Body => {
                    text_in.submit_body();
                    if text_in.update.body.is_none() {
                        self.err = Some("Must enter an update body.".to_string());
                    } else {
                        self.err = None;
                        text_in.update_step = UpdateStep::Next;
                        text_in.prefill_update_field();
                    }
                }
                KeyCode::Enter if text_in.update_step == UpdateStep::Next => {
                    text_in.submit_next();
                    text_in.update_step = UpdateStep::Confirm;
                    self.confirmation_scroll = 0;
                }
                KeyCode::Enter => {
                    let project_id = self.opened_project_id.clone();
                    let project_id = project_id.expect("saving an update needs an opened project");
                    if text_in.editing_update.is_none() {
                        self.capture_git_context(&mut text_in.update);
                    }

                    match text_in.submit_update(conn, project_id) {
                        Ok(update_id) => {
                            self.err = None;
                            if let Err(err) = self.reload_updates(conn) {
                                self.err = Some(format!("Couldn't load updates: {err}"));
                            }

                            text_in.reset_all();
                            self.show_update_input = false;

                            let idx = self.updates.iter().position(|u| u.id == update_id);
                            self.update_selection.select(idx);

                            self.opened_update_id = Some(update_id);
                            self.focused_pane = BrowserPane::LatestUpdate;
                        }
                        Err(err) => self.err = Some(format!("{err}. Please try again.")),
                    }
                }
                KeyCode::Esc => {
                    text_in.reset_all();
                    self.err = None;
                    text_in.input_mode = InputMode::Normal;
                    self.show_update_input = false;
                }
                _ if text_in.update_step != UpdateStep::Confirm => text_in.edit(code),
                _ => {}
            }
        } else if self.show_plan_input {
            match code {
                KeyCode::Enter if text_in.input.trim().is_empty() => {
                    self.err = Some("Must enter a plan item.".to_string());
                }
                KeyCode::Enter => {
                    let project_id = self.opened_project_id.clone();
                    let project_id =
                        project_id.expect("the plan item form needs an opened project");
                    match text_in.submit_plan_item(conn, &project_id) {
                        Ok(id) => {
                            self.show_plan_input = false;
                            self.focused_pane = BrowserPane::Plan;
                            self.after_plan_change(conn, Ok(()), "save", Some(id));
                        }
                        Err(error) => self.err = Some(format!("{error}. Please try again.")),
                    }
                }
                KeyCode::Esc => {
                    text_in.reset_all();
                    self.err = None;
                    self.show_plan_input = false;
                }
                _ => text_in.edit(code),
            }
        } else if self.show_update_table {
            let selected = self.update_selection.selected();
            match code {
                KeyCode::Backspace => self.show_update_table = false,
                KeyCode::Char('q') => self.exit = true,
                // Focus preview / table
                KeyCode::Char('j') if ctrl => self.table_pane = TablePane::Preview,
                KeyCode::Char('k') if ctrl => self.table_pane = TablePane::Updates,
                _ if let Some(index) = moved(code, selected, self.updates.len()) => {
                    self.select_update(index);
                }
                KeyCode::Enter => {
                    if let Some(update) = self.selected_update() {
                        self.opened_update_id = Some(update.id.clone());
                        self.detail_scroll = 0;
                        self.show_update_table = false;
                        self.focused_pane = BrowserPane::LatestUpdate;
                    }
                }
                KeyCode::Char('e') => {
                    if let Some(id) = self.selected_update().map(|update| update.id.clone()) {
                        self.start_update_edit(conn, text_in, &id);
                    }
                }
                KeyCode::Char('d') => {
                    if let Some(update) = self.selected_update() {
                        self.pending_update_delete_id = Some(update.id.clone());
                        self.err = None;
                    }
                }
                _ => {}
            }
        } else if self.show_git_view {
            let list_focused = self.git.focused_pane == GitPane::List;
            match code {
                // Step back: diff -> commits -> branches -> close
                KeyCode::Backspace => {
                    if !list_focused {
                        self.git.focused_pane = GitPane::List;
                    } else if self.git.opened_branch.is_some() && !self.git.branches.is_empty() {
                        self.git.opened_branch = None;
                        self.git.entries.clear();
                    } else {
                        self.show_git_view = false;
                    }
                }
                KeyCode::Char('q') => self.exit = true,
                KeyCode::Char('r') => self.reload_git(),
                // Focus list / diff
                KeyCode::Char('h') if ctrl => self.git.focused_pane = GitPane::List,
                KeyCode::Char('l') if ctrl && self.git.diff.is_some() => {
                    self.git.focused_pane = GitPane::Diff;
                }
                // Move through branches / commits
                KeyCode::Char('j' | 'k' | 'g' | 'G') | KeyCode::Down | KeyCode::Up
                    if list_focused =>
                {
                    let (selection, len) = self.git_list_selection();
                    if let Some(index) = moved(code, selection.selected(), len) {
                        selection.select(Some(index));
                    }
                }
                // Open branch commits
                KeyCode::Enter if list_focused && self.git.opened_branch.is_none() => {
                    let selected = self.git.branch_selection.selected();
                    if let Some(branch) = selected.and_then(|index| self.git.branches.get(index)) {
                        let name = branch.name.clone();
                        self.err = None;
                        self.open_git_branch(name);
                    }
                }
                // Open commit diff
                KeyCode::Enter if list_focused => {
                    let selected = self.git.entry_selection.selected();
                    let (source, title) = match selected.and_then(|i| self.git.entries.get(i)) {
                        Some(GitEntry::Uncommitted) => {
                            (DiffSource::Uncommitted, "Uncommitted changes".to_string())
                        }
                        Some(GitEntry::Commit(commit)) => (
                            DiffSource::Commit(commit.sha.clone()),
                            format!("{} {}", commit.short_sha, commit.subject),
                        ),
                        None => return Ok(()),
                    };
                    self.err = None;
                    self.open_git_diff(source, title);
                }
                _ => {}
            }
        } else if self.focused_pane == BrowserPane::Plan
            && self.handle_plan_key(key_event, text_in, conn)
        {
        } else {
            let selected = self.project_selection.selected();
            let projects_focused = self.focused_pane == BrowserPane::Projects;
            match code {
                // New Project
                KeyCode::Char('A') => {
                    self.show_project_input = true;
                    self.err = None;
                    text_in.input_mode = InputMode::Editing;
                }
                // Quit
                KeyCode::Char('q') => self.exit = true,
                // Move through the projects list
                _ if projects_focused
                    && let Some(index) = moved(code, selected, self.projects.len()) =>
                {
                    self.project_selection.select(Some(index));
                }
                // Open updates table
                KeyCode::Char('u') if self.opened_project_id.is_some() => {
                    self.show_update_table = true;
                    self.table_pane = TablePane::Updates;
                    self.preview_scroll = 0;
                }
                // Open git view
                KeyCode::Char('g') if self.opened_git_directory().is_some() => {
                    self.open_git_view();
                }
                // Open project
                KeyCode::Enter if projects_focused => {
                    if let Some(project) = selected.and_then(|index| self.projects.get(index)) {
                        self.opened_project_id = Some(project.id.clone());
                        self.clear_updates();
                        if let Err(error) = self.reload_updates(conn) {
                            self.err = Some(format!(
                                "Error retrieving updates for this project: {error}"
                            ))
                        }
                        self.clear_plan();
                        if let Err(error) = self.reload_plan(conn) {
                            self.err = Some(format!("Couldn't load the plan: {error}"));
                        }
                        self.reload_git_summary();
                        self.focused_pane = BrowserPane::LatestUpdate;
                    }
                }
                // Left pane
                KeyCode::Char('h') if ctrl => self.focused_pane = BrowserPane::Projects,
                // Right pane
                KeyCode::Char('l') if ctrl => self.focused_pane = BrowserPane::LatestUpdate,
                // Plan pane, under the latest update
                KeyCode::Char('j') if ctrl && self.opened_project_id.is_some() => {
                    self.focused_pane = BrowserPane::Plan;
                }
                // Delete project
                KeyCode::Char('d')
                    if projects_focused
                        && let Some(project) =
                            selected.and_then(|index| self.projects.get(index)) =>
                {
                    self.pending_project_delete_id = Some(project.id.clone());
                }
                KeyCode::Char('e') if self.focused_pane == BrowserPane::LatestUpdate => {
                    if let Some(id) = self.displayed_update().map(|update| update.id.clone()) {
                        self.start_update_edit(conn, text_in, &id);
                    }
                }
                // New update
                KeyCode::Char('a') if self.opened_project_id.is_some() => {
                    self.show_update_input = true;
                    self.err = None;
                    text_in.input_mode = InputMode::Editing;
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// Keys for the focused Plan pane. Returns false for keys it leaves to the
    /// rest of the browser (new project, quit, other panes, the table).
    fn handle_plan_key(
        &mut self,
        key_event: KeyEvent,
        text_in: &mut input::Input,
        conn: &Connection,
    ) -> bool {
        let ctrl = key_event.modifiers.contains(KeyModifiers::CONTROL);
        let index = self.plan_selection.selected();
        let selected = self.selected_plan_item().cloned();
        match key_event.code {
            // Focus Latest Update
            KeyCode::Char('k') if ctrl => self.focused_pane = BrowserPane::LatestUpdate,
            KeyCode::Char('j') if ctrl => {}
            // Move through the plan. `g` is never the git view, even with an empty plan.
            code @ (KeyCode::Char('j' | 'k' | 'g' | 'G') | KeyCode::Down | KeyCode::Up) => {
                let len = self.visible_plan().len();
                self.plan_selection.select(moved(code, index, len));
            }
            // New plan item
            KeyCode::Char('a') => {
                text_in.reset_all();
                self.show_plan_input = true;
                self.err = None;
            }
            KeyCode::Char('e') => {
                if let Some(item) = selected {
                    text_in.edit_plan_item(item);
                    self.show_plan_input = true;
                    self.err = None;
                }
            }
            // Done / dropped
            KeyCode::Char(key @ ('x' | 'X')) => {
                if let Some(item) = selected.filter(|item| item.state == PlanState::Open) {
                    let state = if key == 'x' {
                        PlanState::Done
                    } else {
                        PlanState::Dropped
                    };
                    let result = sqlite::close_plan_item(conn, item.id, state, None);
                    self.after_plan_change(conn, result, "close the plan item", Some(item.id));
                }
            }
            KeyCode::Char('r') => {
                if let Some(item) = selected.filter(|item| item.state != PlanState::Open) {
                    let result = sqlite::reopen_plan_item(conn, item.id);
                    self.after_plan_change(conn, result, "reopen the plan item", Some(item.id));
                }
            }
            KeyCode::Char('d') => {
                if let Some(item) = selected {
                    self.pending_plan_delete_id = Some(item.id);
                    self.err = None;
                }
            }
            // Move the selected item down / up the plan
            KeyCode::Char(key @ ('J' | 'K')) => {
                let neighbour = index.and_then(|index| {
                    let other = if key == 'J' {
                        index + 1
                    } else {
                        index.checked_sub(1)?
                    };
                    self.visible_plan().get(other).map(|item| (*item).clone())
                });
                if let (Some(item), Some(other)) = (selected, neighbour) {
                    let result = sqlite::swap_plan_items(conn, &item, &other);
                    self.after_plan_change(conn, result, "move the plan item", Some(item.id));
                }
            }
            // Show / hide done and dropped items
            KeyCode::Char('c') => {
                self.show_closed_plan = !self.show_closed_plan;
                let kept = selected
                    .and_then(|item| self.visible_plan().iter().position(|i| i.id == item.id));
                self.clamp_plan_selection(kept.unwrap_or(0));
            }
            _ => return false,
        }
        true
    }

    /// Moves the new-project form to Confirm once the directory exists and the
    /// name isn't taken. Otherwise shows why and returns to the step to fix.
    fn confirm_project_form(&mut self, text_in: &mut input::Input, conn: &Connection) {
        if let Err(error) = text_in.validate_path() {
            self.err = Some(format!("Couldn't validate path: {error}"));
            text_in.project_step = ProjectStep::Directory;
            return;
        }

        match text_in.name_taken(conn) {
            Ok(false) => {
                self.err = None;
                text_in.project_step = ProjectStep::Confirm;
            }
            Ok(true) => {
                let name = text_in.project.name.as_deref().unwrap_or_default();
                self.err = Some(format!(
                    "A project named {name} already exists. Please enter another name."
                ));
                text_in.project_step = ProjectStep::Name;
            }
            Err(error) => self.err = Some(format!("Couldn't check project names: {error}")),
        }
    }
}

/// Where a scroll key takes `scroll`, or `None` for any other key. Drawing
/// clamps the result to the text, so `End` can ask for the far end.
fn scrolled(scroll: u16, code: KeyCode) -> Option<u16> {
    Some(match code {
        KeyCode::Down | KeyCode::Char('j') => scroll.saturating_add(1),
        KeyCode::Up | KeyCode::Char('k') => scroll.saturating_sub(1),
        KeyCode::PageDown => scroll.saturating_add(10),
        KeyCode::PageUp => scroll.saturating_sub(10),
        KeyCode::Home => 0,
        KeyCode::End | KeyCode::Char('G') => u16::MAX,
        _ => return None,
    })
}

/// Where `j`/`k`/`g`/`G` or an arrow moves a list's selection: down or up one,
/// or to the first or last item. `None` for any other key, and for an empty list.
fn moved(code: KeyCode, selected: Option<usize>, len: usize) -> Option<usize> {
    let last = len.checked_sub(1)?;
    Some(match code {
        KeyCode::Char('j') | KeyCode::Down => selected.map_or(0, |index| (index + 1).min(last)),
        KeyCode::Char('k') | KeyCode::Up => selected.unwrap_or(0).saturating_sub(1),
        KeyCode::Char('g') => 0,
        KeyCode::Char('G') => last,
        _ => return None,
    })
}
