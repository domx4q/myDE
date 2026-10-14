//! Renders a document: gutter, highlighted text, selections, carets, search matches.

use crate::theme::Theme;
use crate::view::ViewState;
use myde_core::lexer::{Highlighter, Sem, Tok};
use myde_core::text::{char_cols, last_line, line_end, line_start, visual_col};
use myde_core::{Document, Rope, Settings};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};

pub struct Deco<'a> {
    pub matches: &'a [(usize, usize)],
    pub current: Option<usize>,
    pub brace: Option<(usize, usize)>,
    /// (from, to, severity) of diagnostics; 1 = error, 2 = warning.
    pub diags: &'a [(usize, usize, u8)],
    /// Semantic token colors (sorted, non-overlapping).
    pub sem: &'a [(usize, usize, Sem)],
}

pub fn gutter_width(rope: &Rope) -> u16 {
    (rope.len_lines().to_string().len() + 2) as u16
}

fn cell_bg(pos: usize, doc: &Document, deco: &Deco, theme: &Theme, line_bg: Color) -> Color {
    if doc.sels().ranges().iter().any(|s| pos >= s.from() && pos < s.to()) {
        return theme.selection;
    }
    let i = deco.matches.partition_point(|m| m.1 <= pos);
    if deco.matches.get(i).is_some_and(|m| m.0 <= pos) {
        return if deco.current == Some(i) { theme.search_current } else { theme.search_match };
    }
    if deco.brace.is_some_and(|(a, b)| pos == a || pos == b) {
        return theme.brace;
    }
    line_bg
}

