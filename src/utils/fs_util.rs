//! Filesystem operations the app performs on whole entries (create, copy,
//! move, remove), with the symlink-aware semantics the UI expects.

use std::fs;
use std::io;
use std::path::Path;

use super::paths;

/// True if `path` exists, following symlinks — so a broken link reads as
/// missing, exactly like the checks the dialogs make before writing.
pub fn exists(path: &str) -> bool {
    fs::metadata(path).is_ok()
}

/// True if `path` exists and is a directory, following symlinks (a link
/// pointing at a directory counts).
pub fn is_directory(path: &str) -> bool {
    fs::metadata(path).map(|m| m.is_dir()).unwrap_or(false)
}

/// Remove a file, a symlink, or a directory and everything under it. Symlinks
/// are removed as links — never followed into their target.
pub fn remove_item(path: &str) -> io::Result<()> {
    let meta = fs::symlink_metadata(path)?;
    if meta.is_dir() {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    }
}

/// Move `src` to `dst`. A same-filesystem move is an instant rename; a
/// cross-filesystem one falls back to a recursive copy followed by removing the
/// source, so moves out of `/tmp` (a separate volume on some systems) work.
pub fn move_item(src: &str, dst: &str) -> io::Result<()> {
    match fs::rename(src, dst) {
        Ok(()) => Ok(()),
        Err(e) if e.raw_os_error() == Some(libc::EXDEV) => {
            copy_tree(src, dst)?;
            remove_item(src)
        }
        Err(e) => Err(e),
    }
}

/// Recursively copy a file, symlink or directory tree from `src` to `dst`.
/// Used only as the cross-filesystem half of `move_item`; the interactive F5
/// copy has its own cancellable, progress-reporting implementation in
/// `CopyJob`.
pub fn copy_tree(src: &str, dst: &str) -> io::Result<()> {
    let meta = fs::symlink_metadata(src)?;
    if meta.file_type().is_symlink() {
        let target = fs::read_link(src)?;
        return std::os::unix::fs::symlink(target, dst);
    }
    if meta.is_dir() {
        fs::create_dir_all(dst)?;
        let mut children: Vec<String> = Vec::new();
        for entry in fs::read_dir(src)? {
            children.push(entry?.file_name().to_string_lossy().into_owned());
        }
        children.sort();
        for child in children {
            copy_tree(&paths::join(src, &child), &paths::join(dst, &child))?;
        }
        return Ok(());
    }
    fs::copy(src, dst).map(|_| ())
}

/// True if `path` is a regular file (or a link to one) with an execute bit the
/// current process can use — the test used when resolving an editor on `PATH`.
pub fn is_executable_file(path: &str) -> bool {
    if !fs::metadata(path).map(|m| m.is_file()).unwrap_or(false) {
        return false;
    }
    let Ok(c) = std::ffi::CString::new(path) else {
        return false;
    };
    unsafe { libc::access(c.as_ptr(), libc::X_OK) == 0 }
}

/// A short, human-readable form of an I/O error for the status bar: the system
/// message without Rust's trailing ` (os error N)`.
pub fn message(error: &io::Error) -> String {
    let text = error.to_string();
    match text.find(" (os error ") {
        Some(i) => text[..i].to_string(),
        None => text,
    }
}

/// A path guaranteed not to collide with a concurrent run of the app, used for
/// the scratch directory archive extraction unpacks into. No randomness is
/// needed beyond that: the directory is created exclusively and removed again
/// once the extraction finishes.
pub fn unique_temp_dir(prefix: &str) -> String {
    let base = std::env::temp_dir();
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let pid = std::process::id();
    let candidate = base.join(format!("{prefix}{pid}-{stamp}"));
    candidate.to_string_lossy().into_owned()
}

/// The string form of a path, for the few places a `Path` has to re-enter the
/// app's string-based world.
pub fn to_string(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}
