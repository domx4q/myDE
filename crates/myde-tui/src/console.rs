//! Run window and terminal: a vt100 screen in the panel below the editor, places underlined.

use crate::theme::Theme;
use myde_core::textsel::TextSel;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};

/// A clickable place in a visible row (screen columns).
pub struct Mark {
    pub row: u16,
    pub from: u16,
    pub to: u16,
    pub color: Color,
    pub selected: bool,
}

fn color(c: vt100::Color) -> Option<Color> {
    match c {
        vt100::Color::Default => None,
        vt100::Color::Idx(i) => Some(Color::Indexed(i)),
        vt100::Color::Rgb(r, g, b) => Some(Color::Rgb(r, g, b)),
    }
}

/// Header plus the visible screen rows. Returns the cursor when `focused`, the program shows
/// one and the view is at the newest output. `sel` is marked text in absolute rows together with
/// the absolute row shown first.
#[allow(clippy::too_many_arguments)]
pub fn render_console(
    buf: &mut Buffer,
    area: Rect,
    title: &str,
    screen: &vt100::Screen,
    marks: &[Mark],
    sel: Option<(&TextSel, usize)>,
    focused: bool,
    theme: &Theme,
) -> Option<(u16, u16)> {
    let base = Style::default().bg(theme.bg).fg(theme.fg);
    buf.set_style(area, base);
    if area.height == 0 || area.width == 0 {
        return None;
    }
    let w = area.width as usize;
    let hs = if focused { base.bg(theme.tab_active_bg).add_modifier(Modifier::BOLD) } else { base.bg(theme.tab_bg) };
    buf.set_stringn(area.x, area.y, format!("{title:<w$}"), w, hs);
    let body = area.height - 1;
    for r in 0..body {
        let y = area.y + 1 + r;
        let mark = marks.iter().find(|m| m.row == r);
        let row_bg = mark.filter(|m| m.selected).map(|_| if focused { theme.selection } else { theme.current_line });
        let marked = sel.and_then(|(s, top)| s.cells_in(top + usize::from(r)));
        for c in 0..area.width {
            let Some(cell) = screen.cell(r, c) else { continue };
            if cell.is_wide_continuation() {
                continue;
            }
            let mut s = base;
            if let Some(fg) = color(cell.fgcolor()) {
                s = s.fg(fg);
            }
            if let Some(bg) = color(cell.bgcolor()) {
                s = s.bg(bg);
            }
            if cell.bold() {
                s = s.add_modifier(Modifier::BOLD);
            }
            if cell.dim() {
                s = s.add_modifier(Modifier::DIM);
            }
            if cell.italic() {
                s = s.add_modifier(Modifier::ITALIC);
            }
            if cell.underline() {
                s = s.add_modifier(Modifier::UNDERLINED);
            }
            if cell.inverse() {
                s = s.add_modifier(Modifier::REVERSED);
            }
            if let Some(bg) = row_bg {
                s = s.bg(bg);
            }
            if marked.is_some_and(|(from, to)| usize::from(c) >= from && usize::from(c) < to) {
                s = s.bg(theme.selection).remove_modifier(Modifier::REVERSED);
            }
            if let Some(m) = mark {
                if c >= m.from && c < m.to {
                    s = s.fg(m.color).add_modifier(Modifier::UNDERLINED);
                }
            }
            let sym = if cell.has_contents() { cell.contents() } else { " " };
            buf[(area.x + c, y)].set_symbol(sym).set_style(s);
        }
    }
    let (cr, cc) = screen.cursor_position();
    (focused && !screen.hide_cursor() && screen.scrollback() == 0 && cr < body && cc < area.width)
        .then_some((area.x + cc, area.y + 1 + cr))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::buffer_lines;

    #[test]
    fn screen_rows_colors_marks_and_cursor() {
        let mut p = vt100::Parser::new(3, 30, 0);
        p.process(b"hello \x1b[31mred\x1b[0m\x1b[2mdim\x1b[0m\r\nmain.c:3:1: error: x\r\n$ ");
        let area = Rect::new(0, 0, 30, 4);
        let mut buf = Buffer::empty(area);
        let t = Theme::darcula();
        let marks = [Mark { row: 1, from: 0, to: 10, color: t.error, selected: true }];
        let cur = render_console(&mut buf, area, " Run: main", p.screen(), &marks, None, true, &t);
        let lines = buffer_lines(&buf);
        assert!(lines[0].starts_with(" Run: main"));
        assert!(lines[1].starts_with("hello red"));
        assert_eq!(buf[(6, 1)].fg, Color::Indexed(1));
        assert!(buf[(9, 1)].modifier.contains(Modifier::DIM) && !buf[(8, 1)].modifier.contains(Modifier::DIM));
        assert!(buf[(0, 2)].modifier.contains(Modifier::UNDERLINED));
        assert_eq!(buf[(0, 2)].fg, t.error);
        assert!(!buf[(12, 2)].modifier.contains(Modifier::UNDERLINED));
        assert_eq!(buf[(15, 2)].bg, t.selection, "selected place row");
        assert_eq!(cur, Some((2, 3)));
        assert_eq!(render_console(&mut buf, area, "x", p.screen(), &marks, None, false, &t), None);
        let tiny = Rect::new(0, 0, 5, 1);
        render_console(&mut Buffer::empty(tiny), tiny, "x", p.screen(), &marks, None, true, &t);
    }
}
