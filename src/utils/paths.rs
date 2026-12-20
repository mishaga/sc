//! Lexical path helpers for the string-level path handling the app relies on.
//! Everything here is pure string manipulation — nothing touches the filesystem — so the
//! result is predictable for paths that do not exist yet.

use std::ffi::CStr;

/// Append `name` as a path component to `dir`, collapsing the separator.
pub fn join(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        return name.to_string();
    }
    if dir.ends_with('/') {
        return format!("{dir}{name}");
    }
    format!("{dir}/{name}")
}

/// The last path component: `/a/b` → `b`, `/a/b/` → `b`, `/` → `/`.
pub fn last_component(path: &str) -> String {
    if path == "/" {
        return "/".to_string();
    }
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        return "/".to_string();
    }
    match trimmed.rfind('/') {
        Some(i) => trimmed[i + 1..].to_string(),
        None => trimmed.to_string(),
    }
}

/// The path with its last component removed: `/a/b` → `/a`, `/a` → `/`,
/// `/` → `/`, `a` → `` (empty, i.e. the current directory).
pub fn deleting_last_component(path: &str) -> String {
    if path == "/" {
        return "/".to_string();
    }
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        return "/".to_string();
    }
    match trimmed.rfind('/') {
        Some(0) => "/".to_string(),
        Some(i) => trimmed[..i].to_string(),
        None => String::new(),
    }
}

/// The extension of the last component (without the dot), lower-cased by the
/// caller if needed. A leading dot does not start an extension, so `.zshrc`
/// has none.
pub fn extension(path: &str) -> String {
    let name = last_component(path);
    match name.rfind('.') {
        Some(i) if i > 0 && i + 1 < name.len() => name[i + 1..].to_string(),
        _ => String::new(),
    }
}

/// The current user's home directory (`$HOME`, falling back to the passwd
/// database, then to `/`).
pub fn home_dir() -> String {
    if let Ok(home) = std::env::var("HOME")
        && !home.is_empty()
    {
        return home;
    }
    unsafe {
        let entry = libc::getpwuid(libc::getuid());
        if !entry.is_null() && !(*entry).pw_dir.is_null() {
            return CStr::from_ptr((*entry).pw_dir)
                .to_string_lossy()
                .into_owned();
        }
    }
    "/".to_string()
}

/// Expand a leading `~` (the current user) or `~name` (another account) into
/// the matching home directory; anything else is returned unchanged.
pub fn expanding_tilde(path: &str) -> String {
    if !path.starts_with('~') {
        return path.to_string();
    }
    let rest = &path[1..];
    let (user, tail) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, ""),
    };
    let home = if user.is_empty() {
        home_dir()
    } else {
        match super::system_accounts::uid_for_user(user) {
            Some(_) => unsafe {
                let c = match std::ffi::CString::new(user) {
                    Ok(c) => c,
                    Err(_) => return path.to_string(),
                };
                let entry = libc::getpwnam(c.as_ptr());
                if entry.is_null() || (*entry).pw_dir.is_null() {
                    return path.to_string();
                }
                CStr::from_ptr((*entry).pw_dir)
                    .to_string_lossy()
                    .into_owned()
            },
            None => return path.to_string(),
        }
    };
    format!("{home}{tail}")
}

/// Standardise a path the way the app's navigation expects.
///
/// * `~` and `~user` expand to the matching home directory.
/// * Empty (`//`) and current-directory (`/./`) components collapse away, as
///   does a trailing separator.
/// * In an **absolute** path, `..` is resolved against the real directory
///   structure — symlinked components are followed first, so `dir/link/..`
///   lands where the link actually points. Components that do not exist are
///   still collapsed lexically, so a path can be standardised before it is
///   created. Symlinks are otherwise left alone: a path with no `..` in it is
///   never rewritten through a link.
/// * In a **relative** path `..` is kept verbatim — there is no base directory
///   to resolve it against — and an empty result becomes `.`.
/// * A leading `/private` is dropped when the shortened path exists, so the
///   panel shows `/tmp/x` rather than `/private/tmp/x` on systems where the
///   short forms are symlinks into `/private`.
pub fn standardizing(path: &str) -> String {
    let expanded = expanding_tilde(path);

    if !expanded.starts_with('/') {
        let parts: Vec<&str> = expanded
            .split('/')
            .filter(|c| !c.is_empty() && *c != ".")
            .collect();
        let joined = parts.join("/");
        return if joined.is_empty() {
            ".".to_string()
        } else {
            joined
        };
    }

    let resolved = if expanded.split('/').any(|c| c == "..") {
        resolving_symlinks(&expanded)
    } else {
        let parts: Vec<&str> = expanded
            .split('/')
            .filter(|c| !c.is_empty() && *c != ".")
            .collect();
        format!("/{}", parts.join("/"))
    };
    strip_private_prefix(&resolved)
}

/// Walk an absolute path component by component, following any symlink as it is
/// reached and popping a component for each `..`, so the result names the
/// directory `..` really leads to. Missing components are simply kept (and
/// popped by a later `..`); the follow loop is bounded so a symlink cycle cannot
/// spin forever.
fn resolving_symlinks(path: &str) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut hops = 0;

    for component in path.split('/') {
        match component {
            "" | "." => continue,
            ".." => {
                parts.pop();
            }
            name => {
                parts.push(name.to_string());
                while hops < 32 {
                    let current = format!("/{}", parts.join("/"));
                    let Ok(meta) = std::fs::symlink_metadata(&current) else {
                        break;
                    };
                    if !meta.file_type().is_symlink() {
                        break;
                    }
                    let Ok(target) = std::fs::read_link(&current) else {
                        break;
                    };
                    hops += 1;
                    let target = target.to_string_lossy().into_owned();
                    if target.starts_with('/') {
                        parts.clear();
                    } else {
                        parts.pop(); // the link itself; its target replaces it
                    }
                    for piece in target.split('/') {
                        match piece {
                            "" | "." => continue,
                            ".." => {
                                parts.pop();
                            }
                            other => parts.push(other.to_string()),
                        }
                    }
                }
            }
        }
    }
    format!("/{}", parts.join("/"))
}

/// Drop a leading `/private` when the shortened path still names something that
/// exists. On macOS `/tmp`, `/var` and `/etc` are symlinks into `/private`, so
/// this is what keeps the panel title showing the short form the user typed.
fn strip_private_prefix(path: &str) -> String {
    let Some(rest) = path.strip_prefix("/private") else {
        return path.to_string();
    };
    if !rest.starts_with('/') {
        return path.to_string(); // "/private" itself, or "/privateer/..."
    }
    if std::fs::symlink_metadata(rest).is_ok() {
        rest.to_string()
    } else {
        path.to_string()
    }
}
