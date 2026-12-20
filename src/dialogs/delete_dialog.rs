//! Confirmation modal for deleting the entry under the cursor — or every
//! marked entry. Two buttons, `[ Cancel ]` (also Esc) and `[ Delete ]` (also
//! Enter); no text input. Rendering lives in `app`; this type owns the focus
//! state and key behaviour.

use crate::terminal::Key;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DeleteFocus {
    Cancel,
    Delete,
}

impl DeleteFocus {
    fn toggled(self) -> DeleteFocus {
        match self {
            DeleteFocus::Cancel => DeleteFocus::Delete,
            DeleteFocus::Delete => DeleteFocus::Cancel,
        }
    }
}

pub enum DeleteOutcome {
    /// Keep the dialog open.
    Stay,
    /// Close, delete nothing.
    Cancel,
    /// Delete these paths.
    Confirm(Vec<String>),
}

pub struct DeleteDialog {
    /// `(name, full path)` of every entry to delete.
    pub targets: Vec<(String, String)>,
    /// Any directory among the targets — drives the warning wording.
    pub is_directory: bool,
    /// Delete is focused by default so Enter confirms; Esc always cancels.
    pub focus: DeleteFocus,
}

impl DeleteDialog {
    pub fn new(targets: Vec<(String, String)>, is_directory: bool) -> DeleteDialog {
        DeleteDialog {
            targets,
            is_directory,
            focus: DeleteFocus::Delete,
        }
    }

    pub fn handle(&mut self, key: Key) -> DeleteOutcome {
        match key {
            Key::Escape => return DeleteOutcome::Cancel,
            Key::Enter => {
                return if self.focus == DeleteFocus::Cancel {
                    DeleteOutcome::Cancel
                } else {
                    DeleteOutcome::Confirm(
                        self.targets.iter().map(|(_, path)| path.clone()).collect(),
                    )
                };
            }
            Key::Tab => self.focus = self.focus.toggled(),
            Key::Left => self.focus = DeleteFocus::Cancel,
            Key::Right => self.focus = DeleteFocus::Delete,
            _ => {}
        }
        DeleteOutcome::Stay
    }
}
