//! Low-level terminal handling: raw mode, key decoding, size queries and ANSI
//! escape-sequence helpers. Works on both macOS and Linux.
//!
//! No colours are ever emitted from here — only text attributes (reverse /
//! bold / underline). This way the terminal keeps the user's own colour scheme
//! (e.g. black background, grey text).

use std::sync::atomic::{AtomicBool, Ordering};

/// A key event read from the terminal in raw mode.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Key {
    Tab,
    Enter,
    Backspace,
    Escape,
    Up,
    Down,
    /// Shift+↑ / Shift+↓ — extend the panel selection while moving.
    ShiftUp,
    ShiftDown,
    Left,
    Right,
    PageUp,
    PageDown,
    Home,
    End,
    Insert,
    /// F1…F12.
    Function(u8),
    /// A typed character (ASCII or full Unicode).
    Char(char),
    /// Ctrl+letter or Ctrl+digit, e.g. `Ctrl('s')`, `Ctrl('1')`.
    Ctrl(char),
    /// Terminal window resized (SIGWINCH).
    Resize,
    /// stdin closed.
    Eof,
    Unknown,
}

/// Set by the SIGWINCH handler when the terminal is resized; consumed on the
/// main thread. An atomic is the only thing safe to write from a handler.
static TERMINAL_RESIZED: AtomicBool = AtomicBool::new(false);

extern "C" fn handle_window_resize(_signal: libc::c_int) {
    TERMINAL_RESIZED.store(true, Ordering::SeqCst);
}

/// Escape sequence that parks the cursor at `row`, `col` (both 1-based).
///
/// A free function rather than a method: it depends on nothing the terminal
/// owns, and the render code calls it while other parts of the app are already
/// borrowed.
pub fn move_cursor(row: usize, col: usize) -> String {
    format!("\x1b[{row};{col}H")
}

/// Write a string straight to the terminal, bypassing any buffering, so a frame
/// reaches the screen as one uninterrupted burst.
fn write_out(s: &str) {
    let bytes = s.as_bytes();
    let mut written = 0;
    while written < bytes.len() {
        // SAFETY: writing `len - written` bytes from a valid slice offset.
        let n = unsafe {
            libc::write(
                libc::STDOUT_FILENO,
                bytes[written..].as_ptr() as *const libc::c_void,
                bytes.len() - written,
            )
        };
        if n <= 0 {
            // EINTR (a signal landed mid-write) is worth retrying; anything else
            // means the terminal is gone and there is nothing useful to do.
            if n < 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {
                continue;
            }
            break;
        }
        written += n as usize;
    }
}

pub struct Terminal {
    original: libc::termios,
    pub rows: usize,
    pub cols: usize,
}

impl Terminal {
    pub fn new() -> Self {
        Terminal {
            original: unsafe { std::mem::zeroed() },
            rows: 24,
            cols: 80,
        }
    }

    // MARK: - Raw mode

    pub fn enable_raw_mode(&mut self) {
        unsafe {
            libc::tcgetattr(libc::STDIN_FILENO, &mut self.original);
            let mut raw = self.original;
            raw.c_lflag &= !(libc::ECHO | libc::ICANON | libc::ISIG | libc::IEXTEN);
            raw.c_iflag &= !(libc::IXON | libc::ICRNL | libc::BRKINT | libc::INPCK | libc::ISTRIP);
            raw.c_oflag &= !libc::OPOST;
            raw.c_cflag |= libc::CS8;
            raw.c_cc[libc::VMIN] = 1; // block until at least one byte
            raw.c_cc[libc::VTIME] = 0; // no inter-byte timeout
            libc::tcsetattr(libc::STDIN_FILENO, libc::TCSAFLUSH, &raw);
        }
    }

    pub fn disable_raw_mode(&self) {
        unsafe {
            libc::tcsetattr(libc::STDIN_FILENO, libc::TCSAFLUSH, &self.original);
        }
    }

    // MARK: - Resize (SIGWINCH)

