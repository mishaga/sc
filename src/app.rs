//! The application: owns the terminal, the two panels, and the render/input
//! loop.
//!
//! The whole event model is a single-threaded synchronous loop — no async, no
//! threads. Each iteration: consume any pending resize → if a `CopyJob` is in
//! flight, pump one slice of it (keeps the UI responsive and cancellable) →
//! otherwise block on `read_key()` → `handle(key)` → `render()`.
//!
//! Rendering is full-frame every iteration: `render_browser` rewrites every cell
//! (both panels' rows, the status bar), then modal overlays are drawn on top
//! with `move_cursor`. `Terminal::present()` does *not* clear the screen —
//! correctness relies on every cell being repainted each frame. This is why
//! stacking overlays (e.g. the `ListPicker` on top of `InfoDialog`) leaves no
//! artifacts when the top one closes.

use std::fs::{self, OpenOptions, Permissions};
use std::io::BufRead;
use std::os::unix::fs::PermissionsExt;

use crate::components::owner_group_selector::OwnerGroupSelector;
use crate::components::permissions_editor::PermissionsEditor;
use crate::dialogs::command_dialog::{CommandDialog, CommandOutcome};
use crate::dialogs::copy_dialog::{
    CopyDialog, CopyFocus, CopyItem, CopyMode, CopyOutcome, CopyRequest,
};
use crate::dialogs::copy_job::CopyJob;
use crate::dialogs::delete_dialog::{DeleteDialog, DeleteFocus, DeleteOutcome};
use crate::dialogs::editor_dialog::{self, EditorDialog, EditorFocus, EditorOutcome};
use crate::dialogs::help_dialogs::{HelpOutcome, MainHelpDialog, ViewerHelpDialog};
use crate::dialogs::info_dialog::{InfoDialog, InfoFocus, InfoOutcome};
use crate::dialogs::list_picker::ListPicker;
use crate::dialogs::make_file_dialog::{MakeFileDialog, MakeFileFocus, MakeFileOutcome};
use crate::dialogs::mkdir_dialog::{MkdirDialog, MkdirFocus, MkdirOutcome};
use crate::dialogs::text_field::TextField;
use crate::dialogs::viewer_search_dialog::{
    Direction, SearchFocus, SearchOutcome, ViewerSearchDialog,
};
use crate::file_item::FileItem;
use crate::file_viewer::{ByteSource, DataByteSource, FileByteSource, FileViewer};
use crate::panel::Panel;
use crate::terminal::{Key, Terminal, move_cursor};
use crate::utils::{
    byte_size, date_format, executable, fs_util, paths, style, system_accounts, text,
};

/// Severity of a status-bar notice; picks the bar's colour (green / amber / red)
/// so the message reads as a confirmation, a refusal, or a failure.
#[derive(Clone, Copy, PartialEq, Eq)]
enum NoticeKind {
    Success,
    Warning,
    Error,
}

fn notice_colour(kind: NoticeKind) -> &'static str {
    match kind {
        NoticeKind::Success => style::GREEN,
        NoticeKind::Warning => style::AMBER,
        NoticeKind::Error => style::RED,
    }
}

/// Which optional columns a panel row shows, and whether sizes are compacted.
/// Passed to the panel renderer so it needs nothing else from `App`.
#[derive(Clone, Copy)]
struct Columns {
    perms: bool,
    owner: bool,
    group: bool,
    size: bool,
    created: bool,
    modified: bool,
    human_sizes: bool,
}

/// Widths of the variable columns, measured once per panel per frame.
struct RowWidths {
    owner: usize,
    group: usize,
    size: usize,
    created: usize,
    modified: usize,
    inner: usize,
}

/// Commands the prompt runs in place, each creating an entry the cursor should
/// land on.
const CREATE_COMMANDS: [&str; 2] = ["touch", "mkdir"];

pub struct App {
    term: Terminal,
    left: Panel,
    right: Panel,
    active_is_left: bool,
    running: bool,

    /// Number of file rows currently visible in a panel — kept in sync during
    /// rendering so Page Up / Page Down can move by a screenful.
    content_rows: usize,

    /// `Some` while the F3 text viewer is open.
    viewer: Option<FileViewer>,
    /// Number of text lines visible in the viewer, kept in sync during rendering.
    viewer_rows: usize,
    /// Terminal width the viewer was last laid out for, kept in sync during
    /// rendering; it decides where lines wrap and how far → may go.
    viewer_cols: usize,
    /// `Some` while the F1 help dialog is open over the file viewer.
    viewer_help_dialog: Option<ViewerHelpDialog>,
    /// `Some` while the F7 search dialog is open over the file viewer.
    viewer_search_dialog: Option<ViewerSearchDialog>,
    /// Last text searched for in the viewer, pre-filled when the dialog reopens.
    last_viewer_search: String,

    /// `Some` while the F1 help dialog is open.
    main_help_dialog: Option<MainHelpDialog>,
    /// `Some` while the F7 "new directory" dialog is open.
    mkdir_dialog: Option<MkdirDialog>,
    /// `Some` while the F8 delete confirmation is open.
    delete_dialog: Option<DeleteDialog>,
    /// `Some` while the F2 file-info / rename dialog is open.
    info_dialog: Option<InfoDialog>,
    /// `Some` while the Ctrl+T "new file" dialog is open.
    make_file_dialog: Option<MakeFileDialog>,
    /// `Some` while the F4 editor chooser is open.
    editor_dialog: Option<EditorDialog>,
    /// `Some` while the F5 copy / F6 move dialog is asking for a target name.
    copy_dialog: Option<CopyDialog>,
    /// `Some` while a copy (or the copy half of a cross-filesystem move) is in
    /// progress, driven cooperatively by the run loop.
    copy_job: Option<CopyJob>,
    /// Panel that receives the copy, refreshed when the job completes.
    copy_target_is_left: Option<bool>,
    /// Source panel of an in-progress move, refreshed when the job completes so
    /// the moved-away entry disappears (`None` for a plain copy).
    copy_source_is_left: Option<bool>,
    /// `Some` while the "run command" input dialog is open (opened by typing any
    /// printable character in the browser, or empty with Ctrl+C).
    command_dialog: Option<CommandDialog>,
    /// `Some` while the incremental search bar is open on the active panel; the
    /// query types into this field and the cursor jumps to the first match.
    search_field: Option<TextField>,
    /// Whether the current search query matched an entry (tints the bar's label
    /// red when it does not).
    search_matched: bool,

    /// When true, both panels show human-readable file sizes (e.g. `370K`)
    /// instead of the raw byte count; on by default, toggled with Ctrl+H.
    human_sizes: bool,
    /// Which optional columns are shown in both panels, toggled with Ctrl+1
    /// (Permission), Ctrl+2 (Owner), Ctrl+3 (Group), Ctrl+4 (Size), Ctrl+5
    /// (Created) and Ctrl+6 (Modified). The first four are on by default; the
    /// two date columns are off. The Name column is always shown.
    show_perms: bool,
    show_owner: bool,
    show_group: bool,
    show_size: bool,
    show_created: bool,
    show_modified: bool,

    /// Transient one-line message shown in the status bar (cleared on next key),
    /// paired with the severity that tints the bar.
    notice: Option<(String, NoticeKind)>,
}

impl App {
    pub fn new() -> App {
        let cwd = std::env::current_dir()
            .map(|p| fs_util::to_string(&p))
            .unwrap_or_else(|_| "/".to_string());
        App {
            term: Terminal::new(),
            left: Panel::new(&cwd),
            right: Panel::new(&cwd),
            active_is_left: true,
            running: true,
            content_rows: 1,
            viewer: None,
            viewer_rows: 1,
            viewer_cols: 1,
            viewer_help_dialog: None,
            viewer_search_dialog: None,
            last_viewer_search: String::new(),
            main_help_dialog: None,
            mkdir_dialog: None,
            delete_dialog: None,
            info_dialog: None,
            make_file_dialog: None,
            editor_dialog: None,
            copy_dialog: None,
            copy_job: None,
            copy_target_is_left: None,
            copy_source_is_left: None,
            command_dialog: None,
            search_field: None,
            search_matched: true,
            human_sizes: true,
            show_perms: true,
            show_owner: true,
            show_group: true,
            show_size: true,
            show_created: false,
            show_modified: false,
            notice: None,
        }
    }

    fn active(&self) -> &Panel {
        if self.active_is_left {
            &self.left
        } else {
            &self.right
        }
    }

    fn active_mut(&mut self) -> &mut Panel {
        if self.active_is_left {
            &mut self.left
        } else {
            &mut self.right
        }
    }

    fn other(&self) -> &Panel {
        if self.active_is_left {
            &self.right
        } else {
            &self.left
        }
    }

    fn other_mut(&mut self) -> &mut Panel {
        if self.active_is_left {
            &mut self.right
        } else {
            &mut self.left
        }
    }

    fn panel_mut(&mut self, is_left: bool) -> &mut Panel {
        if is_left {
            &mut self.left
        } else {
            &mut self.right
        }
    }

    fn columns(&self) -> Columns {
        Columns {
            perms: self.show_perms,
            owner: self.show_owner,
            group: self.show_group,
            size: self.show_size,
            created: self.show_created,
            modified: self.show_modified,
            human_sizes: self.human_sizes,
        }
    }

    // MARK: - Run loop

    pub fn run(&mut self) {
        self.term.enable_raw_mode();
        self.term.enter_alt_screen();
        self.term.hide_cursor();
        self.term.enable_enhanced_keys();
        self.term.observe_resize();

        self.render();
        while self.running {
            // A resize that landed between reads: just redraw at the new size.
            if self.term.consume_resize() {
                self.render();
                continue;
            }
            if self.copy_job.is_some() {
                self.pump_copy();
            } else {
                let key = self.term.read_key();
                if key != Key::Resize {
                    self.handle(key); // Resize only triggers the redraw below
                }
            }
            if self.running {
                self.render();
            }
        }

        self.term.stop_observing_resize();
        self.term.disable_enhanced_keys();
        self.term.show_cursor();
        self.term.leave_alt_screen();
        self.term.disable_raw_mode();
    }

    // MARK: - Copy

