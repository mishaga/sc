//! One entry shown in a panel: a file, directory or symbolic link.

use std::fs;
use std::os::unix::fs::MetadataExt;
use std::time::SystemTime;

use crate::utils::{fs_util, paths, system_accounts};

#[derive(Clone)]
pub struct FileItem {
    pub name: String,
    pub is_dir: bool,
    pub is_symlink: bool,
    pub perm: u32,
    pub size: u64,
    pub owner: String,
    pub group: String,
    /// Creation and last-modification timestamps, `None` when unavailable (e.g.
    /// an entry inside an archive, which carries no per-file date here).
    pub created: Option<SystemTime>,
    pub modified: Option<SystemTime>,
    /// For a symlink, the path it points to (as stored in the link); else `None`.
    pub link_target: Option<String>,
    /// True for a symlink whose target does not exist (a broken link).
    pub link_broken: bool,
}

/// Common archive / compression extensions, lower-cased (final component only —
/// `.gz` already covers `tar.gz`, `.bz2` covers `tar.bz2`, etc.).
const ARCHIVE_EXTENSIONS: &[&str] = &[
    "zip", "tar", "gz", "tgz", "bz2", "tbz", "tbz2", "xz", "txz", "7z", "rar", "z", "lz", "lzma",
    "lz4", "zst", "zstd", "cab", "ar", "jar", "war", "ear", "deb", "rpm", "cpio", "xar",
];

impl FileItem {
    /// Single-character indicator distinguishing the three kinds of entry:
    /// `/` directory, `@` symbolic link, ` ` (blank) regular file.
    pub fn indicator(&self) -> &'static str {
        if self.is_symlink {
            return "@";
        }
        if self.is_dir {
            return "/";
        }
        " "
    }

    /// A regular file with any execute bit set (directories and symlinks
    /// excluded).
    pub fn is_executable(&self) -> bool {
        !self.is_dir && !self.is_symlink && (self.perm & 0o111) != 0
    }

    /// A file whose extension names a known archive / compression format.
    pub fn is_archive(&self) -> bool {
        !self.is_dir
            && !self.is_symlink
            && ARCHIVE_EXTENSIONS.contains(&paths::extension(&self.name).to_lowercase().as_str())
    }

    /// Unix-style 10-character permission string, e.g. `drwxr-xr-x`.
    pub fn permissions(&self) -> String {
        let type_char = if self.is_symlink {
            'l'
        } else if self.is_dir {
            'd'
        } else {
            '-'
        };
        const FLAGS: [u32; 9] = [
            0o400, 0o200, 0o100, 0o040, 0o020, 0o010, 0o004, 0o002, 0o001,
        ];
        const LETTERS: [char; 9] = ['r', 'w', 'x', 'r', 'w', 'x', 'r', 'w', 'x'];
        let mut s = String::with_capacity(10);
        s.push(type_char);
        for i in 0..9 {
            s.push(if self.perm & FLAGS[i] != 0 {
                LETTERS[i]
            } else {
                '-'
            });
        }
        s
    }

    // MARK: - Listing

    /// List the contents of `directory`, adding a `..` entry (unless at root)
    /// and hiding the current `.` directory. Directories sort before files.
    pub fn list(directory: &str) -> Vec<FileItem> {
        let mut entries: Vec<FileItem> = Vec::new();

        if let Ok(read_dir) = fs::read_dir(directory) {
            for entry in read_dir.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                let full = paths::join(directory, &name);
                entries.push(FileItem::make(&name, &full));
            }
        }

        entries.sort_by(|a, b| {
            if a.is_dir != b.is_dir {
                return b.is_dir.cmp(&a.is_dir); // directories first
            }
            a.name.to_lowercase().cmp(&b.name.to_lowercase())
        });

        // ".." always first, so the user can step up from anywhere but root.
        if directory != "/" {
            let parent = paths::deleting_last_component(directory);
            let parent_path = if parent.is_empty() { "/" } else { &parent };
            entries.insert(0, FileItem::make("..", parent_path));
        }

        entries
    }

    fn make(name: &str, full_path: &str) -> FileItem {
        // symlink_metadata does not follow symlinks, so links are detectable.
        let meta = fs::symlink_metadata(full_path).ok();
        let is_link = meta
            .as_ref()
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false);
        let is_dir = meta.as_ref().map(|m| m.is_dir()).unwrap_or(false);
        let perm = meta.as_ref().map(|m| m.mode() & 0o7777).unwrap_or(0);
        let size = meta.as_ref().map(|m| m.len()).unwrap_or(0);
        let owner = meta
            .as_ref()
            .map(|m| {
                let uid = m.uid();
                system_accounts::user_for_uid(uid).unwrap_or_else(|| uid.to_string())
            })
            .unwrap_or_else(|| "?".to_string());
        let group = meta
            .as_ref()
            .map(|m| {
                let gid = m.gid();
                system_accounts::group_for_gid(gid).unwrap_or_else(|| gid.to_string())
            })
            .unwrap_or_else(|| "?".to_string());
        let created = meta.as_ref().and_then(created_time);
        let modified = meta.as_ref().and_then(|m| m.modified().ok());
        let link_target = if is_link {
            fs::read_link(full_path)
                .ok()
                .map(|p| p.to_string_lossy().into_owned())
        } else {
            None
        };
        // `exists` follows symlinks, so it is false for a broken link.
        let link_broken = is_link && !fs_util::exists(full_path);

        FileItem {
            name: name.to_string(),
            is_dir,
            is_symlink: is_link,
            perm,
            size,
            owner,
            group,
            created,
            modified,
            link_target,
            link_broken,
        }
    }
}

/// Timestamp for the Created column.
///
/// macOS records a real birth time, so that is what the column shows there.
/// Linux has no portable birth time, so the column shows the inode *change*
/// time (ctime) instead. That is a deliberate stand-in, not a bug: ctime also
/// moves on metadata changes such as `chmod`, so the Linux "Created" value can
/// be later than the file's real creation.
#[cfg(target_os = "macos")]
fn created_time(meta: &fs::Metadata) -> Option<SystemTime> {
    meta.created().ok()
}

#[cfg(not(target_os = "macos"))]
fn created_time(meta: &fs::Metadata) -> Option<SystemTime> {
    system_time(meta.ctime(), meta.ctime_nsec())
}

/// Build a `SystemTime` from a raw `(seconds, nanoseconds)` pair, handling
/// timestamps from before 1970.
#[cfg(not(target_os = "macos"))]
fn system_time(secs: i64, nsecs: i64) -> Option<SystemTime> {
    use std::time::{Duration, UNIX_EPOCH};
    let nanos = nsecs.clamp(0, 999_999_999) as u32;
    if secs >= 0 {
        UNIX_EPOCH.checked_add(Duration::new(secs as u64, nanos))
    } else {
        UNIX_EPOCH
            .checked_sub(Duration::new(secs.unsigned_abs(), 0))?
            .checked_add(Duration::new(0, nanos))
    }
}
