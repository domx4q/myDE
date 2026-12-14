//! Find bar, prompts, message boxes and list dialogs with diff preview.

use crate::field::TextField;
use crate::shapes::{self, Shape};
use crate::theme::Theme;
use myde_core::diff::{DiffLine, Tag};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

pub struct FindBar<'a> {
    pub query: &'a TextField,
    pub replace: Option<&'a TextField>,
    pub focus_replace: bool,
    /// The bar has the keys (no tool window took them): only then a field shows the focus color.
    pub focused: bool,
    pub case_sensitive: bool,
    pub whole_words: bool,
    pub regex: bool,
    pub current: Option<usize>,
    pub total: usize,
    pub error: Option<&'a str>,
}

pub(crate) fn dialog(theme: &Theme) -> Style {
    Style::default().bg(theme.dialog_bg).fg(theme.fg)
}

/// Frame color of an input field for a graphical front end.
pub(crate) fn focus(theme: &Theme, focused: bool) -> Color {
    if focused { theme.accent } else { theme.dialog_border }
}

/// Draws `text` from (`x`, `y`) into at most `w` cells, each char in `style(char index)`; returns
/// the cells used. Widths count cells (CJK = 2); a tab is one blank, marks without width are left out.
pub(crate) fn put_chars(
    buf: &mut Buffer,
    (x, y): (u16, u16),
    w: u16,
    text: &str,
    style: impl Fn(usize) -> Style,
) -> u16 {
    use unicode_width::UnicodeWidthChar;
    let mut used = 0;
    for (i, c) in text.chars().enumerate() {
        let c = if c == '\t' { ' ' } else { c };
        let cw = c.width().unwrap_or(0) as u16;
        if cw == 0 {
            continue;
        }
        if used + cw > w {
            break;
        }
        buf.set_stringn(x + used, y, c.encode_utf8(&mut [0; 4]), cw as usize, style(i));
        used += cw;
    }
    used
}

/// Draws `label` + field text; returns the cursor x position.
pub(crate) fn field(
    buf: &mut Buffer,
    (x, y, w): (u16, u16, u16),
    label: &str,
    f: &TextField,
    style: Style,
    focus: Color,
) -> u16 {
    buf.set_stringn(x, y, label, w as usize, style);
    let lw = label.chars().count() as u16;
    if w > lw {
        shapes::record(Shape::Field { area: Rect::new(x + lw, y, w - lw, 1), color: focus });
    }
    let bold = style.add_modifier(Modifier::BOLD);
    let room = w.saturating_sub(lw) as usize;
    let (shown, skip, at) = f.view(room);
    buf.set_stringn(x + lw, y, &shown, room, bold);
    if f.selected {
        // A selection that starts left of the scrolled text is shown from the field's start.
        let from = f.sel_from.max(skip);
        let before: String = f.text.chars().skip(skip).take(from - skip).collect();
        let sx = unicode_width::UnicodeWidthStr::width(before.as_str());
        let sel: String = f.text.chars().skip(from).take(f.cursor.saturating_sub(from)).collect();
        if sx < room {
            buf.set_stringn(x + lw + sx as u16, y, &sel, room - sx, bold.add_modifier(Modifier::REVERSED));
        }
    }
    // A label wider than the field (tiny window) must not put the cursor past it.
    (x + lw + (at as u16).min(w.saturating_sub(lw + 1))).min(x + w.saturating_sub(1))
}

