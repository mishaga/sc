//! Local user and group accounts, read from the system databases via the POSIX
//! `getpwent`/`getgrent` family (works on both macOS and Linux).

use std::collections::BTreeSet;
use std::ffi::{CStr, CString};

/// All user account names, de-duplicated and sorted.
pub fn users() -> Vec<String> {
    let mut names = BTreeSet::new();
    unsafe {
        libc::setpwent();
        loop {
            let entry = libc::getpwent();
            if entry.is_null() {
                break;
            }
            let name = (*entry).pw_name;
            if !name.is_null() {
                names.insert(CStr::from_ptr(name).to_string_lossy().into_owned());
            }
        }
        libc::endpwent();
    }
    names.into_iter().collect()
}

/// All group names, de-duplicated and sorted.
pub fn groups() -> Vec<String> {
    let mut names = BTreeSet::new();
    unsafe {
        libc::setgrent();
        loop {
            let entry = libc::getgrent();
            if entry.is_null() {
                break;
            }
            let name = (*entry).gr_name;
            if !name.is_null() {
                names.insert(CStr::from_ptr(name).to_string_lossy().into_owned());
            }
        }
        libc::endgrent();
    }
    names.into_iter().collect()
}

/// Numeric id of a user account, or `None` if there is no such user.
pub fn uid_for_user(name: &str) -> Option<libc::uid_t> {
    let c = CString::new(name).ok()?;
    unsafe {
        let entry = libc::getpwnam(c.as_ptr());
        if entry.is_null() {
            None
        } else {
            Some((*entry).pw_uid)
        }
    }
}

/// Numeric id of a group, or `None` if there is no such group.
pub fn gid_for_group(name: &str) -> Option<libc::gid_t> {
    let c = CString::new(name).ok()?;
    unsafe {
        let entry = libc::getgrnam(c.as_ptr());
        if entry.is_null() {
            None
        } else {
            Some((*entry).gr_gid)
        }
    }
}

/// Account name for a numeric user id, or `None` if it cannot be resolved.
pub fn user_for_uid(uid: libc::uid_t) -> Option<String> {
    unsafe {
        let entry = libc::getpwuid(uid);
        if entry.is_null() || (*entry).pw_name.is_null() {
            return None;
        }
        Some(
            CStr::from_ptr((*entry).pw_name)
                .to_string_lossy()
                .into_owned(),
        )
    }
}

/// Group name for a numeric group id, or `None` if it cannot be resolved.
pub fn group_for_gid(gid: libc::gid_t) -> Option<String> {
    unsafe {
        let entry = libc::getgrgid(gid);
        if entry.is_null() || (*entry).gr_name.is_null() {
            return None;
        }
        Some(
            CStr::from_ptr((*entry).gr_name)
                .to_string_lossy()
                .into_owned(),
        )
    }
}

/// Name of the current effective user, or `None` if it can't be resolved.
pub fn current_user() -> Option<String> {
    user_for_uid(unsafe { libc::geteuid() })
}

/// Name of the current effective group, or `None` if it can't be resolved.
pub fn current_group() -> Option<String> {
    group_for_gid(unsafe { libc::getegid() })
}
