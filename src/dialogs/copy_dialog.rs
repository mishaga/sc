//! Modal that asks for the target name before a copy or a move — or, when
//! several entries are marked, confirms the whole set at once. A single entry
//! gets an editable name; a marked set has no name field, every entry keeps
//! its own name. Rendering lives in `app`; this type owns the state and the
//! keyboard behaviour.

use super::text_field::TextField;
use crate::components::file_name;
use crate::terminal::Key;
use crate::utils::{fs_util, paths};

/// What the dialog is confirming. Only the wording (title / confirm button)
/// differs between the three; `App` decides the actual work from the mode.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CopyMode {
    /// Real files/directories copied to the other panel.
    Copy,
    /// Real files/directories moved to the other panel.
    Move,
    /// Archive entries unarchived onto the real filesystem.
    Extract,
}

impl CopyMode {
    /// Action word used for the title and the confirm button.
    pub fn verb(self) -> &'static str {
        match self {
            CopyMode::Copy => "Copy",
            CopyMode::Move => "Move",
            CopyMode::Extract => "Extract",
        }
    }
}

/// One entry the operation applies to.
pub struct CopyItem {
    pub name: String,
    /// Full path on disk — or the path inside the archive when extracting.
    pub source: String,
    pub is_dir: bool,
}

/// One confirmed piece of work: `source` lands at `dest`.
pub struct CopyRequest {
    pub source: String,
    pub dest: String,
    pub is_dir: bool,
}

/// Which control currently has focus.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CopyFocus {
    Field,
    Cancel,
    Copy,
}

impl CopyFocus {
    fn next(self) -> CopyFocus {
        match self {
            CopyFocus::Field => CopyFocus::Cancel,
            CopyFocus::Cancel => CopyFocus::Copy,
            CopyFocus::Copy => CopyFocus::Field,
        }
    }
}

/// Result of handling a key.
pub enum CopyOutcome {
    /// Keep the dialog open.
    Stay,
    /// Close, copy nothing.
    Cancel,
    Confirm(Vec<CopyRequest>),
}

pub struct CopyDialog {
    pub items: Vec<CopyItem>,
    pub dest_dir: String,
    pub mode: CopyMode,

    /// Editable target name — only used (and shown) for a single entry.
    pub field: TextField,
    pub focus: CopyFocus,
    pub error: Option<String>,
}

impl CopyDialog {
    pub fn new(items: Vec<CopyItem>, dest_dir: &str, mode: CopyMode) -> CopyDialog {
        let field = TextField::new(items.first().map(|i| i.name.as_str()).unwrap_or(""));
        // With a marked set there is no name to edit, so Enter should confirm
        // straight away.
        let focus = if items.len() > 1 {
            CopyFocus::Copy
        } else {
            CopyFocus::Field
        };
        CopyDialog {
            items,
            dest_dir: dest_dir.to_string(),
            mode,
            field,
            focus,
            error: None,
        }
    }

    /// Action word used for the title and the confirm button.
    pub fn verb(&self) -> &'static str {
        self.mode.verb()
    }

    /// Several marked entries rather than the one under the cursor.
    pub fn is_multi(&self) -> bool {
        self.items.len() > 1
    }

    // MARK: - Input

    pub fn handle(&mut self, key: Key) -> CopyOutcome {
        match key {
            Key::Escape => return CopyOutcome::Cancel,
            Key::Enter => {
                return if self.focus == CopyFocus::Cancel {
                    CopyOutcome::Cancel
                } else {
                    self.confirm()
                };
            }
            Key::Tab => {
                // A marked set has no field to visit.
                self.focus = if self.is_multi() {
                    match self.focus {
                        CopyFocus::Cancel => CopyFocus::Copy,
                        _ => CopyFocus::Cancel,
                    }
                } else {
                    self.focus.next()
                };
                return CopyOutcome::Stay;
            }
            // ←/→ switch buttons, but only when the field doesn't own them.
            Key::Left if self.focus != CopyFocus::Field => {
                self.focus = CopyFocus::Cancel;
                return CopyOutcome::Stay;
            }
            Key::Right if self.focus != CopyFocus::Field => {
                self.focus = CopyFocus::Copy;
                return CopyOutcome::Stay;
            }
            _ => {}
        }
        // Remaining keys (typing, caret moves) go to the field when it's focused.
        // Any illegal character is caught by validation on confirm.
        if self.focus == CopyFocus::Field && self.field.handle(key) {
            self.error = None;
        }
        CopyOutcome::Stay
    }

    fn confirm(&mut self) -> CopyOutcome {
        if self.is_multi() {
            // Entries keep their own names; refuse if any would land on
            // something that already exists (nothing is ever overwritten).
            for item in &self.items {
                if fs_util::exists(&paths::join(&self.dest_dir, &item.name)) {
                    self.error = Some(format!("\"{}\" already exists", item.name));
                    return CopyOutcome::Stay;
                }
            }
            let requests = self
                .items
                .iter()
                .map(|item| CopyRequest {
                    source: item.source.clone(),
                    dest: paths::join(&self.dest_dir, &item.name),
                    is_dir: item.is_dir,
                })
                .collect();
            return CopyOutcome::Confirm(requests);
        }
        let name = self.field.text();
        if let Some(problem) = file_name::validation_error(&name, &self.dest_dir) {
            self.error = Some(problem);
            self.focus = CopyFocus::Field;
            return CopyOutcome::Stay;
        }
        let item = &self.items[0];
        CopyOutcome::Confirm(vec![CopyRequest {
            source: item.source.clone(),
            dest: paths::join(&self.dest_dir, &name),
            is_dir: item.is_dir,
        }])
    }
}
