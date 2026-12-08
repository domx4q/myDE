//! Tab bar and status bar.

use crate::shapes::{self, Shape};
use crate::theme::Theme;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

pub struct TabInfo {
    pub title: String,
    pub dirty: bool,
    /// Name color (Git state of the file).
    pub color: Option<Color>,
}

/// Returns hit ranges `(x_start, x_end, tab_index)` for mouse clicks.
pub fn render_tabs(
    buf: &mut Buffer,
    area: Rect,
    tabs: &[TabInfo],
    active: usize,
    theme: &Theme,
) -> Vec<(u16, u16, usize)> {
    let base = Style::default().bg(theme.tab_bg).fg(theme.tab_fg);
    buf.set_style(area, base);
    let label = |t: &TabInfo| format!(" {}{} ", if t.dirty { "*" } else { "" }, t.title);
    // Widths in cells: a CJK char takes two.
    let cells = |s: &str| unicode_width::UnicodeWidthStr::width(s);
    // Many tabs: start late enough that the active one is fully visible.
    let width = |t: &TabInfo| cells(&label(t)) + 1;
    let mut first = 0;
    while first < active
        && active < tabs.len()
        && tabs[first..=active].iter().map(width).sum::<usize>() > area.width as usize
    {
        first += 1;
    }
    let mut x = area.x;
    let mut hits = Vec::new();
    for (i, t) in tabs.iter().enumerate().skip(first) {
        let label = label(t);
        let w = (cells(&label) as u16).min(area.right().saturating_sub(x));
        if w == 0 {
            break;
        }
        let mut style = if i == active {
            Style::default().bg(theme.tab_active_bg).fg(theme.fg).add_modifier(Modifier::BOLD)
        } else {
            base
        };
        if let Some(c) = t.color {
            style = style.fg(c);
        }
        buf.set_stringn(x, area.y, &label, w as usize, style);
        let tab = Rect::new(x, area.y, w, 1);
        let sep = x + w < area.right();
        shapes::record(Shape::Tab { area: tab, active: i == active, accent: theme.accent, sep });
        hits.push((x, x + w, i));
        x += w;
        if sep {
            buf.set_stringn(x, area.y, "│", 1, base.fg(theme.gutter_fg));
            x += 1;
        }
    }
    hits
}

pub struct StatusInfo<'a> {
    pub message: Option<&'a str>,
    pub error: bool,
    /// 1-based line and column.
    pub position: Option<(usize, usize)>,
    pub line_ending: &'a str,
    pub encoding: &'a str,
    pub read_only: bool,
    pub lsp: Option<&'a str>,
    /// Git branch of the project.
    pub branch: Option<&'a str>,
    /// Vim mode with a started command (Spec 11.6).
    pub mode: Option<&'a str>,
}

