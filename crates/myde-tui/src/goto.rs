//! Search popup: tab row, input line, ranked rows, footer (Search Everywhere, Goto File, ...).

use crate::field::TextField;
use crate::overlays::{cells, centered, draw_box, share};
use crate::shapes::{self, Shape};
use crate::theme::Theme;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};

pub struct GotoView<'a> {
    pub title: &'a str,
    /// Tab labels, the active one marked; empty: no tab row.
    pub tabs: &'a [(&'a str, bool)],
    pub field: &'a TextField,
    /// Kind letter, name, detail (right-aligned, grey).
    pub rows: &'a [(char, &'a str, &'a str)],
    pub selected: usize,
    pub footer: &'a str,
    /// Lines shown below the rows (the selected place with its neighbours); empty: none.
    pub preview: &'a [String],
}

/// Where things ended up: the text cursor and the rows (for mouse clicks; `first` is the row index
/// shown at the top).
pub struct GotoHits {
    pub cursor: (u16, u16),
    pub rows: Rect,
    pub first: usize,
}

pub fn render_goto(buf: &mut Buffer, area: Rect, v: &GotoView, theme: &Theme) -> GotoHits {
    let w = share(area.width, 80).min(110).max(40.min(area.width));
    let h = share(area.height, 70).max(8.min(area.height));
    let inner = draw_box(buf, centered(area, w, h), v.title, theme);
    let head = if v.tabs.is_empty() { 1 } else { 2 };
    if inner.width < 8 || inner.height < head + 2 {
        return GotoHits { cursor: (area.x, area.y), rows: Rect::default(), first: 0 };
    }
    let style = Style::default().bg(theme.dialog_bg).fg(theme.fg);
    let dim = style.fg(theme.gutter_fg);
    let mut y = inner.y;
    if !v.tabs.is_empty() {
        let mut x = inner.x + 1;
        for (label, active) in v.tabs {
            if x >= inner.right() {
                break;
            }
            let s = if *active { style.bg(theme.selection).add_modifier(Modifier::BOLD) } else { dim };
            let t = format!(" {label} ");
            buf.set_stringn(x, y, &t, inner.right().saturating_sub(x) as usize, s);
            if *active {
                let w = (t.chars().count() as u16).min(inner.right() - x);
                shapes::record(Shape::Pick {
                    area: Rect::new(x, y, w, 1),
                    base: theme.dialog_bg,
                    fill: theme.selection,
                });
            }
            x += t.chars().count() as u16 + 1;
        }
        y += 1;
    }
    buf.set_stringn(inner.x, y, " › ", 3, dim);
    let fw = inner.width.saturating_sub(3);
    if fw > 0 {
        shapes::record(Shape::Field { area: Rect::new(inner.x + 3, y, fw, 1), color: theme.accent });
    }
    let (shown, _, at) = v.field.view(fw as usize);
    buf.set_stringn(inner.x + 3, y, &shown, fw as usize, style.add_modifier(Modifier::BOLD));
    let cursor = (inner.x + 3 + (at as u16).min(fw.saturating_sub(1)), y);
    y += 1;
    // The preview only when at least three rows of the list stay.
    let room = inner.bottom().saturating_sub(y + 1);
    let want = if v.preview.is_empty() { 0 } else { cells(v.preview.len()).saturating_add(1) };
    let extra = if room >= want.saturating_add(3) { want } else { 0 };
    let body = room - extra;
    let rows = Rect::new(inner.x, y, inner.width, body);
    let first = v.selected.saturating_sub((body as usize).saturating_sub(1));
    for (row, (i, (kind, name, detail))) in v.rows.iter().enumerate().skip(first).take(body as usize).enumerate() {
        let s = if i == v.selected { style.bg(theme.selection) } else { style };
        let ry = y + row as u16;
        if i == v.selected {
            let area = Rect::new(inner.x, ry, inner.width, 1);
            shapes::record(Shape::Pick { area, base: theme.dialog_bg, fill: theme.selection });
        }
        buf.set_stringn(inner.x, ry, " ".repeat(inner.width as usize), inner.width as usize, s);
        buf.set_stringn(inner.x + 1, ry, kind.to_string(), 1, s.fg(theme.keyword));
        let dw = (detail.chars().count() as u16).min(inner.width / 2);
        let dx = inner.right().saturating_sub(dw + 1);
        buf.set_stringn(inner.x + 3, ry, name, dx.saturating_sub(inner.x + 4) as usize, s);
        buf.set_stringn(dx, ry, detail, dw as usize, s.fg(theme.gutter_fg));
    }
    if extra > 0 && body > 0 {
        let py = y + body;
        buf.set_stringn(inner.x, py, "─".repeat(inner.width as usize), inner.width as usize, dim);
        for (k, l) in v.preview.iter().enumerate() {
            let text = l.replace('\t', "    ");
            buf.set_stringn(inner.x + 1, py + 1 + k as u16, text, inner.width.saturating_sub(2) as usize, style);
        }
    }
    buf.set_stringn(inner.x, inner.bottom() - 1, v.footer, inner.width as usize, dim);
    GotoHits { cursor, rows, first }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::buffer_lines;

    fn view<'a>(
        tabs: &'a [(&'a str, bool)],
        field: &'a TextField,
        rows: &'a [(char, &'a str, &'a str)],
        selected: usize,
    ) -> GotoView<'a> {
        GotoView { title: "Suchen", tabs, field, rows, selected, footer: " 2 Treffer", preview: &[] }
    }

    #[test]
    fn a_preview_never_hides_the_rows() {
        let field = TextField::new("");
        let rows = [('E', "a.c:11", "x")];
        let preview: Vec<String> = ["  10 a", "› 11 b", "  12 c"].map(String::from).to_vec();
        for (h, shows_preview) in [(12, false), (14, false), (30, true)] {
            let area = Rect::new(0, 0, 80, h);
            let mut buf = Buffer::empty(area);
            let v = GotoView {
                title: "Suchen",
                tabs: &[],
                field: &field,
                rows: &rows,
                selected: 0,
                footer: "f",
                preview: &preview,
            };
            render_goto(&mut buf, area, &v, &Theme::darcula());
            let l = buffer_lines(&buf);
            assert!(l.iter().any(|x| x.contains("a.c:11")), "{h}: {l:#?}");
            assert_eq!(l.iter().any(|x| x.contains("› 11 b")), shows_preview, "{h}: {l:#?}");
        }
    }

    #[test]
    fn draws_tabs_field_rows_and_selection() {
        let area = Rect::new(0, 0, 60, 12);
        let mut buf = Buffer::empty(area);
        let field = TextField::new("ut");
        let rows = [('F', "util.c", "src"), ('F', "utf8.h", "include")];
        let tabs = [("Alle", false), ("Dateien", true)];
        let hits = render_goto(&mut buf, area, &view(&tabs, &field, &rows, 1), &Theme::darcula());
        let lines = buffer_lines(&buf);
        let text = lines.join("\n");
        assert!(text.contains("Dateien") && text.contains("› ut") && text.contains("util.c"), "{text}");
        assert!(text.contains("include") && text.contains("2 Treffer"), "{text}");
        let sel_y = lines.iter().position(|l| l.contains("utf8.h")).unwrap() as u16;
        assert_eq!(hits.rows.y + 1, sel_y, "rows start right below the input line");
        assert_eq!(buf[(hits.rows.x + 3, sel_y)].bg, Theme::darcula().selection);
        assert_eq!((hits.first, hits.cursor.1), (0, hits.rows.y - 1));
    }

    #[test]
    fn tiny_areas_do_not_panic() {
        let field = TextField::new("x");
        let rows = [('F', "a.c", "")];
        for (w, h) in [(0, 0), (5, 3), (12, 4), (200, 2)] {
            let area = Rect::new(0, 0, w, h);
            let mut buf = Buffer::empty(area);
            render_goto(&mut buf, area, &view(&[], &field, &rows, 0), &Theme::darcula());
        }
    }

    #[test]
    fn long_lists_scroll_to_the_selection() {
        let area = Rect::new(0, 0, 50, 10);
        let mut buf = Buffer::empty(area);
        let names: Vec<String> = (0..40).map(|i| format!("file{i}.c")).collect();
        let rows: Vec<(char, &str, &str)> = names.iter().map(|n| ('F', n.as_str(), "")).collect();
        let field = TextField::default();
        let hits = render_goto(&mut buf, area, &view(&[], &field, &rows, 30), &Theme::darcula());
        assert!(buffer_lines(&buf).join("\n").contains("file30.c"));
        assert!(hits.first > 0);
    }
}
