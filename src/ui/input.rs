use crate::types::{
    plan::PlanItem,
    project::{ProjectDraft, ProjectStep},
    update::{Update, UpdateDraft, UpdateStep},
};
use crossterm::event::KeyCode;

mod completion;
mod planform;
mod projectform;
mod updateform;

pub use completion::Completion;

pub struct Input {
    pub input: String,
    pub character_index: usize,
    pub input_mode: InputMode,
    pub project: ProjectDraft,
    pub project_step: ProjectStep,
    pub update: UpdateDraft,
    pub update_step: UpdateStep,
    pub editing_update: Option<Update>,
    /// The plan item the plan item form is editing; `None` when adding one.
    pub editing_plan_item: Option<PlanItem>,
    /// Folders listed by Tab in the directory field, cleared by any other key.
    pub completion: Option<Completion>,
}

#[derive(PartialEq)]
pub enum InputMode {
    Normal,
    Editing,
}

impl Input {
    pub fn new() -> Self {
        Self {
            input: String::new(),
            input_mode: InputMode::Normal,
            character_index: 0,
            project: ProjectDraft::default(),
            project_step: ProjectStep::Name,
            update: UpdateDraft::default(),
            update_step: UpdateStep::Title,
            editing_update: None,
            editing_plan_item: None,
            completion: None,
        }
    }

    /// Types, deletes or moves the cursor in the field. Other keys do nothing.
    pub fn edit(&mut self, key: KeyCode) {
        match key {
            KeyCode::Char(to_insert) => self.enter_char(to_insert),
            KeyCode::Left => self.character_index = self.character_index.saturating_sub(1),
            KeyCode::Right => {
                self.character_index = (self.character_index + 1).min(self.input.chars().count())
            }
            KeyCode::Backspace if self.character_index > 0 => {
                self.character_index -= 1;
                let index = self.byte_index();
                if index < self.input.len() {
                    self.input.remove(index);
                }
            }
            _ => {}
        }
    }

    pub fn enter_char(&mut self, new_char: char) {
        self.input.insert(self.byte_index(), new_char);
        self.character_index += 1;
    }

    /// Replaces the field's text and puts the cursor after it.
    pub(super) fn set_input(&mut self, text: String) {
        self.character_index = text.chars().count();
        self.input = text;
    }

    /// Empties the field and returns what was typed, or `None` if it was blank.
    pub(super) fn take_input(&mut self) -> Option<String> {
        self.character_index = 0;
        Some(std::mem::take(&mut self.input)).filter(|text| !text.trim().is_empty())
    }

    fn byte_index(&self) -> usize {
        self.input
            .char_indices()
            .map(|(i, _)| i)
            .nth(self.character_index)
            .unwrap_or(self.input.len())
    }

    pub fn reset_all(&mut self) {
        self.set_input(String::new());
        self.completion = None;
        self.project = ProjectDraft::default();
        self.update = UpdateDraft::default();
        self.editing_update = None;
        self.editing_plan_item = None;
        self.project_step = ProjectStep::Name;
        self.update_step = UpdateStep::Title;
    }
}