    /// Advance an in-progress copy by one slice, then poll for a cancel key.
    fn pump_copy(&mut self) {
        if let Some(job) = self.copy_job.as_mut() {
            job.pump(4 * 1024 * 1024);
        }
        if let Some(key) = self.term.read_key_if_ready(0)
            && (key == Key::Escape || key == Key::Enter)
            && let Some(job) = self.copy_job.as_mut()
        {
            job.cancel();
        }
        if self
            .copy_job
            .as_ref()
            .map(|j| j.is_finished)
            .unwrap_or(false)
        {
            self.finish_copy();
        }
    }

    fn finish_copy(&mut self) {
        let Some(job) = self.copy_job.take() else {
            return;
        };
        let verb = if job.is_move { "Move" } else { "Copy" };
        if let Some(error) = &job.error {
            self.notice = Some((format!("{verb} failed: {error}"), NoticeKind::Error));
        } else if job.was_cancelled {
            self.notice = Some((format!("{verb} cancelled"), NoticeKind::Warning));
        } else {
            let message = if job.root_count() == 1 {
                let name = job.dest_name();
                if let Some(is_left) = self.copy_target_is_left {
                    self.panel_mut(is_left).reload_selecting(&name);
                }
                if job.is_move {
                    format!("Moved to {name}")
                } else {
                    format!("Copied to {name}")
                }
            } else {
                if let Some(is_left) = self.copy_target_is_left {
                    self.panel_mut(is_left).reload();
                }
                format!(
                    "{} {} items",
                    if job.is_move { "Moved" } else { "Copied" },
                    job.root_count()
                )
            };
            self.notice = Some((message, NoticeKind::Success));
            // The operation consumed the selection it was started from.
            self.active_mut().marked.clear();
        }
        // A move removed the source entry, so refresh the panel it came from
        // (harmless on cancel/failure, where the source is left in place).
        if let Some(is_left) = self.copy_source_is_left {
            self.panel_mut(is_left).reload();
        }
        self.copy_target_is_left = None;
        self.copy_source_is_left = None;
    }

    /// The entries a copy / move / delete applies to: every marked entry in the
    /// active panel, or the one under the cursor when nothing is marked. ".."
    /// never qualifies.
    fn operands(&self) -> Vec<FileItem> {
        let panel = self.active();
        let marked: Vec<FileItem> = panel
            .items
            .iter()
            .filter(|item| item.name != ".." && panel.marked.contains(&item.name))
            .cloned()
            .collect();
        if !marked.is_empty() {
            return marked;
        }
        match panel.selected_item() {
            Some(item) if item.name != ".." => vec![item.clone()],
            _ => Vec::new(),
        }
    }

    /// Open the copy dialog for the marked entries (or the one under the
    /// cursor). Copying into an archive is not allowed (archives are
    /// read-only); copying *from* an archive unarchives the entries onto the
    /// real filesystem instead.
    fn start_copy_dialog(&mut self) {
        if self.other().archive.is_some() {
            self.notice = Some((
                "Cannot copy into an archive".to_string(),
                NoticeKind::Warning,
            ));
            return;
        }
        let operands = self.operands();
        if operands.is_empty() {
            return;
        }
        let dest_dir = self.other().path.clone();
        let panel = self.active();
        let in_archive = panel.archive.is_some();
        let mode = if in_archive {
            CopyMode::Extract
        } else {
            CopyMode::Copy
        };
        let items = operands
            .iter()
            .map(|item| CopyItem {
                name: item.name.clone(),
                source: if in_archive {
                    panel.child_inner(&item.name)
                } else {
                    paths::join(&panel.path, &item.name)
                },
                is_dir: item.is_dir,
            })
            .collect();
        self.copy_dialog = Some(CopyDialog::new(items, &dest_dir, mode));
    }

    /// Open the move dialog for the marked entries (or the one under the
    /// cursor). Both panels must be on the real filesystem: an archive is
    /// read-only, so we can neither move into one nor remove the source from
    /// one.
    fn start_move_dialog(&mut self) {
        if self.active().archive.is_some() {
            self.notice = Some((
                "Cannot move from an archive".to_string(),
                NoticeKind::Warning,
            ));
            return;
        }
        if self.other().archive.is_some() {
            self.notice = Some((
                "Cannot move into an archive".to_string(),
                NoticeKind::Warning,
            ));
            return;
        }
        let operands = self.operands();
        if operands.is_empty() {
            return;
        }
        let dest_dir = self.other().path.clone();
        let dir = &self.active().path;
        let items = operands
            .iter()
            .map(|item| CopyItem {
                name: item.name.clone(),
                source: paths::join(dir, &item.name),
                is_dir: item.is_dir,
            })
            .collect();
        self.copy_dialog = Some(CopyDialog::new(items, &dest_dir, CopyMode::Move));
    }

    fn handle_copy_dialog(&mut self, key: Key) {
        let (outcome, mode) = match self.copy_dialog.as_mut() {
            Some(dialog) => (dialog.handle(key), dialog.mode),
            None => return,
        };
        match outcome {
            CopyOutcome::Stay => {}
            CopyOutcome::Cancel => self.copy_dialog = None,
            CopyOutcome::Confirm(requests) => {
                self.copy_dialog = None;
                match mode {
                    CopyMode::Extract => self.perform_extract(&requests),
                    CopyMode::Copy => {
                        self.copy_target_is_left = Some(!self.active_is_left);
                        let pairs: Vec<(String, String)> =
                            requests.into_iter().map(|r| (r.source, r.dest)).collect();
                        self.copy_job = Some(CopyJob::new(&pairs, false));
                    }
                    CopyMode::Move => self.perform_move(&requests),
                }
            }
        }
    }

    /// Move each request's source to its dest. A same-filesystem move is an
    /// instant rename; a cross-filesystem one falls back to F5's copy job (with
    /// the sources removed on success) so it stays cancellable and shows
    /// progress. All sources live in one directory and all dests in another, so
    /// in practice the whole set goes one way or the other.
    fn perform_move(&mut self, requests: &[CopyRequest]) {
        let mut pending: Vec<(String, String)> = Vec::new(); // needs the copy job
        let mut last_name = String::new();
        for request in requests {
            match fs::rename(&request.source, &request.dest) {
                Ok(()) => last_name = paths::last_component(&request.dest),
                Err(e) if e.raw_os_error() == Some(libc::EXDEV) => {
                    // Different filesystems: rename can't cross them, so copy
                    // across and delete the source once the copy finishes.
                    pending.push((request.source.clone(), request.dest.clone()));
                }
                Err(e) => {
                    self.notice = Some((
                        format!("Move failed: {}", fs_util::message(&e)),
                        NoticeKind::Error,
                    ));
                    self.active_mut().reload();
                    self.other_mut().reload();
                    return;
                }
            }
        }
        if !pending.is_empty() {
            self.copy_target_is_left = Some(!self.active_is_left);
            self.copy_source_is_left = Some(self.active_is_left);
            self.copy_job = Some(CopyJob::new(&pending, true));
            return;
        }
        if requests.len() == 1 {
            self.notice = Some((format!("Moved to {last_name}"), NoticeKind::Success));
            self.active_mut().reload();
            self.other_mut().reload_selecting(&last_name);
        } else {
            self.notice = Some((
                format!("Moved {} items", requests.len()),
                NoticeKind::Success,
            ));
            self.active_mut().reload();
            self.other_mut().reload();
        }
    }

    /// Unarchive the requested archive entries onto the real filesystem, then
    /// refresh the receiving panel. Stops at the first failure — entries
    /// extracted before it stay in place.
    fn perform_extract(&mut self, requests: &[CopyRequest]) {
        let failure = match &self.active().archive {
            Some(reader) => requests
                .iter()
                .find_map(|r| reader.extract(&r.source, &r.dest, r.is_dir)),
            None => return,
        };
        match failure {
            Some(error) => {
                self.notice = Some((format!("Extract failed: {error}"), NoticeKind::Error));
                self.other_mut().reload();
            }
            None => {
                if requests.len() == 1 {
                    let name = paths::last_component(&requests[0].dest);
                    self.notice = Some((format!("Extracted to {name}"), NoticeKind::Success));
                    self.other_mut().reload_selecting(&name);
                } else {
                    self.notice = Some((
                        format!("Extracted {} items", requests.len()),
                        NoticeKind::Success,
                    ));
                    self.other_mut().reload();
                }
                // The operation consumed the selection it was started from.
                self.active_mut().marked.clear();
            }
        }
    }

    // MARK: - Help

    fn handle_main_help_dialog(&mut self, key: Key) {
        if let Some(dialog) = self.main_help_dialog.as_ref()
            && matches!(dialog.handle(key), HelpOutcome::Close)
        {
            self.main_help_dialog = None;
        }
    }

    // MARK: - New directory

    /// Open the "new directory" dialog for the active panel (real filesystem
    /// only).
    fn start_mkdir_dialog(&mut self) {
        if self.active().archive.is_some() {
            self.notice = Some((
                "Cannot create inside an archive".to_string(),
                NoticeKind::Warning,
            ));
            return;
        }
        let dir = self.active().path.clone();
        self.mkdir_dialog = Some(MkdirDialog::new(&dir));
    }

    fn handle_mkdir_dialog(&mut self, key: Key) {
        let outcome = match self.mkdir_dialog.as_mut() {
            Some(dialog) => dialog.handle(key),
            None => return,
        };
        match outcome {
            MkdirOutcome::Stay => {}
            MkdirOutcome::Cancel => self.mkdir_dialog = None,
            MkdirOutcome::Confirm(path) => {
                self.mkdir_dialog = None;
                self.create_directory(&path);
            }
        }
    }

    fn create_directory(&mut self, path: &str) {
        let name = paths::last_component(path);
        match fs::create_dir(path) {
            Ok(()) => {
                self.notice = Some((format!("Created {name}"), NoticeKind::Success));
                self.active_mut().reload_selecting(&name);
            }
            Err(e) => {
                self.notice = Some((
                    format!("Create failed: {}", fs_util::message(&e)),
                    NoticeKind::Error,
                ));
                self.active_mut().reload();
            }
        }
        self.other_mut().reload();
    }

    // MARK: - Delete

