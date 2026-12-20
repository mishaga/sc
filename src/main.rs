//! `sc` — a two-panel terminal file manager (à la Norton Commander).

mod app;
mod archive_reader;
mod components;
mod dialogs;
mod file_item;
mod file_viewer;
mod panel;
mod terminal;
mod utils;
mod version;

use app::App;

/// Best-effort terminal restore if the process is terminated externally. Only
/// async-signal-safe calls are used: a direct write and `_exit`.
extern "C" fn handle_terminate(_signal: libc::c_int) {
    const RESTORE: &[u8] = b"\x1b[?25h\x1b[?1049l";
    unsafe {
        libc::write(
            libc::STDOUT_FILENO,
            RESTORE.as_ptr() as *const libc::c_void,
            RESTORE.len(),
        );
        libc::_exit(0);
    }
}

fn main() {
    // Handle informational flags before touching the TTY, so `sc --version`
    // works even when stdout is piped or redirected.
    if std::env::args()
        .skip(1)
        .any(|arg| arg == "--version" || arg == "-v")
    {
        println!("sc {}", version::CURRENT);
        return;
    }

    unsafe {
        libc::signal(libc::SIGTERM, handle_terminate as *const () as usize);
    }

    App::new().run();
}
