//! Modal shown over the file viewer (F7): a text field plus three buttons —
//! `[ Prev ]` searches backward from the current position, `[ Next ]` searches
//! forward (also Enter), and `[ Close ]` dismisses the dialog (also Esc).
//! Choosing Prev/Next hands the query and direction back to `App`, which runs
//! the search and closes the dialog. Uses the shared `TextField`; rendering
//! lives in `app`.

use super::text_field::TextField;
use crate::terminal::Key;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Prev,
    Next,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SearchFocus {
    Field,
    Prev,
    Next,
    Close,
}

impl SearchFocus {
    fn next(self) -> SearchFocus {
        match self {
            SearchFocus::Field => SearchFocus::Prev,
            SearchFocus::Prev => SearchFocus::Next,
            SearchFocus::Next => SearchFocus::Close,
            SearchFocus::Close => SearchFocus::Field,
        }
    }
}

pub enum SearchOutcome {
    Stay,
    Close,
    Search { direction: Direction, query: String },
}

pub struct ViewerSearchDialog {
    pub field: TextField,
    pub focus: SearchFocus,
}

impl ViewerSearchDialog {
    pub fn new(query: &str) -> ViewerSearchDialog {
        ViewerSearchDialog {
            field: TextField::new(query),
            focus: SearchFocus::Field,
        }
    }

    pub fn handle(&mut self, key: Key) -> SearchOutcome {
        match key {
            Key::Escape => return SearchOutcome::Close,
            Key::Enter => {
                return match self.focus {
                    SearchFocus::Close => SearchOutcome::Close,
                    SearchFocus::Prev => self.search(Direction::Prev),
                    SearchFocus::Field | SearchFocus::Next => self.search(Direction::Next),
                };
            }
            Key::Tab => {
                self.focus = self.focus.next();
                return SearchOutcome::Stay;
            }
            // ←/→ walk the button row; while the field has focus they move the caret.
            Key::Left if self.focus == SearchFocus::Next => {
                self.focus = SearchFocus::Prev;
                return SearchOutcome::Stay;
            }
            Key::Left if self.focus == SearchFocus::Close => {
                self.focus = SearchFocus::Next;
                return SearchOutcome::Stay;
            }
            Key::Right if self.focus == SearchFocus::Prev => {
                self.focus = SearchFocus::Next;
                return SearchOutcome::Stay;
            }
            Key::Right if self.focus == SearchFocus::Next => {
                self.focus = SearchFocus::Close;
                return SearchOutcome::Stay;
            }
            _ => {}
        }
        if self.focus == SearchFocus::Field {
            self.field.handle(key);
        }
        SearchOutcome::Stay
    }

    /// Emit a search for the current query, or stay put when it is empty.
    fn search(&self, direction: Direction) -> SearchOutcome {
        let query = self.field.text();
        if query.is_empty() {
            SearchOutcome::Stay
        } else {
            SearchOutcome::Search { direction, query }
        }
    }
}