pub fn render_find_bar(buf: &mut Buffer, area: Rect, fb: &FindBar, theme: &Theme) -> (u16, u16) {
    let style = dialog(theme);
    buf.set_style(area, style);
    if area.width == 0 || area.height == 0 {
        return (area.x, area.y);
    }
    let flag = |on: bool, label: &str| {
        (
            label.to_string(),
            if on { Style::default().bg(theme.selection).fg(theme.fg) } else { style.fg(theme.gutter_fg) },
        )
    };
    let status = match (fb.error, fb.total) {
        (Some(e), _) => e.lines().next().unwrap_or("").to_string(),
        (None, 0) => "0 Treffer".into(),
        (None, n) => format!("{}/{n}", fb.current.map_or(0, |c| c + 1)),
    };
    let right = [
        flag(fb.case_sensitive, " Aa "),
        flag(fb.whole_words, " W "),
        flag(fb.regex, " .* "),
        (format!("  {status} "), if fb.error.is_some() { style.fg(theme.error) } else { style }),
    ];
    let rw: u16 = right.iter().map(|r| r.0.chars().count() as u16).sum();
    let fw = area.width.saturating_sub(rw + 1);
    let (query_focus, replace_focus) = (fb.focused && !fb.focus_replace, fb.focused && fb.focus_replace);
    let mut cursor =
        (field(buf, (area.x, area.y, fw), " Suchen:   ", fb.query, style, focus(theme, query_focus)), area.y);
    // In a bar narrower than the flags they start at its left edge, never left of it.
    let mut x = area.right().saturating_sub(rw).max(area.x);
    for (t, s) in &right {
        buf.set_stringn(x, area.y, t, area.right().saturating_sub(x) as usize, *s);
        x = x.saturating_add(t.chars().count() as u16);
    }
    if let (Some(r), true) = (fb.replace, area.height > 1) {
        let label = " Ersetzen: ";
        let help = " Alt+P ersetzen · Alt+A alle ";
        // The help stands right of the field, not over it (the cursor at the end of a long
        // replacement would hide under it); without room for a usable field it is left out.
        let beside = area.width.saturating_sub(help.chars().count() as u16 + 1);
        let help_shown = beside >= label.chars().count() as u16 + 10;
        let rw = if help_shown { fw.min(beside) } else { fw };
        let rx = field(buf, (area.x, area.y + 1, rw), label, r, style, focus(theme, replace_focus));
        if help_shown {
            let hx = area.right() - help.chars().count() as u16;
            buf.set_stringn(hx, area.y + 1, help, area.right().saturating_sub(hx) as usize, style.fg(theme.gutter_fg));
        }
        if fb.focus_replace {
            cursor = (rx, area.y + 1);
        }
    }
    cursor
}

/// A count as cells, `u16::MAX` at most (a huge line or list must not overflow).
pub(crate) fn cells(n: usize) -> u16 {
    u16::try_from(n).unwrap_or(u16::MAX)
}

/// `percent` of `n` cells (in u32: a huge window must not overflow).
pub(crate) fn share(n: u16, percent: u32) -> u16 {
    (u32::from(n) * percent / 100) as u16
}

pub fn centered(area: Rect, w: u16, h: u16) -> Rect {
    let (w, h) = (w.min(area.width), h.min(area.height));
    Rect::new(area.x + (area.width - w) / 2, area.y + (area.height - h) / 2, w, h)
}

/// Empties the cells of a popup. Writing spaces is not enough: a style only adds to the cell, so the
/// underline of an error below would stay.
pub(crate) fn blank(buf: &mut Buffer, r: Rect, style: Style) {
    let r = r.intersection(buf.area);
    for y in r.y..r.bottom() {
        // A wide char half under the left edge would be drawn over it.
        if r.x > buf.area.x && buf[(r.x - 1, y)].symbol().width() > 1 {
            buf[(r.x - 1, y)].set_symbol(" ");
        }
        for x in r.x..r.right() {
            buf[(x, y)].reset();
            buf[(x, y)].set_style(style);
        }
    }
}

/// Draws a bordered box with title; returns the inner area.
pub(crate) fn draw_box(buf: &mut Buffer, r: Rect, title: &str, theme: &Theme) -> Rect {
    let style = dialog(theme);
    blank(buf, r, style);
    if r.width < 2 || r.height < 2 {
        return Rect::new(r.x, r.y, 0, 0);
    }
    shapes::record(Shape::Dialog { area: r, bg: theme.dialog_bg, border: theme.dialog_border });
    let border = style.fg(theme.dialog_border);
    for x in r.x..r.right() {
        buf.set_string(x, r.y, "─", border);
        buf.set_string(x, r.bottom() - 1, "─", border);
    }
    for y in r.y..r.bottom() {
        buf.set_string(r.x, y, "│", border);
        buf.set_string(r.right() - 1, y, "│", border);
    }
    buf.set_string(r.x, r.y, "┌", border);
    buf.set_string(r.right() - 1, r.y, "┐", border);
    buf.set_string(r.x, r.bottom() - 1, "└", border);
    buf.set_string(r.right() - 1, r.bottom() - 1, "┘", border);
    if r.width > 4 {
        buf.set_stringn(r.x + 2, r.y, format!(" {title} "), (r.width - 4) as usize, style.add_modifier(Modifier::BOLD));
    }
    Rect::new(r.x + 1, r.y + 1, r.width - 2, r.height - 2)
}

