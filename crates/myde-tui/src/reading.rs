//! Reading view of a Markdown note (Spec 7.5): rendered lines, a line cursor, line selection.

use crate::theme::Theme;
use myde_core::markdown::{Line, Look};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use unicode_width::UnicodeWidthChar;

/// Bytes of one cell's symbol: a character and a few combining marks.
pub(crate) const MAX_CELL_BYTES: usize = 16;

pub struct ReadingView<'a> {
    pub lines: &'a [Line],
    pub cursor: usize,
    /// Selected lines, inclusive.
    pub sel: Option<(usize, usize)>,
    pub top: usize,
    /// Search hits sorted by position: line, first and end char column.
    pub hits: &'a [(usize, usize, usize)],
    /// Index into `hits` of the current hit.
    pub current: Option<usize>,
    pub focused: bool,
}

fn look_style(l: Look, theme: &Theme) -> Style {
    let fg = match (l.tok, l.heading) {
        (Some(t), _) => theme.tok(t),
        (None, 1 | 2) => theme.function,
        _ if l.dim => theme.gutter_fg,
        _ => theme.fg,
    };
    let mut s = Style::default().fg(fg);
    if l.code {
        s = s.bg(theme.tab_bg);
    }
    for (on, m) in [
        (l.bold, Modifier::BOLD),
        (l.italic, Modifier::ITALIC),
        (l.strike, Modifier::CROSSED_OUT),
        (l.underline, Modifier::UNDERLINED),
    ] {
        if on {
            s = s.add_modifier(m);
        }
    }
    s
}

/// Top line that keeps `cursor` visible, moving as little as possible.
pub fn visible_top(top: usize, cursor: usize, height: usize) -> usize {
    if cursor < top {
        cursor
    } else if height > 0 && cursor >= top + height {
        cursor + 1 - height
    } else {
        top
    }
}

/// Draws the view; returns the first visible line.
/// Zero-width chars that change how wide a terminal draws the chars around them: zero-width
/// space and joiners, word joiner, variation selectors, BOM, tags.
fn changes_width(c: char) -> bool {
    matches!(
        c,
        '\u{200B}'..='\u{200D}'
            | '\u{2060}'..='\u{2064}'
            | '\u{FE00}'..='\u{FE0F}'
            | '\u{FEFF}'
            | '\u{E0000}'..='\u{E007F}'
            | '\u{E0100}'..='\u{E01EF}'
    )
}

