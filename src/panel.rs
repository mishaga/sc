//! State for one of the two file panels: its directory, the entries it shows,
//! the cursor position, the vertical scroll offset, and the set of marked
//! (multi-selected) entries.

use std::collections::HashSet;
use std::fs;

use crate::archive_reader::{ArchiveReader, OpenFailure};
use crate::file_item::FileItem;
use crate::utils::{fs_util, paths};

pub struct Panel {
    pub path: String,
    pub items: Vec<FileItem>,
    pub selected_index: usize,
    pub scroll_offset: usize,

    /// When `Some`, the panel is browsing inside this archive rather than the
    /// real filesystem; `inner_path` is the location within it ("" = its root),
    /// while `path` keeps pointing at the directory that contains the archive.
    pub archive: Option<ArchiveReader>,
    pub inner_path: String,

    /// Names of the marked entries (Space / Insert) in the current location.
    /// F5 / F6 / F8 act on this set instead of the cursor when it is not empty.
    /// Only meaningful for the location currently shown: navigating anywhere
    /// clears it, and a reload drops names that no longer exist.
    pub marked: HashSet<String>,
}

impl Panel {
    pub fn new(path: &str) -> Panel {
        let mut panel = Panel {
            path: path.to_string(),
            items: Vec::new(),
            selected_index: 0,
            scroll_offset: 0,
            archive: None,
            inner_path: String::new(),
            marked: HashSet::new(),
        };
        panel.reload();
        panel
    }

    pub fn selected_item(&self) -> Option<&FileItem> {
        self.items.get(self.selected_index)
    }

    /// Full path of the selected entry (`None` if the panel is empty).
    pub fn selected_path(&self) -> Option<String> {
        let item = self.selected_item()?;
        if item.name == ".." {
            return Some(paths::deleting_last_component(&self.path));
        }
        Some(paths::join(&self.path, &item.name))
    }

    /// Path shown to the user: a real filesystem path, or the archive's own path
    /// extended with the current location inside it.
    pub fn display_path(&self) -> String {
        match &self.archive {
            None => self.path.clone(),
            Some(archive) => {
                if self.inner_path.is_empty() {
                    archive.path.clone()
                } else {
                    format!("{}/{}", archive.path, self.inner_path)
                }
            }
        }
    }

    pub fn reload(&mut self) {
        self.items = match &self.archive {
            Some(archive) => archive.list(&self.inner_path),
            None => FileItem::list(&self.path),
        };
        if self.selected_index >= self.items.len() {
            self.selected_index = self.items.len().saturating_sub(1);
        }
        // Drop marks whose entry no longer exists (deleted, moved away —
        // possibly by an external command).
        let items = &self.items;
        self.marked
            .retain(|name| items.iter().any(|item| &item.name == name));
    }

    /// Reload and put the cursor on the entry called `name` if it exists.
    pub fn reload_selecting(&mut self, name: &str) {
        self.reload();
        self.select_entry(Some(name));
    }

    // MARK: - Navigation

    pub fn move_up(&mut self) {
        if self.selected_index > 0 {
            self.selected_index -= 1;
        }
    }

    pub fn move_down(&mut self) {
        if self.selected_index + 1 < self.items.len() {
            self.selected_index += 1;
        }
    }

    pub fn move_to_top(&mut self) {
        self.selected_index = 0;
    }

    pub fn move_to_bottom(&mut self) {
        self.selected_index = self.items.len().saturating_sub(1);
    }

    pub fn page_up(&mut self, n: usize) {
        self.selected_index = self.selected_index.saturating_sub(n);
    }

    pub fn page_down(&mut self, n: usize) {
        self.selected_index = (self.selected_index + n).min(self.items.len().saturating_sub(1));
    }

    /// Toggle the mark on the entry under the cursor (".." is never markable)
    /// and step down one row, so repeated presses sweep a range — the classic
    /// commander gesture. Space, Insert and Shift+↓ all do this.
    pub fn toggle_mark(&mut self) {
        self.toggle_mark_in_place();
        self.move_down();
    }

