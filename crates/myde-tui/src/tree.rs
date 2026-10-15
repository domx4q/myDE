//! Tree panel: project tree on the left, notes on the right.

use crate::shapes::{self, Shape};
use crate::theme::Theme;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};

pub struct TreeRow<'a> {
    pub depth: usize,
    pub name: &'a str,
    pub dir: bool,
    pub expanded: bool,
    pub dimmed: bool,
    /// Name color (Git state).
    pub color: Option<Color>,
}

pub struct TreeView<'a> {
    /// Header text, e.g. "Projekt".
    pub title: &'a str,
    /// Border on the left (panel on the right side of the screen) instead of the right.
    pub border_left: bool,
    pub rows: &'a [TreeRow<'a>],
    pub selected: usize,
    pub focused: bool,
    /// Row of the active editor tab's file.
    pub active: Option<usize>,
    /// Speed search text (shown in the header).
    pub speed: &'a str,
    /// First visible row of the previous frame.
    pub first: usize,
}

/// Column of the `▸`/`▾` marker of a row at `depth`.
pub fn tree_marker_x(area: Rect, depth: usize) -> u16 {
    area.x + 1 + 2 * depth as u16
}

/// Draws the panel; returns the first visible row.
pub fn render_tree(buf: &mut Buffer, area: Rect, v: &TreeView, theme: &Theme) -> usize {
    let style = Style::default().bg(theme.gutter_bg).fg(theme.fg);
    buf.set_style(area, style);
    if area.width < 2 || area.height == 0 {
        return v.first;
    }
    let (bx, area) = if v.border_left {
        (area.x, Rect::new(area.x + 1, area.y, area.width - 1, area.height))
    } else {
        (area.right() - 1, Rect::new(area.x, area.y, area.width - 1, area.height))
    };
    let w = area.width;
    for y in area.y..area.bottom() {
        buf.set_string(bx, y, "│", style.fg(theme.dialog_border));
    }
    let head = if v.speed.is_empty() { format!(" {}", v.title) } else { format!(" Suche: {}", v.speed) };
    let hs =
        if v.focused { style.bg(theme.tab_active_bg).add_modifier(Modifier::BOLD) } else { style.bg(theme.tab_bg) };
    buf.set_stringn(area.x, area.y, format!("{head:<0$}", w as usize), w as usize, hs);
    let body = area.height.saturating_sub(1) as usize;
    if body == 0 {
        return v.first;
    }
    let sel = v.selected.min(v.rows.len().saturating_sub(1));
    let first = if sel < v.first {
        sel
    } else if sel >= v.first + body {
        sel + 1 - body
    } else {
        v.first
    };
    for (row, (i, r)) in v.rows.iter().enumerate().skip(first).take(body).enumerate() {
        let y = area.y + 1 + row as u16;
        let bg = match (i == sel, v.focused) {
            (true, true) => theme.selection,
            (true, false) => theme.current_line,
            _ => theme.gutter_bg,
        };
        if i == sel {
            shapes::record(Shape::Pick { area: Rect::new(area.x, y, w, 1), base: theme.gutter_bg, fill: bg });
        }
        let mut s = style.bg(bg);
        if r.dimmed {
            s = s.fg(theme.gutter_fg);
        } else if let Some(c) = r.color {
            s = s.fg(c);
        }
        if v.active == Some(i) {
            s = s.add_modifier(Modifier::BOLD);
        }
        buf.set_stringn(area.x, y, " ".repeat(w as usize), w as usize, s);
        let marker = match (r.dir, r.expanded) {
            (true, true) => "▾ ",
            (true, false) => "▸ ",
            _ => "  ",
        };
        let x = tree_marker_x(area, r.depth);
        if x < area.x + w {
            let room = (area.x + w - x) as usize;
            buf.set_stringn(x, y, format!("{marker}{}", r.name), room, s);
        }
    }
    first
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::buffer_lines;

    fn rows() -> Vec<TreeRow<'static>> {
        vec![
            TreeRow { depth: 0, name: "proj", dir: true, expanded: true, dimmed: false, color: None },
            TreeRow { depth: 1, name: "build", dir: true, expanded: false, dimmed: true, color: None },
            TreeRow { depth: 1, name: "src", dir: true, expanded: true, dimmed: false, color: None },
            TreeRow { depth: 2, name: "main.c", dir: false, expanded: false, dimmed: false, color: Some(Color::Blue) },
        ]
    }

    #[test]
    fn draws_header_markers_indent_and_selection() {
        let area = Rect::new(0, 0, 24, 6);
        let mut buf = Buffer::empty(area);
        let r = rows();
        let v = TreeView {
            title: "Projekt",
            border_left: false,
            rows: &r,
            selected: 3,
            focused: true,
            active: Some(3),
            speed: "",
            first: 0,
        };
        let first = render_tree(&mut buf, area, &v, &Theme::darcula());
        let l = buffer_lines(&buf);
        assert!(l[0].contains("Projekt"), "{l:?}");
        assert!(l[1].starts_with(" ▾ proj"), "{l:?}");
        assert!(l[2].starts_with("   ▸ build"), "{l:?}");
        assert!(l[4].starts_with("       main.c"), "{l:?}");
        assert!(l[1].ends_with('│'));
        assert_eq!(first, 0);
        assert_eq!(buf[(8, 4)].bg, Theme::darcula().selection);
        assert_eq!(buf[(6, 2)].fg, Theme::darcula().gutter_fg, "dimmed");
        assert_eq!(buf[(8, 4)].fg, Color::Blue, "Git color");
        assert_eq!(tree_marker_x(area, 1), 3);
    }

    #[test]
    fn keeps_the_selection_visible_and_stable() {
        let area = Rect::new(0, 0, 20, 3); // header + 2 rows
        let r = rows();
        let mut buf = Buffer::empty(area);
        let v = TreeView {
            title: "Projekt",
            border_left: false,
            rows: &r,
            selected: 3,
            focused: false,
            active: None,
            speed: "ma",
            first: 0,
        };
        assert_eq!(render_tree(&mut buf, area, &v, &Theme::darcula()), 2);
        assert!(buffer_lines(&buf)[0].contains("Suche: ma"));
        let v = TreeView { first: 2, selected: 2, ..v };
        assert_eq!(render_tree(&mut buf, area, &v, &Theme::darcula()), 2, "no jump while visible");
        for (w, h) in [(0, 0), (3, 1), (5, 2)] {
            render_tree(&mut Buffer::empty(Rect::new(0, 0, w, h)), Rect::new(0, 0, w, h), &v, &Theme::darcula());
        }
    }

    #[test]
    fn left_border_panel_for_the_notes() {
        let area = Rect::new(10, 0, 20, 4);
        let mut buf = Buffer::empty(Rect::new(0, 0, 30, 4));
        let r = rows();
        let v = TreeView {
            title: "Notizen",
            border_left: true,
            rows: &r,
            selected: 0,
            focused: false,
            active: None,
            speed: "",
            first: 0,
        };
        render_tree(&mut buf, area, &v, &Theme::darcula());
        let l = buffer_lines(&buf);
        assert_eq!(l[0][10..].trim_end(), "│ Notizen");
        assert!(l[1][10..].starts_with("│ ▾ proj"), "{l:?}");
    }

    #[test]
    fn control_characters_in_names_never_reach_the_terminal() {
        let area = Rect::new(0, 0, 30, 3);
        let mut buf = Buffer::empty(area);
        let r = vec![TreeRow {
            depth: 0,
            name: "a\x1b]0;x\x07b\u{9b}c.md",
            dir: false,
            expanded: false,
            dimmed: false,
            color: None,
        }];
        let v = TreeView {
            title: "Notizen\x1b[2J",
            border_left: true,
            rows: &r,
            selected: 0,
            focused: true,
            active: None,
            speed: "",
            first: 0,
        };
        render_tree(&mut buf, area, &v, &Theme::darcula());
        for y in 0..3 {
            for x in 0..30 {
                assert!(!buf[(x, y)].symbol().chars().any(char::is_control), "({x},{y})");
            }
        }
    }
}