pub fn render_reading(buf: &mut Buffer, area: Rect, v: &ReadingView, theme: &Theme) -> usize {
    buf.set_style(area, Style::default().bg(theme.bg).fg(theme.fg));
    let h = area.height as usize;
    let top = visible_top(v.top, v.cursor, h);
    for (row, (i, line)) in v.lines.iter().enumerate().skip(top).take(h).enumerate() {
        let y = area.y + row as u16;
        let selected = v.sel.is_some_and(|(a, b)| (a..=b).contains(&i));
        // The cursor line is brighter than the code-block grey, so it shows everywhere.
        let row_bg = if selected {
            theme.selection
        } else if i == v.cursor && v.focused && v.sel.is_none() {
            theme.tab_active_bg
        } else if line.fill {
            theme.gutter_bg
        } else {
            theme.bg
        };
        buf.set_style(Rect::new(area.x, y, area.width, 1), Style::default().bg(row_bg));
        // Hits are sorted by line: only this line's ones are checked per character.
        let from = v.hits.partition_point(|h| h.0 < i);
        let to = from + v.hits[from..].partition_point(|h| h.0 == i);
        let mut x = area.x;
        let mut col = 0;
        let mut last = None;
        'spans: for (text, look) in &line.spans {
            let mut s = look_style(*look, theme);
            if selected || !look.code {
                s = s.bg(row_bg);
            }
            for c in text.chars() {
                // Control characters (ESC, BEL, C1 …) would be sent to the terminal as commands.
                let c = match c {
                    '\t' => ' ',
                    c if c.is_control() => '\u{fffd}',
                    c => c,
                };
                let w = c.width().unwrap_or(0) as u16;
                if w == 0 {
                    // Combining marks belong to the character before. Joiners and variation
                    // selectors are left out, as in the editor: they would change how wide the
                    // terminal draws that cell.
                    // At most a few per cell: thousands in a row would make every frame slow.
                    if let Some(px) = last.filter(|_| !changes_width(c)) {
                        if buf[(px, y)].symbol().len() < MAX_CELL_BYTES {
                            let sym = format!("{}{c}", buf[(px, y)].symbol());
                            buf[(px, y)].set_symbol(&sym);
                        }
                    }
                    col += 1;
                    continue;
                }
                if x + w > area.right() {
                    // The rest of the line is off screen, marks included.
                    break 'spans;
                }
                last = Some(x);
                let mut cs = s;
                if let Some(k) = (from..to).find(|&k| (v.hits[k].1..v.hits[k].2).contains(&col)) {
                    cs = cs.bg(if v.current == Some(k) { theme.search_current } else { theme.search_match });
                }
                buf[(x, y)].set_char(c).set_style(cs);
                x += w;
                col += 1;
            }
        }
    }
    top
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::buffer_lines;
    use myde_core::markdown::render;

    #[test]
    fn draws_cursor_selection_and_code_background() {
        let theme = Theme::darcula();
        let out = render("# T\n\nText\n\n```c\nint x;\n```\n", 20);
        let area = Rect::new(0, 0, 20, 5);
        let mut buf = Buffer::empty(area);
        let v = ReadingView {
            lines: &out.lines,
            cursor: 2,
            sel: None,
            top: 0,
            hits: &[(2, 0, 2)],
            current: Some(0),
            focused: true,
        };
        assert_eq!(render_reading(&mut buf, area, &v, &theme), 0);
        let l = buffer_lines(&buf);
        assert_eq!(l[0].trim_end(), "T");
        assert_eq!(l[4].trim_end(), " int x;");
        assert_eq!(buf[(0, 0)].fg, theme.function, "heading color");
        assert!(buf[(0, 0)].modifier.contains(Modifier::UNDERLINED));
        assert_eq!(buf[(3, 2)].bg, theme.tab_active_bg, "cursor line");
        let v4 = ReadingView { cursor: 4, ..v };
        render_reading(&mut buf, area, &v4, &theme);
        assert_eq!(buf[(19, 4)].bg, theme.tab_active_bg, "the cursor is visible in a code block too");
        render_reading(&mut buf, area, &v, &theme);
        assert_eq!(buf[(0, 2)].bg, theme.search_current, "current hit");
        assert_eq!(buf[(19, 4)].bg, theme.gutter_bg, "code block over the whole width");
        assert_eq!(buf[(1, 4)].fg, theme.keyword, "C colors");
        let v = ReadingView { sel: Some((0, 2)), ..v };
        render_reading(&mut buf, area, &v, &theme);
        assert_eq!(buf[(10, 1)].bg, theme.selection);
        let v = ReadingView { cursor: 4, top: 0, ..v };
        assert_eq!(render_reading(&mut buf, Rect::new(0, 0, 20, 2), &v, &theme), 3, "cursor kept visible");
    }

    #[test]
    fn zero_width_characters_join_the_cell_before() {
        let out = render("e\u{301}x\n", 10);
        let area = Rect::new(0, 0, 10, 1);
        let mut buf = Buffer::empty(area);
        let v =
            ReadingView { lines: &out.lines, cursor: 0, sel: None, top: 0, hits: &[], current: None, focused: true };
        render_reading(&mut buf, area, &v, &Theme::darcula());
        assert_eq!(buf[(0, 0)].symbol(), "e\u{301}");
        assert_eq!(buf[(1, 0)].symbol(), "x");
    }

    #[test]
    fn joiners_and_variation_selectors_are_left_out() {
        // U+FE0F makes ⚠ two cells wide in many terminals, which would shift the rest of the line.
        let cells = |src: &str| {
            let out = render(src, 10);
            let area = Rect::new(0, 0, 10, 1);
            let mut buf = Buffer::empty(area);
            let v = ReadingView {
                lines: &out.lines,
                cursor: 0,
                sel: None,
                top: 0,
                hits: &[],
                current: None,
                focused: true,
            };
            render_reading(&mut buf, area, &v, &Theme::darcula());
            (0..10).map(|x| buf[(x, 0)].symbol().to_string()).collect::<Vec<_>>()
        };
        assert_eq!(cells("\u{26a0}\u{fe0f} x\n"), cells("\u{26a0} x\n"));
        assert_eq!(cells("a\u{200d}b\u{200b}c\n"), cells("abc\n"));
        assert_eq!(cells("e\u{301}\n")[0], "e\u{301}", "accents still join");
        assert_eq!(cells("\u{628}\u{64e}\n")[0], "\u{628}\u{64e}", "other marks too (Arabic fatha)");
    }

    #[test]
    fn endless_combining_marks_stay_cheap() {
        let src = format!("e{}x\n", "\u{301}".repeat(200_000));
        let out = render(&src, 10);
        let area = Rect::new(0, 0, 10, 1);
        let mut buf = Buffer::empty(area);
        let v =
            ReadingView { lines: &out.lines, cursor: 0, sel: None, top: 0, hits: &[], current: None, focused: true };
        let t = std::time::Instant::now();
        render_reading(&mut buf, area, &v, &Theme::darcula());
        assert!(t.elapsed() < std::time::Duration::from_millis(500), "{:?}", t.elapsed());
        assert!(buf[(0, 0)].symbol().len() <= MAX_CELL_BYTES + 4);
        assert_eq!(buf[(1, 0)].symbol(), "x");
    }

    #[test]
    fn control_characters_never_reach_the_terminal() {
        let out = render("Text \x1b]52;c;aGFsbG8=\x07 und \x1b[2J\tTab\u{9b}31m\n\n```\ncode\x1b[31m\n```\n", 60);
        let area = Rect::new(0, 0, 60, 4);
        let mut buf = Buffer::empty(area);
        let v =
            ReadingView { lines: &out.lines, cursor: 0, sel: None, top: 0, hits: &[], current: None, focused: true };
        render_reading(&mut buf, area, &v, &Theme::darcula());
        for y in 0..4 {
            for x in 0..60 {
                let sym = buf[(x, y)].symbol();
                assert!(!sym.chars().any(char::is_control), "({x},{y}): {sym:?}");
            }
        }
    }

    #[test]
    fn many_hits_draw_fast() {
        let src: String = (0..400).map(|i| format!("Zeile {i} {}\n\n", "e ".repeat(40))).collect();
        let out = render(&src, 200);
        let hits: Vec<(usize, usize, usize)> =
            (0..out.lines.len()).flat_map(|l| (0..40).map(move |k| (l, 2 * k, 2 * k + 1))).collect();
        let area = Rect::new(0, 0, 200, 60);
        let mut buf = Buffer::empty(area);
        let v = ReadingView {
            lines: &out.lines,
            cursor: 0,
            sel: None,
            top: 0,
            hits: &hits,
            current: Some(5),
            focused: true,
        };
        let t = std::time::Instant::now();
        render_reading(&mut buf, area, &v, &Theme::darcula());
        assert!(t.elapsed() < std::time::Duration::from_millis(30), "{:?}", t.elapsed());
        assert_eq!(buf[(10, 0)].bg, Theme::darcula().search_current);
    }
}
