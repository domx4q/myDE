//! Find/Replace in Path popup: fields with option flags, hit list, preview with context.

use crate::field::TextField;
use crate::overlays::{centered, draw_box, focus, put_chars, share};
use crate::shapes::{self, Shape};
use crate::theme::Theme;
use myde_core::lexer::Span;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};

pub struct PathRow<'a> {
    pub text: &'a str,
    /// Highlighted char range of the match in `text`.
    pub hl: (usize, usize),
    pub place: &'a str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreviewKind {
    Context,
    Hit,
    /// Replace mode: the line now (red) and after replacing (green).
    Old,
    New,
}

pub struct PreviewLine<'a> {
    pub number: usize,
    pub text: &'a str,
    pub spans: Vec<Span>,
    pub hl: Option<(usize, usize)>,
    pub kind: PreviewKind,
}

pub struct FindPathView<'a> {
    pub replace_mode: bool,
    pub scope: &'a str,
    pub query: &'a TextField,
    pub replace: Option<&'a TextField>,
    pub focus_replace: bool,
    pub case_sensitive: bool,
    pub whole_words: bool,
    pub regex: bool,
    pub error: Option<&'a str>,
    pub rows: &'a [PathRow<'a>],
    pub selected: usize,
    pub first: usize,
    pub preview: &'a [PreviewLine<'a>],
    pub footer: &'a str,
}

pub struct FindPathHits {
    pub cursor: (u16, u16),
    pub rows: Rect,
    pub first: usize,
}

const PREVIEW: u16 = 7;

/// Writes `text` (at most `w` cells) with the char range `hl` in style `hs`.
fn line_with_hl(buf: &mut Buffer, at: (u16, u16), w: u16, text: &str, hl: Option<(usize, usize)>, s: Style, hs: Style) {
    put_chars(buf, at, w, text, |i| if hl.is_some_and(|(a, b)| i >= a && i < b) { hs } else { s });
}

