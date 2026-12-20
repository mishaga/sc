//! Modal shown by Ctrl+T: creates a new, empty file inside `parent_dir`. Has an
//! editable name field, a permissions strip (`PermissionsEditor`, 0644 by
//! default) and an owner / group chooser (`OwnerGroupSelector`, defaulting to
//! the current user / group). Buttons: `[ Cancel ]` (also Esc) and
//! `[ Create ]`. Rendering lives in `app`; this type owns the state and
//! keyboard behaviour.

use super::list_picker::ListPicker;
use super::text_field::TextField;
use crate::components::file_name;
use crate::components::owner_group_selector::OwnerGroupSelector;
use crate::components::permissions_editor::PermissionsEditor;
use crate::terminal::Key;
use crate::utils::paths;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum MakeFileFocus {
    Name,
    Owner,
    Group,
    Perms,
    Cancel,
    Create,
}

impl MakeFileFocus {
    fn next(self) -> MakeFileFocus {
        match self {
            MakeFileFocus::Name => MakeFileFocus::Owner,
            MakeFileFocus::Owner => MakeFileFocus::Group,
            MakeFileFocus::Group => MakeFileFocus::Perms,
            MakeFileFocus::Perms => MakeFileFocus::Cancel,
            MakeFileFocus::Cancel => MakeFileFocus::Create,
            MakeFileFocus::Create => MakeFileFocus::Name,
        }
    }
}

pub enum MakeFileOutcome {
    Stay,
    Cancel,
    /// `owner` / `group` are `Some` only when changed from the defaults.
    Confirm {
        path: String,
        perm: u32,
        owner: Option<String>,
        group: Option<String>,
    },
}

/// Default permissions for a new file: `rw-r--r--`.
pub const DEFAULT_PERM: u32 = 0o644;

pub struct MakeFileDialog {
    pub parent_dir: String,
    pub field: TextField,
    pub perms: PermissionsEditor,
    pub owner_group: OwnerGroupSelector,
    pub focus: MakeFileFocus,
    pub error: Option<String>,
}

impl MakeFileDialog {
    pub fn new(parent_dir: &str, owner: &str, group: &str) -> MakeFileDialog {
        MakeFileDialog {
            parent_dir: parent_dir.to_string(),
            field: TextField::new(""),
            perms: PermissionsEditor::new(DEFAULT_PERM),
            owner_group: OwnerGroupSelector::new(owner, group),
            focus: MakeFileFocus::Name,
            error: None,
        }
    }

    pub fn name(&self) -> String {
        self.field.text()
    }

    /// `Some` while a user / group chooser is open on top of this dialog.
    pub fn picker_mut(&mut self) -> Option<&mut ListPicker> {
        self.owner_group.picker.as_mut()
    }

    pub fn handle(&mut self, key: Key) -> MakeFileOutcome {
        // While a chooser is open, all keys drive it; this dialog stays put.
        if self.owner_group.handle_picker_key(key) {
            return MakeFileOutcome::Stay;
        }

        match key {
            Key::Escape => return MakeFileOutcome::Cancel,
            Key::Enter => {
                // On the perms / owner / group fields, Enter acts like Space
                // (toggle the bit, open the chooser); elsewhere it confirms or
                // cancels.
                return match self.focus {
                    MakeFileFocus::Perms => {
                        self.perms.toggle();
                        MakeFileOutcome::Stay
                    }
                    MakeFileFocus::Owner => {
                        self.owner_group.choose_owner();
                        MakeFileOutcome::Stay
                    }
                    MakeFileFocus::Group => {
                        self.owner_group.choose_group();
                        MakeFileOutcome::Stay
                    }
                    MakeFileFocus::Cancel => MakeFileOutcome::Cancel,
                    MakeFileFocus::Name | MakeFileFocus::Create => self.confirm(),
                };
            }
            Key::Tab => {
                self.focus = self.focus.next();
                return MakeFileOutcome::Stay;
            }
            Key::Left => {
                match self.focus {
                    MakeFileFocus::Name => {
                        self.field.handle(Key::Left);
                    }
                    MakeFileFocus::Perms => self.perms.move_left(),
                    MakeFileFocus::Owner | MakeFileFocus::Group => {}
                    MakeFileFocus::Cancel | MakeFileFocus::Create => {
                        self.focus = MakeFileFocus::Cancel
                    }
                }
                return MakeFileOutcome::Stay;
            }
            Key::Right => {
                match self.focus {
                    MakeFileFocus::Name => {
                        self.field.handle(Key::Right);
                    }
                    MakeFileFocus::Perms => self.perms.move_right(),
                    MakeFileFocus::Owner | MakeFileFocus::Group => {}
                    MakeFileFocus::Cancel | MakeFileFocus::Create => {
                        self.focus = MakeFileFocus::Create
                    }
                }
                return MakeFileOutcome::Stay;
            }
            // Space toggles the focused permission bit, or opens the owner /
            // group chooser; on the name field it is just a typed character.
            Key::Char(' ') if self.focus == MakeFileFocus::Perms => {
                self.perms.toggle();
                return MakeFileOutcome::Stay;
            }
            Key::Char(' ') if self.focus == MakeFileFocus::Owner => {
                self.owner_group.choose_owner();
                return MakeFileOutcome::Stay;
            }
            Key::Char(' ') if self.focus == MakeFileFocus::Group => {
                self.owner_group.choose_group();
                return MakeFileOutcome::Stay;
            }
            _ => {}
        }
        // Remaining keys (typing, caret moves) go to the name field when focused.
        if self.focus == MakeFileFocus::Name && self.field.handle(key) {
            self.error = None;
        }
        MakeFileOutcome::Stay
    }

    fn confirm(&mut self) -> MakeFileOutcome {
        let name = self.name();
        if let Some(problem) = file_name::validation_error(&name, &self.parent_dir) {
            self.error = Some(problem);
            self.focus = MakeFileFocus::Name;
            return MakeFileOutcome::Stay;
        }
        MakeFileOutcome::Confirm {
            path: paths::join(&self.parent_dir, &name),
            perm: self.perms.perm,
            owner: self.owner_group.changed_owner(),
            group: self.owner_group.changed_group(),
        }
    }
}
