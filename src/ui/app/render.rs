use super::{App, BrowserPane, Click, GitEntry, GitPane, TablePane, mouse::ctrl};
use crate::{
    format,
    git::repo::Head,
    types::{
        plan::{PlanItem, PlanState},
        project::ProjectStep,
        update::{Update, UpdateStep},
    },
    ui::{input, theme::Theme},
};
use chrono::{DateTime, Local, Utc};
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Margin, Position, Rect},
    style::{Style, Stylize},
    text::{Line, Span, Text},
    widgets::{
        Block, Cell, Clear, List, ListItem, Padding, Paragraph, Row, Scrollbar, ScrollbarState,
        Table, Wrap,
    },
};

const TABLE_HINTS: &str = "(Enter) open | (j/k) select | (Ctrl+j) preview | (e) edit | (d) delete | (Backspace) back | (?) help | (q) quit";
const PLAN_HINTS: &str = "(a) add | (e) edit | (x) done | (X) drop | (r) reopen | (d) delete | (J/K) move | (c) closed | (j/k) select | (Ctrl+k) update | (Ctrl+h) projects | (?) help | (q) quit";
const PREVIEW_HINTS: &str = "(Enter) open | (j/k) scroll | (Ctrl+k) table | (e) edit | (d) delete | (Backspace) back | (?) help | (q) quit";

impl App {
    pub(super) fn render(&mut self, frame: &mut Frame, text_in: &mut input::Input) {
        self.clicks.clear();
        frame.render_widget(Block::new().style(self.theme.base()), frame.area());
        if self.show_help {
            // Help covers every page and popup; closing it shows them again.
            self.render_help_window(frame);
            return;
        }
        if self.show_plan_input {
            self.render_plan_input(frame, text_in);
        } else if self.show_project_input
            && (text_in.project_step == ProjectStep::Name
                || text_in.project_step == ProjectStep::Directory)
        {
            self.render_project_input(frame, text_in);
        } else if self.show_update_input
            && (text_in.update_step == UpdateStep::Title
                || text_in.update_step == UpdateStep::Body
                || text_in.update_step == UpdateStep::Next)
        {
            self.render_update_input(frame, text_in);
        } else if self.show_project_input && text_in.project_step == ProjectStep::Confirm {
            self.render_project_confirmation(frame, text_in);
        } else if self.show_update_input && text_in.update_step == UpdateStep::Confirm {
            self.render_update_confirmation(frame, text_in);
        } else if self.show_update_popup {
            if self.projects.is_empty() {
                self.render_empty_state(frame);
            } else {
                self.render_browser(frame);
            }
            self.render_update_popup(frame);
        } else if self.projects.is_empty() {
            self.render_empty_state(frame);
        } else if self.show_git_view {
            self.render_git_view(frame);
        } else if self.show_update_table {
            let hints = match self.table_pane {
                TablePane::Updates => TABLE_HINTS,
                TablePane::Preview => PREVIEW_HINTS,
            };
            let area = self.render_bottom_rows(frame, hints);
            self.render_table(frame, area);
        } else {
            self.render_browser(frame);
        }
        self.render_delete_confirmation(frame);
    }

    fn render_project_input(&mut self, frame: &mut Frame, text_in: &input::Input) {
        let (title, placeholder) = match text_in.project_step {
            ProjectStep::Name => ("Project Name", "Optional: name, defaults to directory name"),
            ProjectStep::Directory => (
                "Project Directory",
                "Required: path to your project directory",
            ),
            ProjectStep::Confirm => unreachable!("Confirm is rendered separately"),
        };
        let help = match (&text_in.project_step, &text_in.completion) {
            (ProjectStep::Directory, Some(_)) => {
                "(Tab/Shift+Tab) cycle | (Right) accept | (Enter) continue | (Esc) cancel"
            }
            (ProjectStep::Directory, None) => "(Tab) complete | (Enter) continue | (Esc) cancel",
            _ => "(Enter) continue | (Esc) cancel",
        };
        self.render_input(frame, text_in, title, placeholder, help);
    }

    fn render_update_input(&mut self, frame: &mut Frame, text_in: &input::Input) {
        let (title, placeholder) = match text_in.update_step {
            UpdateStep::Title => ("Update Title", "Required: a short title for this update"),
            UpdateStep::Body => ("Update Body", "Required: what did you work on?"),
            UpdateStep::Next => ("What's Next?", "Optional: what will you work on next?"),
            UpdateStep::Confirm => unreachable!("Confirm is rendered separately"),
        };
        let help = if matches!(text_in.update_step, UpdateStep::Body | UpdateStep::Next) {
            "(Enter) continue | (Shift+Enter) new line | (Esc) cancel"
        } else {
            "(Enter) continue | (Esc) cancel"
        };
        let title = if text_in.editing_update.is_some() {
            format!("Edit: {title}")
        } else {
            title.to_string()
        };
        self.render_input(frame, text_in, &title, placeholder, help);
    }

    fn render_plan_input(&mut self, frame: &mut Frame, text_in: &input::Input) {
        let title = if text_in.editing_plan_item.is_some() {
            "Edit: Plan Item"
        } else {
            "Plan Item"
        };
        self.render_input(
            frame,
            text_in,
            title,
            "Required: a piece of work still to do",
            "(Enter) save | (Esc) cancel",
        );
    }