pub fn render_find_path(buf: &mut Buffer, area: Rect, v: &FindPathView, theme: &Theme) -> FindPathHits {
    let w = share(area.width, 90).min(140).max(40.min(area.width));
    let h = share(area.height, 80).max(10.min(area.height));
    let title = if v.replace_mode { "Replace in Path" } else { "Find in Path" };
    let inner = draw_box(buf, centered(area, w, h), title, theme);
    let none = FindPathHits { cursor: (area.x, area.y), rows: Rect::default(), first: 0 };
    let fields = if v.replace.is_some() { 2 } else { 1 };
    if inner.width < 20 || inner.height < fields + 3 {
        return none;
    }
    let style = Style::default().bg(theme.dialog_bg).fg(theme.fg);
    let dim = style.fg(theme.gutter_fg);
    // Flags and scope on the right of the first line.
    let flag = |on: bool| if on { style.bg(theme.selection).add_modifier(Modifier::BOLD) } else { dim };
    let flags = [("Aa", v.case_sensitive), ("W", v.whole_words), (".*", v.regex)];
    let flags_w: u16 = flags.iter().map(|f| f.0.chars().count() as u16 + 3).sum();
    let scope_w = u16::try_from(v.scope.chars().count()).unwrap_or(u16::MAX).saturating_add(1);
    // The query field keeps at least 10 cells: in a narrow popup the scope gives way, then the flags.
    let room = inner.width.saturating_sub(4 + 10);
    let (scope_shown, flags_shown) = (flags_w.saturating_add(scope_w) <= room, flags_w <= room);
    let fw = if scope_shown {
        flags_w + scope_w
    } else if flags_shown {
        flags_w
    } else {
        0
    };
    let fx = inner.right() - fw;
    let mut x = fx;
    if scope_shown {
        buf.set_stringn(x, inner.y, v.scope, usize::from(scope_w - 1), dim);
        x += scope_w;
    }
    for (label, on) in flags.into_iter().filter(|_| flags_shown) {
        let t = format!("[{label}]");
        buf.set_stringn(x, inner.y, &t, t.chars().count(), flag(on));
        x += t.chars().count() as u16 + 1;
    }
    let field_w = fx.saturating_sub(inner.x + 4);
    let put_field = |buf: &mut Buffer, y: u16, mark: &str, f: &TextField, focused: bool| {
        buf.set_stringn(inner.x, y, mark, 3, dim);
        if field_w > 0 {
            let area = Rect::new(inner.x + 3, y, field_w, 1);
            shapes::record(Shape::Field { area, color: focus(theme, focused) });
        }
        let bold = style.add_modifier(Modifier::BOLD);
        let (shown, _, at) = f.view(field_w as usize);
        buf.set_stringn(
            inner.x + 3,
            y,
            &shown,
            field_w as usize,
            if f.selected { bold.add_modifier(Modifier::REVERSED) } else { bold },
        );
        (inner.x + 3 + (at as u16).min(field_w.saturating_sub(1)), y)
    };
    let mut cursor = put_field(buf, inner.y, " › ", v.query, !v.focus_replace || v.replace.is_none());
    if let Some(r) = v.replace {
        let c = put_field(buf, inner.y + 1, " ⇄ ", r, v.focus_replace);
        if v.focus_replace {
            cursor = c;
        }
    }
    let mut y = inner.y + fields;
    if let Some(e) = v.error {
        buf.set_stringn(
            inner.x + 1,
            y,
            e.lines().next().unwrap_or(""),
            inner.width as usize - 1,
            style.fg(theme.error),
        );
        y += 1;
    }
    let footer_y = inner.bottom() - 1;
    let preview_h = if inner.bottom().saturating_sub(y) >= PREVIEW + 6 { PREVIEW } else { 0 };
    let rows_h = footer_y.saturating_sub(y + preview_h + u16::from(preview_h > 0));
    let rows = Rect::new(inner.x, y, inner.width, rows_h);
    let body = rows_h as usize;
    let sel = v.selected.min(v.rows.len().saturating_sub(1));
    let first = if body == 0 {
        0
    } else if sel < v.first {
        sel
    } else if sel >= v.first + body {
        sel + 1 - body
    } else {
        v.first
    };
    for (row, (i, r)) in v.rows.iter().enumerate().skip(first).take(body).enumerate() {
        let ry = y + row as u16;
        let s = if i == sel { style.bg(theme.selection) } else { style };
        if i == sel {
            let area = Rect::new(inner.x, ry, inner.width, 1);
            shapes::record(Shape::Pick { area, base: theme.dialog_bg, fill: theme.selection });
        }
        buf.set_stringn(inner.x, ry, " ".repeat(inner.width as usize), inner.width as usize, s);
        let pw = (r.place.chars().count() as u16).min(inner.width / 2);
        let px = inner.right().saturating_sub(pw + 1);
        line_with_hl(
            buf,
            (inner.x + 1, ry),
            px.saturating_sub(inner.x + 2),
            r.text,
            Some(r.hl),
            s,
            s.bg(theme.search_match),
        );
        buf.set_stringn(px, ry, r.place, pw as usize, s.fg(theme.gutter_fg));
    }
    if preview_h > 0 {
        let py = y + rows_h;
        buf.set_stringn(
            inner.x,
            py,
            "─".repeat(inner.width as usize),
            inner.width as usize,
            style.fg(theme.dialog_border),
        );
        for (k, l) in v.preview.iter().take(preview_h as usize).enumerate() {
            let ly = py + 1 + k as u16;
            let bg = match l.kind {
                PreviewKind::Old => theme.diff_delete,
                PreviewKind::New => theme.diff_insert,
                PreviewKind::Hit => theme.current_line,
                PreviewKind::Context => theme.dialog_bg,
            };
            let s = style.bg(bg);
            buf.set_stringn(inner.x, ly, " ".repeat(inner.width as usize), inner.width as usize, s);
            let num = format!("{:>5} ", l.number);
            buf.set_stringn(inner.x, ly, &num, 6, s.fg(theme.gutter_fg));
            let tx = inner.x + 6;
            let tw = inner.width.saturating_sub(7);
            put_chars(buf, (tx, ly), tw, l.text, |i| {
                let tok = l.spans.iter().find(|sp| i >= sp.start && i < sp.end).map(|sp| theme.tok(sp.tok));
                let mut st = s;
                if let Some(color) = tok {
                    st = st.fg(color);
                }
                if l.hl.is_some_and(|(a, b)| i >= a && i < b) {
                    st = st.bg(theme.search_match);
                }
                st
            });
        }
    }
    buf.set_stringn(inner.x, footer_y, v.footer, inner.width as usize, dim);
    FindPathHits { cursor, rows, first }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::buffer_lines;

    #[test]
    fn draws_fields_flags_rows_and_preview() {
        let area = Rect::new(0, 0, 80, 24);
        let mut buf = Buffer::empty(area);
        let q = TextField::selected("malloc");
        let rows = [
            PathRow { text: "p = malloc(n);", hl: (4, 10), place: "list.c:12" },
            PathRow { text: "q = malloc(1);", hl: (4, 10), place: "main.c:7" },
        ];
        let preview = [
            PreviewLine { number: 11, text: "void f(void) {", spans: vec![], hl: None, kind: PreviewKind::Context },
            PreviewLine {
                number: 12,
                text: "    p = malloc(n);",
                spans: vec![],
                hl: Some((8, 14)),
                kind: PreviewKind::Hit,
            },
        ];
        let v = FindPathView {
            replace_mode: false,
            scope: "In: src/",
            query: &q,
            replace: None,
            focus_replace: false,
            case_sensitive: true,
            whole_words: false,
            regex: false,
            error: None,
            rows: &rows,
            selected: 1,
            first: 0,
            preview: &preview,
            footer: " 2 Treffer",
        };
        let hits = render_find_path(&mut buf, area, &v, &Theme::darcula());
        let t = buffer_lines(&buf).join("\n");
        assert!(t.contains("Find in Path") && t.contains("› malloc") && t.contains("In: src/"), "{t}");
        assert!(
            t.contains("Aa")
                && t.contains(".*")
                && t.contains("list.c:12")
                && t.contains("12 ")
                && t.contains("2 Treffer"),
            "{t}"
        );
        let sel_y = buffer_lines(&buf).iter().position(|l| l.contains("main.c:7")).unwrap() as u16;
        assert_eq!(hits.rows.y + 1, sel_y);
        for (w, h) in [(0, 0), (10, 4), (30, 8)] {
            render_find_path(&mut Buffer::empty(Rect::new(0, 0, w, h)), Rect::new(0, 0, w, h), &v, &Theme::darcula());
        }
    }

    #[test]
    fn wide_chars_in_rows_and_preview_are_drawn() {
        let area = Rect::new(0, 0, 80, 24);
        let mut buf = Buffer::empty(area);
        let q = TextField::new("名前");
        let rows = [PathRow { text: "x = 名前; // 👍", hl: (4, 6), place: "a.c:1" }];
        let preview =
            [PreviewLine { number: 1, text: "\tx = 名前;", spans: vec![], hl: Some((5, 7)), kind: PreviewKind::Hit }];
        let v = FindPathView {
            replace_mode: false,
            scope: "In: /",
            query: &q,
            replace: None,
            focus_replace: false,
            case_sensitive: false,
            whole_words: false,
            regex: false,
            error: None,
            rows: &rows,
            selected: 0,
            first: 0,
            preview: &preview,
            footer: "",
        };
        render_find_path(&mut buf, area, &v, &Theme::darcula());
        let lines = buffer_lines(&buf);
        let row = lines.iter().position(|l| l.contains("a.c:1")).unwrap();
        assert!(lines[row].contains("x = 名 前 ; // 👍 "), "{:?}", lines[row]);
        let x = lines[row].chars().position(|c| c == '名').unwrap() as u16;
        assert_eq!(buf[(x, row as u16)].bg, Theme::darcula().search_match);
        let p = lines.iter().position(|l| l.contains("    1 ")).unwrap();
        assert!(lines[p].contains(" x = 名 前 ;"), "{:?}", lines[p]);
    }
}