pub fn render_status(buf: &mut Buffer, area: Rect, info: &StatusInfo, theme: &Theme) {
    let base = Style::default().bg(theme.status_bg).fg(theme.status_fg);
    buf.set_style(area, base);
    let mut lsp = info.lsp.map(|l| format!("{l}  ")).unwrap_or_default();
    if let Some(b) = info.branch {
        lsp = format!("Git: {b}  {lsp}");
    }
    if let Some(m) = info.mode {
        lsp = format!("{m}  {lsp}");
    }
    let right = match info.position {
        Some((l, c)) => format!(
            "{lsp}{l}:{c}  {}  {}{} ",
            info.line_ending,
            info.encoding,
            if info.read_only { "  [schreibgeschützt]" } else { "" }
        ),
        None => lsp,
    };
    let rw = right.chars().count() as u16;
    if let Some(m) = info.message {
        let style = if info.error { base.fg(theme.error) } else { base };
        // Two cells before the right part; a cut message ends in "…" so it never runs into it.
        let room = area.width.saturating_sub(rw + 3) as usize;
        let shown: String = if UnicodeWidthStr::width(m) > room && room > 0 {
            let mut s = String::new();
            for c in m.chars() {
                if UnicodeWidthStr::width(s.as_str()) + c.width().unwrap_or(0) + 1 > room {
                    break;
                }
                s.push(c);
            }
            s.push('…');
            s
        } else {
            m.to_string()
        };
        buf.set_stringn(area.x + 1, area.y, &shown, room, style);
    }
    if rw <= area.width {
        buf.set_string(area.right() - rw, area.y, &right, base);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::buffer_lines;

    #[test]
    fn tabs_and_hits() {
        let area = Rect::new(0, 0, 30, 1);
        let mut buf = Buffer::empty(Rect::new(0, 0, 30, 1));
        let tabs = [
            TabInfo { title: "a.c".into(), dirty: false, color: None },
            TabInfo { title: "b.c".into(), dirty: true, color: None },
        ];
        let hits = render_tabs(&mut buf, area, &tabs, 0, &Theme::darcula());
        assert!(buffer_lines(&buf)[0].starts_with(" a.c │ *b.c "));
        assert_eq!(hits, vec![(0, 5, 0), (6, 12, 1)]);
    }

    #[test]
    fn the_active_tab_stays_visible_with_many_tabs() {
        let area = Rect::new(0, 0, 40, 1);
        let mut buf = Buffer::empty(area);
        let tabs: Vec<TabInfo> =
            (0..10).map(|i| TabInfo { title: format!("datei_{i}.c"), dirty: i == 9, color: None }).collect();
        let hits = render_tabs(&mut buf, area, &tabs, 9, &Theme::darcula());
        assert!(hits.iter().any(|h| h.2 == 9));
        assert!(buffer_lines(&buf)[0].contains("*datei_9.c"));
        let hits = render_tabs(&mut buf, area, &tabs, 0, &Theme::darcula());
        assert_eq!(hits[0].2, 0);
    }

    #[test]
    fn wide_tab_names_count_cells() {
        let area = Rect::new(0, 0, 30, 1);
        let mut buf = Buffer::empty(area);
        let tabs = [
            TabInfo { title: "日本.c".into(), dirty: false, color: None },
            TabInfo { title: "b.c".into(), dirty: false, color: None },
        ];
        let hits = render_tabs(&mut buf, area, &tabs, 0, &Theme::darcula());
        assert!(buffer_lines(&buf)[0].starts_with(" 日 本 .c │ b.c "), "{:?}", buffer_lines(&buf)[0]);
        assert_eq!(hits, vec![(0, 8, 0), (9, 14, 1)]);
    }

    #[test]
    fn status_shows_position() {
        let area = Rect::new(0, 0, 50, 1);
        let mut buf = Buffer::empty(Rect::new(0, 0, 50, 1));
        let info = StatusInfo {
            message: Some("Gespeichert"),
            error: false,
            position: Some((3, 7)),
            line_ending: "LF",
            encoding: "UTF-8",
            read_only: false,
            lsp: None,
            branch: None,
            mode: None,
        };
        render_status(&mut buf, area, &info, &Theme::darcula());
        let line = &buffer_lines(&buf)[0];
        assert!(line.contains("Gespeichert"));
        assert!(line.contains("3:7  LF  UTF-8"));
    }

    /// A long message is cut with "…" and keeps a gap: it never runs into the right part.
    #[test]
    fn long_message_is_cut_before_the_right_part() {
        let area = Rect::new(0, 0, 60, 1);
        let mut buf = Buffer::empty(area);
        let info = StatusInfo {
            message: Some("Vorlage: Tab nächstes Feld · Shift+Tab zurück · Esc fertig"),
            error: false,
            position: Some((5, 21)),
            line_ending: "LF",
            encoding: "UTF-8",
            read_only: false,
            lsp: Some("ohne clangd: Fehler von gcc"),
            branch: None,
            mode: None,
        };
        render_status(&mut buf, area, &info, &Theme::darcula());
        let line = &buffer_lines(&buf)[0];
        let cut = line.find('…').expect("cut message ends in …");
        let label = line.find("ohne clangd").unwrap();
        assert!(label >= cut + '…'.len_utf8() + 2, "gap before the label: {line:?}");
    }

    #[test]
    fn status_shows_lsp_label() {
        let area = Rect::new(0, 0, 60, 1);
        let mut buf = Buffer::empty(area);
        let info = StatusInfo {
            message: None,
            error: false,
            position: Some((1, 1)),
            line_ending: "LF",
            encoding: "UTF-8",
            read_only: false,
            lsp: Some("clangd"),
            branch: Some("main"),
            mode: Some("NORMAL"),
        };
        render_status(&mut buf, area, &info, &Theme::darcula());
        assert!(buffer_lines(&buf)[0].contains("NORMAL  Git: main  clangd  1:1  LF"));
    }

    #[test]
    fn a_tab_name_takes_its_git_color() {
        let t = Theme::darcula();
        let area = Rect::new(0, 0, 30, 1);
        let mut buf = Buffer::empty(area);
        let tabs = [
            TabInfo { title: "a.c".into(), dirty: false, color: Some(t.vcs_modified) },
            TabInfo { title: "b.c".into(), dirty: false, color: None },
        ];
        render_tabs(&mut buf, area, &tabs, 0, &t);
        assert_eq!(buf[(1, 0)].fg, t.vcs_modified, "active tab");
        assert_eq!(buf[(7, 0)].fg, t.tab_fg);
    }
}