/// Returns the terminal cursor position of the primary caret if visible.
#[allow(clippy::too_many_arguments)]
pub fn render_editor(
    buf: &mut Buffer,
    area: Rect,
    doc: &Document,
    view: &mut ViewState,
    hl: &mut Highlighter,
    deco: &Deco,
    theme: &Theme,
    st: &Settings,
) -> Option<(u16, u16)> {
    let rope = doc.rope();
    let gw = gutter_width(rope).min(area.width);
    let text_w = (area.width - gw) as usize;
    view.height = area.height as usize;
    view.width = text_w.max(1);
    let primary = doc.sels().primary();
    if view.follow {
        view.ensure_visible(rope, primary.head, st.tab_width);
        view.follow = false;
    }
    buf.set_style(area, Style::default().fg(theme.fg).bg(theme.bg));
    let caret_line = rope.char_to_line(primary.head);
    let digits = gw.saturating_sub(2) as usize;
    let x0 = area.x + gw;
    let mut cursor = None;
    let sem_at = |pos: usize| {
        let i = deco.sem.partition_point(|s| s.1 <= pos);
        deco.sem.get(i).filter(|s| s.0 <= pos).map(|s| s.2)
    };
    for row in 0..area.height as usize {
        let line = view.top + row;
        if line > last_line(rope) {
            break;
        }
        let y = area.y + row as u16;
        let gutter = Style::default().fg(theme.gutter_fg).bg(theme.gutter_bg);
        buf.set_stringn(area.x, y, format!("{:>w$} ", line + 1, w = digits + 1), gw as usize, gutter);
        let (ls, le) = (line_start(rope, line), line_end(rope, line));
        let line_bg = if line == caret_line && primary.is_empty() { theme.current_line } else { theme.bg };
        if text_w > 0 {
            buf.set_style(Rect::new(x0, y, text_w as u16, 1), Style::default().bg(line_bg));
        }
        let line_diags: Vec<(usize, usize, Color)> = deco
            .diags
            .iter()
            .filter(|(_, _, sev)| *sev <= 2)
            .map(|&(a, b, sev)| (a, b.max(a + 1), if sev == 1 { theme.error } else { theme.warning }))
            .filter(|(a, b, _)| *a <= le && *b > ls)
            .collect();
        let diag_color = |pos: usize| line_diags.iter().find(|(a, b, _)| pos >= *a && pos < *b).map(|d| d.2);
        let spans = hl.line_spans(rope, line);
        let mut span_i = 0;
        let mut col = 0usize;
        for (i, c) in rope.slice(ls..le).chars().enumerate() {
            let w = char_cols(c, col, st.tab_width);
            while span_i < spans.len() && spans[span_i].end <= i {
                span_i += 1;
            }
            let tok = spans.get(span_i).filter(|s| s.start <= i).map_or(Tok::Text, |s| s.tok);
            let mut style = Style::default().fg(theme.tok(tok)).bg(cell_bg(ls + i, doc, deco, theme, line_bg));
            if let Some(k) = sem_at(ls + i)
                && (k == Sem::Inactive || !matches!(tok, Tok::Comment | Tok::String))
            {
                let (color, italic) = theme.sem(k);
                style = style.fg(color);
                if italic {
                    style = style.add_modifier(Modifier::ITALIC);
                }
            }
            if let Some(c) = diag_color(ls + i) {
                style = style.add_modifier(Modifier::UNDERLINED).underline_color(c);
            }
            if col >= view.left && col + w <= view.left + text_w {
                let x = x0 + (col - view.left) as u16;
                if c == '\t' {
                    buf.set_stringn(x, y, " ".repeat(w), w, style);
                } else {
                    let shown = if c.is_control() { '?' } else { c };
                    buf.set_stringn(x, y, shown.to_string(), w, style);
                }
            }
            col += w;
            if col >= view.left + text_w {
                break;
            }
        }
        // A diagnostic at the line end (e.g. a missing semicolon) marks the cell after the text.
        if let Some(c) = diag_color(le)
            && col >= view.left
            && col < view.left + text_w
        {
            let cell = &mut buf[(x0 + (col - view.left) as u16, y)];
            cell.set_style(Style::default().add_modifier(Modifier::UNDERLINED).underline_color(c));
            cell.set_symbol(" ");
        }
        // A selected line break is shown as one highlighted cell.
        if le < rope.len_chars()
            && doc.sels().ranges().iter().any(|s| le >= s.from() && le < s.to())
            && col >= view.left
            && col < view.left + text_w
        {
            buf[(x0 + (col - view.left) as u16, y)].set_bg(theme.selection);
        }
        for s in doc.sels().ranges() {
            if *s == primary || s.head < ls || s.head > le {
                continue;
            }
            let vc = visual_col(rope, s.head, st.tab_width);
            if vc >= view.left && vc < view.left + text_w {
                buf[(x0 + (vc - view.left) as u16, y)].set_bg(theme.secondary_caret).set_fg(theme.bg);
            }
        }
        if line == caret_line {
            let vc = visual_col(rope, primary.head, st.tab_width);
            if vc >= view.left && vc < view.left + text_w {
                cursor = Some((x0 + (vc - view.left) as u16, y));
            }
        }
    }
    cursor
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::buffer_lines;
    use myde_core::testutil::doc;

    fn draw(src: &str, w: u16, h: u16) -> (Buffer, Option<(u16, u16)>, ViewState) {
        let d = doc(src);
        let mut buf = Buffer::empty(Rect::new(0, 0, w, h));
        let mut view = ViewState::default();
        let mut hl = Highlighter::new(d.lang);
        let deco = Deco { matches: &[], current: None, brace: None, diags: &[], sem: &[] };
        let cur = render_editor(
            &mut buf,
            Rect::new(0, 0, w, h),
            &d,
            &mut view,
            &mut hl,
            &deco,
            &Theme::darcula(),
            &Settings::default(),
        );
        (buf, cur, view)
    }

    #[test]
    fn gutter_text_and_cursor() {
        let (buf, cur, _) = draw("|ab\ncd", 12, 3);
        assert_eq!(buffer_lines(&buf), vec![" 1 ab       ", " 2 cd       ", "            "]);
        assert_eq!(cur, Some((3, 0)));
    }

    #[test]
    fn tabs_expand() {
        let (buf, _, _) = draw("|\tx", 10, 1);
        assert_eq!(buffer_lines(&buf), vec![" 1     x  "]);
    }

    #[test]
    fn horizontal_scroll_follows_caret() {
        let src = format!("{}|{}", "a".repeat(30), "b".repeat(10));
        let (_, cur, view) = draw(&src, 12, 1);
        assert_eq!(view.left, 26);
        assert_eq!(cur, Some((7, 0)));
    }

    #[test]
    fn selection_background() {
        let (buf, _, _) = draw("a«bc»d", 10, 1);
        let t = Theme::darcula();
        assert_eq!(buf[(4, 0)].bg, t.selection);
        assert_eq!(buf[(5, 0)].bg, t.selection);
        assert_ne!(buf[(3, 0)].bg, t.selection);
        assert_ne!(buf[(6, 0)].bg, t.selection);
    }

    #[test]
    fn keyword_colored() {
        let (buf, _, _) = draw("|int x;", 12, 1);
        assert_eq!(buf[(3, 0)].fg, Theme::darcula().keyword);
    }

    #[test]
    fn diagnostics_are_underlined() {
        let d = doc("|int x;");
        let mut buf = Buffer::empty(Rect::new(0, 0, 12, 1));
        let mut view = ViewState::default();
        let mut hl = Highlighter::new(d.lang);
        let deco = Deco { matches: &[], current: None, brace: None, diags: &[(4, 5, 1), (0, 0, 2)], sem: &[] };
        render_editor(
            &mut buf,
            Rect::new(0, 0, 12, 1),
            &d,
            &mut view,
            &mut hl,
            &deco,
            &Theme::darcula(),
            &Settings::default(),
        );
        let t = Theme::darcula();
        assert!(buf[(7, 0)].modifier.contains(Modifier::UNDERLINED));
        assert_eq!(buf[(7, 0)].underline_color, t.error);
        assert_eq!(buf[(3, 0)].underline_color, t.warning, "empty range marks one char");
        assert!(!buf[(5, 0)].modifier.contains(Modifier::UNDERLINED));
    }

    #[test]
    fn semantic_tokens_override_lexer_colors() {
        let d = doc("|int foo; // foo");
        let mut buf = Buffer::empty(Rect::new(0, 0, 20, 1));
        let mut view = ViewState::default();
        let mut hl = Highlighter::new(d.lang);
        let sem = [(4, 7, Sem::GlobalVar), (13, 16, Sem::Field)];
        let deco = Deco { matches: &[], current: None, brace: None, diags: &[], sem: &sem };
        render_editor(
            &mut buf,
            Rect::new(0, 0, 20, 1),
            &d,
            &mut view,
            &mut hl,
            &deco,
            &Theme::darcula(),
            &Settings::default(),
        );
        let t = Theme::darcula();
        assert_eq!(buf[(3 + 4, 0)].fg, t.sem(Sem::GlobalVar).0);
        assert!(buf[(3 + 4, 0)].modifier.contains(Modifier::ITALIC));
        assert_eq!(buf[(3 + 14, 0)].fg, t.comment, "comments keep their color");
    }
}
