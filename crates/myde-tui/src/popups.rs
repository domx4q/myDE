//! Popups next to the caret: completion list, parameter info, documentation.

use crate::overlays::{cells, centered, draw_box, put_chars, share};
use crate::shapes::{self, Shape};
use crate::theme::Theme;
use myde_core::textsel::TextSel;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};

pub struct LookupRow<'a> {
    pub kind: char,
    pub label: &'a str,
    pub detail: &'a str,
}

/// LSP CompletionItemKind → one-letter marker.
/// Completion kind used for live templates (outside the LSP kind range).
pub const TEMPLATE_KIND: u32 = 1000;

pub fn kind_char(kind: u32) -> char {
    match kind {
        TEMPLATE_KIND => 'T',
        2..=4 => 'f',
        5 | 10 => 'm',
        6 => 'v',
        7 | 8 | 22 | 25 => 's',
        13 => 'e',
        20 | 21 => 'c',
        14 => 'k',
        1 | 15 => '#',
        _ => '•',
    }
}

const MAX_ROWS: usize = 10;

/// Returns the rows' area and the index of the first one, for clicks.
pub fn render_lookup(
    buf: &mut Buffer,
    bounds: Rect,
    caret: (u16, u16),
    rows: &[LookupRow],
    selected: usize,
    theme: &Theme,
) -> Option<(Rect, usize)> {
    if rows.is_empty() || bounds.width < 10 {
        return None;
    }
    let label_w = rows.iter().map(|r| r.label.chars().count()).max().unwrap_or(0);
    let detail_w = rows.iter().map(|r| r.detail.chars().count()).max().unwrap_or(0).min(25);
    let width = cells(label_w + detail_w + 6).clamp(20, 70).min(bounds.width);
    // In a narrow window the detail keeps the kind column free.
    let detail_w = detail_w.min(width as usize - 4);
    let below = bounds.bottom().saturating_sub(caret.1 + 1);
    let above = caret.1.saturating_sub(bounds.y);
    let want = rows.len().min(MAX_ROWS) as u16;
    let (y0, height) = if below >= want || below >= above {
        (caret.1 + 1, want.min(below))
    } else {
        (caret.1 - want.min(above), want.min(above))
    };
    if height == 0 {
        return None;
    }
    let x0 = caret.0.min(bounds.right().saturating_sub(width)).max(bounds.x);
    let first = selected.saturating_sub(height as usize - 1);
    let area = Rect::new(x0, y0, width, height);
    shapes::record(Shape::Popup { area, bg: theme.dialog_bg, border: theme.dialog_border });
    for (row, (i, r)) in rows.iter().enumerate().skip(first).take(height as usize).enumerate() {
        let y = y0 + row as u16;
        let bg = if i == selected { theme.selection } else { theme.dialog_bg };
        if i == selected {
            let area = Rect::new(x0, y, width, 1);
            shapes::record(Shape::Pick { area, base: theme.dialog_bg, fill: theme.selection });
        }
        let base = Style::default().bg(bg).fg(theme.fg);
        buf.set_stringn(x0, y, " ".repeat(width as usize), width as usize, base);
        buf.set_stringn(x0 + 1, y, r.kind.to_string(), 1, base.fg(theme.kind(r.kind)));
        let detail: String = r.detail.chars().take(detail_w).collect();
        let dw = detail.chars().count() as u16;
        let label_room = width.saturating_sub(dw + 5) as usize;
        buf.set_stringn(x0 + 3, y, r.label, label_room, base);
        buf.set_stringn(x0 + width - dw - 1, y, &detail, dw as usize, base.fg(theme.gutter_fg));
    }
    Some((area, first))
}