pub fn render_prompt(
    buf: &mut Buffer,
    area: Rect,
    title: &str,
    label: &str,
    f: &TextField,
    theme: &Theme,
) -> (u16, u16) {
    let inner = draw_box(buf, centered(area, 50, 3), title, theme);
    if inner.width == 0 || inner.height == 0 {
        return (area.x, area.y);
    }
    (field(buf, (inner.x, inner.y, inner.width), label, f, dialog(theme), theme.accent), inner.y)
}

/// A dialog with one text field per row (label before it); the selected row has the cursor,
/// which is returned. The last line shows `help`.
pub fn render_form(
    buf: &mut Buffer,
    area: Rect,
    title: &str,
    rows: &[(String, &TextField)],
    selected: usize,
    help: &str,
    theme: &Theme,
) -> Option<(u16, u16)> {
    render_form_info(buf, area, title, rows, selected, &[], help, theme)
}

/// `render_form` with grey lines of `info` below the fields (e.g. the resulting command).
#[allow(clippy::too_many_arguments)]
pub fn render_form_info(
    buf: &mut Buffer,
    area: Rect,
    title: &str,
    rows: &[(String, &TextField)],
    selected: usize,
    info: &[String],
    help: &str,
    theme: &Theme,
) -> Option<(u16, u16)> {
    let width = 72u16.min(area.width.saturating_sub(2)).max(20);
    // Info lines wrap at the box width (the command can be long).
    let mut wrapped: Vec<String> = Vec::new();
    for l in info {
        let chars: Vec<char> = l.chars().collect();
        let w = width.saturating_sub(3).max(10) as usize;
        if chars.is_empty() {
            wrapped.push(String::new());
        }
        for part in chars.chunks(w) {
            wrapped.push(part.iter().collect());
        }
    }
    let extra = if wrapped.is_empty() { 0 } else { cells(wrapped.len()).saturating_add(1) };
    let h = cells(rows.len().max(1)).saturating_add(3).saturating_add(extra);
    let inner = draw_box(buf, centered(area, 72, h), title, theme);
    if inner.height == 0 || inner.width == 0 {
        return None;
    }
    let style = dialog(theme);
    let lines = inner.height.saturating_sub(1 + extra).max(1) as usize;
    if rows.is_empty() {
        buf.set_stringn(inner.x + 1, inner.y, "(keine Parameter)", inner.width as usize, style);
    }
    // Long lists scroll so that the selected row stays visible.
    let top = selected.saturating_sub(lines.saturating_sub(1));
    let mut cursor = None;
    for (i, (label, f)) in rows.iter().enumerate().skip(top).take(lines) {
        let y = inner.y + (i - top) as u16;
        let x = field(buf, (inner.x, y, inner.width), label, f, style, focus(theme, i == selected));
        if i == selected {
            cursor = Some((x, y));
        }
    }
    let hy = inner.y + inner.height - 1;
    if !wrapped.is_empty() {
        let first = inner.y.saturating_add(cells(rows.len().max(1))).saturating_add(1);
        for (i, l) in wrapped.iter().enumerate() {
            let y = first + i as u16;
            if y >= hy {
                break;
            }
            buf.set_stringn(inner.x + 1, y, l, inner.width.saturating_sub(1) as usize, style.fg(theme.gutter_fg));
        }
    }
    buf.set_stringn(inner.x, hy, help, inner.width as usize, style.fg(theme.gutter_fg));
    cursor
}

/// A window with `text`; lines wider than the screen are wrapped.
pub fn render_message(buf: &mut Buffer, area: Rect, title: &str, text: &str, theme: &Theme) {
    // Border and one blank cell on each side.
    let max = area.width.saturating_sub(4).max(1) as usize;
    let mut lines: Vec<&str> = text.lines().flat_map(|l| wrap(l, max)).collect();
    if lines.len() + 2 > area.height as usize {
        // Too low: the keys in the last lines matter more than the gaps.
        lines.retain(|l| !l.is_empty());
    }
    let w = cells(lines.iter().map(|l| l.width()).max().unwrap_or(0).max(title.width() + 4)).saturating_add(4);
    let inner = draw_box(buf, centered(area, w, cells(lines.len()).saturating_add(2)), title, theme);
    for (i, l) in lines.iter().enumerate().take(inner.height as usize) {
        buf.set_stringn(inner.x + 1, inner.y + i as u16, l, inner.width.saturating_sub(1) as usize, dialog(theme));
    }
}