    /// Open the delete confirmation for the marked entries (or the one under
    /// the cursor). Real filesystem only.
    fn start_delete_dialog(&mut self) {
        if self.active().archive.is_some() {
            self.notice = Some((
                "Cannot delete inside an archive".to_string(),
                NoticeKind::Warning,
            ));
            return;
        }
        let operands = self.operands();
        if operands.is_empty() {
            return;
        }
        let dir = &self.active().path;
        let any_dir = operands.iter().any(|item| item.is_dir);
        let targets = operands
            .iter()
            .map(|item| (item.name.clone(), paths::join(dir, &item.name)))
            .collect();
        self.delete_dialog = Some(DeleteDialog::new(targets, any_dir));
    }

    fn handle_delete_dialog(&mut self, key: Key) {
        let outcome = match self.delete_dialog.as_mut() {
            Some(dialog) => dialog.handle(key),
            None => return,
        };
        match outcome {
            DeleteOutcome::Stay => {}
            DeleteOutcome::Cancel => self.delete_dialog = None,
            DeleteOutcome::Confirm(paths) => {
                self.delete_dialog = None;
                self.perform_delete(&paths);
            }
        }
    }

    /// Delete each path, stopping at the first failure — entries removed
    /// before it stay removed (their marks disappear with them on reload).
    fn perform_delete(&mut self, paths: &[String]) {
        let mut failure: Option<String> = None;
        for path in paths {
            if let Err(e) = fs_util::remove_item(path) {
                failure = Some(fs_util::message(&e));
                break;
            }
        }
        self.notice = Some(match failure {
            Some(error) => (format!("Delete failed: {error}"), NoticeKind::Error),
            None if paths.len() == 1 => (
                format!("Deleted {}", paths::last_component(&paths[0])),
                NoticeKind::Success,
            ),
            None => (
                format!("Deleted {} items", paths.len()),
                NoticeKind::Success,
            ),
        });
        // Refresh both panels: the entries may have been visible in either, and
        // reload() clamps the cursor if the active list got shorter.
        self.refresh_panels();
    }

    // MARK: - File info / rename

    /// Open the F2 info dialog for the selected entry (real filesystem only).
    fn start_info_dialog(&mut self) {
        if self.active().archive.is_some() {
            self.notice = Some((
                "Cannot edit inside an archive".to_string(),
                NoticeKind::Warning,
            ));
            return;
        }
        let Some(item) = self.active().selected_item().cloned() else {
            return;
        };
        if item.name == ".." {
            return;
        }
        let directory = self.active().path.clone();
        self.info_dialog = Some(InfoDialog::new(
            &directory,
            &item.name,
            item.is_dir,
            item.size,
            item.created,
            item.modified,
            item.perm,
            &item.owner,
            &item.group,
        ));
    }

    fn handle_info_dialog(&mut self, key: Key) {
        let outcome = match self.info_dialog.as_mut() {
            Some(dialog) => dialog.handle(key),
            None => return,
        };
        match outcome {
            InfoOutcome::Stay => {}
            InfoOutcome::Cancel => self.info_dialog = None,
            InfoOutcome::Confirm {
                old_path,
                new_name,
                perm,
                owner,
                group,
            } => {
                self.info_dialog = None;
                self.apply_info(&old_path, &new_name, perm, owner, group);
            }
        }
    }

    /// Apply the rename (if the name changed), the new permission bits, and any
    /// owner / group change, then refresh both panels onto the updated entry.
    fn apply_info(
        &mut self,
        old_path: &str,
        new_name: &str,
        perm: u32,
        owner: Option<String>,
        group: Option<String>,
    ) {
        let dir = paths::deleting_last_component(old_path);
        let old_name = paths::last_component(old_path);
        let mut final_path = old_path.to_string();

        if new_name != old_name {
            final_path = paths::join(&dir, new_name);
            if let Err(e) = fs_util::move_item(old_path, &final_path) {
                self.fail_update(&e);
                return;
            }
        }
        if let Err(e) = fs::set_permissions(&final_path, Permissions::from_mode(perm)) {
            self.fail_update(&e);
            return;
        }
        // Owner / group are applied separately: changing them usually needs
        // elevated privileges, so they may fail on their own after the rename
        // and chmod above have already succeeded — report that as an error even
        // though the rest of the update went through.
        match change_ownership(owner.as_deref(), group.as_deref(), &final_path) {
            Some(failure) => self.notice = Some((failure, NoticeKind::Error)),
            None => self.notice = Some((format!("Updated {new_name}"), NoticeKind::Success)),
        }
        self.active_mut().reload_selecting(new_name);
        self.other_mut().reload();
    }

    fn fail_update(&mut self, error: &std::io::Error) {
        self.notice = Some((
            format!("Update failed: {}", fs_util::message(error)),
            NoticeKind::Error,
        ));
        self.active_mut().reload();
        self.other_mut().reload();
    }

    // MARK: - New file

    /// Open the Ctrl+T "new file" dialog for the active panel (real filesystem
    /// only). Owner / group default to the current user and primary group.
    fn start_make_file_dialog(&mut self) {
        if self.active().archive.is_some() {
            self.notice = Some((
                "Cannot create inside an archive".to_string(),
                NoticeKind::Warning,
            ));
            return;
        }
        let owner = system_accounts::current_user().unwrap_or_else(|| "?".to_string());
        let group = system_accounts::current_group().unwrap_or_else(|| "?".to_string());
        let dir = self.active().path.clone();
        self.make_file_dialog = Some(MakeFileDialog::new(&dir, &owner, &group));
    }

    fn handle_make_file_dialog(&mut self, key: Key) {
        let outcome = match self.make_file_dialog.as_mut() {
            Some(dialog) => dialog.handle(key),
            None => return,
        };
        match outcome {
            MakeFileOutcome::Stay => {}
            MakeFileOutcome::Cancel => self.make_file_dialog = None,
            MakeFileOutcome::Confirm {
                path,
                perm,
                owner,
                group,
            } => {
                self.make_file_dialog = None;
                self.create_file(&path, perm, owner, group);
            }
        }
    }

    /// Create an empty file with the chosen permissions, then apply any owner /
    /// group change and refresh both panels onto the new entry.
    fn create_file(&mut self, path: &str, perm: u32, owner: Option<String>, group: Option<String>) {
        let name = paths::last_component(path);
        let created = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .and_then(|_| fs::set_permissions(path, Permissions::from_mode(perm)));
        if let Err(e) = created {
            self.notice = Some((
                format!("Create failed: {}", fs_util::message(&e)),
                NoticeKind::Error,
            ));
            self.active_mut().reload();
            self.other_mut().reload();
            return;
        }
        // Owner / group usually need elevated privileges, so they may fail on
        // their own after the file and its mode are already in place — report
        // that as an error even though the file was created.
        match change_ownership(owner.as_deref(), group.as_deref(), path) {
            Some(failure) => self.notice = Some((failure, NoticeKind::Error)),
            None => self.notice = Some((format!("Created {name}"), NoticeKind::Success)),
        }
        self.active_mut().reload_selecting(&name);
        self.other_mut().reload();
    }

    // MARK: - Edit in external editor

    /// Open the F4 editor chooser for the selected entry. Files inside an
    /// archive have no path on disk to edit, and directories can't be opened in
    /// a text editor — both are refused with a notice.
    fn start_editor_dialog(&mut self) {
        if self.active().archive.is_some() {
            self.notice = Some((
                "Cannot edit inside an archive".to_string(),
                NoticeKind::Warning,
            ));
            return;
        }
        let Some(item) = self.active().selected_item().cloned() else {
            return;
        };
        if item.name == ".." {
            return;
        }
        let Some(path) = self.active().selected_path() else {
            return;
        };
        // `is_directory` follows symlinks, so a link pointing at a directory is
        // refused too.
        if fs_util::is_directory(&path) {
            self.notice = Some((
                "Could not open dir in file editor".to_string(),
                NoticeKind::Warning,
            ));
            return;
        }
        self.editor_dialog = Some(EditorDialog::new(&item.name));
    }

    fn handle_editor_dialog(&mut self, key: Key) {
        let outcome = match self.editor_dialog.as_mut() {
            Some(dialog) => dialog.handle(key),
            None => return,
        };
        match outcome {
            EditorOutcome::Stay => {}
            EditorOutcome::Cancel => self.editor_dialog = None,
            EditorOutcome::Confirm(index) => {
                self.editor_dialog = None;
                self.open_editor(index);
            }
        }
    }

    /// Launch the chosen editor on the selected file, suspending the TUI while
    /// it runs. A missing editor is reported without disturbing the screen; on
    /// return both panels refresh in case the file's size / mtime changed.
    fn open_editor(&mut self, index: usize) {
        let Some(path) = self.active().selected_path() else {
            return;
        };
        let editor = &editor_dialog::EDITORS[index];
        let Some(program) = executable::find(editor.command) else {
            self.notice = Some((
                format!("{}: editor not found", editor.command),
                NoticeKind::Error,
            ));
            return;
        };
        let name = paths::last_component(&path);
        let mut arguments: Vec<String> = editor.args.iter().map(|a| a.to_string()).collect();
        arguments.push(path);
        if !self.run_external(&program, &arguments) {
            self.notice = Some((
                format!("Could not launch {}", editor.command),
                NoticeKind::Error,
            ));
        }
        self.active_mut().reload_selecting(&name);
        self.other_mut().reload();
    }

    /// Run an external program attached to the real terminal, returning once it
    /// exits. The TUI is suspended for the duration (and restored afterwards) so
    /// the program drives the screen and keyboard directly. Returns false if the
    /// program could not be launched.
    fn run_external(&mut self, program: &str, arguments: &[String]) -> bool {
        self.term.suspend();
        let launched = executable::run(program, arguments, None);
        self.term.resume();
        launched
    }

    // MARK: - Run command

    /// Open the little "Command:" prompt for the active panel — empty (Ctrl+C)
    /// or pre-filled with the character whose typing opened it. The command runs
    /// in the panel's directory (always a real path, even when browsing inside
    /// an archive), so this works in either mode.
    fn start_command_dialog(&mut self, initial: &str) {
        self.command_dialog = Some(CommandDialog::new(initial));
    }

