//! Modal that asks for a name and creates a directory inside `parent_dir`.
//! Buttons: `[ Cancel ]` (also Esc) and `[ Create ]` (also Enter). Uses the
//! shared `TextField` for input; rendering lives in `app`.

use super::text_field::TextField;
use crate::components::file_name;
use crate::terminal::Key;
use crate::utils::paths;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum MkdirFocus {
    Field,
    Cancel,
    Create,
}

impl MkdirFocus {
    fn next(self) -> MkdirFocus {
        match self {
            MkdirFocus::Field => MkdirFocus::Cancel,
            MkdirFocus::Cancel => MkdirFocus::Create,
            MkdirFocus::Create => MkdirFocus::Field,
        }
    }
}

pub enum MkdirOutcome {
    Stay,
    Cancel,
    Confirm(String),
}

pub struct MkdirDialog {
    pub parent_dir: String,
    pub field: TextField,
    pub focus: MkdirFocus,
    pub error: Option<String>,
}

impl MkdirDialog {
    pub fn new(parent_dir: &str) -> MkdirDialog {
        MkdirDialog {
            parent_dir: parent_dir.to_string(),
            field: TextField::new(""),
            focus: MkdirFocus::Field,
            error: None,
        }
    }

    pub fn name(&self) -> String {
        self.field.text()
    }

    pub fn handle(&mut self, key: Key) -> MkdirOutcome {
        match key {
            Key::Escape => return MkdirOutcome::Cancel,
            Key::Enter => {
                return if self.focus == MkdirFocus::Cancel {
                    MkdirOutcome::Cancel
                } else {
                    self.confirm()
                };
            }
            Key::Tab => {
                self.focus = self.focus.next();
                return MkdirOutcome::Stay;
            }
            Key::Left if self.focus != MkdirFocus::Field => {
                self.focus = MkdirFocus::Cancel;
                return MkdirOutcome::Stay;
            }
            Key::Right if self.focus != MkdirFocus::Field => {
                self.focus = MkdirFocus::Create;
                return MkdirOutcome::Stay;
            }
            _ => {}
        }
        if self.focus == MkdirFocus::Field && self.field.handle(key) {
            self.error = None;
        }
        MkdirOutcome::Stay
    }

    fn confirm(&mut self) -> MkdirOutcome {
        let name = self.name();
        if let Some(problem) = file_name::validation_error(&name, &self.parent_dir) {
            self.error = Some(problem);
            self.focus = MkdirFocus::Field;
            return MkdirOutcome::Stay;
        }
        MkdirOutcome::Confirm(paths::join(&self.parent_dir, &name))
    }
}
