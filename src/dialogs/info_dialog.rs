//! Modal shown by F2: displays an entry's metadata and lets the user rename it
//! and edit its permission bits and owner / group. The name is an editable text
//! field; the permissions are a focusable `rwxrwxrwx` strip
//! (`PermissionsEditor`) where Space or Enter toggles the bit under the caret,
//! and the owner / group fields open a chooser on Space or Enter
//! (`OwnerGroupSelector`). Rendering lives in `app`; this type owns the state
//! and the keyboard behaviour.

use std::time::SystemTime;

use super::list_picker::ListPicker;
use super::text_field::TextField;
use crate::components::file_name;
use crate::components::owner_group_selector::OwnerGroupSelector;
use crate::components::permissions_editor::PermissionsEditor;
use crate::terminal::Key;
use crate::utils::paths;

/// Which control currently has focus.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum InfoFocus {
    Name,
    Owner,
    Group,
    Perms,
    Cancel,
    Save,
}

impl InfoFocus {
    fn next(self) -> InfoFocus {
        match self {
            InfoFocus::Name => InfoFocus::Owner,
            InfoFocus::Owner => InfoFocus::Group,
            InfoFocus::Group => InfoFocus::Perms,
            InfoFocus::Perms => InfoFocus::Cancel,
            InfoFocus::Cancel => InfoFocus::Save,
            InfoFocus::Save => InfoFocus::Name,
        }
    }
}

/// Result of handling a key.
pub enum InfoOutcome {
    /// Keep the dialog open.
    Stay,
    /// Close, discard changes.
    Cancel,
    /// `owner` / `group` are `Some` only when they were changed.
    Confirm {
        old_path: String,
        new_name: String,
        perm: u32,
        owner: Option<String>,
        group: Option<String>,
    },
}

pub struct InfoDialog {
    pub directory: String,
    pub original_name: String,
    /// Kind of the entry being edited. Carried alongside the rest of its
    /// metadata; the dialog body shows the same fields for either kind, so
    /// nothing branches on it today.
    #[allow(dead_code)]
    pub is_directory: bool,
    pub size: u64,
    /// Creation / last-modification timestamps, `None` when unavailable.
    pub created: Option<SystemTime>,
    pub modified: Option<SystemTime>,

    pub field: TextField,
    pub perms: PermissionsEditor,
    pub owner_group: OwnerGroupSelector,
    pub focus: InfoFocus,
    pub error: Option<String>,
}

impl InfoDialog {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        directory: &str,
        name: &str,
        is_directory: bool,
        size: u64,
        created: Option<SystemTime>,
        modified: Option<SystemTime>,
        perm: u32,
        owner: &str,
        group: &str,
    ) -> InfoDialog {
        InfoDialog {
            directory: directory.to_string(),
            original_name: name.to_string(),
            is_directory,
            size,
            created,
            modified,
            field: TextField::new(name),
            perms: PermissionsEditor::new(perm),
            owner_group: OwnerGroupSelector::new(owner, group),
            focus: InfoFocus::Name,
            error: None,
        }
    }

    pub fn original_path(&self) -> String {
        paths::join(&self.directory, &self.original_name)
    }

    /// `Some` while a user / group chooser is open on top of this dialog.
    pub fn picker_mut(&mut self) -> Option<&mut ListPicker> {
        self.owner_group.picker.as_mut()
    }

    // MARK: - Input

    pub fn handle(&mut self, key: Key) -> InfoOutcome {
        // While a chooser is open, all keys drive it; the info dialog stays put.
        if self.owner_group.handle_picker_key(key) {
            return InfoOutcome::Stay;
        }

        match key {
            Key::Escape => return InfoOutcome::Cancel,
            Key::Enter => {
                // On the perms / owner / group fields, Enter acts like Space
                // (toggle the bit, open the chooser); elsewhere it confirms or
                // cancels.
                return match self.focus {
                    InfoFocus::Perms => {
                        self.perms.toggle();
                        InfoOutcome::Stay
                    }
                    InfoFocus::Owner => {
                        self.owner_group.choose_owner();
                        InfoOutcome::Stay
                    }
                    InfoFocus::Group => {
                        self.owner_group.choose_group();
                        InfoOutcome::Stay
                    }
                    InfoFocus::Cancel => InfoOutcome::Cancel,
                    InfoFocus::Name | InfoFocus::Save => self.confirm(),
                };
            }
            Key::Tab => {
                self.focus = self.focus.next();
                return InfoOutcome::Stay;
            }
            Key::Left => {
                match self.focus {
                    InfoFocus::Name => {
                        self.field.handle(Key::Left);
                    }
                    InfoFocus::Perms => self.perms.move_left(),
                    InfoFocus::Owner | InfoFocus::Group => {}
                    InfoFocus::Cancel | InfoFocus::Save => self.focus = InfoFocus::Cancel,
                }
                return InfoOutcome::Stay;
            }
            Key::Right => {
                match self.focus {
                    InfoFocus::Name => {
                        self.field.handle(Key::Right);
                    }
                    InfoFocus::Perms => self.perms.move_right(),
                    InfoFocus::Owner | InfoFocus::Group => {}
                    InfoFocus::Cancel | InfoFocus::Save => self.focus = InfoFocus::Save,
                }
                return InfoOutcome::Stay;
            }
            // Space toggles the focused permission bit, or opens the owner /
            // group chooser; on the name field it is just a typed character.
            Key::Char(' ') if self.focus == InfoFocus::Perms => {
                self.perms.toggle();
                return InfoOutcome::Stay;
            }
            Key::Char(' ') if self.focus == InfoFocus::Owner => {
                self.owner_group.choose_owner();
                return InfoOutcome::Stay;
            }
            Key::Char(' ') if self.focus == InfoFocus::Group => {
                self.owner_group.choose_group();
                return InfoOutcome::Stay;
            }
            _ => {}
        }
        // Remaining keys (typing, caret moves) go to the name field when focused.
        if self.focus == InfoFocus::Name && self.field.handle(key) {
            self.error = None;
        }
        InfoOutcome::Stay
    }

    fn confirm(&mut self) -> InfoOutcome {
        let new_name = self.field.text();
        // Only validate when the name actually changed: validating the unchanged
        // name would trip the "already exists" check against the entry itself.
        if new_name != self.original_name
            && let Some(problem) = file_name::validation_error(&new_name, &self.directory)
        {
            self.error = Some(problem);
            self.focus = InfoFocus::Name;
            return InfoOutcome::Stay;
        }
        InfoOutcome::Confirm {
            old_path: self.original_path(),
            new_name,
            perm: self.perms.perm,
            owner: self.owner_group.changed_owner(),
            group: self.owner_group.changed_group(),
        }
    }
}