    fn render_input(
        &mut self,
        frame: &mut Frame,
        text_in: &input::Input,
        title: &str,
        placeholder: &str,
        help: &str,
    ) {
        let area = self.render_bottom_rows(frame, help);
        let width = area.width.min(72);
        let matches = text_in
            .completion
            .as_ref()
            .map(|completion| completion_line(completion, usize::from(width), &self.theme));
        let matches_height = u16::from(matches.is_some());
        if width < 3 || area.height < 3 + matches_height {
            return;
        }
        let (mut lines, (cursor_x, cursor_y)) = wrapped_input(
            &text_in.input,
            text_in.character_index,
            usize::from(width - 2),
        );
        let color = if text_in.input.is_empty() {
            lines = wrapped_input(placeholder, usize::MAX, usize::from(width - 2)).0;
            self.theme.muted
        } else {
            self.theme.text
        };
        let height = (lines.len() + 2).min(usize::from(area.height - matches_height)) as u16;
        let input_area = Rect::new(
            area.x + (area.width - width) / 2,
            area.y + (area.height - height - matches_height) / 2,
            width,
            height,
        );
        let scroll = (cursor_y + 1).saturating_sub(usize::from(height - 2));
        let content = Paragraph::new(Text::from(
            lines
                .into_iter()
                .skip(scroll)
                .map(Line::from)
                .collect::<Vec<_>>(),
        ))
        .fg(color);
        frame.render_widget(
            content.block(
                Block::bordered()
                    .title(title)
                    .border_style(self.theme.border(true)),
            ),
            input_area,
        );
        if let Some(matches) = matches {
            frame.render_widget(
                Paragraph::new(matches),
                Rect::new(input_area.x, input_area.bottom(), width, matches_height),
            );
        }
        frame.set_cursor_position(Position::new(
            input_area.x + 1 + cursor_x as u16,
            input_area.y + 1 + (cursor_y - scroll) as u16,
        ));
    }

    fn render_project_confirmation(&mut self, frame: &mut Frame, text_in: &input::Input) {
        let area = self.render_bottom_rows(frame, "(Enter) create project | (Esc) cancel");
        let [box_area, _] = area.layout(&Layout::vertical([
            Constraint::Length(4),
            Constraint::Min(0),
        ]));

        let directory = text_in.project.directory.as_deref().unwrap_or("(missing)");
        let name = text_in.project.name.as_deref().unwrap_or("(missing)");
        let details = Paragraph::new(vec![
            Line::from(vec![
                Span::styled("Name       ", self.theme.secondary()),
                name.bold(),
            ]),
            Line::from(vec![
                Span::styled("Directory  ", self.theme.secondary()),
                directory.bold(),
            ]),
        ])
        .block(
            Block::bordered()
                .title("New Project")
                .padding(Padding::horizontal(1))
                .border_style(self.theme.border(true)),
        );
        frame.render_widget(details, box_area);
    }

    fn render_update_confirmation(&mut self, frame: &mut Frame, text_in: &input::Input) {
        let (title, hints) = if text_in.editing_update.is_some() {
            (
                "Edit Update",
                "(Enter) save changes | (j/k) scroll | (Esc) cancel",
            )
        } else {
            (
                "New Update",
                "(Enter) save update | (j/k) scroll | (Esc) cancel",
            )
        };
        let area = self.render_bottom_rows(frame, hints);

        let details = update_lines(
            text_in.update.title.as_deref().unwrap_or("(missing)"),
            None,
            text_in.update.body.as_deref().unwrap_or("(missing)"),
            text_in.update.next.as_deref().unwrap_or("(missing)"),
            &self.theme,
        );
        let block = Block::bordered()
            .title(title)
            .padding(Padding::horizontal(1))
            .border_style(self.theme.border(true));
        let inner = block.inner(area);
        frame.render_widget(block, area);
        render_scrolled(frame, details, inner, &mut self.confirmation_scroll);
    }

    fn render_empty_state(&mut self, frame: &mut Frame) {
        let area = self.render_bottom_rows(frame, "(A) new project | (?) help | (q) quit");
        let [box_area, _] = area.layout(&Layout::vertical([
            Constraint::Length(3),
            Constraint::Min(0),
        ]));

        let line = Line::from(vec![
            "No projects yet. Press ".into(),
            "A".bold(),
            " to add your first one.".into(),
        ]);
        let block = Block::bordered()
            .title("Get Started")
            .padding(Padding::horizontal(1))
            .border_style(self.theme.border(true));
        let inner = block.inner(box_area);
        self.record_bold_keys(&line, inner);
        frame.render_widget(Paragraph::new(line).block(block), box_area);
    }

