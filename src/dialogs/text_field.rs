//! A single-line editable text field: owns its content and caret, processes
//! editing keys, and renders itself as a fixed-width strip. Shared by dialogs.

use crate::terminal::Key;
use crate::utils::style;

pub struct TextField {
    characters: Vec<char>,
    caret: usize,
}

impl TextField {
    pub fn new(initial: &str) -> TextField {
        let characters: Vec<char> = initial.chars().collect();
        let caret = characters.len();
        TextField { characters, caret }
    }

    pub fn text(&self) -> String {
        self.characters.iter().collect()
    }

    pub fn is_empty(&self) -> bool {
        self.characters.is_empty()
    }

    /// Process an editing key, returning true if it was consumed. The caller
    /// decides which keys to offer (e.g. it may reserve ←/→ for its own button
    /// navigation and only delegate them while the field has focus).
    pub fn handle(&mut self, key: Key) -> bool {
        match key {
            Key::Char(ch) => {
                self.characters.insert(self.caret, ch);
                self.caret += 1;
            }
            // Ctrl-H erases like readline does — and keeps Backspace working on
            // terminals that send 0x08 (decoded as Ctrl-H) instead of DEL.
            Key::Backspace | Key::Ctrl('h') => {
                if self.caret == 0 {
                    return false;
                }
                self.characters.remove(self.caret - 1);
                self.caret -= 1;
            }
            Key::Left => {
                if self.caret == 0 {
                    return false;
                }
                self.caret -= 1;
            }
            Key::Right => {
                if self.caret >= self.characters.len() {
                    return false;
                }
                self.caret += 1;
            }
            Key::Home => self.caret = 0,
            Key::End => self.caret = self.characters.len(),
            _ => return false,
        }
        true
    }

    /// Render exactly `width` columns: an underlined strip with a reversed caret
    /// cell when focused, scrolled horizontally so the caret stays visible.
    ///
    /// Width is counted in characters, like the rest of the UI; wide glyphs such
    /// as CJK occupy a single cell here, so they may not align perfectly.
    pub fn render(&self, width: usize, focused: bool) -> String {
        if width == 0 {
            return String::new();
        }
        let start = if self.caret >= width {
            self.caret - width + 1
        } else {
            0
        };
        let mut out = String::new();
        for p in start..(start + width) {
            let ch = self.characters.get(p).copied().unwrap_or(' ');
            if focused && p == self.caret {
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
