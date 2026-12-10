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
    if area.height == 0 {
        return Vec::new();
    }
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
    /// Clock (and time left), rightmost; `true`: in the warning color.
    pub clock: Option<(&'a str, bool)>,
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
    let fixed = match info.position {
        Some((l, c)) => format!(
            "{l}:{c}  {}  {}{} ",
            info.line_ending,
            info.encoding,
            if info.read_only { "  [schreibgeschützt]" } else { "" }
        ),
        None => String::new(),
    };
    // The labels before the position take 30 cells or half the bar with it: a long one (a
    // switched-off server with its hint) is cut, else it pushed out the position and left no room
    // for any message.
    let max_right = (area.width as usize / 2).saturating_sub(fixed.chars().count()).max(30);
    if lsp.chars().count() > max_right {
        let keep = max_right.saturating_sub(3);
        lsp = if keep == 0 { String::new() } else { lsp.chars().take(keep).collect::<String>() + "…  " };
    }
    let right = lsp + &fixed;
    // A message that would be cut beside the clock wins over it (the clock is back with the next
    // key); only a warning clock (little time left) always stays.
    // Widths in cells (a branch or label may hold wide chars), at most the u16 range.
    let cells = |s: &str| u16::try_from(UnicodeWidthStr::width(s)).unwrap_or(u16::MAX);
    let rw = cells(&right);
    let room_without = area.width.saturating_sub(rw.saturating_add(3)) as usize;
    let message = info.message.map(crate::one_line);
    let fits = |extra: usize| message.as_deref().is_none_or(|m| UnicodeWidthStr::width(m) + extra <= room_without);
    let shown_clock = info.clock.filter(|(c, warn)| *warn || fits(UnicodeWidthStr::width(*c) + 2));
    let clock = shown_clock.map(|(c, _)| format!(" {c} ")).unwrap_or_default();
    let cw = cells(&clock);
    if let Some((_, warn)) = shown_clock.filter(|_| area.width > cw) {
        let style = if warn { base.fg(theme.error).add_modifier(Modifier::BOLD) } else { base };
        buf.set_stringn(area.right() - cw, area.y, &clock, cw as usize, style);
    }
    let area = Rect { width: area.width.saturating_sub(cw), ..area };
    if let Some(m) = message.as_deref() {
        let style = if info.error { base.fg(theme.error) } else { base };
        // Two cells before the right part; a cut message ends in "…" so it never runs into it.
        let room = area.width.saturating_sub(rw.saturating_add(3)) as usize;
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
            clock: None,
        };
        render_status(&mut buf, area, &info, &Theme::darcula());
        let line = &buffer_lines(&buf)[0];
        assert!(line.contains("Gespeichert"));
        assert!(line.contains("3:7  LF  UTF-8"));
    }

    /// The clock sits rightmost, the rest moves left of it; a warning clock is red.
    #[test]
    fn clock_is_rightmost_and_warns_in_red() {
        let area = Rect::new(0, 0, 70, 1);
        let mut buf = Buffer::empty(area);
        let info = StatusInfo {
            message: Some("Gespeichert"),
            error: false,
            position: Some((5, 21)),
            line_ending: "LF",
            encoding: "UTF-8",
            read_only: false,
            lsp: None,
            branch: None,
            mode: None,
            clock: Some(("11:18 · noch 12 min", true)),
        };
        let theme = Theme::darcula();
        render_status(&mut buf, area, &info, &theme);
        let line = &buffer_lines(&buf)[0];
        assert!(line.ends_with(" 11:18 · noch 12 min "), "{line:?}");
        assert!(line.contains("5:21  LF  UTF-8  11:18"), "{line:?}");
        let x = line.chars().position(|c| c == '·').unwrap() as u16;
        assert_eq!(buf[(x, 0)].fg, theme.error);
    }

    /// A message that does not fit beside the clock hides it, unless the clock warns.
    #[test]
    fn long_message_hides_the_clock_unless_it_warns() {
        let area = Rect::new(0, 0, 50, 1);
        let msg = "Umbenennen: Enter übernehmen · Esc abbrechen";
        for (warn, shown) in [(false, false), (true, true)] {
            let mut buf = Buffer::empty(area);
            let info = StatusInfo {
                message: Some(msg),
                error: false,
                position: None,
                line_ending: "",
                encoding: "",
                read_only: false,
                lsp: None,
                branch: None,
                mode: None,
                clock: Some(("11:18", warn)),
            };
            render_status(&mut buf, area, &info, &Theme::darcula());
            let line = &buffer_lines(&buf)[0];
            assert_eq!(line.contains("11:18"), shown, "{line:?}");
            assert_eq!(line.contains("Esc abbrechen"), !shown, "{line:?}");
        }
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
            clock: None,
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
            clock: None,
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

#[cfg(test)]
mod qa_tests {
    use super::*;
    use crate::buffer_lines;

    fn line(width: u16, lsp: &str, message: Option<&str>) -> String {
        let area = Rect::new(0, 0, width, 1);
        let mut buf = Buffer::empty(area);
        let info = StatusInfo {
            message,
            error: false,
            position: Some((2, 1)),
            line_ending: "LF",
            encoding: "UTF-8",
            read_only: false,
            lsp: Some(lsp),
            branch: None,
            mode: None,
            clock: Some(("11:02", false)),
        };
        render_status(&mut buf, area, &info, &Theme::darcula());
        buffer_lines(&buf)[0].clone()
    }

    /// A shell or Python file without its (switched-off) server: the long hint label must not
    /// push out position and messages – the status bar stayed empty at 110 columns.
    #[test]
    fn a_long_server_label_is_cut_not_the_whole_bar() {
        let gated = "bash-language-server aus (kann Projektcode ausführen) – einschalten: config.toml \
                     [lsp.shellscript] command = [\"bash-language-server\"…]";
        for width in [80, 110, 140] {
            let l = line(width, gated, Some("Alle Dateien gespeichert"));
            assert!(l.contains("2:1  LF  UTF-8"), "{width}: {l:?}");
            assert!(l.contains("Alle Dateien gespeichert"), "{width}: {l:?}");
            assert!(l.contains("bash-language-server") && l.contains('…'), "{width}: {l:?}");
        }
        // Short labels stay whole, as on an exam PC without clangd at 80 columns.
        let l = line(80, "ohne clangd: Fehler von gcc", None);
        assert!(l.contains("ohne clangd: Fehler von gcc  2:1  LF  UTF-8"), "{l:?}");
    }
}