    fn render_browser(&mut self, frame: &mut Frame) {
        let help = match self.focused_pane {
            BrowserPane::Projects => {
                "(A) new | (Enter) open | (j/k) select | (d) delete | (Ctrl+l) updates | (?) help | (q) quit"
            }
            BrowserPane::LatestUpdate if self.opened_git_directory().is_some() => {
                "(a) new | (e) edit | (u) table | (g) git | (j/k) scroll | (Ctrl+j) plan | (Ctrl+h) projects | (?) help | (q) quit"
            }
            BrowserPane::LatestUpdate => {
                "(a) new | (e) edit | (u) table | (j/k) scroll | (Ctrl+j) plan | (Ctrl+h) projects | (?) help | (q) quit"
            }
            BrowserPane::Plan => PLAN_HINTS,
        };
        let content_area = self.render_bottom_rows(frame, help);

        let [project_list_area, right_area] = content_area.layout(&Layout::horizontal([
            Constraint::Percentage(20),
            Constraint::Percentage(80),
        ]));
        // The plan sits under the latest update, as tall as its items, up to 40%.
        let plan_height = if self.opened_project_id.is_some() {
            let rows = self.visible_plan().len().max(1) as u16;
            (rows + 2).min((right_area.height * 2 / 5).max(3))
        } else {
            0
        };
        let [latest_update_area, plan_area] = right_area.layout(&Layout::vertical([
            Constraint::Min(0),
            Constraint::Length(plan_height),
        ]));
        self.add_click(
            project_list_area,
            project_list_area,
            Click::Focus(ctrl('h')),
        );
        self.add_click(
            latest_update_area,
            latest_update_area,
            Click::Focus(ctrl('l')),
        );
        if !plan_area.is_empty() {
            self.add_click(plan_area, plan_area, Click::Focus(ctrl('j')));
            self.render_plan(frame, plan_area);
        }

        let projects: Vec<ListItem<'_>> = self
            .projects
            .iter()
            .map(|project| {
                let item = if self.git.repos.contains(&project.id) {
                    ListItem::new(Line::from(vec![
                        project.name.as_str().into(),
                        Span::styled(" git", self.theme.secondary()),
                    ]))
                } else {
                    ListItem::new(project.name.as_str())
                };
                if self.opened_project_id.as_deref() == Some(project.id.as_str()) {
                    item.style(self.theme.row().fg(self.theme.accent))
                } else {
                    item
                }
            })
            .collect();

        let projects_focused = self.focused_pane == BrowserPane::Projects;
        let list = List::new(projects).highlight_symbol("> ").block(
            Block::bordered()
                .title("Projects")
                .border_style(self.theme.border(projects_focused)),
        );
        frame.render_stateful_widget(list, project_list_area, &mut self.project_selection);
        self.record_list_rows(
            project_list_area,
            self.project_selection.offset(),
            self.projects.len(),
            Click::Project,
        );

        let git_summary = self.git_summary_line();
        if let Some(update) = self.displayed_update() {
            let is_latest = self
                .updates
                .first()
                .is_some_and(|latest| latest.id == update.id);
            let text = update_text(update, &self.theme);
            let mut block = Block::bordered()
                .title(if is_latest { "Latest Update" } else { "Update" })
                .padding(Padding::horizontal(1))
                .border_style(
                    self.theme
                        .border(self.focused_pane == BrowserPane::LatestUpdate),
                );
            if let Some(git_summary) = git_summary {
                block = block.title_top(git_summary);
            }
            let inner = block.inner(latest_update_area);
            frame.render_widget(block, latest_update_area);
            render_scrolled(frame, text, inner, &mut self.detail_scroll);
        } else {
            let inner = latest_update_area.inner(Margin::new(1, 1));
            if self.opened_project_id.is_none() {
                let prompt = "Select a project and press ";
                if let Some(index) = self.project_selection.selected() {
                    let x = inner.x + Span::raw(prompt).width() as u16;
                    self.add_click(Rect::new(x, inner.y, 5, 1), inner, Click::Project(index));
                }
                let (msg, style) = (vec![prompt.into(), "Enter".bold()], Style::default());
                let text = Text::from(Line::from(msg)).patch_style(style);
                let project_message = Paragraph::new(text).style(self.theme.secondary()).block(
                    Block::bordered().border_style(
                        self.theme
                            .border(self.focused_pane == BrowserPane::LatestUpdate),
                    ),
                );
                frame.render_widget(project_message, latest_update_area);
            } else if self.updates.is_empty() {
                let (msg, style) = (
                    vec![
                        "No updates yet. Press ".into(),
                        "a".bold(),
                        " to add one.".into(),
                    ],
                    Style::default(),
                );

                let line = Line::from(msg);
                if line.width() <= usize::from(inner.width) {
                    self.record_bold_keys(&line, inner);
                }
                let text = Text::from(line).patch_style(style);
                let mut block = Block::bordered().title("Latest Update").border_style(
                    self.theme
                        .border(self.focused_pane == BrowserPane::LatestUpdate),
                );
                if let Some(git_summary) = git_summary {
                    block = block.title_top(git_summary);
                }
                let project_message = Paragraph::new(text)
                    .wrap(Wrap { trim: false })
                    .style(self.theme.secondary())
                    .block(block);
                frame.render_widget(project_message, latest_update_area);
            }
        }
    }

    fn render_plan(&mut self, frame: &mut Frame, area: Rect) {
        let open = self
            .plan
            .iter()
            .filter(|item| item.state == PlanState::Open)
            .count();
        let closed = self.plan.len() - open;
        let mut counts = vec![format!("{open} open")];
        if closed > 0 {
            counts.push(format!(
                "{closed} closed{}",
                if self.show_closed_plan { "" } else { " hidden" }
            ));
        }
        let mut block = Block::bordered()
            .title("Plan")
            .border_style(self.theme.border(self.focused_pane == BrowserPane::Plan));
        if !self.plan.is_empty() {
            block = block.title_top(
                Line::from(format!(" {} ", counts.join(" · ")))
                    .style(self.theme.secondary())
                    .right_aligned(),
            );
        }

        let visible = self.visible_plan();
        if visible.is_empty() {
            let line = if self.plan.is_empty() {
                Line::from(vec![
                    "No plan yet. Press ".into(),
                    "a".bold(),
                    " to add one.".into(),
                ])
            } else {
                Line::from(vec![
                    "Nothing left to do. Press ".into(),
                    "c".bold(),
                    " to show closed items.".into(),
                ])
            };
            let inner = block.inner(area);
            if line.width() <= usize::from(inner.width) {
                self.record_bold_keys(&line, inner);
            }
            frame.render_widget(
                Paragraph::new(line)
                    .style(self.theme.secondary())
                    .block(block),
                area,
            );
            return;
        }

        let items: Vec<ListItem<'_>> = visible
            .iter()
            .map(|item| ListItem::new(self.plan_line(item)))
            .collect();
        let len = items.len();
        let list = List::new(items).highlight_symbol("> ").block(block);
        frame.render_stateful_widget(list, area, &mut self.plan_selection);
        self.record_list_rows(area, self.plan_selection.offset(), len, Click::PlanItem);
    }