    fn handle_command_dialog(&mut self, key: Key) {
        let outcome = match self.command_dialog.as_mut() {
            Some(dialog) => dialog.handle(key),
            None => return,
        };
        match outcome {
            CommandOutcome::Stay => {}
            CommandOutcome::Cancel => self.command_dialog = None,
            CommandOutcome::Confirm(command) => {
                self.command_dialog = None;
                // Some commands skip the suspend / press-Enter round-trip:
                // `touch` and `mkdir` need no terminal interaction, so they run
                // in place with the cursor put on the entry they created; `cd`
                // would change nothing in a subshell, so it becomes panel
                // navigation instead.
                if let Some(target) = create_target(&command) {
                    self.run_create(&command, &target);
                } else if let Some(dir) = self.cd_target(&command) {
                    self.perform_cd(&dir);
                } else {
                    self.run_interactive(&command);
                }
            }
        }
    }

    /// If `command` is a `cd` invocation, the absolute directory it targets:
    /// resolved against the active panel's directory, with `~` expanded and `..`
    /// collapsed, and a bare `cd` going home. `None` for anything else.
    fn cd_target(&self, command: &str) -> Option<String> {
        let words = shell_words(command);
        if words.first().map(String::as_str) != Some("cd") {
            return None;
        }
        let Some(arg) = words.get(1) else {
            return Some(paths::home_dir());
        };
        let mut dir = paths::expanding_tilde(arg);
        if !dir.starts_with('/') {
            dir = paths::join(&self.active().path, &dir);
        }
        let standardized = paths::standardizing(&dir);
        Some(if standardized.is_empty() {
            "/".to_string()
        } else {
            standardized
        })
    }

    /// Apply a `cd` from the command prompt: point the active panel at `dir`,
    /// stepping out of an archive if it was inside one. A missing or
    /// non-directory target is refused with a notice, like the shell's own error.
    fn perform_cd(&mut self, dir: &str) {
        // `is_directory` follows symlinks, so a link to a directory works too.
        if !fs_util::is_directory(dir) {
            self.notice = Some((format!("cd: no such directory: {dir}"), NoticeKind::Error));
            return;
        }
        self.active_mut().change_directory(dir);
    }

    /// Run a `touch` / `mkdir` command without leaving the TUI (its output is
    /// captured), then refresh both panels and land the cursor on the created
    /// entry. A failure surfaces the command's own stderr in the status bar.
    fn run_create(&mut self, command: &str, target: &str) {
        let directory = self.active().path.clone();
        let Some((status, stderr)) =
            executable::capture("/bin/sh", &["-c", command], Some(&directory))
        else {
            self.notice = Some(("Could not run command".to_string(), NoticeKind::Error));
            return;
        };
        if status == 0 {
            self.notice = Some((format!("Created {target}"), NoticeKind::Success));
            let selectable = selectable_name(target);
            self.active_mut().reload_selecting(&selectable);
            self.other_mut().reload();
        } else {
            let reason = stderr
                .split('\n')
                .find(|line| !line.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| format!("Command failed (exit {status})"));
            self.notice = Some((reason, NoticeKind::Error));
            self.refresh_panels();
        }
    }

    /// Run `command` interactively: suspend the TUI and hand the real terminal
    /// to a shell so the command can read input (a password, a `y/n` prompt) and
    /// draw freely. After it exits we wait for a keypress so its output can be
    /// read before the panels repaint over it, then restore the TUI and refresh
    /// both panels in case the command changed the filesystem.
    fn run_interactive(&mut self, command: &str) {
        self.term.suspend();
        self.term.write(&format!("\x1b[1msc$\x1b[0m {command}\n\n"));
        let directory = self.active().path.clone();
        let launched = executable::run(
            "/bin/sh",
            &["-c".to_string(), command.to_string()],
            Some(&directory),
        );
        let footer = if launched {
            "\n\x1b[7m Press Enter to return to sc \x1b[0m"
        } else {
            "\n\x1b[7m Could not run command — press Enter \x1b[0m"
        };
        self.term.write(footer);
        // Cooked mode is restored by suspend(); this waits for Enter.
        let mut line = String::new();
        let _ = std::io::stdin().lock().read_line(&mut line);
        self.term.resume();
        self.refresh_panels(); // the command may have changed either panel's directory
        if !launched {
            self.notice = Some(("Could not run command".to_string(), NoticeKind::Error));
        }
    }

    // MARK: - Key dispatch

    fn handle(&mut self, key: Key) {
        if self.copy_dialog.is_some() {
            self.handle_copy_dialog(key);
        } else if self.mkdir_dialog.is_some() {
            self.handle_mkdir_dialog(key);
        } else if self.delete_dialog.is_some() {
            self.handle_delete_dialog(key);
        } else if self.info_dialog.is_some() {
            self.handle_info_dialog(key);
        } else if self.make_file_dialog.is_some() {
            self.handle_make_file_dialog(key);
        } else if self.editor_dialog.is_some() {
            self.handle_editor_dialog(key);
        } else if self.main_help_dialog.is_some() {
            self.handle_main_help_dialog(key);
        } else if self.viewer_help_dialog.is_some() {
            self.handle_viewer_help_dialog(key);
        } else if self.viewer_search_dialog.is_some() {
            self.handle_viewer_search(key);
        } else if self.viewer.is_some() {
            self.handle_viewer(key);
        } else if self.command_dialog.is_some() {
            self.handle_command_dialog(key);
        } else if self.search_field.is_some() {
            self.handle_search(key);
        } else {
            self.handle_browser(key);
        }
    }

    fn handle_browser(&mut self, key: Key) {
        self.notice = None; // any action clears a lingering status message
        let rows = self.content_rows;
        match key {
            Key::Tab => self.active_is_left = !self.active_is_left,
            Key::Up => self.active_mut().move_up(),
            Key::Down => self.active_mut().move_down(),
            Key::PageUp => self.active_mut().page_up(rows),
            Key::PageDown => self.active_mut().page_down(rows),
            Key::Home => self.active_mut().move_to_top(),
            Key::End => self.active_mut().move_to_bottom(),
            Key::Enter => {
                if let Some(message) = self.active_mut().enter() {
                    self.notice = Some((message, NoticeKind::Warning));
                }
            }
            Key::Backspace => self.active_mut().go_up(),
            // Space (and Insert, where the keyboard has one) marks entries for
            // a multi-file F5 / F6 / F8. Space therefore can't start a command
            // prompt the way other printable characters do — a command never
            // begins with a space anyway. Shift+↓ marks the same way, and
            // Shift+↑ marks while moving up so a range can be swept upwards.
            Key::Insert | Key::Char(' ') | Key::ShiftDown => self.active_mut().toggle_mark(),
            Key::ShiftUp => self.active_mut().toggle_mark_up(),
            // `*` inverts the marks (select all when nothing is marked), so it
            // is the other printable character that never reaches the command
            // prompt. It must stay above the Key::Char catch-all.
            Key::Char('*') => self.active_mut().invert_marks(),
            Key::Function(1) => self.main_help_dialog = Some(MainHelpDialog),
            Key::Function(2) => self.start_info_dialog(),
            Key::Function(3) => self.open_viewer(),
            Key::Function(4) => self.start_editor_dialog(),
            Key::Ctrl('t') => self.start_make_file_dialog(),
            Key::Ctrl('r') => self.refresh_panels(),
            Key::Ctrl('s') => self.start_search(),
            Key::Ctrl('c') => self.start_command_dialog(""),
            Key::Ctrl('h') => self.human_sizes = !self.human_sizes,
            Key::Ctrl('1') => self.show_perms = !self.show_perms,
            Key::Ctrl('2') => self.show_owner = !self.show_owner,
            Key::Ctrl('3') => self.show_group = !self.show_group,
            Key::Ctrl('4') => self.show_size = !self.show_size,
            Key::Ctrl('5') => self.show_created = !self.show_created,
            Key::Ctrl('6') => self.show_modified = !self.show_modified,
            Key::Function(5) => self.start_copy_dialog(),
            Key::Function(6) => self.start_move_dialog(),
            Key::Function(7) => self.start_mkdir_dialog(),
            Key::Function(8) => self.start_delete_dialog(),
            Key::Function(10) => self.running = false,
            Key::Eof => self.running = false,
            // Typing goes straight into the command prompt, pre-filled with the
            // character that opened it.
            Key::Char(ch) => self.start_command_dialog(&ch.to_string()),
            _ => {}
        }
    }

    fn handle_viewer(&mut self, key: Key) {
        if self.viewer.is_none() {
            return;
        }
        self.notice = None; // any action clears a lingering "not found" message
        let (rows, cols) = (self.viewer_rows, self.viewer_cols);
        match key {
            Key::Function(10) | Key::Escape => self.viewer = None, // back to the panels
            Key::Function(1) => self.viewer_help_dialog = Some(ViewerHelpDialog),
            Key::Function(7) => self.start_viewer_search(),
            Key::Eof => self.running = false,
            _ => {
                let Some(viewer) = self.viewer.as_mut() else {
                    return;
                };
                match key {
                    Key::Up => viewer.move_up(cols),
                    Key::Down => viewer.move_down(cols),
                    Key::PageUp => viewer.page_up(rows, cols),
                    Key::PageDown => viewer.page_down(rows, cols),
                    Key::Home => viewer.scroll_to_top(),
                    Key::End => viewer.scroll_to_end(rows, cols),
                    // Sideways through the overflow of long lines; a no-op
                    // while lines wrap, since nothing is hidden then.
                    Key::Left => viewer.scroll_left(),
                    Key::Right => viewer.scroll_right(rows, cols),
                    Key::Char('w' | 'W') => viewer.toggle_wrap(),
                    _ => {}
                }
            }
        }
    }

    fn handle_viewer_help_dialog(&mut self, key: Key) {
        if let Some(dialog) = self.viewer_help_dialog.as_ref()
            && matches!(dialog.handle(key), HelpOutcome::Close)
        {
            self.viewer_help_dialog = None;
        }
    }

    // MARK: - Viewer search

    /// Open the F7 search dialog over the file viewer, pre-filled with the last
    /// query so repeating a search is a single Enter away.
    fn start_viewer_search(&mut self) {
        if self.viewer.is_none() {
            return;
        }
        let query = self.last_viewer_search.clone();
        self.viewer_search_dialog = Some(ViewerSearchDialog::new(&query));
    }

