//! A scrollable single-choice list shown on top of another dialog (e.g. the
//! user / group choosers in the F2 info dialog). Owns the items, the highlighted
//! index and the scroll offset; rendering lives in `app`.

use crate::terminal::Key;

pub enum PickerOutcome {
    /// Keep the picker open.
    Stay,
    /// Close, choose nothing.
    Cancel,
    /// Close, return the highlighted item.
    Select(String),
}

pub struct ListPicker {
    pub title: String,
    pub items: Vec<String>,
    pub index: usize,
    pub scroll_offset: usize,
    /// Rows currently drawn, kept in sync during rendering so PgUp / PgDn can
    /// move by a screenful.
    pub visible_rows: usize,
}

impl ListPicker {
    pub fn new(title: &str, items: Vec<String>, current: Option<&str>) -> ListPicker {
        let index = current
            .and_then(|c| items.iter().position(|item| item == c))
            .unwrap_or(0);
        ListPicker {
            title: title.to_string(),
            items,
            index,
            scroll_offset: 0,
            visible_rows: 1,
        }
    }

    pub fn handle(&mut self, key: Key) -> PickerOutcome {
        match key {
            Key::Escape => return PickerOutcome::Cancel,
            Key::Enter => {
                return match self.items.get(self.index) {
                    Some(item) => PickerOutcome::Select(item.clone()),
                    None => PickerOutcome::Cancel,
                };
            }
            Key::Up => {
                if self.index > 0 {
                    self.index -= 1;
                }
            }
            Key::Down => {
                if self.index + 1 < self.items.len() {
                    self.index += 1;
                }
            }
            Key::PageUp => self.index = self.index.saturating_sub(self.visible_rows),
            Key::PageDown => {
                self.index =
                    (self.index + self.visible_rows).min(self.items.len().saturating_sub(1));
            }
            Key::Home => self.index = 0,
            Key::End => self.index = self.items.len().saturating_sub(1),
            _ => {}
        }
        PickerOutcome::Stay
    }
}
