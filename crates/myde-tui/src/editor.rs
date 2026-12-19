//! Renders a document: gutter, highlighted text, selections, carets, search matches.

use crate::theme::Theme;
use crate::view::{ViewState, inlay_width};
use myde_core::diff::Mark;
use myde_core::lexer::{Highlighter, Sem, Tok};
use myde_core::text::{char_cols, control_picture, last_line, line_end, line_start};
use myde_core::{Document, Rope, Settings};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};

#[derive(Default)]
pub struct Deco<'a> {
    pub matches: &'a [(usize, usize)],
    pub current: Option<usize>,
    pub brace: Option<(usize, usize)>,
    /// Places of the name at the caret (sorted, non-overlapping); `true`: written there.
    pub usages: &'a [(usize, usize, bool)],
    /// (from, to, severity) of diagnostics; 1 = error, 2 = warning.
    pub diags: &'a [(usize, usize, u8)],
    /// Semantic token colors (sorted, non-overlapping).
    pub sem: &'a [(usize, usize, Sem)],
    /// Lines with a breakpoint (`●` in the gutter).
    pub marks: &'a [usize],
    /// Bookmarked lines (sorted) with their mnemonic: `✓` or the mnemonic in the gutter.
    pub bookmarks: &'a [(usize, Option<char>)],
    /// The placeholder drawn after a folded header line (`…}`); asked only for drawn lines.
    pub fold_at: Option<&'a dyn Fn(usize) -> Option<String>>,
    /// Line where the debugger stopped (`▶`, own background).
    pub exec: Option<usize>,
    /// Git change signs per line (sorted), in the gutter's last column (Spec 11.5).
    pub changes: &'a [(usize, Mark)],
    /// Annotate: text per line left of the line numbers (empty: no column).
    pub blame: &'a [String],
    /// Vim Normal/Visual mode: block caret on this char instead of the terminal cursor.
    pub block: Option<usize>,
    /// Hint texts shown before chars (sorted); their widths are in `ViewState::inlays`.
    pub inlays: &'a [(usize, String)],
}

pub fn gutter_width(rope: &Rope) -> u16 {
    (rope.len_lines().to_string().len() + 2) as u16
}

/// Width of the annotation column (0 without annotations).
pub fn blame_width(blame: &[String]) -> u16 {
    match blame.iter().map(|b| b.chars().count()).max() {
        None => 0,
        Some(w) => (w.clamp(1, 22) + 1) as u16,
    }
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
    let u = deco.usages.partition_point(|m| m.1 <= pos);
    if let Some(&(a, _, write)) = deco.usages.get(u) {
        if a <= pos {
            return if write { theme.usage_write } else { theme.usage_read };
        }
    }
    line_bg
}