    /// Shift+↑'s variant: toggle the mark, then step up, so a range can be
    /// swept upwards too.
    pub fn toggle_mark_up(&mut self) {
        self.toggle_mark_in_place();
        self.move_up();
    }

    fn toggle_mark_in_place(&mut self) {
        let Some(item) = self.selected_item() else {
            return;
        };
        if item.name != ".." {
            let name = item.name.clone();
            if !self.marked.remove(&name) {
                self.marked.insert(name);
            }
        }
    }

    /// `*`'s gesture: invert every mark, so the marked entries become unmarked
    /// and everything else becomes marked — with nothing marked it selects the
    /// whole listing. ".." is never markable, here as everywhere else.
    pub fn invert_marks(&mut self) {
        self.marked = self
            .items
            .iter()
            .filter(|item| item.name != ".." && !self.marked.contains(&item.name))
            .map(|item| item.name.clone())
            .collect();
    }

    /// Move the cursor to the first entry whose name starts with `query`
    /// (case-insensitive), used by the incremental search bar. Returns true if a
    /// match was found; on no match the cursor is left where it was.
    pub fn jump_to_match(&mut self, query: &str) -> bool {
        if query.is_empty() {
            return false;
        }
        let q = query.to_lowercase();
        match self
            .items
            .iter()
            .position(|item| item.name.to_lowercase().starts_with(&q))
        {
            Some(index) => {
                self.selected_index = index;
                true
            }
            None => false,
        }
    }

    /// Enter the selected entry. On the real filesystem this steps into a
    /// directory, steps up via "..", or opens an archive as if it were a folder.
    /// Inside an archive it walks the archive's virtual tree, stepping back out
    /// to the real filesystem when ".." is used at the archive's root.
    ///
    /// Returns a message for the status bar when an entry that names an archive
    /// could not be opened — an unreadable file, or a format this system has no
    /// tool for — so that keypress does not just look ignored.
    pub fn enter(&mut self) -> Option<String> {
        let item = self.selected_item()?;
        let name = item.name.clone();
        let is_dir = item.is_dir;
        if self.archive.is_none() {
            self.enter_real(&name)
        } else {
            self.enter_archive(&name, is_dir);
            None
        }
    }

    /// Step up one level regardless of the current selection: to the parent
    /// directory on the real filesystem, up the archive's tree, or out of the
    /// archive entirely when at its root. The cursor lands on the directory
    /// (or archive) just left.
    pub fn go_up(&mut self) {
        if self.archive.is_none() {
            let leaving = paths::last_component(&self.path);
            let parent = paths::deleting_last_component(&self.path);
            self.navigate(&parent, Some(&leaving));
        } else if self.inner_path.is_empty() {
            self.exit_archive();
        } else {
            let leaving = paths::last_component(&self.inner_path);
            self.inner_path = paths::deleting_last_component(&self.inner_path);
            self.scroll_offset = 0;
            self.marked.clear();
            self.reload();
            self.select_entry(Some(&leaving));
        }
    }

    fn enter_real(&mut self, name: &str) -> Option<String> {
        if name == ".." {
            self.go_up();
            return None;
        }

        let target = paths::join(&self.path, name);
        let standardized = paths::standardizing(&target);
        let resolved = if standardized.is_empty() {
            "/".to_string()
        } else {
            standardized
        };

        // `is_directory` follows symlinks, so a link to a directory works too.
        if fs_util::is_directory(&resolved) {
            self.navigate(&resolved, None);
            return None;
        }

        match ArchiveReader::open(&resolved) {
            Ok(reader) => {
                // Treat the archive as a directory and drop into it at its root.
                // `path` stays on the containing directory so we can step back
                // out later.
                self.archive = Some(reader);
                self.inner_path = String::new();
                self.scroll_offset = 0;
                self.marked.clear();
                self.reload();
                self.selected_index = 0;
                None
            }
            // Enter on an ordinary file is not an "open the archive" gesture, so
            // it stays silent; the other two cases are worth telling the user.
            Err(OpenFailure::NotArchive) => None,
            Err(OpenFailure::NoTool(program)) => {
                Some(format!("Cannot open {name}: {program} is not installed"))
            }
            Err(OpenFailure::Unreadable) => Some(format!("Cannot read {name}")),
        }
    }