pub fn render_signature(
    buf: &mut Buffer,
    bounds: Rect,
    caret: (u16, u16),
    label: &str,
    active: Option<(usize, usize)>,
    theme: &Theme,
) {
    let width = cells(unicode_width::UnicodeWidthStr::width(label)).saturating_add(2).min(bounds.width);
    if width < 3 {
        return;
    }
    let y = if caret.1 > bounds.y { caret.1 - 1 } else { (caret.1 + 1).min(bounds.bottom().saturating_sub(1)) };
    let x0 = caret.0.min(bounds.right().saturating_sub(width)).max(bounds.x);
    let base = Style::default().bg(theme.dialog_bg).fg(theme.fg);
    let area = Rect::new(x0, y, width, 1);
    shapes::record(Shape::Popup { area, bg: theme.dialog_bg, border: theme.dialog_border });
    buf.set_stringn(x0, y, " ".repeat(width as usize), width as usize, base);
    put_chars(buf, (x0 + 1, y), width - 2, label, |i| {
        let hot = active.is_some_and(|(a, b)| i >= a && i < b);
        if hot { base.fg(theme.keyword).add_modifier(Modifier::BOLD) } else { base }
    });
}

/// Screen width of a doc line's character (tabs show as 4 spaces).
fn doc_width(c: char) -> usize {
    if c == '\t' { 4 } else { unicode_width::UnicodeWidthChar::width(c).unwrap_or(0) }
}

/// Character column of a doc line under screen column `x` (mouse); past the end: the line length.
pub fn doc_col_at(line: &str, x: usize) -> usize {
    let mut at = 0;
    for (i, c) in line.chars().enumerate() {
        at += doc_width(c);
        if x < at {
            return i;
        }
    }
    line.chars().count()
}

/// Documentation box with a marked part (`sel`). Returns the text area (mouse hits); row 0 shows
/// line `scroll`.
pub fn render_doc(
    buf: &mut Buffer,
    area: Rect,
    title: &str,
    lines: &[String],
    scroll: usize,
    sel: Option<&TextSel>,
    theme: &Theme,
) -> Rect {
    // As high as the text needs (a hover of three lines is no full-screen box), at most 70 %:
    // two border rows and the footer around it.
    let needed = u16::try_from(lines.len()).unwrap_or(u16::MAX).saturating_add(3).max(6);
    let r = centered(area, share(area.width, 80), share(area.height, 70).min(needed));
    let inner = draw_box(buf, r, title, theme);
    if inner.height < 2 || inner.width < 4 {
        return Rect::default();
    }
    let style = Style::default().bg(theme.dialog_bg).fg(theme.fg);
    let text = Rect::new(inner.x + 1, inner.y, inner.width - 1, inner.height - 1);
    for (row, (i, l)) in lines.iter().enumerate().skip(scroll).take(text.height as usize).enumerate() {
        let y = text.y + row as u16;
        buf.set_stringn(text.x, y, l.replace('\t', "    "), text.width as usize, style);
        if let Some((from, to)) = sel.and_then(|s| s.cols_in(lines, i)) {
            let x_of = |n: usize| l.chars().take(n).map(doc_width).sum::<usize>();
            // Selected through the line end: one more cell shows the line break.
            let (x0, x1) = (x_of(from), if to == usize::MAX { x_of(usize::MAX) + 1 } else { x_of(to) });
            let x1 = x1.min(text.width as usize);
            if x0 < x1 {
                buf.set_style(Rect::new(text.x + x0 as u16, y, (x1 - x0) as u16, 1), style.bg(theme.selection));
            }
        }
    }
    let marked = sel.is_some_and(|s| !s.is_empty(lines));
    let copy = if marked { "Ctrl+C kopiert Markierung" } else { "Ctrl+C kopieren" };
    let footer = format!(" ↑↓ blättern · Esc schließen · {copy}  ({}/{})", (scroll + 1).min(lines.len()), lines.len());
    buf.set_stringn(inner.x, inner.bottom() - 1, footer, inner.width as usize, style.fg(theme.gutter_fg));
    text
}