    /// An open item is its text. A closed one is greyed out and says when it was
    /// done or dropped, and which update finished it.
    fn plan_line(&self, item: &PlanItem) -> Line<'static> {
        if item.state == PlanState::Open {
            return Line::from(item.text.clone());
        }
        let mark = if item.state == PlanState::Done {
            "✓"
        } else {
            "✗"
        };
        let mut details = vec![item.state.as_str().to_string()];
        if let Some(closed_at) = item.closed_at {
            details[0].push_str(&format!(" {}", format::relative_time(closed_at)));
        }
        if let Some(update) = item
            .closed_by_update
            .as_deref()
            .and_then(|id| self.updates.iter().find(|update| update.id == id))
        {
            details.push(format!("in: {}", update.title));
        }
        Line::from(vec![
            Span::raw(format!("{mark} {}", item.text)),
            Span::raw(format!("  {}", details.join(" · "))),
        ])
        .style(self.theme.secondary())
    }

    fn git_summary_line(&self) -> Option<Line<'static>> {
        let summary = self.git.summary.as_ref()?;

        let mut parts = vec![match &summary.head {
            Head::Branch(name) => name.clone(),
            Head::Detached(sha) => format!("detached @ {sha}"),
        }];
        match summary.files_changed {
            0 => {}
            1 => parts.push("1 file changed".to_string()),
            count => parts.push(format!("{count} files changed")),
        }
        if let Some(last_commit) = summary.last_commit {
            parts.push(format!(
                "last commit {}",
                format::relative_time(last_commit)
            ));
        }

        Some(
            Line::from(format!(" {} ", parts.join(" · ")))
                .style(self.theme.secondary())
                .right_aligned(),
        )
    }

    fn render_git_view(&mut self, frame: &mut Frame) {
        let help = match self.git.focused_pane {
            GitPane::List => {
                "(Enter) open | (j/k) select | (Ctrl+l) diff | (r) refresh | (Backspace) back | (?) help | (q) quit"
            }
            GitPane::Diff => {
                "(j/k) scroll | (Ctrl+h) list | (r) refresh | (Backspace) back | (?) help | (q) quit"
            }
        };
        let content_area = self.render_bottom_rows(frame, help);

        let list_focused = self.git.focused_pane == GitPane::List;
        // Room for a row at the widest the list gets: half the screen, less the "> " marker and borders.
        let max_row_width = usize::from(content_area.width / 2).saturating_sub(4);
        let (title, items, selection) = if let Some(branch) = &self.git.opened_branch {
            let entries: Vec<ListItem<'_>> = self
                .git
                .entries
                .iter()
                .map(|entry| match entry {
                    GitEntry::Uncommitted => ListItem::new("Uncommitted changes")
                        .style(Style::new().fg(self.theme.accent)),
                    GitEntry::Commit(commit) => {
                        // Shorten the subject rather than lose the age off the end.
                        let age = format!(" · {}", format::relative_time(commit.time));
                        let subject_width = max_row_width.saturating_sub(
                            Span::raw(commit.short_sha.as_str()).width()
                                + 1
                                + Span::raw(age.as_str()).width(),
                        );
                        ListItem::new(Line::from(vec![
                            Span::styled(commit.short_sha.as_str(), self.theme.secondary()),
                            " ".into(),
                            truncate(&commit.subject, subject_width).into(),
                            Span::styled(age, self.theme.secondary()),
                        ]))
                    }
                })
                .collect();
            (
                format!("Commits · {branch}"),
                entries,
                &mut self.git.entry_selection,
            )
        } else {
            let branches: Vec<ListItem<'_>> = self
                .git
                .branches
                .iter()
                .map(|branch| {
                    let age = Span::styled(
                        format!(" · {}", format::relative_time(branch.last_commit)),
                        self.theme.secondary(),
                    );
                    if branch.is_head {
                        ListItem::new(Line::from(vec![
                            Span::styled(
                                format!("* {}", branch.name),
                                Style::new().fg(self.theme.accent),
                            ),
                            age,
                        ]))
                    } else {
                        ListItem::new(Line::from(vec![format!("  {}", branch.name).into(), age]))
                    }
                })
                .collect();
            (
                "Branches".to_string(),
                branches,
                &mut self.git.branch_selection,
            )
        };

        // Fit the list to its widest row (plus the "> " marker and borders), from
        // 30 columns up to half the screen, so subjects and ages aren't cut off.
        let widest = items
            .iter()
            .map(ListItem::width)
            .chain([Span::raw(title.as_str()).width()])
            .max()
            .unwrap_or(0);
        let list_width = (widest as u16 + 4).max(30).min(content_area.width / 2);
        let [list_area, diff_area] = content_area.layout(&Layout::horizontal([
            Constraint::Length(list_width),
            Constraint::Min(0),
        ]));

        let block = Block::bordered()
            .title(title)
            .border_style(self.theme.border(list_focused));
        let len = items.len();
        if items.is_empty() {
            let message = Paragraph::new("No commits yet")
                .style(self.theme.secondary())
                .block(block);
            frame.render_widget(message, list_area);
        } else {
            let list = List::new(items).highlight_symbol("> ").block(block);
            frame.render_stateful_widget(list, list_area, selection);
        }
        let offset = selection.offset();

        self.add_click(list_area, list_area, Click::Focus(ctrl('h')));
        if self.git.diff.is_some() {
            self.add_click(diff_area, diff_area, Click::Focus(ctrl('l')));
        }
        self.record_list_rows(list_area, offset, len, Click::GitItem);

        let diff_focused = self.git.focused_pane == GitPane::Diff;
        if let Some(diff) = &self.git.diff {
            let mut lines: Vec<Line<'_>> = diff
                .stat
                .lines()
                .map(|line| Line::from(line).style(self.theme.secondary()))
                .collect();
            if !diff.untracked.is_empty() {
                if !lines.is_empty() {
                    lines.push(Line::from(""));
                }
                lines.push(Line::from("Untracked:").style(self.theme.heading()));
                lines.extend(
                    diff.untracked
                        .iter()
                        .map(|file| Line::from(format!("  {file}"))),
                );
            }
            if !diff.patch.is_empty() {
                lines.push(Line::from(""));
                lines.extend(diff.patch.iter().map(|line| diff_line(line, &self.theme)));
            }
            if diff.truncated {
                lines.push(Line::from("… truncated").style(self.theme.secondary()));
            }
            if lines.is_empty() {
                lines.push(Line::from("No changes").style(self.theme.secondary()));
            }

            let block = Block::bordered()
                .title(self.git.diff_title.as_str())
                .border_style(self.theme.border(diff_focused));
            let inner = block.inner(diff_area);
            frame.render_widget(block, diff_area);
            render_scrolled(frame, Text::from(lines), inner, &mut self.git.diff_scroll);
        } else {
            let (msg, style) = (
                vec![
                    "Choose a branch, then a commit, and press ".into(),
                    "Enter".bold(),
                    " to view its diff".into(),
                ],
                Style::default(),
            );
            let text = Text::from(Line::from(msg)).patch_style(style);
            let diff_message = Paragraph::new(text)
                .wrap(Wrap { trim: false })
                .style(self.theme.secondary())
                .block(
                    Block::bordered()
                        .title("Diff")
                        .border_style(self.theme.border(diff_focused)),
                );
            frame.render_widget(diff_message, diff_area);
        }
    }

    /// Draws the bottom of every page: the error row (when there's an error)
    /// above the help row, which wraps onto more lines when it doesn't fit.
    /// Returns the area left above them for the page.
    fn render_bottom_rows(&mut self, frame: &mut Frame, hints: &str) -> Rect {
        let help_lines = wrap_hints(hints, frame.area().width);
        let [content_area, error_area, help_area] = frame.area().layout(&Layout::vertical([
            Constraint::Min(0),
            Constraint::Length(u16::from(self.err.is_some())),
            Constraint::Length(help_lines.len() as u16),
        ]));

        if let Some(error) = &self.err {
            frame.render_widget(
                Paragraph::new(error.as_str()).style(Style::new().fg(self.theme.error)),
                error_area,
            );
        }
        for (row, line) in help_lines.iter().enumerate() {
            let row_area = Rect::new(help_area.x, help_area.y + row as u16, help_area.width, 1);
            frame.render_widget(
                Paragraph::new(line.as_str()).style(self.theme.secondary()),
                row_area,
            );
            self.record_hints(line, row_area);
        }
        content_area
    }

    fn render_delete_confirmation(&mut self, frame: &mut Frame) {
        let (title, name, description, note) =
            if let Some(project) = self.projects.iter().find(|project| {
                self.pending_project_delete_id.as_deref() == Some(project.id.as_str())
            }) {
                (
                    "Delete project?",
                    project.name.as_str(),
                    "This removes the project from Trail.",
                    "Files on disk will remain.",
                )
            } else if let Some(update) = self
                .updates
                .iter()
                .find(|update| self.pending_update_delete_id.as_deref() == Some(update.id.as_str()))
            {
                (
                    "Delete update?",
                    update.title.as_str(),
                    "This removes the update from Trail.",
                    "This cannot be undone.",
                )
            } else if let Some(item) = self
                .plan
                .iter()
                .find(|item| self.pending_plan_delete_id == Some(item.id))
            {
                (
                    "Delete plan item?",
                    item.text.as_str(),
                    "This removes the item from the plan for good.",
                    "To keep a record of it, drop it with X instead.",
                )
            } else {
                return;
            };

        let area = frame.area();
        let width = area.width.min(60);
        let height = area.height.min(8);
        let popup = Rect::new(
            area.x + (area.width - width) / 2,
            area.y + (area.height - height) / 2,
            width,
            height,
        );
        let keys = "(Enter) delete | (Esc) cancel";
        let message = Paragraph::new(vec![
            Line::from(name.bold()),
            Line::from(""),
            Line::from(description),
            Line::from(note),
            Line::from(""),
            Line::from(keys).style(self.theme.secondary()),
        ])
        .style(self.theme.base())
        .block(
            Block::bordered()
                .title(title)
                .border_style(Style::new().fg(self.theme.error)),
        );

        frame.render_widget(Clear, popup);
        frame.render_widget(message, popup);
        self.record_popup_keys(keys, popup);
    }

    fn render_update_popup(&mut self, frame: &mut Frame) {
        let Some(release) = &self.pending_release else {
            return;
        };

        let area = frame.area();
        let width = area.width.min(64);
        let height = area.height.min(8);
        let popup = Rect::new(
            area.x + (area.width - width) / 2,
            area.y + (area.height - height) / 2,
            width,
            height,
        );
        let pm = crate::update::updater::current_package_manager();
        let (action_line, keys) = match pm {
            Some(pm) => (pm.upgrade_hint(), "(Esc) later | (n) don't remind me"),
            None => (
                "Installing will close Trail.",
                "(i) install | (Esc) later | (n) don't remind me",
            ),
        };
        let message = Paragraph::new(vec![
            Line::from(format!("Trail {} is available", release.tag_name).bold()),
            Line::from(""),
            Line::from(format!("You are on v{}.", env!("CARGO_PKG_VERSION"))),
            Line::from(action_line),
            Line::from(""),
            Line::from(keys).style(self.theme.secondary()),
        ])
        .style(self.theme.base())
        .block(
            Block::bordered()
                .title("Update available")
                .border_style(self.theme.border(true)),
        );

        frame.render_widget(Clear, popup);
        frame.render_widget(message, popup);
        self.record_popup_keys(keys, popup);
    }

    fn render_table(&mut self, frame: &mut Frame, area: Rect) {
        // The focused section gets the room: the preview takes most of it while it's being read.
        let preview_focused = self.table_pane == TablePane::Preview;
        let table_share = if preview_focused { 30 } else { 50 };
        let [table_area, preview_area] = area.layout(&Layout::vertical([
            Constraint::Percentage(table_share),
            Constraint::Percentage(100 - table_share),
        ]));
        self.add_click(table_area, table_area, Click::Focus(ctrl('k')));
        self.add_click(preview_area, preview_area, Click::Focus(ctrl('j')));
        let table_block = Block::bordered()
            .title("Updates")
            .border_style(self.theme.border(!preview_focused));
        let preview_block = Block::bordered()
            .title("Preview")
            .padding(Padding::horizontal(1))
            .border_style(self.theme.border(preview_focused));
        let table_inner = table_block.inner(table_area);
        let preview_inner = preview_block.inner(preview_area);
        frame.render_widget(table_block, table_area);
        frame.render_widget(preview_block, preview_area);

        if self.updates.is_empty() {
            frame.render_widget(
                Paragraph::new("No updates are available for this project.")
                    .style(self.theme.secondary()),
                table_inner,
            );
            return;
        }

        let [rows_area, scrollbar_area] = table_inner.layout(&Layout::horizontal([
            Constraint::Min(0),
            Constraint::Length(1),
        ]));
        let visible_rows = usize::from(rows_area.height.saturating_sub(1));
        let max_offset = self.updates.len().saturating_sub(visible_rows);
        *self.update_selection.offset_mut() = self.update_selection.offset().min(max_offset);

        let header = ["Title", "Body", "Next", "Created", "Edited"]
            .into_iter()
            .map(|title| Cell::from(title).style(self.theme.heading()))
            .collect::<Row>();
        let first_line = |text: &str| text.lines().next().unwrap_or_default().to_string();
        let rows = self.updates.iter().map(|update| {
            Row::new([
                Cell::from(update.title.clone()),
                Cell::from(first_line(&update.body)),
                Cell::from(first_line(&update.next)),
                Cell::from(format::relative_time(update.created_at)).style(self.theme.secondary()),
                Cell::from(if update.updated_at > update.created_at {
                    format::relative_time(update.updated_at)
                } else {
                    String::new()
                })
                .style(self.theme.secondary()),
            ])
        });
        let table = Table::new(
            rows,
            [
                Constraint::Fill(3),
                Constraint::Fill(4),
                Constraint::Fill(3),
                Constraint::Length(9),
                Constraint::Length(9),
            ],
        )
        .header(header)
        .column_spacing(2)
        .row_highlight_style(self.theme.row())
        .highlight_symbol("> ")
        .highlight_spacing(ratatui::widgets::HighlightSpacing::Always);
        frame.render_stateful_widget(table, rows_area, &mut self.update_selection);
        let offset = self.update_selection.offset();
        for row in 0..visible_rows {
            let index = offset + row;
            if index >= self.updates.len() {
                break;
            }
            let y = rows_area.y + 1 + row as u16;
            self.add_click(
                Rect::new(rows_area.x, y, rows_area.width, 1),
                rows_area,
                Click::Update(index),
            );
        }

        if let Some(update) = self
            .update_selection
            .selected()
            .and_then(|index| self.updates.get(index))
        {
            render_scrolled(
                frame,
                update_text(update, &self.theme),
                preview_inner,
                &mut self.preview_scroll,
            );
        }

        let [_, scrollbar_area] = scrollbar_area.layout(&Layout::vertical([
            Constraint::Length(1),
            Constraint::Min(0),
        ]));
        if visible_rows == 0 || self.updates.len() <= visible_rows {
            return;
        }
        // Ratatui counts scroll positions, including the final viewport, in content_length.
        let mut scroll_state = ScrollbarState::new(max_offset + 1)
            .position(self.update_selection.offset())
            .viewport_content_length(visible_rows);
        frame.render_stateful_widget(
            Scrollbar::default()
                .orientation(ratatui::widgets::ScrollbarOrientation::VerticalRight)
                .thumb_style(Style::new().fg(self.theme.accent))
                .track_style(Style::new().fg(self.theme.border))
                .begin_symbol(None)
                .end_symbol(None),
            scrollbar_area,
            &mut scroll_state,
        );
    }

    fn render_help_window(&mut self, frame: &mut Frame) {
        let heading = self.theme.heading();
        let help = Text::from(vec![
            Line::from("Browser").style(heading),
            Line::from("A: new project"),
            Line::from("q: quit"),
            Line::from("j / Down, k / Up: select a project (Projects focused)"),
            Line::from("g / G: first / last project (Projects focused)"),
            Line::from("Enter: open selected project (Projects focused)"),
            Line::from("Ctrl+h: focus Projects"),
            Line::from("Ctrl+l: focus Latest Update"),
            Line::from("Ctrl+j: focus Plan (requires an open project)"),
            Line::from("d: delete selected project (Projects focused)"),
            Line::from("a: new update"),
            Line::from("e: edit displayed update (Latest Update focused)"),
            Line::from("j/k or Up/Down: scroll update details"),
            Line::from("G: scroll to the end of the update (Latest Update focused)"),
            Line::from("u: update table (requires an open project)"),
            Line::from("g: git view (Latest Update focused, requires a git project)"),
            Line::from(""),
            Line::from("Plan").style(heading),
            Line::from("j / Down, k / Up: select an item"),
            Line::from("g / G: first / last item"),
            Line::from("a: add an item to the end of the plan"),
            Line::from("e: edit the selected item"),
            Line::from("x: mark the selected item done"),
            Line::from("X: drop the selected item (it won't be done)"),
            Line::from("r: reopen a done or dropped item"),
            Line::from("d: delete the selected item"),
            Line::from("J / K: move the selected item down / up"),
            Line::from("c: show or hide done and dropped items"),
            Line::from("Ctrl+k: focus Latest Update"),
            Line::from(""),
            Line::from("Update table").style(heading),
            Line::from("j / Down, k / Up: select row"),
            Line::from("g / G: first / last update"),
            Line::from("Ctrl+j: focus Preview (j/k then scroll it)"),
            Line::from("Ctrl+k: focus Updates"),
            Line::from("Enter: open selected update"),
            Line::from("d: delete selected update"),
            Line::from("e: edit selected update"),
            Line::from("Backspace: back"),
            Line::from("q: quit"),
            Line::from(""),
            Line::from("Git view").style(heading),
            Line::from("j / Down, k / Up: select a branch or commit (list focused)"),
            Line::from("g / G: first / last branch or commit (list focused)"),
            Line::from("Enter: open branch commits / show commit diff"),
            Line::from("j/k or Up/Down: scroll diff (diff focused)"),
            Line::from("g / G: top / end of diff (diff focused)"),
            Line::from("Ctrl+h: focus list"),
            Line::from("Ctrl+l: focus diff"),
            Line::from("r: refresh"),
            Line::from("Backspace: back (diff, commits, branches, close)"),
            Line::from("q: quit"),
            Line::from(""),
            Line::from("Project, update and plan item forms").style(heading),
            Line::from("Type: insert text"),
            Line::from("Left / Right: move cursor"),
            Line::from("Backspace: delete previous character"),
            Line::from("Enter: submit field"),
            Line::from("j/k or Up/Down: scroll confirmation"),
            Line::from("Shift+Enter: new line in update body / next"),
            Line::from("Esc: cancel"),
            Line::from(""),
            Line::from("Delete confirmation").style(heading),
            Line::from("Enter: confirm deletion"),
            Line::from("Esc: cancel"),
            Line::from(""),
            Line::from("Mouse").style(heading),
            Line::from("Click a project, branch or commit: open it"),
            Line::from("Click an update table row: select it, click again to open"),
            Line::from("Click a pane: focus it"),
            Line::from("Click a key in a help row or prompt: same as pressing it"),
            Line::from("Scroll: scroll or move the selection in the pane under the cursor"),
            Line::from(""),
            Line::from("Help").style(heading),
            Line::from("?: open help from any page except the forms"),
            Line::from("j/k or Up/Down: scroll"),
            Line::from("PgUp/PgDn, Home/End: scroll details, confirmation, diff or help"),
            Line::from("g / G: top / end"),
            Line::from("Backspace / ?: close, back to where you opened it"),
            Line::from("q: quit"),
        ]);
        let window_area = self.render_bottom_rows(
            frame,
            "(j/k) scroll | (g/G) top/end | (Backspace) close | (q) quit",
        );
        let block = Block::bordered()
            .title("Trail keybindings")
            .border_style(self.theme.border(true));
        let inner = block.inner(window_area);
        frame.render_widget(block, window_area);
        render_scrolled(frame, help, inner, &mut self.help_scroll);
    }
}

