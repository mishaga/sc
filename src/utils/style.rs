//! ANSI text attributes used across the UI. Layout relies only on attributes
//! (reverse / bold / underline) so the terminal keeps the user's own colour
//! scheme; a few foreground colours are used sparingly to flag entry kinds and
//! status notices.

pub const REVERSE: &str = "\x1b[7m";
pub const BOLD: &str = "\x1b[1m";
pub const UNDERLINE: &str = "\x1b[4m";
pub const RESET: &str = "\x1b[0m";

pub const RED: &str = "\x1b[31m";
pub const GREEN: &str = "\x1b[32m";
/// ANSI yellow, the nearest to amber.
pub const AMBER: &str = "\x1b[33m";
pub const BLUE: &str = "\x1b[34m";
/// ANSI magenta, the nearest to purple.
pub const PURPLE: &str = "\x1b[35m";
