//! myDE terminal UI building blocks (rendering functions, input normalization).

pub mod chrome;
pub mod console;
pub mod debugwin;
pub mod editor;
pub mod field;
pub mod findpath;
pub mod goto;
pub mod graphics;
pub mod input;
pub mod overlays;
pub mod picture;
pub mod popups;
pub mod reading;
pub mod shapes;
pub mod termcolor;
pub mod termkeys;
pub mod theme;
pub mod toolwin;
pub mod tree;
pub mod vcs;
pub mod view;

use ratatui::buffer::Buffer;

/// `s` for a single screen row: line breaks (rustc's "mismatched types\nexpected …", gcc
/// notes) become " · " instead of vanishing and gluing the words together.
pub fn one_line(s: &str) -> std::borrow::Cow<'_, str> {
    if !s.contains(['\n', '\r']) {
        return s.into();
    }
    let parts: Vec<&str> = s.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    parts.join(" · ").into()
}

/// Buffer content as one string per row (symbols only).
pub fn buffer_lines(buf: &Buffer) -> Vec<String> {
    let a = buf.area;
    (a.y..a.bottom()).map(|y| (a.x..a.right()).map(|x| buf[(x, y)].symbol()).collect()).collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn line_breaks_become_separators() {
        assert_eq!(super::one_line("plain"), "plain");
        assert_eq!(
            super::one_line("mismatched types\nexpected `String`, found `i32`\r\n\n"),
            "mismatched types · expected `String`, found `i32`"
        );
    }
}
