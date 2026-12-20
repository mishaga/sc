//! Compact timestamp formatting for the optional Created / Modified columns.

use std::time::{SystemTime, UNIX_EPOCH};

/// Visible width of a formatted timestamp (`yyyy-MM-dd HH:mm`), so the columns
/// can be sized without formatting every row twice.
pub const WIDTH: usize = 16;

/// The timestamp for `time`, or `-` when it is unknown (e.g. an entry inside an
/// archive, where no per-file date is read).
///
/// A fixed numeric format that does not vary by region, rendered in the local
/// time zone via `localtime_r` — stable to sort by eye and always exactly
/// `WIDTH` columns wide.
pub fn compact(time: Option<SystemTime>) -> String {
    let Some(time) = time else {
        return "-".to_string();
    };
    let secs = match time.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs() as i64,
        Err(e) => -(e.duration().as_secs() as i64), // before 1970
    };
    // Inferred from `localtime_r`'s own parameter type rather than spelled out:
    // the width of `time_t` differs between platforms (and libc deprecates its
    // musl alias), so letting the call decide keeps this correct everywhere.
    let raw = secs as _;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: `raw` and `tm` are valid, distinct pointers for the call's duration.
    if unsafe { libc::localtime_r(&raw, &mut tm) }.is_null() {
        return "-".to_string();
    }
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}",
        tm.tm_year + 1900,
        tm.tm_mon + 1,
        tm.tm_mday,
        tm.tm_hour,
        tm.tm_min
    )
}