    /// Start reacting to terminal resizes. A resize then either interrupts a
    /// blocking `read_key` (which returns `Key::Resize`) or is reported by
    /// `consume_resize()` for resizes that land between reads.
    pub fn observe_resize(&self) {
        // Install via sigaction without SA_RESTART so SIGWINCH interrupts a
        // blocking read()/poll() with EINTR (rather than transparently
        // restarting it), letting read_key() report the resize promptly.
        unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = handle_window_resize as *const () as usize;
            libc::sigemptyset(&mut action.sa_mask);
            action.sa_flags = 0;
            libc::sigaction(libc::SIGWINCH, &action, std::ptr::null_mut());
        }
    }

    pub fn stop_observing_resize(&self) {
        unsafe {
            libc::signal(libc::SIGWINCH, libc::SIG_DFL);
        }
    }

    /// Returns true once if a resize happened since the last call.
    pub fn consume_resize(&self) -> bool {
        TERMINAL_RESIZED.swap(false, Ordering::SeqCst)
    }

    // MARK: - Screen lifecycle

    pub fn enter_alt_screen(&self) {
        write_out("\x1b[?1049h");
    }

    pub fn leave_alt_screen(&self) {
        write_out("\x1b[?1049l");
    }

    pub fn hide_cursor(&self) {
        write_out("\x1b[?25l");
    }

    pub fn show_cursor(&self) {
        write_out("\x1b[?25h");
    }

    /// Ask the terminal to report key combos that have no classic byte encoding
    /// (Ctrl+1, Ctrl+3, …): the kitty keyboard protocol ("disambiguate escape
    /// codes", flag 1) and xterm's modifyOtherKeys. Each terminal honours the
    /// scheme it knows and ignores the other; `read_key()` decodes both
    /// resulting formats (`CSI code;mods u` and `CSI 27;mods;code ~`). Terminals
    /// that support neither (e.g. macOS Terminal.app) still deliver the classic
    /// control bytes, which cover Ctrl+letters and Ctrl+2/4/5/6/7.
    ///
    /// modifyOtherKeys is requested at level **2**, not 1, and the difference is
    /// the whole reason Ctrl+3 works. Level 1 only reports combos that have no
    /// legacy encoding — so Ctrl+1 arrives as an escape sequence, but Ctrl+3
    /// keeps its legacy byte, which is `0x1B`: the very same byte the Escape key
    /// sends, making the two impossible to tell apart. Level 2 reports modified
    /// keys as escape sequences even when a legacy code exists, so Ctrl+3 comes
    /// through as `CSI 27;5;51 ~`. Ctrl+letters and Ctrl+2/4/5/6 then also
    /// arrive as sequences rather than control bytes; `read_key()` handles both,
    /// so nothing else changes.
    pub fn enable_enhanced_keys(&self) {
        write_out("\x1b[>1u\x1b[>4;2m");
    }

    /// Undo `enable_enhanced_keys()` (pop the kitty flags, reset
    /// modifyOtherKeys) so the shell gets the terminal back in its default
    /// keyboard mode.
    pub fn disable_enhanced_keys(&self) {
        write_out("\x1b[<u\x1b[>4;0m");
    }

    /// Hand the terminal to an external full-screen program (e.g. a file
    /// editor): restore cooked mode and the main screen and stop intercepting
    /// resizes, so the program has full control. Pair with `resume()`.
    pub fn suspend(&self) {
        self.stop_observing_resize();
        self.disable_enhanced_keys();
        self.show_cursor();
        self.leave_alt_screen();
        self.disable_raw_mode();
    }

    /// Retake the terminal after `suspend()`: raw mode, alt screen, hidden
    /// cursor and resize handling, as during normal operation. The caller then
    /// repaints.
    pub fn resume(&mut self) {
        self.enable_raw_mode();
        self.enter_alt_screen();
        self.hide_cursor();
        self.enable_enhanced_keys();
        self.observe_resize();
    }

    pub fn update_size(&mut self) {
        let mut ws: libc::winsize = unsafe { std::mem::zeroed() };
        let ok = unsafe { libc::ioctl(libc::STDOUT_FILENO, libc::TIOCGWINSZ as _, &mut ws) };
        if ok == 0 && ws.ws_row > 0 && ws.ws_col > 0 {
            self.rows = ws.ws_row as usize;
            self.cols = ws.ws_col as usize;
        }
    }

    // MARK: - Output

    /// Write a full pre-built frame in one shot to minimise flicker.
    pub fn present(&self, frame: &str) {
        let mut out = String::with_capacity(frame.len() + 4);
        out.push_str("\x1b[0m");
        out.push_str(frame);
        write_out(&out);
    }

    /// Write arbitrary text to the terminal (used for the banner and footer
    /// around an interactive command, once the TUI has been suspended).
    pub fn write(&self, s: &str) {
        write_out(s);
    }

    // MARK: - Input

    fn read_byte(&self) -> Option<u8> {
        let mut b: u8 = 0;
        let n = unsafe {
            libc::read(
                libc::STDIN_FILENO,
                &mut b as *mut u8 as *mut libc::c_void,
                1,
            )
        };
        if n == 1 { Some(b) } else { None }
    }

    /// True if there is input pending within `timeout_ms` milliseconds.
    fn input_ready(&self, timeout_ms: i32) -> bool {
        let mut pfd = libc::pollfd {
            fd: libc::STDIN_FILENO,
            events: libc::POLLIN,
            revents: 0,
        };
        let n = unsafe { libc::poll(&mut pfd, 1, timeout_ms) };
        n > 0 && (pfd.revents & libc::POLLIN) != 0
    }

    /// Read a key only if one arrives within `timeout_ms`, else `None`. Used to
    /// poll for a cancel key during a long operation without blocking it.
    pub fn read_key_if_ready(&self, timeout_ms: i32) -> Option<Key> {
        if self.input_ready(timeout_ms) {
            Some(self.read_key())
        } else {
            None
        }
    }

    /// Read and decode a single key press (blocking).
    pub fn read_key(&self) -> Key {
        let mut b: u8 = 0;
        let n = unsafe {
            libc::read(
                libc::STDIN_FILENO,
                &mut b as *mut u8 as *mut libc::c_void,
                1,
            )
        };
        if n == 0 {
            return Key::Eof; // stdin closed
        }
        if n < 0 {
            // Interrupted (e.g. SIGWINCH) or a transient error.
            if TERMINAL_RESIZED.swap(false, Ordering::SeqCst) {
                return Key::Resize;
            }
            return Key::Unknown;
        }
        match b {
            0x00 => Key::Ctrl('2'), // NUL: Ctrl-2 (also Ctrl-Space) classically
            0x09 => Key::Tab,
            0x0A | 0x0D => Key::Enter,
            0x7F => Key::Backspace, // DEL — what modern terminals send for Backspace
            0x1B => self.read_escape_sequence(),
            0x01..=0x1A => {
                // Classic control letters: Ctrl-A … Ctrl-Z (Tab/Enter caught
                // above). 0x08 lands here as Ctrl('h'); terminals whose
                // Backspace sends 0x08 instead of DEL are covered by TextField
                // treating Ctrl-H as erase.
                Key::Ctrl((0x60 + b) as char)
            }
            0x1C..=0x1F => {
                // FS/GS/RS/US: what most terminals send for Ctrl-4 … Ctrl-7.
                Key::Ctrl((b + 0x18) as char)
            }
            _ => self.decode_text(b),
        }
    }

    /// Decode a typed character from `first` plus any UTF-8 continuation bytes,
    /// so input in any language (Cyrillic, CJK, Arabic, …) becomes one key.
    fn decode_text(&self, first: u8) -> Key {
        if first < 0x80 {
            // Printable ASCII becomes a character; other control bytes are ignored.
            return if first >= 0x20 {
                Key::Char(first as char)
            } else {
                Key::Unknown
            };
        }
        // Multi-byte UTF-8: the lead byte encodes how many bytes follow.
        let extra = if first & 0xE0 == 0xC0 {
            1
        } else if first & 0xF0 == 0xE0 {
            2
        } else if first & 0xF8 == 0xF0 {
            3
        } else {
            return Key::Unknown; // stray continuation or invalid lead byte
        };

        let mut bytes = vec![first];
        for _ in 0..extra {
            // Continuation bytes arrive together with the lead byte; bail if not.
            if !self.input_ready(50) {
                return Key::Unknown;
            }
            match self.read_byte() {
                Some(cont) if cont & 0xC0 == 0x80 => bytes.push(cont),
                _ => return Key::Unknown,
            }
        }
        match std::str::from_utf8(&bytes)
            .ok()
            .and_then(|s| s.chars().next())
        {
            Some(ch) => Key::Char(ch),
            None => Key::Unknown,
        }
    }

    fn read_escape_sequence(&self) -> Key {
        // A lone ESC with nothing following.
        if !self.input_ready(30) {
            return Key::Escape;
        }
        let Some(b1) = self.read_byte() else {
            return Key::Escape;
        };

        if b1 == 0x4F {
            // SS3: many terminals (incl. macOS Terminal, iTerm2, xterm) send
            // F1-F4 as ESC O P/Q/R/S rather than CSI.
            let Some(b2) = self.read_byte() else {
                return Key::Escape;
            };
            return match b2 {
                0x41 => Key::Up,
                0x42 => Key::Down,
                0x43 => Key::Right,
                0x44 => Key::Left,
                0x48 => Key::Home,
                0x46 => Key::End,
                0x50..=0x53 => Key::Function(b2 - 0x4F),
                _ => Key::Unknown,
            };
        }
        if b1 != 0x5B {
            return Key::Escape; // not CSI: treat as a lone ESC
        }

        // CSI: parameter bytes (digits, ';', ':', …) followed by one final byte.
        let mut params = String::new();
        let mut final_byte: u8 = 0;
        while self.input_ready(30) {
            let Some(nb) = self.read_byte() else { break };
            if (0x30..=0x3F).contains(&nb) {
                params.push(nb as char);
            } else {
                final_byte = nb;
                break;
            }
        }

        // A modified arrow arrives as `CSI 1;m A/B` (xterm and kitty alike,
        // `m` = 1 + Shift 1 / Alt 2 / Ctrl 4). Only plain Shift means anything
        // to us — Shift+↑/↓ extends the panel selection.
        let shifted = csi_numbers(&params).get(1) == Some(&2);
        match final_byte {
            0x41 if shifted => Key::ShiftUp,
            0x42 if shifted => Key::ShiftDown,
            0x41 => Key::Up,
            0x42 => Key::Down,
            0x43 => Key::Right,
            0x44 => Key::Left,
            0x48 => Key::Home,
            0x46 => Key::End,
            0x50..=0x53 => Key::Function(final_byte - 0x4F), // CSI 1;n P..S = F1-F4
            0x7E => map_csi_tilde(&params),                  // '~'
            0x75 => map_csi_u(&params),                      // 'u' (kitty / CSI-u)
            _ => Key::Unknown,
        }
    }
}

