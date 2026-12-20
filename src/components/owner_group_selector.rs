//! Owner / group chooser shared by the F2 info dialog and the Ctrl+T "new file"
//! dialog. Holds the currently selected owner and group (plus the originals, so
//! a change can be detected) and owns the `ListPicker` sub-modal that lists the
//! system's users / groups. The host dialog routes keys here first while a
//! chooser is open; rendering of the picker lives in `app`.

use crate::dialogs::list_picker::{ListPicker, PickerOutcome};
use crate::terminal::Key;
use crate::utils::system_accounts;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    Owner,
    Group,
}

pub struct OwnerGroupSelector {
    pub original_owner: String,
    pub original_group: String,
    pub owner: String,
    pub group: String,

    /// `Some` while a user / group chooser is open on top of the host dialog.
    pub picker: Option<ListPicker>,
    picker_field: Option<Field>,
}

impl OwnerGroupSelector {
    pub fn new(owner: &str, group: &str) -> OwnerGroupSelector {
        OwnerGroupSelector {
            original_owner: owner.to_string(),
            original_group: group.to_string(),
            owner: owner.to_string(),
            group: group.to_string(),
            picker: None,
            picker_field: None,
        }
    }

    /// New owner, or `None` when it was left unchanged — matching the `Confirm`
    /// payload the host dialogs hand back to `App`.
    pub fn changed_owner(&self) -> Option<String> {
        if self.owner == self.original_owner {
            None
        } else {
            Some(self.owner.clone())
        }
    }

    /// New group, or `None` when it was left unchanged.
    pub fn changed_group(&self) -> Option<String> {
        if self.group == self.original_group {
            None
        } else {
            Some(self.group.clone())
        }
    }

    /// Open the chooser listing every user, highlighting the current owner.
    pub fn choose_owner(&mut self) {
        self.open_picker(Field::Owner);
    }

    /// Open the chooser listing every group, highlighting the current group.
    pub fn choose_group(&mut self) {
        self.open_picker(Field::Group);
    }

    /// A no-op if the system lists nothing.
    fn open_picker(&mut self, field: Field) {
        let is_owner = field == Field::Owner;
        let items = if is_owner {
            system_accounts::users()
        } else {
            system_accounts::groups()
        };
        if items.is_empty() {
            return;
        }
        let current = if is_owner { &self.owner } else { &self.group };
        self.picker = Some(ListPicker::new(
            if is_owner {
                "Select user"
            } else {
                "Select group"
            },
            items,
            Some(current),
        ));
        self.picker_field = Some(field);
    }

    /// Route a key to the open chooser. Returns true if a chooser was open and
    /// consumed the key, so the host dialog knows to stay put.
    pub fn handle_picker_key(&mut self, key: Key) -> bool {
        let Some(picker) = self.picker.as_mut() else {
            return false;
        };
        match picker.handle(key) {
            PickerOutcome::Stay => {}
            PickerOutcome::Cancel => self.picker = None,
            PickerOutcome::Select(value) => {
                if self.picker_field == Some(Field::Owner) {
                    self.owner = value;
                } else {
                    self.group = value;
                }
                self.picker = None;
            }
        }
        true
    }
}
