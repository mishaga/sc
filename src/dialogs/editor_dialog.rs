//! Modal shown by F4: pick a console editor to open the selected file in.
//! ↑ / ↓ move through the list; `[ Cancel ]` (also Esc) closes without acting
//! and `[ Edit ]` (also Enter) launches the chosen editor. The list is static —
//! whether a given editor is actually installed is checked by `App` when it is
//! chosen, and a missing one is reported as an error notice. Rendering lives in
//! `app`; this type owns the state and keyboard behaviour.

use crate::terminal::Key;

/// A console editor: the label shown in the list, the command to launch, and any
/// fixed arguments it needs (e.g. `emacs -nw` to stay in the terminal).
pub struct Editor {
    pub label: &'static str,
    pub command: &'static str,
    pub args: &'static [&'static str],
}

/// Common console editors, most widely used first. Add more here as needed —
/// nothing else has to change.
pub const EDITORS: &[Editor] = &[
    Editor {
        label: "vim",
        command: "vim",
        args: &[],
    },
    Editor {
        label: "nano",
        command: "nano",
        args: &[],
    },
    Editor {
        label: "neovim (nvim)",
        command: "nvim",
        args: &[],
    },
    Editor {
        label: "micro",
        command: "micro",
        args: &[],
    },
    Editor {
        label: "emacs",
        command: "emacs",
        args: &["-nw"],
    },
    Editor {
        label: "helix (hx)",
        command: "hx",
        args: &[],
    },
    Editor {
        label: "mcedit",
        command: "mcedit",
        args: &[],
    },
    Editor {
        label: "vi",
        command: "vi",
        args: &[],
    },
    Editor {
        label: "joe",
        command: "joe",
        args: &[],
    },
    Editor {
        label: "kakoune (kak)",
        command: "kak",
        args: &[],
    },
];

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum EditorFocus {
    List,
    Cancel,
    Edit,
}

impl EditorFocus {
    fn next(self) -> EditorFocus {
        match self {
            EditorFocus::List => EditorFocus::Cancel,
            EditorFocus::Cancel => EditorFocus::Edit,
            EditorFocus::Edit => EditorFocus::List,
        }
    }
}

pub enum EditorOutcome {
    Stay,
    Cancel,
    /// Index into `EDITORS`.
    Confirm(usize),
}

pub struct EditorDialog {
    pub file_name: String,
    pub index: usize,
    pub focus: EditorFocus,
}

impl EditorDialog {
    pub fn new(file_name: &str) -> EditorDialog {
        EditorDialog {
            file_name: file_name.to_string(),
            index: 0,
            focus: EditorFocus::List,
        }
    }

    pub fn handle(&mut self, key: Key) -> EditorOutcome {
        match key {
            Key::Escape => EditorOutcome::Cancel,
            Key::Enter => {
                if self.focus == EditorFocus::Cancel {
                    EditorOutcome::Cancel
                } else {
                    EditorOutcome::Confirm(self.index)
                }
            }
            Key::Tab => {
                self.focus = self.focus.next();
                EditorOutcome::Stay
            }
            // ↑ / ↓ always move the editor selection, whatever has focus.
            Key::Up => {
                if self.index > 0 {
                    self.index -= 1;
                }
                EditorOutcome::Stay
            }
            Key::Down => {
                if self.index + 1 < EDITORS.len() {
                    self.index += 1;
                }
                EditorOutcome::Stay
            }
            Key::Left if self.focus != EditorFocus::List => {
                self.focus = EditorFocus::Cancel;
                EditorOutcome::Stay
            }
            Key::Right if self.focus != EditorFocus::List => {
                self.focus = EditorFocus::Edit;
                EditorOutcome::Stay
            }
            _ => EditorOutcome::Stay,
        }
    }
}