/// `line` in rows of at most `max` cells: broken at spaces, a longer word (a path) anywhere.
pub fn wrap(line: &str, max: usize) -> Vec<&str> {
    let mut rows = Vec::new();
    let mut rest = line;
    // Measured up to the end of each row only: the width of all the rest per row made long
    // messages cost quadratic time on every frame.
    loop {
        let mut used = 0;
        let Some((fit, _)) = rest.char_indices().find(|(_, c)| {
            used += c.width().unwrap_or(0);
            used > max
        }) else {
            break;
        };
        // At least one char per row, also if it is wider than the row.
        let first = rest.chars().next().map_or(0, char::len_utf8);
        let end = fit.max(first);
        let next_is_space = rest[end..].starts_with(' ');
        let at = if next_is_space { end } else { rest[..end].rfind(' ').filter(|&i| i > 0).unwrap_or(end) };
        rows.push(rest[..at].trim_end());
        rest = rest[at..].trim_start();
    }
    if !rest.is_empty() || rows.is_empty() {
        rows.push(rest);
    }
    rows
}

pub struct ListDialog<'a> {
    pub title: &'a str,
    pub items: &'a [String],
    pub selected: usize,
    pub diff: &'a [DiffLine],
    pub help: &'a str,
}

pub fn render_list_dialog(buf: &mut Buffer, area: Rect, d: &ListDialog, theme: &Theme) {
    let r = centered(area, share(area.width, 90), share(area.height, 80));
    let inner = draw_box(buf, r, d.title, theme);
    if inner.height < 2 || inner.width < 10 {
        return;
    }
    let style = dialog(theme);
    let list_w = (inner.width / 3).max(10);
    let body_h = (inner.height - 1) as usize;
    let first = d.selected.saturating_sub(body_h - 1);
    for (row, (i, item)) in d.items.iter().enumerate().skip(first).take(body_h).enumerate() {
        let s = if i == d.selected { Style::default().bg(theme.selection).fg(theme.fg) } else { style };
        if i == d.selected {
            let area = Rect::new(inner.x, inner.y + row as u16, list_w, 1);
            shapes::record(Shape::Pick { area, base: theme.dialog_bg, fill: theme.selection });
        }
        buf.set_stringn(inner.x, inner.y + row as u16, format!(" {item:<w$}", w = list_w as usize), list_w as usize, s);
    }
    let dx = inner.x + list_w + 1;
    let dw = inner.right().saturating_sub(dx);
    draw_diff(buf, Rect::new(dx, inner.y, dw, body_h as u16), d.diff, first_change(d.diff), theme);
    buf.set_stringn(inner.x, inner.bottom() - 1, d.help, inner.width as usize, style.fg(theme.gutter_fg));
}

/// Where a diff preview starts: three lines above the first change.
pub(crate) fn first_change(diff: &[DiffLine]) -> usize {
    diff.iter().position(|l| l.tag != Tag::Equal).unwrap_or(0).saturating_sub(3)
}

