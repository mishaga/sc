//! Editable POSIX permission bits: owns the mode value and a caret over the nine
//! `rwxrwxrwx` cells. Space / Enter toggles the bit under the caret; ← / → move
//! the caret. Only the low nine bits are editable, so any setuid / setgid /
//! sticky bits the entry carries are preserved. Shared by the F2 info dialog and
//! the Ctrl+T "new file" dialog; the host dialog owns focus and the surrounding
//! layout, but the styled strip itself is produced here.

use crate::utils::style;

/// Permission flags for the nine editable bits, in display order.
const BITS: [u32; 9] = [
    0o400, 0o200, 0o100, 0o040, 0o020, 0o010, 0o004, 0o002, 0o001,
];
const LETTERS: [char; 9] = ['r', 'w', 'x', 'r', 'w', 'x', 'r', 'w', 'x'];

pub struct PermissionsEditor {
    /// Full permission value; only the low nine bits are editable here.
    pub perm: u32,
    pub caret: usize,
}

impl PermissionsEditor {
    pub fn new(perm: u32) -> PermissionsEditor {
        PermissionsEditor { perm, caret: 0 }
    }

    /// Octal mode including any special bits, e.g. `0755`.
    pub fn octal(&self) -> String {
        format!("{:04o}", self.perm)
    }

    pub fn move_left(&mut self) {
        if self.caret > 0 {
            self.caret -= 1;
        }
    }

    pub fn move_right(&mut self) {
        if self.caret < 8 {
            self.caret += 1;
        }
    }

    /// Toggle the bit under the caret (bound to Space / Enter by the host).
    pub fn toggle(&mut self) {
        self.perm ^= BITS[self.caret];
    }

    /// The nine-character `rwxrwxrwx` strip, underlined, with a reversed caret
    /// cell when the field has focus. Contains styling escapes, so the caller
    /// must account for it as exactly nine visible columns.
    pub fn render(&self, focused: bool) -> String {
        let mut out = String::new();
        for i in 0..9 {
            let ch = if self.perm & BITS[i] != 0 {
                LETTERS[i]
            } else {
                '-'
            };
            if focused && i == self.caret {
                out.push_str(style::REVERSE);
            } else {
                out.push_str(style::UNDERLINE);
            }
            out.push(ch);
            out.push_str(style::RESET);
        }
        out
    }
}
