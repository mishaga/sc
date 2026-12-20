//! String helpers for fixed-width terminal layout. Widths are measured in
//! `char` count, which is correct for the typical ASCII / single-width content
//! shown here.

/// Pad with trailing spaces, or truncate with a trailing `~`, to exactly `width`.
pub fn fit(s: &str, width: usize) -> String {
    if width == 0 {
        return String::new();
    }
    let chars: Vec<char> = s.chars().collect();
    if chars.len() > width {
        if width == 1 {
            return "~".to_string();
        }
        let mut out: String = chars[..width - 1].iter().collect();
        out.push('~');
        return out;
    }
    let mut out = s.to_string();
    out.push_str(&" ".repeat(width - chars.len()));
    out
}

/// Like `fit`, but when too long keeps the RIGHTMOST characters and marks the
/// cut with a leading `...`. Use for paths, where the tail (the current
/// directory) matters more than the root.
pub fn fit_tail(s: &str, width: usize) -> String {
    if width == 0 {
        return String::new();
    }
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= width {
        let mut out = s.to_string();
        out.push_str(&" ".repeat(width - chars.len()));
        return out;
    }
    const ELLIPSIS: &str = "...";
    if width <= ELLIPSIS.len() {
        return chars[chars.len() - width..].iter().collect();
    }
    let keep = width - ELLIPSIS.len();
    let mut out = ELLIPSIS.to_string();
    out.extend(&chars[chars.len() - keep..]);
    out
}

/// Left-justify (pad right) to `width`, truncating with `~` if needed.
pub fn pad(s: &str, width: usize) -> String {
    fit(s, width)
}

/// Right-justify (pad left) to `width`, keeping the rightmost characters if too
/// long.
pub fn rjust(s: &str, width: usize) -> String {
    if width == 0 {
        return String::new();
    }
    let chars: Vec<char> = s.chars().collect();
    if chars.len() >= width {
        return chars[chars.len() - width..].iter().collect();
    }
    let mut out = " ".repeat(width - chars.len());
    out.push_str(s);
    out
}

/// Number of display columns `s` occupies (its `char` count).
pub fn width(s: &str) -> usize {
    s.chars().count()
}

/// A run of `n` spaces (never negative — callers pass saturating differences).
pub fn spaces(n: usize) -> String {
    " ".repeat(n)
}
