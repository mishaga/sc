//! The two help modals — one for the file browser (F1) and one for the file
//! viewer (F1 while viewing). Each lists its hotkeys with a short description
//! and has a single `[ OK ]` button; only the key list differs.

use crate::terminal::Key;

pub enum HelpOutcome {
    Stay,
    Close,
}

/// (key, description) rows shown in the browser's help body.
pub const MAIN_ENTRIES: &[(&str, &str)] = &[
    ("Tab", "Switch panel"),
    ("↑ / ↓", "Move cursor"),
    ("PgUp / PgDn", "Move by a page"),
    ("Home / End", "Jump to top / bottom"),
    ("Enter", "Open directory or archive"),
    ("Backspace", "Go up one directory"),
    ("Space / Insert", "Select entries for F5 / F6 / F8"),
    ("Shift+↑ / Shift+↓", "Select and move up / down"),
    ("*", "Invert selection (select all when none)"),
    ("a … z, any text", "Start typing a shell command to run"),
    ("Ctrl+S", "Search (jump to entry by name)"),
    ("Ctrl+R", "Refresh / reload both panels"),
    ("Ctrl+C", "Open an empty command prompt"),
    ("Ctrl+H", "Toggle human-readable file sizes"),
    (
        "Ctrl+1 … Ctrl+6",
        "Toggle Perm/Owner/Group/Size/Created/Modified columns",
    ),
    ("Ctrl+T", "Touch (create file)"),
    ("F1", "Show this help"),
    ("F2", "File info / rename / permissions / owner"),
    ("F3", "View file"),
    ("F4", "Edit file in a console editor"),
    ("F5", "Copy / unarchive to the other panel"),
    ("F6", "Move / rename to the other panel"),
    ("F7", "Create directory"),
    ("F8", "Delete"),
    ("F10", "Quit"),
];

/// (key, description) rows shown in the file viewer's help body.
pub const VIEWER_ENTRIES: &[(&str, &str)] = &[
    ("↑ / ↓", "Scroll one line"),
    ("PgUp / PgDn", "Scroll by a screenful"),
    ("Home / End", "Jump to start / end of file"),
    (
        "← / →",
        "Scroll sideways through long lines (when not wrapped)",
    ),
    ("W", "Toggle line wrapping"),
    ("F7", "Search (jump to next / previous match)"),
    ("F1", "Show this help"),
    ("F10 / Esc", "Close the viewer"),
];

/// Help modal for the file browser (F1).
pub struct MainHelpDialog;

impl MainHelpDialog {
    pub fn entries(&self) -> &'static [(&'static str, &'static str)] {
        MAIN_ENTRIES
    }

    pub fn handle(&self, key: Key) -> HelpOutcome {
        handle_help(key)
    }
}

/// Help modal for the file viewer (F1 while viewing).
pub struct ViewerHelpDialog;

impl ViewerHelpDialog {
    pub fn entries(&self) -> &'static [(&'static str, &'static str)] {
        VIEWER_ENTRIES
    }

    pub fn handle(&self, key: Key) -> HelpOutcome {
        handle_help(key)
    }
}

fn handle_help(key: Key) -> HelpOutcome {
    match key {
        Key::Enter | Key::Escape | Key::Function(1) => HelpOutcome::Close,
        _ => HelpOutcome::Stay,
    }
}