    fn navigate(&mut self, dir: &str, select: Option<&str>) {
        self.path = if dir.is_empty() {
            "/".to_string()
        } else {
            dir.to_string()
        };
        self.scroll_offset = 0;
        self.marked.clear();
        self.reload();
        self.select_entry(select);
    }

    /// Jump to an arbitrary real-filesystem directory (the command prompt's
    /// `cd`), stepping out of an archive first if the panel was inside one.
    pub fn change_directory(&mut self, dir: &str) {
        self.archive = None;
        self.inner_path = String::new();
        self.navigate(dir, None);
    }

    fn enter_archive(&mut self, name: &str, is_dir: bool) {
        if name == ".." {
            self.go_up();
        } else if is_dir {
            self.inner_path = self.child_inner(name);
            self.scroll_offset = 0;
            self.marked.clear();
            self.reload();
            self.selected_index = 0;
        }
        // Files inside the archive are opened with F3, not Enter.
    }

    fn exit_archive(&mut self) {
        let Some(reader) = &self.archive else {
            return;
        };
        let archive_name = paths::last_component(&reader.path);
        self.archive = None;
        self.inner_path = String::new();
        self.scroll_offset = 0;
        self.marked.clear();
        self.reload();
        self.select_entry(Some(&archive_name)); // land back on the archive we came out of
    }

    /// Move the cursor onto the entry called `name`, or to the top if there is
    /// none (or `name` is `None`).
    fn select_entry(&mut self, name: Option<&str>) {
        self.selected_index = name
            .and_then(|n| self.items.iter().position(|item| item.name == n))
            .unwrap_or(0);
    }

    /// Inner path of a child of the current archive directory.
    pub fn child_inner(&self, name: &str) -> String {
        if self.inner_path.is_empty() {
            name.to_string()
        } else {
            format!("{}/{name}", self.inner_path)
        }
    }

    // MARK: - Viewing

    /// Bytes of the selected entry when it is a viewable file, or `None` for
    /// directories, "..", symlinks-to-directories and unreadable entries.
    pub fn selected_file_data(&self) -> Option<Vec<u8>> {
        let item = self.selected_item()?;
        if item.name == ".." || item.is_dir {
            return None;
        }
        if let Some(archive) = &self.archive {
            return archive.read(&self.child_inner(&item.name));
        }
        let path = self.selected_path()?;
        if fs_util::is_directory(&path) || !fs_util::exists(&path) {
            return None;
        }
        fs::read(&path).ok()
    }

    /// Real filesystem path of the selected entry when it is a viewable file on
    /// disk (so it can be read lazily), or `None` for archive entries,
    /// directories, "..", and symlinks pointing at directories.
    pub fn selected_real_file_path(&self) -> Option<String> {
        if self.archive.is_some() {
            return None;
        }
        let item = self.selected_item()?;
        if item.name == ".." || item.is_dir {
            return None;
        }
        let path = self.selected_path()?;
        if !fs_util::exists(&path) || fs_util::is_directory(&path) {
            return None;
        }
        Some(path)
    }

    /// Path shown in the viewer header for the selected entry.
    pub fn selected_display_path(&self) -> String {
        let Some(item) = self.selected_item() else {
            return self.display_path();
        };
        if let Some(archive) = &self.archive {
            return format!("{}/{}", archive.path, self.child_inner(&item.name));
        }
        self.selected_path().unwrap_or_else(|| self.display_path())
    }
}