/// Shortens `text` to `width` cells, ending in `…` when it's cut. Text that
/// fits, or a `width` too small to hold anything but `…`, leaves it whole.
fn truncate(text: &str, width: usize) -> String {
    if width < 2 || Span::raw(text).width() <= width {
        return text.to_string();
    }
    let mut shortened = String::new();
    let mut used = 0;
    for grapheme in Span::raw(text).styled_graphemes(Style::default()) {
        let cell_width = Span::raw(grapheme.symbol).width();
        if used + cell_width + 1 > width {
            break;
        }
        shortened.push_str(grapheme.symbol);
        used += cell_width;
    }
    shortened.push('…');
    shortened
}

/// Splits a ` | `-separated help row into lines that fit in `width`, breaking
/// only between hints. A hint wider than `width` gets a line of its own.
fn wrap_hints(text: &str, width: u16) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for hint in text.split(" | ") {
        match lines.last_mut() {
            Some(line)
                if Span::raw(line.as_str()).width() + 3 + Span::raw(hint).width()
                    <= usize::from(width) =>
            {
                line.push_str(" | ");
                line.push_str(hint);
            }
            _ => lines.push(hint.to_string()),
        }
    }
    lines
}

/// An update as people read it: title, when and where it was written, the
/// body, and what to do next.
fn update_text(update: &Update, theme: &Theme) -> Text<'static> {
    let date = |time: DateTime<Utc>| {
        let local = time.with_timezone(&Local).format("%d %b %Y, %H:%M");
        format!("{} ({local})", format::relative_time(time))
    };
    let mut written = vec![date(update.created_at)];
    if update.updated_at > update.created_at {
        written.push(format!("edited {}", date(update.updated_at)));
    }
    if let Some(written_on) =
        format::written_on(update.branch.as_deref(), update.commit_sha.as_deref())
    {
        written.push(format!("written on {written_on}"));
    }

    update_lines(
        &update.title,
        Some(written.join(" · ")),
        &update.body,
        &update.next,
        theme,
    )
}

