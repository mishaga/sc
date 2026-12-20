//! Inline prompt that asks for a shell command to run in the active panel's
//! directory. Rendered like the search bar — a bare input on the active panel's
//! bottom border, no buttons: type the command, Enter runs it interactively (the
//! terminal is handed to the command so it can read input and draw freely), Esc
//! cancels. Opened by typing in the browser, so it starts pre-filled with the
//! character that opened it. Uses the shared `TextField`; rendering lives in
//! `app`.

use super::text_field::TextField;
use crate::terminal::Key;

pub enum CommandOutcome {
    Stay,
    Cancel,
    Confirm(String),
}

pub struct CommandDialog {
    pub field: TextField,
}

impl CommandDialog {
    pub fn new(initial: &str) -> CommandDialog {
        CommandDialog {
            field: TextField::new(initial),
        }
    }

    pub fn handle(&mut self, key: Key) -> CommandOutcome {
        match key {
            Key::Escape => CommandOutcome::Cancel,
            Key::Enter => {
                let command = self.field.text().trim().to_string();
                if command.is_empty() {
                    CommandOutcome::Cancel
                } else {
                    CommandOutcome::Confirm(command)
                }
            }
            _ => {
                self.field.handle(key);
                CommandOutcome::Stay
            }
        }
    }
}