    fn handle_viewer_search(&mut self, key: Key) {
        let outcome = match self.viewer_search_dialog.as_mut() {
            Some(dialog) => dialog.handle(key),
            None => return,
        };
        match outcome {
            SearchOutcome::Stay => {}
            SearchOutcome::Close => self.viewer_search_dialog = None,
            SearchOutcome::Search { direction, query } => {
                self.viewer_search_dialog = None;
                self.last_viewer_search = query.clone();
                self.perform_viewer_search(direction, &query);
            }
        }
    }

    /// Run the search in the requested direction, scrolling to the match. A miss
    /// leaves the viewport where it was and warns in the status bar.
    fn perform_viewer_search(&mut self, direction: Direction, query: &str) {
        let (rows, cols) = (self.viewer_rows, self.viewer_cols);
        let Some(viewer) = self.viewer.as_mut() else {
            return;
        };
        let found = if direction == Direction::Next {
            viewer.find_forward(query, rows, cols)
        } else {
            viewer.find_backward(query, rows, cols)
        };
        self.notice = if found {
            None
        } else {
            Some((format!("Not found: {query}"), NoticeKind::Warning))
        };
    }

    /// Open the selected entry in the text viewer, but only if it is a file.
    /// Real files are read lazily from disk; files inside an archive are served
    /// from the bytes already extracted. Directories and symlinks pointing to
    /// directories are ignored.
    fn open_viewer(&mut self) {
        let Some(item) = self.active().selected_item() else {
            return;
        };
        if item.name == ".." || item.is_dir {
            return;
        }
        let source: Box<dyn ByteSource> =
            if let Some(real_path) = self.active().selected_real_file_path() {
                match FileByteSource::new(&real_path) {
                    Some(source) => Box::new(source),
                    None => return,
                }
            } else if let Some(data) = self.active().selected_file_data() {
                // Archive entry.
                Box::new(DataByteSource::new(data))
            } else {
                return;
            };
        let path = self.active().selected_display_path();
        self.viewer = Some(FileViewer::new(path, source));
    }

    /// Re-read both panels from disk (or their archive). Each cursor keeps its
    /// position by index (clamped if the list got shorter), so after a delete it
    /// lands on the entry that shifted up into the slot. Picks up changes made
    /// outside `sc`.
    fn refresh_panels(&mut self) {
        self.left.reload();
        self.right.reload();
    }

    // MARK: - Incremental search

    /// Open the little "Search:" bar on the active panel. Typing jumps the
    /// cursor to the first entry whose name starts with the query; Esc closes
    /// the bar. Works on both real-filesystem and archive panels.
    fn start_search(&mut self) {
        self.search_field = Some(TextField::new(""));
        self.search_matched = true;
    }

    /// Drive the search bar: Esc / Enter close it, list-navigation keys close it
    /// and act on the panel, and any editing key updates the query and re-jumps.
    fn handle_search(&mut self, key: Key) {
        if self.search_field.is_none() {
            return;
        }
        match key {
            Key::Escape => self.search_field = None,
            // Moving through the list (or switching panels) ends the search.
            Key::Up | Key::Down | Key::PageUp | Key::PageDown | Key::Tab | Key::Enter => {
                self.search_field = None;
                self.handle_browser(key);
            }
            _ => {
                let (consumed, query, empty) = {
                    let field = self.search_field.as_mut().unwrap();
                    let consumed = field.handle(key);
                    (consumed, field.text(), field.is_empty())
                };
                if consumed {
                    self.search_matched = if empty {
                        true
                    } else {
                        self.active_mut().jump_to_match(&query)
                    };
                }
            }
        }
    }

    // MARK: - Rendering

    fn render(&mut self) {
        self.term.update_size();
        let rows = self.term.rows;
        let cols = self.term.cols;

        if rows < 6 || cols < 30 {
            self.term
                .present(&format!("{}Terminal too small", move_cursor(1, 1)));
            return;
        }

        let mut frame = if self.viewer.is_some() {
            self.render_viewer(rows, cols)
        } else {
            self.render_browser(rows, cols)
        };

        // Modal overlays draw on top of the panels.
        if let Some(dialog) = self.copy_dialog.as_ref() {
            frame += &render_copy_dialog(dialog, rows, cols);
        } else if let Some(dialog) = self.mkdir_dialog.as_ref() {
            frame += &render_mkdir_dialog(dialog, rows, cols);
        } else if let Some(dialog) = self.delete_dialog.as_ref() {
            frame += &render_delete_dialog(dialog, rows, cols);
        } else if let Some(dialog) = self.info_dialog.as_mut() {
            frame += &render_info_dialog(dialog, rows, cols);
            if let Some(picker) = dialog.picker_mut() {
                frame += &render_list_picker(picker, rows, cols);
            }
        } else if let Some(dialog) = self.make_file_dialog.as_mut() {
            frame += &render_make_file_dialog(dialog, rows, cols);
            if let Some(picker) = dialog.picker_mut() {
                frame += &render_list_picker(picker, rows, cols);
            }
        } else if let Some(dialog) = self.editor_dialog.as_ref() {
            frame += &render_editor_dialog(dialog, rows, cols);
        } else if let Some(dialog) = self.main_help_dialog.as_ref() {
            frame += &render_help_box("Help", dialog.entries(), rows, cols);
        } else if let Some(dialog) = self.viewer_help_dialog.as_ref() {
            frame += &render_help_box("File viewer help", dialog.entries(), rows, cols);
        } else if let Some(dialog) = self.viewer_search_dialog.as_ref() {
            frame += &render_viewer_search_dialog(dialog, rows, cols);
        } else if let Some(job) = self.copy_job.as_ref() {
            frame += &render_copy_progress(job, rows, cols);
        }

        self.term.present(&frame);
    }

    fn render_browser(&mut self, rows: usize, cols: usize) -> String {
        let panel_top = 1;
        let panel_height = rows - 1; // rows above the status bar
        let left_width = cols / 2;
        let right_width = cols - left_width;
        let columns = self.columns();
        let active_is_left = self.active_is_left;

        let (mut left_lines, left_rows) = render_panel(
            &mut self.left,
            left_width,
            panel_height,
            active_is_left,
            columns,
        );
        let (mut right_lines, right_rows) = render_panel(
            &mut self.right,
            right_width,
            panel_height,
            !active_is_left,
            columns,
        );
        self.content_rows = if active_is_left {
            left_rows
        } else {
            right_rows
        };

        // An inline prompt (the search bar or the command prompt) replaces the
        // active panel's bottom border while open. At most one is open at a time.
        let active_width = if active_is_left {
            left_width
        } else {
            right_width
        };
        let inner_width = active_width.saturating_sub(2).max(1);
        let prompt = if let Some(field) = self.search_field.as_ref() {
            Some(input_border(
                " Search: ",
                field,
                inner_width,
                !self.search_matched,
            ))
        } else {
            self.command_dialog
                .as_ref()
                .map(|dialog| input_border(" Command: ", &dialog.field, inner_width, false))
        };
        if let Some(bar) = prompt {
            let lines = if active_is_left {
                &mut left_lines
            } else {
                &mut right_lines
            };
            if let Some(last) = lines.last_mut() {
                *last = bar;
            }
        }

        let mut frame = String::new();
        for r in 0..panel_height {
            let l = left_lines.get(r).map(String::as_str).unwrap_or("");
            let rr = right_lines.get(r).map(String::as_str).unwrap_or("");
            frame.push_str(&move_cursor(panel_top + r, 1));
            frame.push_str(l);
            frame.push_str(rr);
        }

        frame.push_str(&move_cursor(rows, 1));
        frame.push_str(&self.status_bar(cols));
        frame
    }

    fn status_bar(&self, width: usize) -> String {
        const HINT: &str = " F1 Help  F10 Quit ";
        let info = if let Some((notice, _)) = self.notice.as_ref() {
            format!(" {notice}")
        } else {
            match self.active().selected_item() {
                Some(item) if item.is_symlink => {
                    format!(" → {}", item.link_target.as_deref().unwrap_or(&item.name))
                }
                _ => String::new(),
            }
        };
        let avail = width.saturating_sub(text::width(HINT));
        let content = format!("{}{HINT}", text::fit(&info, avail));
        // A notice tints the whole bar to match its severity; under reverse the
        // colour shows as the bar's background, which reads as success / alert.
        let colour = self
            .notice
            .as_ref()
            .map(|(_, kind)| notice_colour(*kind))
            .unwrap_or("");
        format!(
            "{}{colour}{}{}",
            style::REVERSE,
            text::fit(&content, width),
            style::RESET
        )
    }

    // MARK: - Viewer rendering

