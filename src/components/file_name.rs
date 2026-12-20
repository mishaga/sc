//! Validation shared by dialogs that ask for a new file/directory name.

use crate::utils::{fs_util, paths};

/// Returns a human-readable problem with using `name` as a new entry inside
/// `directory`, or `None` if it is acceptable.
pub fn validation_error(name: &str, directory: &str) -> Option<String> {
    if name.is_empty() {
        return Some("Name cannot be empty".to_string());
    }
    if name == "." || name == ".." {
        return Some("Invalid name".to_string());
    }
    if name.contains('/') {
        return Some("Name cannot contain '/'".to_string());
    }
    if name.chars().any(|c| (c as u32) < 0x20 || c as u32 == 0x7F) {
        return Some("Name has invalid characters".to_string());
    }
    let path = paths::join(directory, name);
    if fs_util::exists(&path) {
        return Some("Target already exists".to_string());
    }
    None
}