/// The layout `update_text` uses, also for drafts, which have no `written` line yet.
fn update_lines(
    title: &str,
    written: Option<String>,
    body: &str,
    next: &str,
    theme: &Theme,
) -> Text<'static> {
    let mut lines = vec![Line::from(title.to_string()).style(Style::new().fg(theme.bright).bold())];
    lines.extend(written.map(|written| Line::from(written).style(theme.secondary())));
    lines.push(Line::from(""));
    lines.extend(body.lines().map(|line| Line::from(line.to_string())));
    lines.extend([Line::from(""), Line::from("Next").style(theme.heading())]);
    lines.extend(next.lines().map(|line| Line::from(line.to_string())));
    Text::from(lines)
}

fn diff_line(line: &str, theme: &Theme) -> Line<'static> {
    let style =
        if line.starts_with("diff --git") || line.starts_with("+++") || line.starts_with("---") {
            Style::new().bold()
        } else if line.starts_with("@@") {
            theme.secondary()
        } else if line.starts_with('+') {
            Style::new().fg(theme.added)
        } else if line.starts_with('-') {
            Style::new().fg(theme.removed)
        } else {
            theme.secondary()
        };
    // Tabs have no cell width, so expand them before wrapping.
    Line::from(line.replace('\t', "    ")).style(style)
}