    fn render_viewer(&mut self, rows: usize, cols: usize) -> String {
        let content_height = rows.saturating_sub(2).max(1); // minus header and status bars
        self.viewer_rows = content_height;
        self.viewer_cols = cols;

        let Some(viewer) = self.viewer.as_mut() else {
            return String::new();
        };
        // Scan only as far as this viewport needs, and clamp the scroll offset.
        viewer.prepare(content_height, cols);

        // Header bar with the file path.
        let mut frame = format!(
            "{}{}{}{}",
            move_cursor(1, 1),
            style::REVERSE,
            text::fit(&format!(" View  {}", viewer.path), cols),
            style::RESET
        );

        // File body with line numbers (width grows as more lines are scanned).
        // The viewer hands over each row already cut to the wrap / horizontal
        // scroll state; a wrapped line's continuation rows get a blank gutter.
        // The current search hit is reverse-highlighted on its row(s). Rows
        // past the end of the file are blank.
        let num_w = viewer.number_width();
        let body_rows = viewer.rows(content_height, cols);
        for i in 0..content_height {
            let body = match body_rows.get(i) {
                Some(row) => {
                    let gutter = match row.number {
                        Some(n) => text::rjust(&n.to_string(), num_w),
                        None => text::spaces(num_w),
                    };
                    let full = format!("{gutter}  {}", row.text);
                    match row.hit {
                        Some((start, length)) => {
                            highlighted_line(&full, cols, num_w + 2 + start, length)
                        }
                        None => text::fit(&full, cols),
                    }
                }
                None => text::fit("", cols),
            };
            frame.push_str(&move_cursor(2 + i, 1));
            frame.push_str(&body);
        }

        // Status bar: position plus key hints. The total is only known once the
        // file has been fully scanned; until then show "+" and a byte
        // percentage. A transient notice (e.g. a failed search) replaces the
        // position and tints the bar to match its severity.
        let p = viewer.position(content_height, cols);
        let total = if p.complete {
            p.loaded.to_string()
        } else {
            format!("{}+", p.loaded)
        };
        // The `W` hint doubles as the wrap indicator; when scrolled sideways
        // the first visible column is shown, so blank rows (lines shorter than
        // the offset) do not read as the end of the file.
        let hint = if viewer.wrap {
            " F1 Help  F7 Search  W Unwrap  F10 Quit "
        } else {
            " F1 Help  F7 Search  W Wrap  F10 Quit "
        };
        let column = if viewer.left > 0 {
            format!("  col {}", viewer.left + 1)
        } else {
            String::new()
        };
        let (info, colour) = match self.notice.as_ref() {
            Some((notice, kind)) => (format!(" {notice}"), notice_colour(*kind)),
            None => (
                format!(
                    " line {}-{}/{total}  {}%{column}",
                    p.first, p.last, p.percent
                ),
                "",
            ),
        };
        let avail = cols.saturating_sub(text::width(hint));
        frame.push_str(&move_cursor(rows, 1));
        frame.push_str(style::REVERSE);
        frame.push_str(colour);
        frame.push_str(&text::fit(
            &format!("{}{hint}", text::fit(&info, avail)),
            cols,
        ));
        frame.push_str(style::RESET);

        frame
    }
}

// MARK: - Ownership

/// Apply an owner / group change to `path`, resolving names to ids. Returns
/// `None` on success (or when nothing changed), or a message describing why it
/// could not be applied.
fn change_ownership(owner: Option<&str>, group: Option<&str>, path: &str) -> Option<String> {
    let uid = owner.and_then(system_accounts::uid_for_user);
    let gid = group.and_then(system_accounts::gid_for_group);
    if uid.is_none() && gid.is_none() {
        return None;
    }
    let c_path = std::ffi::CString::new(path).ok()?;
    // -1 leaves that half of the ownership untouched.
    let result = unsafe {
        libc::chown(
            c_path.as_ptr(),
            uid.unwrap_or(libc::uid_t::MAX),
            gid.unwrap_or(libc::gid_t::MAX),
        )
    };
    if result == 0 {
        return None;
    }
    Some(format!(
        "Owner/group not changed: {}",
        fs_util::message(&std::io::Error::last_os_error())
    ))
}

// MARK: - Command-line parsing

/// Split a command line into words roughly the way `sh` would: whitespace
/// separates words, single/double quotes group them, and backslash escapes the
/// next character. Good enough to recognise `touch "my file"` — not a full shell
/// parser (no expansions).
fn shell_words(command: &str) -> Vec<String> {
    let mut words: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for ch in command.chars() {
        if escaped {
            current.push(ch);
            escaped = false;
            continue;
        }
        if ch == '\\' && quote != Some('\'') {
            escaped = true;
            continue;
        }
        if let Some(q) = quote {
            if ch == q {
                quote = None;
            } else {
                current.push(ch);
            }
            continue;
        }
        if ch == '"' || ch == '\'' {
            quote = Some(ch);
            continue;
        }
        if ch == ' ' || ch == '\t' {
            if !current.is_empty() {
                words.push(std::mem::take(&mut current));
            }
            continue;
        }
        current.push(ch);
    }
    if !current.is_empty() {
        words.push(current);
    }
    words
}

/// If `command` is a `touch` or `mkdir` invocation, the path it creates (the
/// last non-flag argument, so `touch -t STAMP file` and `mkdir -m 700 dir` still
/// resolve) — used to run it in place and select the result. `None` for anything
/// else.
fn create_target(command: &str) -> Option<String> {
    let words = shell_words(command);
    let first = words.first()?;
    if !CREATE_COMMANDS.contains(&first.as_str()) {
        return None;
    }
    words
        .iter()
        .skip(1)
        .rev()
        .find(|word| !word.starts_with('-'))
        .cloned()
}

/// The panel entry the cursor lands on after creating `target`: the first
/// component of a relative path (`mkdir -p a/b/c` shows up in the panel as `a`),
/// or the last component of an absolute or upward-escaping one — that entry may
/// not be visible in the panel at all, in which case the selection is a no-op
/// and the cursor stays put.
fn selectable_name(target: &str) -> String {
    let clean = paths::standardizing(target); // `~` and `./` resolved
    if !clean.starts_with('/')
        && let Some(head) = clean.split('/').find(|p| !p.is_empty())
        && head != ".."
    {
        return head.to_string();
    }
    paths::last_component(&clean)
}

// MARK: - Panel rendering

/// Render one panel into `height` lines, each exactly `width` columns wide.
/// Returns the lines and the number of file rows shown (which the caller uses to
/// keep Page Up / Page Down in sync).
fn render_panel(
    panel: &mut Panel,
    width: usize,
    height: usize,
    active: bool,
    columns: Columns,
) -> (Vec<String>, usize) {
    let inner_width = width.saturating_sub(2).max(1);
    let inner_height = height.saturating_sub(2).max(1);
    let file_rows = inner_height.saturating_sub(1).max(1); // one row is the column header

    // Keep the cursor visible by adjusting the scroll offset.
    if panel.selected_index < panel.scroll_offset {
        panel.scroll_offset = panel.selected_index;
    }
    if panel.selected_index >= panel.scroll_offset + file_rows {
        panel.scroll_offset = panel.selected_index - file_rows + 1;
    }

    // Size column shows raw bytes, or compact human-readable values when the
    // Ctrl+H toggle is on.
    let size_text = |bytes: u64| {
        if columns.human_sizes {
            byte_size::compact(bytes)
        } else {
            bytes.to_string()
        }
    };

    // Column widths adapt to the content (capped so the name still fits); the
    // date columns are a fixed width (timestamps and their headers fit).
    let widths = RowWidths {
        owner: panel
            .items
            .iter()
            .map(|i| text::width(&i.owner))
            .max()
            .unwrap_or(5)
            .clamp(5, 10),
        group: panel
            .items
            .iter()
            .map(|i| text::width(&i.group))
            .max()
            .unwrap_or(5)
            .clamp(5, 10),
        size: panel
            .items
            .iter()
            .map(|i| text::width(&size_text(i.size)))
            .max()
            .unwrap_or(4)
            .clamp(4, 12),
        created: "Created".len().max(date_format::WIDTH),
        modified: "Modified".len().max(date_format::WIDTH),
        inner: inner_width,
    };

    let mut lines: Vec<String> = Vec::with_capacity(height);

    // Top border, with the path embedded as a title.
    lines.push(style_border(
        &border_top(&panel.display_path(), inner_width),
        active,
    ));

    // Column header.
    let header = compose_row(
        "T",
        "Permission",
        "Owner",
        "Group",
        "Size",
        "Created",
        "Modified",
        "Name",
        &widths,
        columns,
    );
    lines.push(format!("│{}{header}{}│", style::BOLD, style::RESET));

    // File rows.
    for row in 0..file_rows {
        let index = panel.scroll_offset + row;
        match panel.items.get(index) {
            Some(item) => {
                let content = compose_row(
                    item.indicator(),
                    &item.permissions(),
                    &item.owner,
                    &item.group,
                    &size_text(item.size),
                    &date_format::compact(item.created),
                    &date_format::compact(item.modified),
                    &item.name,
                    &widths,
                    columns,
                );
                // Selection attribute and entry colour stack; on a selected
                // (reversed) row the colour becomes the highlight background.
                let attr = if index == panel.selected_index {
                    if active {
                        style::REVERSE
                    } else {
                        style::UNDERLINE
                    }
                } else {
                    ""
                };
                // A marked entry is yellow, which outranks the kind colour (on
                // the cursor row, reverse turns it into a yellow highlight).
                let colour = if panel.marked.contains(&item.name) {
                    style::AMBER
                } else {
                    colour_for(item)
                };
                let styled = if attr.is_empty() && colour.is_empty() {
                    content
                } else {
                    format!("{attr}{colour}{content}{}", style::RESET)
                };
                lines.push(format!("│{styled}│"));
            }
            None => lines.push(format!("│{}│", text::spaces(inner_width))),
        }
    }

    // Bottom border.
    lines.push(style_border(
        &format!("└{}┘", "─".repeat(inner_width)),
        active,
    ));
    (lines, file_rows)
}

fn border_top(path: &str, inner_width: usize) -> String {
    let mut dashes: Vec<String> = vec!["─".to_string(); inner_width];
    let label: Vec<char> = format!(" {} ", text::fit_tail(path, inner_width.saturating_sub(4)))
        .chars()
        .collect();
    if inner_width > label.len() + 1 {
        for (i, ch) in label.iter().enumerate() {
            dashes[1 + i] = ch.to_string();
        }
    }
    format!("┌{}┐", dashes.concat())
}

fn style_border(s: &str, active: bool) -> String {
    if active {
        format!("{}{s}{}", style::BOLD, style::RESET)
    } else {
        s.to_string()
    }
}

/// Bottom-border replacement for the active panel while an inline prompt (the
/// search bar or the command prompt) is open: `label` plus the editable strip,
/// sitting on the panel's bottom edge between the corners. The label turns red
/// when `alert` is set (a search query that matched nothing). The result is
/// exactly `inner_width + 2` visible columns (corners included).
fn input_border(label: &str, field: &TextField, inner_width: usize, alert: bool) -> String {
    let label_w = text::width(label);
    if inner_width <= label_w {
        // Too narrow for a field — fall back to a plain (bold) border.
        return style_border(&format!("└{}┘", "─".repeat(inner_width)), true);
    }
    // The strip is fitted/styled by TextField (underlined cells read as the
    // "______" input line); the label is sized first, then coloured.
    let label_styled = format!(
        "{}{label}{}",
        if alert { style::RED } else { style::BOLD },
        style::RESET
    );
    let strip = field.render(inner_width - label_w, true);
    format!(
        "{}└{}{label_styled}{strip}{}┘{}",
        style::BOLD,
        style::RESET,
        style::BOLD,
        style::RESET
    )
}

