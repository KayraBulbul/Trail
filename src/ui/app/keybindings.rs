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
        key_event: crossterm::event::KeyEvent,
        text_in: &mut input::Input,
        conn: &Connection,
    ) -> io::Result<()> {
        if key_event.kind == KeyEventKind::Press {
            self.update_click = None;
            // Help opens over whatever is on screen, so closing it returns there.
            if self.show_help {
                let scroll = &mut self.help_scroll;
                match key_event.code {
                    KeyCode::Backspace | KeyCode::Char('?') => self.show_help = false,
                    KeyCode::Char('q') => self.exit = true,
                    KeyCode::Down | KeyCode::Char('j') => *scroll = scroll.saturating_add(1),
                    KeyCode::Up | KeyCode::Char('k') => *scroll = scroll.saturating_sub(1),
                    KeyCode::PageDown => *scroll = scroll.saturating_add(10),
                    KeyCode::PageUp => *scroll = scroll.saturating_sub(10),
                    KeyCode::Home | KeyCode::Char('g') => *scroll = 0,
                    KeyCode::End | KeyCode::Char('G') => *scroll = u16::MAX,
                    _ => {}
                }
                return Ok(());
            }
            // Help is for browsing pages; forms take ? as text.
            if key_event.code == KeyCode::Char('?')
                && !self.show_project_input
                && !self.show_update_input
                && !self.show_plan_input
            {
                self.help_scroll = 0;
                self.show_help = true;
                return Ok(());
            }

            if self.pending_project_delete_id.is_some() {
                match key_event.code {
                    KeyCode::Enter => {
                        if let Some(id) = self.pending_project_delete_id.take() {
                            self.delete_project(conn, &id);
                        }
                    }
                    KeyCode::Esc => self.pending_project_delete_id = None,
                    _ => {}
                }
                return Ok(());
            }

            if self.pending_update_delete_id.is_some() {
                match key_event.code {
                    KeyCode::Enter => {
                        if let Some(id) = self.pending_update_delete_id.take() {
                            self.delete_update(conn, &id);
                        }
                    }
                    KeyCode::Esc => self.pending_update_delete_id = None,
                    _ => {}
                }
                return Ok(());
            }

            if self.pending_plan_delete_id.is_some() {
                match key_event.code {
                    KeyCode::Enter => {
                        if let Some(id) = self.pending_plan_delete_id.take() {
                            let result = sqlite::delete_plan_item(conn, id);
                            self.after_plan_change(conn, result, "delete the plan item", None);
                        }
                    }
                    KeyCode::Esc => self.pending_plan_delete_id = None,
                    _ => {}
                }
                return Ok(());
            }

            if self.show_update_popup {
                match key_event.code {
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

            let mut g_scrolls = true;
            let scroll = if key_event.modifiers.contains(KeyModifiers::CONTROL) {
                None
            } else if self.show_update_input && text_in.update_step == UpdateStep::Confirm {
                Some(&mut self.confirmation_scroll)
            } else if self.show_update_table && self.table_pane == TablePane::Preview {
                Some(&mut self.preview_scroll)
            } else if self.show_git_view {
                if self.git.focused_pane == GitPane::Diff {
                    Some(&mut self.git.diff_scroll)
                } else {
                    None
                }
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
                let next = match key_event.code {
                    KeyCode::Down | KeyCode::Char('j') => Some(scroll.saturating_add(1)),
                    KeyCode::Up | KeyCode::Char('k') => Some(scroll.saturating_sub(1)),
                    KeyCode::PageDown => Some(scroll.saturating_add(10)),
                    KeyCode::PageUp => Some(scroll.saturating_sub(10)),
                    KeyCode::Home => Some(0),
                    KeyCode::Char('g') if g_scrolls => Some(0),
                    KeyCode::End | KeyCode::Char('G') => Some(u16::MAX),
                    _ => None,
                };
                if let Some(next) = next {
                    *scroll = next;
                    return Ok(());
                }
            }

            if self.show_project_input && text_in.input_mode == InputMode::Editing {
                if !matches!(key_event.code, KeyCode::Tab | KeyCode::BackTab) {
                    text_in.completion = None;
                }
                match key_event.code {
                    KeyCode::Enter if text_in.project_step == ProjectStep::Name => {
                        text_in.submit_name();
                        if !text_in.project.name.is_none() {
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
                            self.err = Some(
                                "Couldn't derive a project name. Please enter one.".to_string(),
                            )
                        } else {
                            self.confirm_project_form(text_in, conn);
                        }
                    }
                    KeyCode::Enter if text_in.project_step == ProjectStep::Confirm => {
                        match text_in.submit_project(conn) {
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
                        }
                    }
                    KeyCode::Esc => {
                        text_in.reset_all();
                        self.err = None;
                        text_in.input_mode = InputMode::Normal;
                        self.show_project_input = false;
                    }
                    KeyCode::Tab if text_in.project_step == ProjectStep::Directory => {
                        text_in.complete_directory(false);
                    }
                    KeyCode::BackTab if text_in.project_step == ProjectStep::Directory => {
                        text_in.complete_directory(true);
                    }
                    key if matches!(
                        text_in.project_step,
                        ProjectStep::Name | ProjectStep::Directory
                    ) =>
                    {
                        match key {
                            KeyCode::Char(to_insert) => text_in.enter_char(to_insert),
                            KeyCode::Left => text_in.move_cursor_left(),
                            KeyCode::Right => text_in.move_cursor_right(),
                            KeyCode::Backspace => text_in.delete_char(),
                            _ => {}
                        }
                    }
                    _ => {}
                }
            } else if self.show_update_input && text_in.input_mode == InputMode::Editing {
                match key_event.code {
                    KeyCode::Enter
                        if key_event.modifiers.contains(KeyModifiers::SHIFT)
                            && matches!(
                                text_in.update_step,
                                UpdateStep::Body | UpdateStep::Next
                            ) =>
                    {
                        text_in.enter_char('\n');
                    }
                    KeyCode::Enter if text_in.update_step == UpdateStep::Title => {
                        text_in.submit_title();
                        self.err = None;
                        if text_in.update.title.is_none() {
                            self.err = Some("Must enter an update name.".to_string());
                        } else if self.err.is_none() {
                            text_in.update_step = UpdateStep::Body;
                            text_in.prefill_update_field();
                        }
                    }
                    KeyCode::Enter if text_in.update_step == UpdateStep::Body => {
                        text_in.submit_body();
                        self.err = None;
                        if text_in.update.body.is_none() {
                            self.err = Some("Must enter an update body.".to_string());
                        } else if self.err.is_none() {
                            text_in.update_step = UpdateStep::Next;
                            text_in.prefill_update_field();
                        }
                    }
                    KeyCode::Enter if text_in.update_step == UpdateStep::Next => {
                        text_in.submit_next();
                        text_in.update_step = UpdateStep::Confirm;
                        self.confirmation_scroll = 0;
                    }
                    KeyCode::Enter if text_in.update_step == UpdateStep::Confirm => {
                        let Some(project_id) = self.opened_project_id.clone() else {
                            unreachable!("Update confirmation requires a selected project");
                        };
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
                            Err(err) => {
                                self.err = Some(format!("{err}. Please try again."));
                            }
                        }
                    }
                    KeyCode::Esc => {
                        text_in.reset_all();
                        self.err = None;
                        text_in.input_mode = InputMode::Normal;
                        self.show_update_input = false;
                    }
                    key if matches!(
                        text_in.update_step,
                        UpdateStep::Title | UpdateStep::Body | UpdateStep::Next
                    ) =>
                    {
                        match key {
                            KeyCode::Char(to_insert) => text_in.enter_char(to_insert),
                            KeyCode::Left => text_in.move_cursor_left(),
                            KeyCode::Right => text_in.move_cursor_right(),
                            KeyCode::Backspace => text_in.delete_char(),
                            _ => {}
                        }
                    }
                    _ => {}
                }
            } else if self.show_plan_input {
                match key_event.code {
                    KeyCode::Enter if text_in.input.trim().is_empty() => {
                        self.err = Some("Must enter a plan item.".to_string());
                    }
                    KeyCode::Enter => {
                        let Some(project_id) = self.opened_project_id.clone() else {
                            unreachable!("The plan item form requires an opened project");
                        };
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
                    KeyCode::Char(to_insert) => text_in.enter_char(to_insert),
                    KeyCode::Left => text_in.move_cursor_left(),
                    KeyCode::Right => text_in.move_cursor_right(),
                    KeyCode::Backspace => text_in.delete_char(),
                    _ => {}
                }
            } else if self.show_update_table {
                match key_event.code {
                    KeyCode::Backspace => self.show_update_table = false,
                    KeyCode::Char('q') => self.exit = true,
                    // Focus preview
                    KeyCode::Char('j') if key_event.modifiers.contains(KeyModifiers::CONTROL) => {
                        self.table_pane = TablePane::Preview;
                    }
                    // Focus table
                    KeyCode::Char('k') if key_event.modifiers.contains(KeyModifiers::CONTROL) => {
                        self.table_pane = TablePane::Updates;
                    }
                    KeyCode::Char('j') | KeyCode::Down if !self.updates.is_empty() => {
                        let index = match self.update_selection.selected() {
                            Some(index) => index.saturating_add(1).min(self.updates.len() - 1),
                            None => 0,
                        };
                        self.select_update(index);
                    }
                    KeyCode::Char('k') | KeyCode::Up if !self.updates.is_empty() => {
                        let index = self
                            .update_selection
                            .selected()
                            .unwrap_or(0)
                            .saturating_sub(1);
                        self.select_update(index);
                    }
                    KeyCode::Char('g') if !self.updates.is_empty() => self.select_update(0),
                    KeyCode::Char('G') if !self.updates.is_empty() => {
                        self.select_update(self.updates.len() - 1);
                    }
                    KeyCode::Enter => {
                        if let Some(update) = self
                            .update_selection
                            .selected()
                            .and_then(|index| self.updates.get(index))
                        {
                            self.opened_update_id = Some(update.id.clone());
                            self.detail_scroll = 0;
                            self.show_update_table = false;
                            self.focused_pane = BrowserPane::LatestUpdate;
                        }
                    }
                    KeyCode::Char('e') => {
                        if let Some(id) = self
                            .update_selection
                            .selected()
                            .and_then(|index| self.updates.get(index))
                            .map(|update| update.id.clone())
                        {
                            self.start_update_edit(conn, text_in, &id);
                        }
                    }
                    KeyCode::Char('d') => {
                        if let Some(update) = self
                            .update_selection
                            .selected()
                            .and_then(|index| self.updates.get(index))
                        {
                            self.pending_update_delete_id = Some(update.id.clone());
                            self.err = None;
                        }
                    }
                    _ => {}
                }
            } else if self.show_git_view {
                match key_event.code {
                    // Step back: diff -> commits -> branches -> close
                    KeyCode::Backspace => {
                        if self.git.focused_pane == GitPane::Diff {
                            self.git.focused_pane = GitPane::List;
                        } else if self.git.opened_branch.is_some() && !self.git.branches.is_empty()
                        {
                            self.git.opened_branch = None;
                            self.git.entries.clear();
                        } else {
                            self.show_git_view = false;
                        }
                    }
                    KeyCode::Char('q') => self.exit = true,
                    KeyCode::Char('r') => self.reload_git(),
                    // Focus list
                    KeyCode::Char('h') if key_event.modifiers.contains(KeyModifiers::CONTROL) => {
                        self.git.focused_pane = GitPane::List;
                    }
                    // Focus diff
                    KeyCode::Char('l')
                        if key_event.modifiers.contains(KeyModifiers::CONTROL)
                            && self.git.diff.is_some() =>
                    {
                        self.git.focused_pane = GitPane::Diff;
                    }
                    // Down on branches / commits
                    KeyCode::Char('j') | KeyCode::Down
                        if self.git.focused_pane == GitPane::List =>
                    {
                        let (selection, len) = self.git_list_selection();
                        if len > 0 {
                            let index = match selection.selected() {
                                Some(index) => index.saturating_add(1).min(len - 1),
                                None => 0,
                            };
                            selection.select(Some(index));
                        }
                    }
                    // Up on branches / commits
                    KeyCode::Char('k') | KeyCode::Up if self.git.focused_pane == GitPane::List => {
                        let (selection, len) = self.git_list_selection();
                        if len > 0 {
                            let index = match selection.selected() {
                                Some(index) => index.saturating_sub(1),
                                None => 0,
                            };
                            selection.select(Some(index));
                        }
                    }
                    // Top / bottom of branches / commits
                    KeyCode::Char(key @ ('g' | 'G')) if self.git.focused_pane == GitPane::List => {
                        let (selection, len) = self.git_list_selection();
                        if len > 0 {
                            selection.select(Some(if key == 'g' { 0 } else { len - 1 }));
                        }
                    }
                    // Open branch commits
                    KeyCode::Enter
                        if self.git.focused_pane == GitPane::List
                            && self.git.opened_branch.is_none() =>
                    {
                        if let Some(name) = self
                            .git
                            .branch_selection
                            .selected()
                            .and_then(|index| self.git.branches.get(index))
                            .map(|branch| branch.name.clone())
                        {
                            self.err = None;
                            self.open_git_branch(name);
                        }
                    }
                    // Open commit diff
                    KeyCode::Enter if self.git.focused_pane == GitPane::List => {
                        let opened = self
                            .git
                            .entry_selection
                            .selected()
                            .and_then(|index| self.git.entries.get(index))
                            .map(|entry| match entry {
                                GitEntry::Uncommitted => {
                                    (DiffSource::Uncommitted, "Uncommitted changes".to_string())
                                }
                                GitEntry::Commit(commit) => (
                                    DiffSource::Commit(commit.sha.clone()),
                                    format!("{} {}", commit.short_sha, commit.subject),
                                ),
                            });
                        if let Some((source, title)) = opened {
                            self.err = None;
                            self.open_git_diff(source, title);
                        }
                    }
                    _ => {}
                }
            } else if self.focused_pane == BrowserPane::Plan
                && self.handle_plan_key(key_event, text_in, conn)
            {
            } else {
                match key_event.code {
                    // New Project
                    KeyCode::Char('A') => {
                        self.show_project_input = true;
                        self.err = None;
                        text_in.input_mode = InputMode::Editing;
                    }
                    // Quit
                    KeyCode::Char('q') => self.exit = true,
                    // Down on projects list
                    KeyCode::Char('j') | KeyCode::Down
                        if self.focused_pane == BrowserPane::Projects
                            && !self.projects.is_empty() =>
                    {
                        let index = match self.project_selection.selected() {
                            Some(index) => index.saturating_add(1).min(self.projects.len() - 1),
                            None => 0,
                        };

                        self.project_selection.select(Some(index));
                    }
                    // Up on projects list
                    KeyCode::Char('k') | KeyCode::Up
                        if self.focused_pane == BrowserPane::Projects
                            && !self.projects.is_empty() =>
                    {
                        let index = match self.project_selection.selected() {
                            Some(index) => index.saturating_sub(1),
                            None => 0,
                        };

                        self.project_selection.select(Some(index));
                    }
                    // Top / bottom of projects list
                    KeyCode::Char(key @ ('g' | 'G'))
                        if self.focused_pane == BrowserPane::Projects
                            && !self.projects.is_empty() =>
                    {
                        let index = if key == 'g' {
                            0
                        } else {
                            self.projects.len() - 1
                        };
                        self.project_selection.select(Some(index));
                    }
                    // Open updates table
                    KeyCode::Char('u') if !self.opened_project_id.is_none() => {
                        self.show_update_table = true;
                        self.table_pane = TablePane::Updates;
                        self.preview_scroll = 0;
                    }
                    // Open git view
                    KeyCode::Char('g') if self.opened_git_directory().is_some() => {
                        self.open_git_view();
                    }
                    // Open project
                    KeyCode::Enter if self.focused_pane == BrowserPane::Projects => {
                        if let Some(project) = self
                            .project_selection
                            .selected()
                            .and_then(|index| self.projects.get(index))
                        {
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
                    KeyCode::Char('h') if key_event.modifiers.contains(KeyModifiers::CONTROL) => {
                        self.focused_pane = BrowserPane::Projects;
                    }
                    // Right pane
                    KeyCode::Char('l') if key_event.modifiers.contains(KeyModifiers::CONTROL) => {
                        self.focused_pane = BrowserPane::LatestUpdate;
                    }
                    // Plan pane, under the latest update
                    KeyCode::Char('j')
                        if key_event.modifiers.contains(KeyModifiers::CONTROL)
                            && self.opened_project_id.is_some() =>
                    {
                        self.focused_pane = BrowserPane::Plan;
                    }
                    // Delete project
                    KeyCode::Char('d')
                        if let Some(project) = self
                            .project_selection
                            .selected()
                            .and_then(|index| self.projects.get(index))
                            && self.focused_pane == BrowserPane::Projects =>
                    {
                        self.pending_project_delete_id = Some(project.id.clone());
                    }
                    KeyCode::Char('e') if self.focused_pane == BrowserPane::LatestUpdate => {
                        if let Some(id) = self.displayed_update().map(|update| update.id.clone()) {
                            self.start_update_edit(conn, text_in, &id);
                        }
                    }
                    // New update
                    KeyCode::Char('a') if !self.opened_project_id.is_none() => {
                        self.show_update_input = true;
                        self.err = None;
                        text_in.input_mode = InputMode::Editing;
                    }
                    _ => {}
                }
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
        let len = self.visible_plan().len();
        let selected = self.selected_plan_item().cloned();
        match key_event.code {
            // Focus Latest Update
            KeyCode::Char('k') if ctrl => self.focused_pane = BrowserPane::LatestUpdate,
            KeyCode::Char('j') if ctrl => {}
            KeyCode::Char('j') | KeyCode::Down if len > 0 => {
                let index = self.plan_selection.selected().map_or(0, |index| index + 1);
                self.clamp_plan_selection(index);
            }
            KeyCode::Char('k') | KeyCode::Up if len > 0 => {
                let index = self.plan_selection.selected().unwrap_or(0);
                self.clamp_plan_selection(index.saturating_sub(1));
            }
            // Top / bottom of the plan. Never the git view, even with an empty plan.
            KeyCode::Char('g') => self.clamp_plan_selection(0),
            KeyCode::Char('G') => self.clamp_plan_selection(len.saturating_sub(1)),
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
                let index = self.plan_selection.selected();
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