/// Numbers in a CSI parameter string: "27;5;49" → [27, 5, 49]. Kitty may attach
/// sub-parameters with ':' (e.g. shifted key, event type) — only the leading
/// number of each field matters here.
fn csi_numbers(params: &str) -> Vec<i32> {
    params
        .split(';')
        .map(|field| {
            field
                .split(':')
                .next()
                .unwrap_or("")
                .parse::<i32>()
                .unwrap_or(0)
        })
        .collect()
}

/// A `CSI … ~` sequence: legacy navigation/function keys by their first number,
/// plus xterm's modifyOtherKeys report `CSI 27;mods;code ~` for combos with no
/// classic encoding (this is how Ctrl+1 / Ctrl+3 arrive).
fn map_csi_tilde(params: &str) -> Key {
    let nums = csi_numbers(params);
    if nums.len() >= 3 && nums[0] == 27 {
        return modified_key(nums[2], nums[1]);
    }
    match nums.first().copied() {
        Some(1) => Key::Home,
        Some(2) => Key::Insert,
        Some(4) => Key::End,
        Some(5) => Key::PageUp,
        Some(6) => Key::PageDown,
        Some(11) => Key::Function(1),
        Some(12) => Key::Function(2),
        Some(13) => Key::Function(3),
        Some(14) => Key::Function(4),
        Some(15) => Key::Function(5),
        Some(17) => Key::Function(6),
        Some(18) => Key::Function(7),
        Some(19) => Key::Function(8),
        Some(20) => Key::Function(9),
        Some(21) => Key::Function(10),
        Some(23) => Key::Function(11),
        Some(24) => Key::Function(12),
        _ => Key::Unknown,
    }
}