/// Foreground colour for an entry, or "" for the terminal's default: blue for a
/// symlink (red when broken), purple for an archive, green for an executable.
fn colour_for(item: &FileItem) -> &'static str {
    if item.is_symlink {
        return if item.link_broken {
            style::RED
        } else {
            style::BLUE
        };
    }
    if item.is_archive() {
        return style::PURPLE;
    }
    if item.is_executable() {
        return style::GREEN;
    }
    ""
}

/// Build one columnar row (indicator · permissions · owner · group · size ·
/// created · modified · name) and clamp it to exactly `widths.inner` display
/// columns. The Permission, Owner, Group, Size, Created and Modified columns are
/// each dropped when their toggle is off.
#[allow(clippy::too_many_arguments)]
fn compose_row(
    indicator: &str,
    perms: &str,
    owner: &str,
    group: &str,
    size: &str,
    created: &str,
    modified: &str,
    name: &str,
    widths: &RowWidths,
    columns: Columns,
) -> String {
    let mut raw = format!("{indicator} ");
    if columns.perms {
        raw.push_str(perms);
        raw.push(' ');
    }
    if columns.owner {
        raw.push_str(&text::pad(owner, widths.owner));
        raw.push(' ');
    }
    if columns.group {
        raw.push_str(&text::pad(group, widths.group));
        raw.push(' ');
    }
    if columns.size {
        raw.push_str(&text::rjust(size, widths.size));
        raw.push(' ');
    }
    if columns.created {
        raw.push_str(&text::pad(created, widths.created));
        raw.push(' ');
    }
    if columns.modified {
        raw.push_str(&text::pad(modified, widths.modified));
        raw.push(' ');
    }
    raw.push_str(name);
    text::fit(&raw, widths.inner)
}

/// Fit `line` to `width` columns, then reverse-highlight the visible portion of
/// the character range [from, from+length). The escapes wrap the already sized
/// text (per the width-accounting rule); an off-screen range is a no-op.
fn highlighted_line(line: &str, width: usize, from: usize, length: usize) -> String {
    let fitted: Vec<char> = text::fit(line, width).chars().collect(); // exactly `width` chars
    let lo = from;
    let hi = (from + length).min(fitted.len());
    if lo >= hi {
        return fitted.into_iter().collect();
    }
    let head: String = fitted[..lo].iter().collect();
    let mid: String = fitted[lo..hi].iter().collect();
    let tail: String = fitted[hi..].iter().collect();
    format!("{head}{}{mid}{}{tail}", style::REVERSE, style::RESET)
}

// MARK: - Modal overlays

fn render_copy_dialog(d: &CopyDialog, rows: usize, cols: usize) -> String {
    let width = cols.saturating_sub(6).clamp(44, 64);
    let inner_w = width - 2;

    let mut body: Vec<String> = Vec::new();
    if d.is_multi() {
        body.push(text::fit(
            &format!(" {} {} items", d.verb(), d.items.len()),
            inner_w,
        ));
    } else {
        let item = &d.items[0];
        let what = if item.is_dir { "directory" } else { "file" };
        body.push(text::fit(
            &format!(" {} {what} \"{}\"", d.verb(), item.name),
            inner_w,
        ));
    }
    body.push(text::fit_tail(&format!(" to {}", d.dest_dir), inner_w));
    body.push(text::spaces(inner_w));
    // The name field only exists for a single entry — a marked set keeps its
    // own names.
    if !d.is_multi() {
        body.push(format!(
            " {} ",
            d.field.render(inner_w - 2, d.focus == CopyFocus::Field)
        ));
        body.push(text::spaces(inner_w));
    }
    body.push(error_line(d.error.as_deref(), inner_w));
    let focused = match d.focus {
        CopyFocus::Cancel => 0,
        CopyFocus::Copy => 1,
        CopyFocus::Field => -1,
    };
    body.push(button_row(&["Cancel", d.verb()], focused, inner_w));

    box_overlay(d.verb(), &body, width, rows, cols)
}

/// Shared body for the help modals: a `key  description` table sized to its
/// widest row, with a single `[ OK ]` button. Used by the browser (F1) and the
/// file viewer (F1) help dialogs.
fn render_help_box(title: &str, entries: &[(&str, &str)], rows: usize, cols: usize) -> String {
    let key_w = entries
        .iter()
        .map(|(k, _)| text::width(k))
        .max()
        .unwrap_or(0);
    let max_row = entries
        .iter()
        .map(|(_, d)| 1 + key_w + 2 + text::width(d))
        .max()
        .unwrap_or(20);
    let width = (max_row + 3).max(44).min(cols.saturating_sub(4));
    let inner_w = width.saturating_sub(2);

    let mut body: Vec<String> = Vec::new();
    for (key, description) in entries {
        body.push(text::fit(
            &format!(" {}  {description}", text::pad(key, key_w)),
            inner_w,
        ));
    }
    body.push(text::spaces(inner_w));
    body.push(button_row(&["OK"], 0, inner_w));

    box_overlay(title, &body, width, rows, cols)
}

fn render_mkdir_dialog(d: &MkdirDialog, rows: usize, cols: usize) -> String {
    let width = cols.saturating_sub(6).clamp(44, 64);
    let inner_w = width - 2;

    let mut body: Vec<String> = Vec::new();
    body.push(text::fit(" New directory in:", inner_w));
    body.push(text::fit_tail(&format!(" {}", d.parent_dir), inner_w));
    body.push(text::spaces(inner_w));
    body.push(format!(
        " {} ",
        d.field.render(inner_w - 2, d.focus == MkdirFocus::Field)
    ));
    body.push(text::spaces(inner_w));
    body.push(error_line(d.error.as_deref(), inner_w));
    let focused = match d.focus {
        MkdirFocus::Cancel => 0,
        MkdirFocus::Create => 1,
        MkdirFocus::Field => -1,
    };
    body.push(button_row(&["Cancel", "Create"], focused, inner_w));

    box_overlay("New Directory", &body, width, rows, cols)
}

fn render_delete_dialog(d: &DeleteDialog, rows: usize, cols: usize) -> String {
    let width = cols.saturating_sub(6).clamp(44, 64);
    let inner_w = width - 2;
    let multi = d.targets.len() > 1;

    let mut body: Vec<String> = Vec::new();
    if multi {
        body.push(text::fit(
            &format!(" Delete {} items", d.targets.len()),
            inner_w,
        ));
    } else {
        let what = if d.is_directory { "directory" } else { "file" };
        body.push(text::fit(&format!(" Delete {what}:"), inner_w));
        body.push(text::fit_tail(&format!("   {}", d.targets[0].0), inner_w));
    }
    body.push(text::spaces(inner_w));
    let warning = match (multi, d.is_directory) {
        (true, true) => " This removes them and all their contents.",
        (false, true) => " This removes it and all its contents.",
        (_, false) => " This cannot be undone.",
    };
    body.push(text::fit(warning, inner_w));
    body.push(text::spaces(inner_w));
    let focused = if d.focus == DeleteFocus::Cancel { 0 } else { 1 };
    body.push(button_row(&["Cancel", "Delete"], focused, inner_w));

    box_overlay("Delete", &body, width, rows, cols)
}

fn render_info_dialog(d: &InfoDialog, rows: usize, cols: usize) -> String {
    let width = cols.saturating_sub(6).clamp(48, 72);
    let inner_w = width - 2;
    const LABEL_W: usize = 8; // widest label: "Modified"

    let label = |t: &str| format!(" {} ", text::pad(t, LABEL_W));

    let mut body: Vec<String> = Vec::new();

    // Containing directory (path may be long, so keep its tail).
    body.push(text::fit_tail(
        &format!("{}{}", label("Dir"), d.directory),
        inner_w,
    ));

    // Name — editable text field, padded to the full inner width.
    let name_prefix = label("Name");
    let field_w = inner_w.saturating_sub(text::width(&name_prefix) + 1).max(1);
    body.push(format!(
        "{name_prefix}{} ",
        d.field.render(field_w, d.focus == InfoFocus::Name)
    ));

    // Owner and group — each a selectable segment; Space opens a chooser.
    body.push(owner_group_line(
        &d.owner_group,
        &label("Owner"),
        d.focus == InfoFocus::Owner,
        d.focus == InfoFocus::Group,
        inner_w,
    ));

    // Permissions — editable rwx strip plus the octal value. Space toggles the
    // bit under the caret.
    body.push(perms_line(
        &d.perms,
        &label("Mode"),
        d.focus == InfoFocus::Perms,
        inner_w,
    ));

    // Size, then the creation / modification timestamps ("-" when unknown).
    body.push(text::fit(
        &format!(
            "{}{} bytes ({})",
            label("Size"),
            d.size,
            byte_size::human(d.size)
        ),
        inner_w,
    ));
    body.push(text::fit(
        &format!("{}{}", label("Created"), date_format::compact(d.created)),
        inner_w,
    ));
    body.push(text::fit(
        &format!("{}{}", label("Modified"), date_format::compact(d.modified)),
        inner_w,
    ));

    body.push(text::spaces(inner_w));
    body.push(error_line(d.error.as_deref(), inner_w));
    let focused = match d.focus {
        InfoFocus::Cancel => 0,
        InfoFocus::Save => 1,
        _ => -1,
    };
    body.push(button_row(&["Cancel", "Save"], focused, inner_w));

    box_overlay("File info", &body, width, rows, cols)
}

