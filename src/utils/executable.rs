//! Looks up and launches console programs (used for the chosen file editor and
//! the command prompt).

use std::process::{Command, Stdio};

use super::fs_util;
use super::paths;

/// Absolute path of `name` if it is found as an executable on `PATH`, else
/// `None`. Already-absolute names are checked in place. Resolved before the TUI
/// is suspended so a missing editor becomes a notice rather than a blank screen.
pub fn find(name: &str) -> Option<String> {
    if name.contains('/') {
        return if fs_util::is_executable_file(name) {
            Some(name.to_string())
        } else {
            None
        };
    }
    let path = std::env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin:/usr/local/bin".to_string());
    for dir in path.split(':').filter(|d| !d.is_empty()) {
        let candidate = paths::join(dir, name);
        if fs_util::is_executable_file(&candidate) {
            return Some(candidate);
        }
    }
    None
}

/// Run `path` with `arguments`, inheriting this process's standard streams and
/// environment, and block until it exits. When `directory` is given the program
/// runs there. Returns false if it could not be launched.
///
/// The child deliberately stays in *our* process group, which is the terminal's
/// foreground group, so a full-screen editor can drive the terminal directly
/// instead of being stopped by SIGTTIN / SIGTTOU the instant it touches it.
/// (`std::process::Command` inherits the process group unless asked otherwise,
/// so never add `process_group()` here: the child would be stopped and we would
/// hang in the wait.) The caller is responsible for suspending / restoring the TUI around this.
pub fn run(path: &str, arguments: &[String], directory: Option<&str>) -> bool {
    let mut command = Command::new(path);
    command.args(arguments);
    if let Some(directory) = directory {
        command.current_dir(directory);
    }
    // Inherited by default, but stated explicitly: the child owns the terminal
    // for the duration of the call.
    command
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit());
    command.status().is_ok()
}

/// Run `path` with `arguments` non-interactively: standard output and error are
/// captured so the child cannot scribble on the TUI, and the call blocks until
/// it exits. Returns the exit status and whatever the child wrote to stderr (for
/// a failure notice), or `None` if it could not be launched. Unlike `run`, the
/// TUI stays up — use this for quick commands that need no terminal, like the
/// `touch` / `mkdir` shortcuts of the command prompt.
pub fn capture(path: &str, arguments: &[&str], directory: Option<&str>) -> Option<(i32, String)> {
    let mut command = Command::new(path);
    command.args(arguments);
    if let Some(directory) = directory {
        command.current_dir(directory);
    }
    let output = command.output().ok()?;
    let status = output.status.code().unwrap_or(-1);
    Some((status, String::from_utf8_lossy(&output.stderr).into_owned()))
}