/// A `CSI code;mods u` sequence (kitty keyboard protocol / xterm CSI-u). With
/// the "disambiguate" flag on, the terminal reports Esc and every Ctrl combo
/// this way instead of as raw control bytes.
fn map_csi_u(params: &str) -> Key {
    let nums = csi_numbers(params);
    let Some(&code) = nums.first() else {
        return Key::Unknown;
    };
    let mods = if nums.len() > 1 { nums[1] } else { 1 };
    modified_key(code, mods)
}

/// A key `code` (Unicode codepoint) reported with a modifier bitmask
/// (`mods` = 1 + Shift 1 / Alt 2 / Ctrl 4): only plain Ctrl combos on printable
/// ASCII are meaningful to us; everything else is ignored.
fn modified_key(code: i32, mods: i32) -> Key {
    if mods <= 1 {
        return plain_key(code);
    }
    if mods != 5 || !(0x20..=0x7E).contains(&code) {
        return Key::Unknown;
    }
    let lower = if (0x41..=0x5A).contains(&code) {
        code + 0x20
    } else {
        code
    };
    Key::Ctrl(lower as u8 as char)
}

/// A key reported through one of the escape formats with **no** modifier held.
///
/// Both schemes are asked only to disambiguate modified keys, so in practice
/// this covers Esc (the one key the kitty protocol always reports this way).
/// Typed characters are mapped too, so that a terminal reporting more
/// aggressively than requested — or one left in a louder mode by a program that
/// exited without restoring it — still delivers usable input instead of
/// swallowing every keystroke.
fn plain_key(code: i32) -> Key {
    match code {
        27 => Key::Escape,
        13 => Key::Enter,
        9 => Key::Tab,
        127 => Key::Backspace,
        c if c >= 0x20 && c != 0x7F => match char::from_u32(c as u32) {
            Some(ch) => Key::Char(ch),
            None => Key::Unknown,
        },
        _ => Key::Unknown,
    }
}