/// The folders Tab matched, as many as fit in `width`, showing the page that
/// holds the selected one.
fn completion_line(completion: &input::Completion, width: usize, theme: &Theme) -> Line<'static> {
    let names: Vec<String> = completion
        .matches
        .iter()
        .map(|name| format!("{name}/"))
        .collect();
    let mut start = 0;
    loop {
        let more = if start > 0 { "… " } else { "" };
        let mut used = Span::raw(more).width();
        let mut end = start;
        while end < names.len() {
            let rest = names.len() - end - 1;
            let suffix = if rest > 0 {
                format!("  +{rest} more").len()
            } else {
                0
            };
            let cell = Span::raw(names[end].as_str()).width() + if end > start { 2 } else { 0 };
            if end > start && used + cell + suffix > width {
                break;
            }
            used += cell;
            end += 1;
        }
        let selected_shown = completion.selected.is_none_or(|i| i < end);
        if selected_shown || end >= names.len() {
            let mut spans = Vec::new();
            if start > 0 {
                spans.push(Span::styled("… ", theme.secondary()));
            }
            for (i, name) in names.iter().enumerate().take(end).skip(start) {
                if i > start {
                    spans.push(Span::raw("  "));
                }
                let style = if completion.selected == Some(i) {
                    theme.cell()
                } else {
                    theme.secondary()
                };
                spans.push(Span::styled(name.clone(), style));
            }
            if end < names.len() {
                spans.push(Span::styled(
                    format!("  +{} more", names.len() - end),
                    theme.secondary(),
                ));
            }
            return Line::from(spans);
        }
        start = end;
    }
}