/// Diff lines from `start` with `+`/`-` and their background colors.
pub(crate) fn draw_diff(buf: &mut Buffer, r: Rect, diff: &[DiffLine], start: usize, theme: &Theme) {
    for (row, l) in diff.iter().skip(start).take(r.height as usize).enumerate() {
        let (prefix, bg) = match l.tag {
            Tag::Insert => ("+ ", theme.diff_insert),
            Tag::Delete => ("- ", theme.diff_delete),
            Tag::Equal => ("  ", theme.dialog_bg),
        };
        let text = format!("{prefix}{}", l.text.replace('\t', "    "));
        let w = r.width as usize;
        buf.set_stringn(r.x, r.y + row as u16, format!("{text:<w$}"), w, Style::default().bg(bg).fg(theme.fg));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::buffer_lines;
    use myde_core::diff::diff_lines;

    #[test]
    fn a_scrolled_selected_field_still_shows_its_selection() {
        let area = Rect::new(0, 0, 24, 5);
        let mut buf = Buffer::empty(area);
        let f = TextField::selected(&"x".repeat(60));
        render_prompt(&mut buf, area, "T", " Name: ", &f, &Theme::darcula());
        let row: Vec<bool> = (0..24).map(|x| buf[(x, 2)].modifier.contains(Modifier::REVERSED)).collect();
        assert!(row.iter().filter(|&&r| r).count() > 10, "typing replaces the text: it looks selected {row:?}");
    }

    #[test]
    fn find_bar_content_and_cursor() {
        let area = Rect::new(0, 0, 60, 2);
        let mut buf = Buffer::empty(Rect::new(0, 0, 60, 2));
        let q = TextField::new("foo");
        let r = TextField::new("");
        let fb = FindBar {
            query: &q,
            replace: Some(&r),
            focus_replace: false,
            focused: true,
            case_sensitive: true,
            whole_words: false,
            regex: false,
            current: Some(0),
            total: 2,
            error: None,
        };
        let cur = render_find_bar(&mut buf, area, &fb, &Theme::darcula());
        let lines = buffer_lines(&buf);
        assert!(lines[0].contains("Suchen:   foo"));
        assert!(lines[0].contains("1/2"));
        assert!(lines[1].contains("Ersetzen:"));
        assert_eq!(cur, (14, 0));
    }

    #[test]
    fn dialogs_render_in_tiny_and_large_areas() {
        let diff = diff_lines("a\nb", "a\nc");
        let items = vec!["/x/a.c".to_string(), "/x/b.c".to_string()];
        for (w, h) in [(5, 3), (100, 30)] {
            let area = Rect::new(0, 0, w, h);
            let mut buf = Buffer::empty(Rect::new(0, 0, w, h));
            let d = ListDialog { title: "T", items: &items, selected: 1, diff: &diff, help: "Esc" };
            render_list_dialog(&mut buf, area, &d, &Theme::darcula());
            render_message(&mut buf, area, "M", "Zeile 1\nZeile 2", &Theme::darcula());
            render_prompt(&mut buf, area, "P", "Zeile: ", &TextField::new("12"), &Theme::darcula());
        }
        let area = Rect::new(0, 0, 100, 30);
        let mut buf = Buffer::empty(Rect::new(0, 0, 100, 30));
        let d = ListDialog { title: "Wiederherstellen", items: &items, selected: 1, diff: &diff, help: "Esc" };
        render_list_dialog(&mut buf, area, &d, &Theme::darcula());
        let text = buffer_lines(&buf).join("\n");
        assert!(text.contains("Wiederherstellen"));
        assert!(text.contains("/x/b.c"));
        assert!(text.contains("- b"));
        assert!(text.contains("+ c"));
    }

    #[test]
    fn a_selected_field_is_shown_reversed() {
        let area = Rect::new(0, 0, 60, 5);
        for (field, reversed) in [(TextField::selected("total"), true), (TextField::new("total"), false)] {
            let mut buf = Buffer::empty(area);
            render_prompt(&mut buf, area, "Umbenennen", " Neuer Name: ", &field, &Theme::darcula());
            let lines = buffer_lines(&buf);
            let line = lines.iter().position(|l| l.contains("total")).unwrap();
            let x = lines[line][..lines[line].find("total").unwrap()].chars().count() as u16;
            let cell = &buf[(x, line as u16)];
            assert_eq!(cell.modifier.contains(Modifier::REVERSED), reversed);
        }
    }

    #[test]
    fn dialogs_hide_what_is_underneath() {
        let area = Rect::new(0, 0, 40, 10);
        let mut buf = Buffer::empty(area);
        for y in 0..10 {
            buf.set_string(0, y, "X".repeat(40), Style::default());
        }
        render_message(&mut buf, area, "t", "hi", &Theme::darcula());
        let lines = buffer_lines(&buf);
        let inner: String =
            lines.iter().map(|l| l.chars().filter(|c| *c == 'X').count().to_string()).collect::<Vec<_>>().join(",");
        assert!(lines.iter().any(|l| l.contains("hi")));
        assert!(
            !lines[lines.iter().position(|l| l.contains("hi")).unwrap()].trim_matches('X').contains('X'),
            "{inner}"
        );
    }
}
