//! Tool windows docked below the editor (Problems; later Run and Terminal).

use crate::shapes::{self, Shape};
use crate::theme::Theme;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};

pub struct ProblemRow<'a> {
    pub severity: u8,
    /// 1-based.
    pub line: usize,
    /// 1-based.
    pub col: usize,
    pub message: &'a str,
}

pub fn render_problems(
    buf: &mut Buffer,
    area: Rect,
    file: &str,
    rows: &[ProblemRow],
    selected: usize,
    focused: bool,
    theme: &Theme,
) {
    let style = Style::default().bg(theme.gutter_bg).fg(theme.fg);
    buf.set_style(area, style);
    if area.height == 0 || area.width == 0 {
        return;
    }
    let w = area.width as usize;
    let errors = rows.iter().filter(|r| r.severity == 1).count();
    let warnings = rows.iter().filter(|r| r.severity == 2).count();
    let head = format!(
        " Problems: {file} – {errors} Fehler, {warnings} {}   (Ctrl+C kopieren · Alt+6 · Shift+Esc schließen)",
        if warnings == 1 { "Warnung" } else { "Warnungen" }
    );
    let hs = if focused { style.bg(theme.tab_active_bg).add_modifier(Modifier::BOLD) } else { style.bg(theme.tab_bg) };
    buf.set_stringn(area.x, area.y, format!("{head:<w$}"), w, hs);
    let body = area.height.saturating_sub(1) as usize;
    if body == 0 {
        return;
    }
    if rows.is_empty() {
        buf.set_stringn(
            area.x + 1,
            area.y + 1,
            "Keine Probleme in dieser Datei",
            w.saturating_sub(1),
            style.fg(theme.gutter_fg),
        );
        return;
    }
    let first = selected.saturating_sub(body - 1);
    for (row, (i, r)) in rows.iter().enumerate().skip(first).take(body).enumerate() {
        let y = area.y + 1 + row as u16;
        let bg = match (i == selected, focused) {
            (true, true) => theme.selection,
            (true, false) => theme.current_line,
            _ => theme.gutter_bg,
        };
        if i == selected {
            shapes::record(Shape::Pick { area: Rect::new(area.x, y, w as u16, 1), base: theme.gutter_bg, fill: bg });
        }
        let s = style.bg(bg);
        buf.set_stringn(area.x, y, " ".repeat(w), w, s);
        let (label, color) = match r.severity {
            1 => ("Fehler", theme.error),
            2 => ("Warnung", theme.warning),
            _ => ("Hinweis", theme.gutter_fg),
        };
        buf.set_stringn(area.x + 1, y, label, w.saturating_sub(1).min(7), s.fg(color));
        let text = format!("{}:{}  {}", r.line, r.col, crate::one_line(r.message));
        buf.set_stringn(area.x + 9, y, text, w.saturating_sub(9), s);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::buffer_lines;

    #[test]
    fn problems_header_rows_and_selection() {
        let area = Rect::new(0, 0, 70, 4);
        let mut buf = Buffer::empty(area);
        let rows = [
            ProblemRow { severity: 1, line: 3, col: 5, message: "Expected ';' after expression" },
            ProblemRow { severity: 2, line: 7, col: 1, message: "unused variable 'x'" },
        ];
        render_problems(&mut buf, area, "a.c", &rows, 1, true, &Theme::darcula());
        let lines = buffer_lines(&buf);
        assert!(lines[0].contains("Problems: a.c") && lines[0].contains("1 Fehler, 1 Warnung"));
        assert!(lines[1].contains("Fehler") && lines[1].contains("3:5  Expected ';' after expression"));
        assert!(lines[2].contains("Warnung") && lines[2].contains("7:1  unused variable 'x'"));
        assert_eq!(buf[(20, 2)].bg, Theme::darcula().selection);
        let mut empty = Buffer::empty(area);
        render_problems(&mut empty, area, "a.c", &[], 0, false, &Theme::darcula());
        assert!(buffer_lines(&empty)[1].contains("Keine Probleme"));
        render_problems(
            &mut Buffer::empty(Rect::new(0, 0, 5, 1)),
            Rect::new(0, 0, 5, 1),
            "a.c",
            &rows,
            0,
            true,
            &Theme::darcula(),
        );
    }
}