/// Centered choice list (usages, code actions); the selected row is highlighted, `help` is the last line.
/// Returns the rows' area and the index of the first one, for clicks.
pub fn render_pick(
    buf: &mut Buffer,
    area: Rect,
    title: &str,
    rows: &[String],
    selected: usize,
    help: &str,
    theme: &Theme,
) -> Option<(Rect, usize)> {
    let content = rows.iter().map(|r| r.chars().count()).max().unwrap_or(0);
    let want = cells(content.max(title.chars().count() + 4).max(help.chars().count())).saturating_add(4);
    let w = want.min(share(area.width, 90)).max(20.min(area.width));
    let h = cells(rows.len()).saturating_add(3).min(share(area.height, 70)).max(4.min(area.height));
    let inner = draw_box(buf, centered(area, w, h), title, theme);
    if inner.height < 2 || inner.width < 4 {
        return None;
    }
    let style = Style::default().bg(theme.dialog_bg).fg(theme.fg);
    let body = (inner.height - 1) as usize;
    let first = selected.saturating_sub(body - 1);
    for (row, (i, r)) in rows.iter().enumerate().skip(first).take(body).enumerate() {
        let s = if i == selected { style.bg(theme.selection) } else { style };
        let y = inner.y + row as u16;
        if i == selected {
            let area = Rect::new(inner.x, y, inner.width, 1);
            shapes::record(Shape::Pick { area, base: theme.dialog_bg, fill: theme.selection });
        }
        buf.set_stringn(inner.x, y, " ".repeat(inner.width as usize), inner.width as usize, s);
        buf.set_stringn(inner.x + 1, y, r.replace('\t', "    "), inner.width as usize - 1, s);
    }
    buf.set_stringn(inner.x, inner.bottom() - 1, help, inner.width as usize, style.fg(theme.gutter_fg));
    Some((Rect { height: inner.height - 1, ..inner }, first))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::buffer_lines;

    fn rows() -> Vec<LookupRow<'static>> {
        vec![
            LookupRow { kind: 'f', label: "printf", detail: "int" },
            LookupRow { kind: 'f', label: "print_point", detail: "void" },
            LookupRow { kind: 'v', label: "x", detail: "int" },
        ]
    }

    #[test]
    fn lookup_below_caret_with_selection() {
        let area = Rect::new(0, 0, 40, 10);
        let mut buf = Buffer::empty(area);
        render_lookup(&mut buf, area, (5, 2), &rows(), 1, &Theme::darcula());
        let lines = buffer_lines(&buf);
        assert!(lines[3].contains("f printf"));
        assert!(lines[4].contains("f print_point"));
        assert!(lines[3].contains("int"));
        let t = Theme::darcula();
        assert_eq!(buf[(6, 4)].bg, t.selection);
        assert_ne!(buf[(6, 3)].bg, t.selection);
    }

    #[test]
    fn lookup_flips_above_near_bottom_and_scrolls() {
        let area = Rect::new(0, 0, 40, 6);
        let mut buf = Buffer::empty(area);
        let many: Vec<LookupRow> = (0..30).map(|_| LookupRow { kind: 'v', label: "item", detail: "" }).collect();
        render_lookup(&mut buf, area, (0, 5), &many, 25, &Theme::darcula());
        let t = Theme::darcula();
        assert!((0..5).any(|y| buf[(1, y)].bg == t.selection), "selected row is visible above the caret");
        assert!(buffer_lines(&buf)[5].trim().is_empty());
    }

    #[test]
    fn lookup_in_a_narrow_window_with_long_details() {
        let area = Rect::new(0, 0, 12, 6);
        let mut buf = Buffer::empty(area);
        let detail = "unsigned long long int (*)(void)";
        let rows = [LookupRow { kind: 'f', label: "a_rather_long_function_name", detail }];
        render_lookup(&mut buf, area, (3, 1), &rows, 0, &Theme::darcula());
        assert!(buffer_lines(&buf)[2].starts_with(" f "), "{:?}", buffer_lines(&buf));
    }

    #[test]
    fn signature_highlights_active_parameter() {
        let area = Rect::new(0, 0, 40, 5);
        let mut buf = Buffer::empty(area);
        render_signature(&mut buf, area, (4, 2), "add(int a, int b)", Some((11, 16)), &Theme::darcula());
        assert!(buffer_lines(&buf)[1].contains("add(int a, int b)"));
        let x = buffer_lines(&buf)[1].find("int b").unwrap() as u16;
        assert!(buf[(x, 1)].modifier.contains(Modifier::BOLD));
        assert!(!buf[(x - 3, 1)].modifier.contains(Modifier::BOLD));
        // Wide chars take two cells and are drawn, the box is as wide as they are.
        let mut buf = Buffer::empty(area);
        render_signature(&mut buf, area, (4, 2), "f(名前 a)", Some((2, 6)), &Theme::darcula());
        assert!(buffer_lines(&buf)[1].contains(" f(名 前  a) "), "{:?}", buffer_lines(&buf)[1]);
    }

    #[test]
    fn doc_box_scrolls() {
        let area = Rect::new(0, 0, 50, 20);
        let mut buf = Buffer::empty(area);
        let lines: Vec<String> = (0..40).map(|i| format!("Zeile {i}")).collect();
        render_doc(&mut buf, area, "printf", &lines, 10, None, &Theme::darcula());
        let text = buffer_lines(&buf).join("\n");
        assert!(text.contains("printf"));
        assert!(text.contains("Zeile 10"));
        assert!(!text.contains("Zeile 9\n") && !text.contains("Zeile 9 "));
        assert!(text.contains("Esc schließen"));
    }

    #[test]
    fn doc_selection_is_highlighted_and_mouse_columns_count_tabs() {
        let area = Rect::new(0, 0, 100, 20);
        let mut buf = Buffer::empty(area);
        let lines: Vec<String> = vec!["error: boom".into(), "next".into()];
        let t = Theme::darcula();
        let sel = TextSel { anchor: (0, 7), head: (0, 11) };
        let text = render_doc(&mut buf, area, "Fehler", &lines, 0, Some(&sel), &t);
        let bg = |x: u16| buf[(text.x + x, text.y)].bg;
        assert_eq!((bg(6), bg(7), bg(10), bg(11)), (t.dialog_bg, t.selection, t.selection, t.dialog_bg));
        assert!(buffer_lines(&buf).join("\n").contains("Ctrl+C kopiert Markierung"));
        assert_eq!(doc_col_at("\tab", 3), 0);
        assert_eq!(doc_col_at("\tab", 4), 1);
        assert_eq!(doc_col_at("ab", 9), 2);
    }

    #[test]
    fn kinds() {
        assert_eq!(kind_char(3), 'f');
        assert_eq!(kind_char(5), 'm');
        assert_eq!(kind_char(22), 's');
        assert_eq!(kind_char(14), 'k');
        assert_eq!(kind_char(99), '•');
    }

    #[test]
    fn templates_are_marked_with_t() {
        assert_eq!(kind_char(TEMPLATE_KIND), 'T');
        assert_eq!(kind_char(3), 'f');
    }

    #[test]
    fn pick_list_shows_rows_selection_and_help() {
        let area = Rect::new(0, 0, 60, 12);
        let mut buf = Buffer::empty(area);
        let rows = vec!["a.c:1  int total = 1;".to_string(), "b.c:3  return total;".to_string()];
        render_pick(&mut buf, area, "Verwendungen", &rows, 1, " Enter springen", &Theme::darcula());
        let lines = buffer_lines(&buf);
        let text = lines.join("\n");
        assert!(
            text.contains("Verwendungen") && text.contains("a.c:1  int total = 1;") && text.contains("Enter springen")
        );
        let y = lines.iter().position(|l| l.contains("b.c:3")).unwrap() as u16;
        let x = lines[y as usize].find("b.c").unwrap() as u16;
        assert_eq!(buf[(x, y)].bg, Theme::darcula().selection);
        let mut tiny = Buffer::empty(Rect::new(0, 0, 6, 3));
        render_pick(&mut tiny, Rect::new(0, 0, 6, 3), "T", &rows, 0, "h", &Theme::darcula());
    }
}