/// Combining accents (no width of their own). Joiners and variation selectors are not: they
/// would change how wide a terminal draws the chars around them.
pub(crate) fn combining(c: char) -> bool {
    matches!(c, '\u{300}'..='\u{36F}' | '\u{1AB0}'..='\u{1AFF}' | '\u{1DC0}'..='\u{1DFF}' | '\u{20D0}'..='\u{20FF}' | '\u{FE20}'..='\u{FE2F}')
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
    let bw = blame_width(deco.blame).min(area.width);
    let gw = (gutter_width(rope) + bw).min(area.width);
    let text_w = (area.width - gw) as usize;
    let primary = doc.sels().primary();
    // With wrap one column stays free: a caret after a full row is still on screen.
    let width = if view.wrap { text_w.saturating_sub(1).max(1) } else { text_w.max(1) };
    if (area.height as usize, width) != (view.height, view.width) && !view.follow {
        // A caret on screen stays there when the window (or a panel beside it) changes size.
        view.follow = view.shows(rope, primary.head, st.tab_width);
    }
    view.height = area.height as usize;
    view.set_width(width, rope, primary.head, st.tab_width);
    view.tab = st.tab_width;
    if view.wrap {
        view.left = 0;
        let top = view.top.min(last_line(rope));
        view.top_sub = view.top_sub.min(view.line_rows(rope, top, st.tab_width) - 1);
    }
    if view.follow {
        view.ensure_visible(rope, primary.head, st.tab_width);
        view.follow = false;
    }
    buf.set_style(area, Style::default().fg(theme.fg).bg(theme.bg));
    let caret_line = rope.char_to_line(primary.head);
    let digits = gw.saturating_sub(bw + 2) as usize;
    let x0 = area.x + gw;
    let mut cursor = None;
    let sem_at = |pos: usize| {
        let i = deco.sem.partition_point(|s| s.1 <= pos);
        deco.sem.get(i).filter(|s| s.0 <= pos).map(|s| s.2)
    };
    // Screen rows: (line, row in line, first char, end char, first column shown, last row of the line).
    let rows: Vec<(usize, usize, usize, usize, usize, bool)> = view
        .visible_rows(rope, st.tab_width)
        .into_iter()
        .map(|r| (r.line, r.sub, r.from, r.to, r.col, r.last))
        .collect();
    let mut spans = (usize::MAX, Vec::new(), Vec::new());
    for (row, &(line, sub, from, to, base, last)) in rows.iter().enumerate() {
        let y = area.y + row as u16;
        let gutter = Style::default().fg(theme.gutter_fg).bg(theme.gutter_bg);
        let number = if sub == 0 { (line + 1).to_string() } else { String::new() };
        if bw > 0 {
            let text = deco.blame.get(line).filter(|_| sub == 0).map_or("", String::as_str);
            buf.set_stringn(area.x, y, format!("{text:<0$}", bw as usize), bw as usize, gutter);
        }
        let nx = area.x + bw;
        buf.set_stringn(nx, y, format!("{number:>w$} ", w = digits + 1), gw.saturating_sub(bw) as usize, gutter);
        if sub == 0 && gw > bw {
            let i = deco.bookmarks.partition_point(|b| b.0 < line);
            let bookmark = deco.bookmarks.get(i).filter(|b| b.0 == line).map(|b| b.1.unwrap_or('✓'));
            if deco.exec == Some(line) {
                buf.set_stringn(nx, y, "▶", 1, gutter.fg(theme.function));
            } else if deco.marks.binary_search(&line).is_ok() {
                buf.set_stringn(nx, y, "●", 1, gutter.fg(theme.error));
            } else if let Some(c) = bookmark {
                // A mnemonic as a badge, so `3` next to line 12 does not read as 312.
                let style = if c == '✓' { gutter.fg(theme.accent) } else { gutter.fg(theme.bg).bg(theme.accent) };
                buf.set_stringn(nx, y, c.to_string(), 1, style);
            }
            // The first column is taken: the line number shows the bookmark instead.
            if bookmark.is_some() && (deco.exec == Some(line) || deco.marks.binary_search(&line).is_ok()) {
                buf.set_stringn(nx + 1, y, format!("{number:>w$}", w = digits), digits, gutter.fg(theme.accent));
            }
        }
        // A change sign marks every row of a changed line; a removal only the line's last row.
        let i = deco.changes.partition_point(|c| c.0 < line);
        let sign = deco.changes.get(i).filter(|c| c.0 == line).map(|c| c.1);
        let sign = match sign {
            Some(Mark::Added) => Some(("▍", theme.vcs_added)),
            Some(Mark::Modified) => Some(("▍", theme.vcs_modified)),
            Some(Mark::DeletedBelow) if last => Some(("▁", theme.vcs_deleted)),
            Some(Mark::DeletedAbove) if sub == 0 => Some(("▔", theme.vcs_deleted)),
            _ => None,
        };
        if let (Some((s, c)), true) = (sign, gw > bw + 1) {
            buf.set_stringn(area.x + gw - 1, y, s, 1, gutter.fg(c));
        }
        let (ls, le) = (line_start(rope, line), line_end(rope, line));
        let line_bg = if deco.exec == Some(line) {
            theme.exec_line
        } else if line == caret_line && primary.is_empty() {
            theme.current_line
        } else {
            theme.bg
        };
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
        // A caret on a row start belongs to that row; the line end to the last row.
        let on_row = |p: usize| p >= from && (p < to || (last && p == le));
        if spans.0 != line {
            let s = hl.line_spans(rope, line);
            // Comments with TODO or FIXME get their own color (Spec 14.5).
            let chars: Vec<char> = rope.line(line).chars().collect();
            let todo = s
                .iter()
                .map(|x| {
                    x.tok == Tok::Comment && myde_core::todo::word_at(&chars[x.start..x.end.min(chars.len())]).is_some()
                })
                .collect();
            spans = (line, s, todo);
        }
        let (todo, spans) = (&spans.2, &spans.1);
        let mut span_i = 0;
        // Without wrap `base` is the first column shown, not the column of `from`. `col` counts
        // the hints shown before chars, `pure` the text's own columns (tab stops).
        let mut col = if view.wrap { base } else { 0 };
        // With wrap: the row's start column less the hints before it (the row layout knows it;
        // `visual_col` here walked the whole line for every row of a long wrapped line).
        let mut pure = match (view.wrap, from > ls) {
            (true, true) => base.saturating_sub(inlay_width(&view.inlays, ls, from - 1)),
            (true, false) => base,
            (false, _) => 0,
        };
        let mut hint_i = deco.inlays.partition_point(|h| h.0 < from);
        // The cell of the last char drawn: a combining accent after it joins it (`e` + U+0301 = é).
        let mut last_cell = None;
        for (i, c) in rope.slice(from..to).chars().enumerate() {
            let i = i + (from - ls);
            while let Some((_, text)) = deco.inlays.get(hint_i).filter(|h| h.0 == ls + i) {
                let style = Style::default().fg(theme.gutter_fg).bg(theme.dialog_bg);
                for ch in text.chars() {
                    if col >= base && col < base + text_w {
                        buf.set_stringn(x0 + (col - base) as u16, y, ch.to_string(), 1, style);
                    }
                    col += 1;
                }
                hint_i += 1;
            }
            let w = char_cols(c, pure, st.tab_width);
            pure += w;
            while span_i < spans.len() && spans[span_i].end <= i {
                span_i += 1;
            }
            let tok = spans.get(span_i).filter(|s| s.start <= i).map_or(Tok::Text, |s| s.tok);
            let fg = if tok == Tok::Comment && todo.get(span_i) == Some(&true) { theme.todo } else { theme.tok(tok) };
            let mut style = Style::default().fg(fg).bg(cell_bg(ls + i, doc, deco, theme, line_bg));
            if let Some(k) = sem_at(ls + i) {
                if k == Sem::Inactive || !matches!(tok, Tok::Comment | Tok::String) {
                    let (color, italic) = theme.sem(k);
                    style = style.fg(color);
                    if italic {
                        style = style.add_modifier(Modifier::ITALIC);
                    }
                }
            }
            if let Some(c) = diag_color(ls + i) {
                style = style.add_modifier(Modifier::UNDERLINED).underline_color(c);
            }
            if col >= base && col + w <= base + text_w {
                let x = x0 + (col - base) as u16;
                if c == '\t' {
                    buf.set_stringn(x, y, " ".repeat(w), w, style);
                    last_cell = None;
                } else if combining(c) {
                    // At most a few per cell: thousands in a row ("Zalgo" text) made every frame slow.
                    if let Some(at) = last_cell.filter(|&at| buf[at].symbol().len() < crate::reading::MAX_CELL_BYTES) {
                        let joined = format!("{}{c}", buf[at].symbol());
                        buf[at].set_symbol(&joined);
                    }
                } else {
                    // A control char as a dimmed `⎋` (ESC) or `⍰`: a real `?` stays text.
                    let (shown, style) = match control_picture(c) {
                        Some(p) if st.control_chars => (p, style.fg(theme.gutter_fg)),
                        Some(_) => ('?', style),
                        None => (c, style),
                    };
                    buf.set_stringn(x, y, shown.to_string(), w, style);
                    last_cell = (w > 0).then_some((x, y));
                }
            }
            col += w;
            if col >= base + text_w {
                break;
            }
        }
        // A folded block: its placeholder after the header's text.
        if last {
            if let Some(text) = deco.fold_at.and_then(|f| f(line)) {
                let style = Style::default().fg(theme.gutter_fg).bg(theme.dialog_bg);
                for (c, ch) in (col + 1..).zip(text.chars()) {
                    if c >= base && c < base + text_w {
                        buf.set_stringn(x0 + (c - base) as u16, y, ch.to_string(), 1, style);
                    }
                }
            }
        }
        // A diagnostic at the line end (e.g. a missing semicolon) marks the cell after the text.
        if let Some(c) = diag_color(le) {
            if last && col >= base && col < base + text_w {
                let cell = &mut buf[(x0 + (col - base) as u16, y)];
                cell.set_style(Style::default().add_modifier(Modifier::UNDERLINED).underline_color(c));
                cell.set_symbol(" ");
            }
        }
        // A selected line break is shown as one highlighted cell.
        if last
            && le < rope.len_chars()
            && doc.sels().ranges().iter().any(|s| le >= s.from() && le < s.to())
            && col >= base
            && col < base + text_w
        {
            buf[(x0 + (col - base) as u16, y)].set_bg(theme.selection);
        }
        for s in doc.sels().ranges() {
            if *s == primary || !on_row(s.head) {
                continue;
            }
            let vc = view.display_col(rope, s.head, st.tab_width);
            if vc >= base && vc < base + text_w {
                buf[(x0 + (vc - base) as u16, y)].set_bg(theme.secondary_caret).set_fg(theme.bg);
            }
        }
        if line == caret_line && on_row(primary.head) {
            let vc = view.display_col(rope, primary.head, st.tab_width);
            if vc >= base && vc < base + text_w {
                cursor = Some((x0 + (vc - base) as u16, y));
            }
        }
        if let Some(b) = deco.block.filter(|&b| b >= ls && b <= le && on_row(b)) {
            let vc = view.display_col(rope, b, st.tab_width);
            if vc >= base && vc < base + text_w {
                buf[(x0 + (vc - base) as u16, y)].modifier.insert(Modifier::REVERSED);
            }
        }
    }
    if deco.block.is_some() { None } else { cursor }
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
        let deco = Deco {
            matches: &[],
            current: None,
            brace: None,
            diags: &[],
            sem: &[],
            marks: &[],
            exec: None,
            ..Default::default()
        };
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
    fn breakpoints_and_the_stop_line_in_the_gutter() {
        let d = doc("|a\nb\nc");
        let mut buf = Buffer::empty(Rect::new(0, 0, 12, 3));
        let mut view = ViewState::default();
        let mut hl = Highlighter::new(d.lang);
        let deco = Deco {
            matches: &[],
            current: None,
            brace: None,
            diags: &[],
            sem: &[],
            marks: &[1, 2],
            exec: Some(2),
            ..Default::default()
        };
        let t = Theme::darcula();
        let area = buf.area;
        render_editor(&mut buf, area, &d, &mut view, &mut hl, &deco, &t, &Settings::default());
        let l = buffer_lines(&buf);
        let head: Vec<String> = l.iter().map(|r| r.chars().take(3).collect()).collect();
        assert_eq!(head, vec![" 1 ", "●2 ", "▶3 "]);
        assert_eq!(buf[(5, 2)].bg, t.exec_line);
        assert_ne!(buf[(5, 1)].bg, t.exec_line);
    }

    #[test]
    fn git_signs_in_the_last_gutter_column_and_annotations_left() {
        let d = doc("|a\nb\nc\nd");
        let area = Rect::new(0, 0, 20, 4);
        let mut buf = Buffer::empty(area);
        let mut view = ViewState::default();
        let mut hl = Highlighter::new(d.lang);
        let changes = [(0, Mark::Added), (1, Mark::Modified), (2, Mark::DeletedBelow)];
        let blame = vec!["2025-10-15 Ann".to_string(), String::new()];
        let deco = Deco { changes: &changes, blame: &blame, marks: &[1], ..Default::default() };
        let t = Theme::darcula();
        let cur = render_editor(&mut buf, area, &d, &mut view, &mut hl, &deco, &t, &Settings::default());
        let l = buffer_lines(&buf);
        assert_eq!(l[0], "2025-10-15 Ann  1▍a ");
        assert_eq!(l[1], "               ●2▍b ");
        assert_eq!(l[2], "                3▁c ");
        assert_eq!(l[3], "                4 d ");
        assert_eq!(buf[(17, 0)].fg, t.vcs_added);
        assert_eq!(buf[(17, 1)].fg, t.vcs_modified);
        assert_eq!(cur, Some((18, 0)), "the text starts after the wider gutter");
        let top = [(0, Mark::DeletedAbove)];
        let mut buf = Buffer::empty(area);
        let deco = Deco { changes: &top, ..Default::default() };
        render_editor(&mut buf, area, &d, &mut view, &mut hl, &deco, &t, &Settings::default());
        assert_eq!(buffer_lines(&buf)[0].chars().take(4).collect::<String>(), " 1▔a");
    }

    #[test]
    fn vim_block_caret_is_a_reversed_cell_without_terminal_cursor() {
        let d = doc("|ab\n\ncd");
        let mut buf = Buffer::empty(Rect::new(0, 0, 12, 3));
        let mut view = ViewState::default();
        let mut hl = Highlighter::new(d.lang);
        for (block, at) in [(1, (4, 0)), (3, (3, 1))] {
            let deco = Deco { block: Some(block), ..Default::default() };
            let area = buf.area;
            let cur =
                render_editor(&mut buf, area, &d, &mut view, &mut hl, &deco, &Theme::darcula(), &Settings::default());
            assert_eq!(cur, None);
            assert!(buf[at].modifier.contains(Modifier::REVERSED), "block at {at:?}");
            assert!(!buf[(3, 0)].modifier.contains(Modifier::REVERSED) || block == 0);
        }
    }

    #[test]
    fn gutter_text_and_cursor() {
        let (buf, cur, _) = draw("|ab\ncd", 12, 3);
        assert_eq!(buffer_lines(&buf), vec![" 1 ab       ", " 2 cd       ", "            "]);
        assert_eq!(cur, Some((3, 0)));
    }

    fn draw_wrapped(src: &str, w: u16, h: u16, wrap: bool) -> (Vec<String>, Option<(u16, u16)>) {
        let d = doc(src);
        let mut buf = Buffer::empty(Rect::new(0, 0, w, h));
        let mut view = ViewState { wrap, ..Default::default() };
        let mut hl = Highlighter::new(d.lang);
        let deco = Deco {
            matches: &[],
            current: None,
            brace: None,
            diags: &[],
            sem: &[],
            marks: &[],
            exec: None,
            ..Default::default()
        };
        let st = Settings::default();
        let area = buf.area;
        let cur = render_editor(&mut buf, area, &d, &mut view, &mut hl, &deco, &Theme::darcula(), &st);
        (buffer_lines(&buf), cur)
    }

    #[test]
    fn soft_wrap_continues_long_lines_below() {
        let (lines, cur) = draw_wrapped("aaa bbb c|cc\nz", 11, 4, true);
        // 8 text columns, one kept free for the caret: rows of at most 7.
        assert_eq!(lines, [" 1 aaa     ", "   bbb ccc ", " 2 z       ", "           "]);
        assert_eq!(cur, Some((8, 1)), "caret in the continuation row");
        let (lines, _) = draw_wrapped("aaa bbb c|cc\nz", 11, 4, false);
        assert!(lines[1].starts_with(" 2 "), "without wrap: one row per line: {lines:?}");
    }

    #[test]
    fn soft_wrap_caret_at_a_full_row_end_stays_visible() {
        // 8 text columns: a line of exactly 8 chars must not hide the caret after it.
        let (_, cur) = draw_wrapped("xxxxxxxx|", 11, 3, true);
        assert!(cur.is_some(), "caret visible");
        let (_, cur) = draw_wrapped("aaa bbbb ccc dddd|", 11, 4, true);
        assert!(cur.is_some(), "caret visible after a word-wrapped full row");
    }

    #[test]
    fn combining_accents_join_their_char() {
        let (buf, _, _) = draw("|e\u{301}x\u{200d}y", 12, 1);
        assert_eq!((buf[(3, 0)].symbol(), buf[(4, 0)].symbol(), buf[(5, 0)].symbol()), ("e\u{301}", "x", "y"));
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
    fn a_wider_window_shows_the_line_starts_again() {
        let d = doc(&format!("int main() {{\n{}|\n}}", "x".repeat(40)));
        let mut view = ViewState::default();
        let mut hl = Highlighter::new(d.lang);
        let (t, st) = (Theme::darcula(), Settings::default());
        let draw = |w: u16, view: &mut ViewState, hl: &mut Highlighter| {
            let mut buf = Buffer::empty(Rect::new(0, 0, w, 3));
            let area = buf.area;
            let cur = render_editor(&mut buf, area, &d, view, hl, &Deco::default(), &t, &st);
            (buffer_lines(&buf), cur)
        };
        let (_, cur) = draw(20, &mut view, &mut hl);
        assert!(view.left > 0 && cur.is_some());
        let (lines, cur) = draw(100, &mut view, &mut hl);
        assert_eq!(view.left, 0);
        assert!(lines[0].starts_with(" 1 int main() {"), "{lines:?}");
        assert_eq!(cur, Some((43, 1)));
        // Narrower: the caret stays on screen; a bit wider again: it keeps its place at the right.
        let (_, cur) = draw(20, &mut view, &mut hl);
        let (_, wider) = draw(30, &mut view, &mut hl);
        assert!(cur.is_some() && wider.is_some());
        assert_eq!(view.left, 40 + 1 + 4 - 27);
        // Lower: the caret's line stays on screen; scrolled away (wheel) it is left alone.
        let d = doc(&format!("{}|x\n{}", "a\n".repeat(25), "b\n".repeat(5)));
        let mut view = ViewState::default();
        let mut cur = |h: u16, view: &mut ViewState| {
            let mut buf = Buffer::empty(Rect::new(0, 0, 20, h));
            let area = buf.area;
            render_editor(&mut buf, area, &d, view, &mut hl, &Deco::default(), &t, &st)
        };
        assert_eq!(cur(40, &mut view), Some((4, 25)));
        assert_eq!(cur(5, &mut view), Some((4, 4)));
        view.scroll(-10, d.rope());
        assert_eq!(cur(5, &mut view), None);
        assert_eq!(cur(6, &mut view), None);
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
        let deco = Deco {
            matches: &[],
            current: None,
            brace: None,
            diags: &[(4, 5, 1), (0, 0, 2)],
            sem: &[],
            marks: &[],
            exec: None,
            ..Default::default()
        };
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
        let deco = Deco {
            matches: &[],
            current: None,
            brace: None,
            diags: &[],
            sem: &sem,
            marks: &[],
            exec: None,
            ..Default::default()
        };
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

    #[test]
    fn inlay_hints_are_drawn_before_their_argument() {
        let d = doc("f(1, |2);");
        let mut buf = Buffer::empty(Rect::new(0, 0, 30, 3));
        let mut view = ViewState { inlays: vec![(2, 3), (5, 3)], ..Default::default() };
        let mut hl = Highlighter::new(d.lang);
        let hints = [(2, "a: ".to_string()), (5, "b: ".to_string())];
        let deco = Deco { inlays: &hints, ..Default::default() };
        let cur = render_editor(
            &mut buf,
            Rect::new(0, 0, 30, 3),
            &d,
            &mut view,
            &mut hl,
            &deco,
            &Theme::darcula(),
            &Settings::default(),
        );
        let lines = buffer_lines(&buf);
        assert_eq!(lines[0].trim_end(), " 1 f(a: 1, b: 2);");
        assert_eq!(cur, Some((3 + 11, 0)), "the caret stands after the hint");
        let theme = Theme::darcula();
        assert_eq!(buf[(3 + 2, 0)].fg, theme.gutter_fg, "hints are dimmed");
    }

    #[test]
    fn wrapped_rows_of_hints_keep_the_top_row() {
        let d = doc("|aaaa bbbb\nc\n");
        let mut buf = Buffer::empty(Rect::new(0, 0, 12, 3));
        // Width 12 - gutter 3 - 1 = 8: the hints make the first line three rows. The view has that
        // size already (a new size would bring the caret back on screen).
        let mut view = ViewState {
            wrap: true,
            follow: false,
            top: 0,
            top_sub: 2,
            inlays: vec![(5, 6)],
            height: 3,
            width: 8,
            ..Default::default()
        };
        let mut hl = Highlighter::new(d.lang);
        let hints = [(5, "xxxxx ".to_string())];
        let deco = Deco { inlays: &hints, ..Default::default() };
        render_editor(
            &mut buf,
            Rect::new(0, 0, 12, 3),
            &d,
            &mut view,
            &mut hl,
            &deco,
            &Theme::darcula(),
            &Settings::default(),
        );
        assert_eq!(view.top_sub, 2, "the third row exists");
    }

    #[test]
    fn a_tab_on_a_wrapped_row_after_a_hint_keeps_its_stop() {
        // Width 8: "h:" + "aaaaaa" fill the first row; the second starts at text column 6 (screen
        // column 8), so the tab after " b" runs from column 8 to the stop at 12.
        let d = doc("|aaaaaa b\tc\n");
        let mut buf = Buffer::empty(Rect::new(0, 0, 12, 3));
        let mut view = ViewState { wrap: true, inlays: vec![(0, 2)], height: 3, width: 8, ..Default::default() };
        let mut hl = Highlighter::new(d.lang);
        let hints = [(0, "h:".to_string())];
        let deco = Deco { inlays: &hints, ..Default::default() };
        render_editor(
            &mut buf,
            Rect::new(0, 0, 12, 3),
            &d,
            &mut view,
            &mut hl,
            &deco,
            &Theme::darcula(),
            &Settings::default(),
        );
        let lines = buffer_lines(&buf);
        assert_eq!(lines[0].trim_end(), " 1 h:aaaaaa");
        assert_eq!(lines[1].trim_end(), "    b    c", "tab from column 8 to 12");
    }
}