fn render_make_file_dialog(d: &MakeFileDialog, rows: usize, cols: usize) -> String {
    let width = cols.saturating_sub(6).clamp(48, 72);
    let inner_w = width - 2;
    const LABEL_W: usize = 5; // "Dir", "Name", "Owner", "Mode"

    let label = |t: &str| format!(" {} ", text::pad(t, LABEL_W));

    let mut body: Vec<String> = Vec::new();

    // Containing directory (path may be long, so keep its tail).
    body.push(text::fit_tail(
        &format!("{}{}", label("Dir"), d.parent_dir),
        inner_w,
    ));

    // Name — editable text field, padded to the full inner width.
    let name_prefix = label("Name");
    let field_w = inner_w.saturating_sub(text::width(&name_prefix) + 1).max(1);
    body.push(format!(
        "{name_prefix}{} ",
        d.field.render(field_w, d.focus == MakeFileFocus::Name)
    ));

    // Owner and group — each a selectable segment; Space opens a chooser.
    body.push(owner_group_line(
        &d.owner_group,
        &label("Owner"),
        d.focus == MakeFileFocus::Owner,
        d.focus == MakeFileFocus::Group,
        inner_w,
    ));

    // Permissions — editable rwx strip plus the octal value.
    body.push(perms_line(
        &d.perms,
        &label("Mode"),
        d.focus == MakeFileFocus::Perms,
        inner_w,
    ));

    body.push(text::spaces(inner_w));
    body.push(error_line(d.error.as_deref(), inner_w));
    let focused = match d.focus {
        MakeFileFocus::Cancel => 0,
        MakeFileFocus::Create => 1,
        _ => -1,
    };
    body.push(button_row(&["Cancel", "Create"], focused, inner_w));

    box_overlay("New File", &body, width, rows, cols)
}

fn render_editor_dialog(d: &EditorDialog, rows: usize, cols: usize) -> String {
    let width = cols.saturating_sub(6).clamp(44, 64);
    let inner_w = width - 2;

    let mut body: Vec<String> = Vec::new();
    body.push(text::fit(" Open in editor:", inner_w));
    body.push(text::fit_tail(&format!("   {}", d.file_name), inner_w));
    body.push(text::spaces(inner_w));

    // The editor list: the current row is reversed while the list has focus,
    // underlined when focus has moved to the buttons (so the choice stays
    // visible). Each row is fitted first, then styling wraps the sized text.
    for (i, editor) in editor_dialog::EDITORS.iter().enumerate() {
        let row = text::fit(&format!("   {}", editor.label), inner_w);
        if i == d.index {
            let attr = if d.focus == EditorFocus::List {
                style::REVERSE
            } else {
                style::UNDERLINE
            };
            body.push(format!("{attr}{row}{}", style::RESET));
        } else {
            body.push(row);
        }
    }

    body.push(text::spaces(inner_w));
    let focused = match d.focus {
        EditorFocus::Cancel => 0,
        EditorFocus::Edit => 1,
        EditorFocus::List => -1,
    };
    body.push(button_row(&["Cancel", "Edit"], focused, inner_w));

    box_overlay("Edit file", &body, width, rows, cols)
}

/// One `owner : group` line, each side a focusable segment (reversed when
/// focused, underlined otherwise). `label` is the already-padded prefix and is
/// counted in the width math; the segments carry styling, so the line is padded
/// by hand to `inner_w` visible columns.
fn owner_group_line(
    sel: &OwnerGroupSelector,
    label: &str,
    owner_focused: bool,
    group_focused: bool,
    inner_w: usize,
) -> String {
    let segment = |s: &str, focused: bool| {
        format!(
            "{}{s}{}",
            if focused {
                style::REVERSE
            } else {
                style::UNDERLINE
            },
            style::RESET
        )
    };
    let line = format!(
        "{label}{} : {}",
        segment(&sel.owner, owner_focused),
        segment(&sel.group, group_focused)
    );
    let visible = text::width(label) + text::width(&sel.owner) + 3 + text::width(&sel.group);
    format!("{line}{}", text::spaces(inner_w.saturating_sub(visible)))
}

/// One permissions line: the `rwxrwxrwx` strip plus the octal value. The strip
/// carries styling, so the line is padded by hand to `inner_w` columns.
fn perms_line(ed: &PermissionsEditor, label: &str, focused: bool, inner_w: usize) -> String {
    let tail = format!("  {}", ed.octal());
    let visible = text::width(label) + 9 + text::width(&tail);
    format!(
        "{label}{}{tail}{}",
        ed.render(focused),
        text::spaces(inner_w.saturating_sub(visible))
    )
}

fn render_list_picker(p: &mut ListPicker, rows: usize, cols: usize) -> String {
    let width = cols.saturating_sub(10).clamp(28, 44);
    let inner_w = width - 2;
    let visible = p.items.len().max(1).min(rows.saturating_sub(6).max(3));
    p.visible_rows = visible;

    // Keep the highlighted row in view.
    if p.index < p.scroll_offset {
        p.scroll_offset = p.index;
    }
    if p.index >= p.scroll_offset + visible {
        p.scroll_offset = p.index - visible + 1;
    }

    let mut body: Vec<String> = Vec::new();
    for r in 0..visible {
        let idx = p.scroll_offset + r;
        match p.items.get(idx) {
            Some(item) => {
                let row = text::fit(&format!(" {item}"), inner_w);
                if idx == p.index {
                    body.push(format!("{}{row}{}", style::REVERSE, style::RESET));
                } else {
                    body.push(row);
                }
            }
            None => body.push(text::spaces(inner_w)),
        }
    }
    let title = p.title.clone();
    box_overlay(&title, &body, width, rows, cols)
}

fn render_copy_progress(j: &CopyJob, rows: usize, cols: usize) -> String {
    let width = cols.saturating_sub(6).clamp(44, 64);
    let inner_w = width - 2;

    let mut body: Vec<String> = Vec::new();
    body.push(text::fit_tail(&format!(" {}", j.current_name), inner_w));
    body.push(text::spaces(inner_w));
    body.push(format!(" {} ", progress_bar(j.fraction(), inner_w - 2)));
    body.push(text::fit(
        &format!(
            " {} of {}",
            byte_size::human(j.copied_bytes),
            byte_size::human(j.total_bytes)
        ),
        inner_w,
    ));
    body.push(text::spaces(inner_w));
    body.push(button_row(&["Cancel"], 0, inner_w));

    box_overlay("Copying", &body, width, rows, cols)
}

/// The file-viewer search modal (F7): an editable line plus `[ Prev ]`,
/// `[ Next ]` and `[ Close ]`. Enter runs Next, Esc closes.
fn render_viewer_search_dialog(d: &ViewerSearchDialog, rows: usize, cols: usize) -> String {
    let width = cols.saturating_sub(6).clamp(44, 64);
    let inner_w = width - 2;
    const LABEL: &str = " Find: ";

    let mut body: Vec<String> = Vec::new();
    let field_w = inner_w.saturating_sub(text::width(LABEL) + 1).max(1);
    body.push(format!(
        "{LABEL}{} ",
        d.field.render(field_w, d.focus == SearchFocus::Field)
    ));
    body.push(text::spaces(inner_w));
    let focused = match d.focus {
        SearchFocus::Prev => 0,
        SearchFocus::Next => 1,
        SearchFocus::Close => 2,
        SearchFocus::Field => -1,
    };
    body.push(button_row(&["Prev", "Next", "Close"], focused, inner_w));

    box_overlay("Search", &body, width, rows, cols)
}

/// The dialogs' error row: the message in bold, or a blank line when there is
/// none. Either way exactly `inner_w` visible columns.
fn error_line(error: Option<&str>, inner_w: usize) -> String {
    match error {
        Some(error) => format!(
            "{}{}{}",
            style::BOLD,
            text::fit(&format!(" ! {error}"), inner_w),
            style::RESET
        ),
        None => text::spaces(inner_w),
    }
}

/// Draw a titled, centred box whose `body` lines are already exactly
/// `width - 2` visible columns wide (they may contain styling escapes).
fn box_overlay(title: &str, body: &[String], width: usize, rows: usize, cols: usize) -> String {
    let inner_w = width.saturating_sub(2);
    let box_h = body.len() + 2;
    let top = rows.saturating_sub(box_h) / 2 + 1;
    let left = cols.saturating_sub(width) / 2 + 1;

    let mut out = style::RESET.to_string();
    out.push_str(&move_cursor(top, left));
    out.push_str(style::BOLD);
    out.push('┌');
    out.push_str(&title_dashes(title, inner_w));
    out.push('┐');
    out.push_str(style::RESET);
    for (i, line) in body.iter().enumerate() {
        out.push_str(&move_cursor(top + 1 + i, left));
        out.push_str(style::BOLD);
        out.push('│');
        out.push_str(style::RESET);
        out.push_str(line);
        out.push_str(style::BOLD);
        out.push('│');
        out.push_str(style::RESET);
    }
    out.push_str(&move_cursor(top + 1 + body.len(), left));
    out.push_str(style::BOLD);
    out.push('└');
    out.push_str(&"─".repeat(inner_w));
    out.push('┘');
    out.push_str(style::RESET);
    out
}

fn title_dashes(title: &str, inner_w: usize) -> String {
    let label = format!(" {title} ");
    let label_w = text::width(&label);
    if label_w >= inner_w {
        return "─".repeat(inner_w);
    }
    format!("{label}{}", "─".repeat(inner_w - label_w))
}

/// A centred row of `[ label ]` buttons, the one at `focused` reversed (pass -1
/// for none). Result is exactly `inner_w` visible columns.
fn button_row(labels: &[&str], focused: i32, inner_w: usize) -> String {
    const GAP: usize = 4;
    let plain_w: usize = labels.iter().map(|l| text::width(l) + 4).sum(); // "[ " + label + " ]"
    let total_w = plain_w + GAP * labels.len().saturating_sub(1);
    let left_pad = inner_w.saturating_sub(total_w) / 2;
    let right_pad = inner_w.saturating_sub(left_pad + total_w);
    let rendered: Vec<String> = labels
        .iter()
        .enumerate()
        .map(|(i, label)| {
            let button = format!("[ {label} ]");
            if i as i32 == focused {
                format!("{}{button}{}", style::REVERSE, style::RESET)
            } else {
                button
            }
        })
        .collect();
    format!(
        "{}{}{}",
        text::spaces(left_pad),
        rendered.join(&text::spaces(GAP)),
        text::spaces(right_pad)
    )
}

fn progress_bar(fraction: f64, width: usize) -> String {
    let bar_w = width.saturating_sub(5).max(1); // leave room for " 100%"
    let filled = ((fraction * bar_w as f64).round() as usize).min(bar_w);
    let bar = format!("[{}{}]", "#".repeat(filled), "-".repeat(bar_w - filled));
    let pct = text::rjust(&format!("{}%", (fraction * 100.0).round() as i64), 4);
    text::fit(&format!("{bar} {pct}"), width)
}