// Wrap text and locate the cursor together so both use the same terminal cell widths.
fn wrapped_input(
    text: &str,
    character_index: usize,
    width: usize,
) -> (Vec<String>, (usize, usize)) {
    let mut lines = Vec::new();
    let mut cursor = (0, 0);
    let mut index = 0;
    for line in text.split('\n') {
        lines.push(String::new());
        let mut x = 0;
        let span = Span::raw(line);
        for grapheme in span.styled_graphemes(Style::default()) {
            let cell_width = Span::raw(grapheme.symbol).width();
            if x + cell_width > width {
                lines.push(String::new());
                x = 0;
            }
            let next_index = index + grapheme.symbol.chars().count();
            if (index..next_index).contains(&character_index) {
                cursor = (x, lines.len() - 1);
            }
            lines.last_mut().unwrap().push_str(grapheme.symbol);
            x += cell_width;
            index = next_index;
        }
        if index == character_index {
            if x >= width {
                lines.push(String::new());
                x = 0;
            }
            cursor = (x, lines.len() - 1);
        }
        index += 1;
    }
    (lines, cursor)
}

fn render_scrolled(frame: &mut Frame, text: Text<'_>, area: Rect, scroll: &mut u16) {
    if area.is_empty() {
        return;
    }
    let mut lines = Vec::new();
    for line in text.lines {
        let mut wrapped = Line::default();
        let mut width = 0;
        for grapheme in line.styled_graphemes(text.style) {
            let cell_width = Span::raw(grapheme.symbol).width();
            if width > 0 && width + cell_width > usize::from(area.width) {
                lines.push(wrapped);
                wrapped = Line::default();
                width = 0;
            }
            wrapped
                .spans
                .push(Span::styled(grapheme.symbol.to_string(), grapheme.style));
            width += cell_width;
        }
        lines.push(wrapped);
    }
    let max_scroll = lines.len().saturating_sub(usize::from(area.height));
    *scroll = usize::from(*scroll).min(max_scroll) as u16;
    frame.render_widget(Paragraph::new(Text::from(lines)).scroll((*scroll, 0)), area);
}
