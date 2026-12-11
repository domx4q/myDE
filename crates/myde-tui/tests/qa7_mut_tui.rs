//! QA round 7 (mutation testing): the drawing functions at their exact limits – a label that just
//! fits, a tab exactly as wide as the bar, an area away from the screen origin – where an off-by-one
//! turns into a cut text, a vanished element or a draw outside the area.

use myde_tui::buffer_lines;
use myde_tui::chrome::{self, StatusInfo, TabInfo};
use myde_tui::theme::Theme;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

fn info<'a>() -> StatusInfo<'a> {
    StatusInfo {
        message: None,
        error: false,
        position: None,
        line_ending: "LF",
        encoding: "UTF-8",
        read_only: false,
        lsp: None,
        branch: None,
        mode: None,
        clock: None,
    }
}

/// The status bar line and the free room `render_status` reports.
fn status(width: u16, info: &StatusInfo) -> (String, Rect) {
    let area = Rect::new(0, 0, width, 1);
    let mut buf = Buffer::empty(area);
    let free = chrome::render_status(&mut buf, area, info, &Theme::darcula());
    (buffer_lines(&buf).remove(0), free)
}

fn tabs(names: &[&str]) -> Vec<TabInfo> {
    names.iter().map(|n| TabInfo { title: n.to_string(), dirty: false, color: None }).collect()
}

/// Ten tabs of 4 cells plus a separator each in a bar of exactly 35 cells: the last seven fit
/// exactly, so the bar starts at the fourth tab – not earlier (the active tab would be cut off),
/// not later (a tab that fits would be hidden).
#[test]
fn tabs_start_exactly_where_the_active_one_still_fits() {
    let names: Vec<String> = (0..10).map(|i| format!("t{i}")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let area = Rect::new(0, 0, 35, 1);
    let mut buf = Buffer::empty(area);
    let hits = chrome::render_tabs(&mut buf, area, &tabs(&names), 9, &Theme::darcula());
    let want: Vec<(u16, u16, usize)> = (3..10).map(|i| ((i as u16 - 3) * 5, (i as u16 - 3) * 5 + 4, i)).collect();
    assert_eq!(hits, want);
    assert_eq!(buffer_lines(&buf)[0], " t3 │ t4 │ t5 │ t6 │ t7 │ t8 │ t9 │");
}

/// An active tab wider than the whole bar is still the one shown (cut), not skipped.
#[test]
fn an_active_tab_wider_than_the_bar_is_shown() {
    let area = Rect::new(0, 0, 10, 1);
    let mut buf = Buffer::empty(area);
    let hits = chrome::render_tabs(&mut buf, area, &tabs(&["a.c", "ein_sehr_langer_name.c"]), 1, &Theme::darcula());
    assert_eq!(hits, vec![(0, 10, 1)]);
    assert_eq!(buffer_lines(&buf)[0], " ein_sehr_");
}

/// A tab bar away from the screen's left edge draws its separators like one at the edge.
#[test]
fn tabs_away_from_the_left_edge_keep_their_separators() {
    let screen = Rect::new(0, 0, 40, 1);
    let mut buf = Buffer::empty(screen);
    let hits = chrome::render_tabs(&mut buf, Rect::new(5, 0, 30, 1), &tabs(&["a.c", "b.c"]), 0, &Theme::darcula());
    assert_eq!(hits, vec![(5, 10, 0), (11, 16, 1)]);
    assert_eq!(buffer_lines(&buf)[0], "      a.c │ b.c │                       ");
}

/// Labels (server, branch) take at most 30 cells together with the mode: one that fits exactly
/// stays whole, a longer one is cut with "…" to exactly the room left beside the mode, and with
/// less than two cells left it is dropped instead of showing a lone "…".
#[test]
fn labels_are_cut_exactly_to_their_room() {
    let label = "a".repeat(28);
    let (l, _) = status(60, &StatusInfo { lsp: Some(&label), ..info() });
    assert_eq!(l, format!("{}{label}  ", " ".repeat(30)), "28 + 2 cells fit exactly");
    // "M  " leaves 30 - 3 - 2 = 25 cells for the cut label.
    let (l, _) = status(60, &StatusInfo { lsp: Some(&label), mode: Some("M"), ..info() });
    assert_eq!(l, format!("{}M  {}…  ", " ".repeat(30), "a".repeat(24)));
    // A 24-cell mode (26 with its gap) leaves two cells: one char and "…".
    let mode = "m".repeat(24);
    let (l, _) = status(60, &StatusInfo { lsp: Some("abc"), mode: Some(&mode), ..info() });
    assert!(l.ends_with(&format!("{mode}  a…  ")), "{l:?}");
    // One cell left: no label at all.
    let mode = "m".repeat(25);
    let (l, _) = status(60, &StatusInfo { lsp: Some("abc"), mode: Some(&mode), ..info() });
    assert!(l.ends_with(&format!("{mode}  ")) && !l.contains('a') && !l.contains('…'), "{l:?}");
}

/// Without a message the right part must fit together with a warning clock: else the labels go,
/// then line ending and encoding – exactly at the width where they no longer fit.
#[test]
fn the_right_part_makes_room_for_a_warning_clock() {
    let full = StatusInfo { position: Some((1, 1)), lsp: Some("clangd"), clock: Some(("11:18", true)), ..info() };
    // "clangd  1:1  LF  UTF-8 " (23) + " 11:18 " (7) = 30 cells.
    assert_eq!(status(30, &full).0, "clangd  1:1  LF  UTF-8  11:18 ");
    for width in [27, 29] {
        let (l, _) = status(width, &full);
        assert!(!l.contains("clangd") && l.ends_with("1:1  LF  UTF-8  11:18 "), "{width}: {l:?}");
    }
    // "1:1  LF  UTF-8 " (15) + 7 = 22 fits exactly; at 21 only the position is left.
    assert_eq!(status(22, &full).0, "1:1  LF  UTF-8  11:18 ");
    let (l, _) = status(21, &full);
    assert!(!l.contains("LF") && l.ends_with("1:1  11:18 "), "{l:?}");
}

/// With a message: the labels go first, then line ending and encoding; a message too long for
/// even the shortest right part keeps line ending and encoding when 30 cells stay for it anyway.
#[test]
fn a_message_pushes_out_labels_then_line_ending() {
    let server = "s".repeat(25);
    let msg = "m".repeat(40);
    let (l, _) = status(80, &StatusInfo { message: Some(&msg), position: Some((1, 1)), lsp: Some(&server), ..info() });
    assert!(l.contains(&msg) && l.ends_with("1:1  LF  UTF-8 ") && !l.contains('s'), "{l:?}");
    // 70 cells: beside "1:1  LF  UTF-8 " there are 62, beside "1:1 " 73.
    let msg = "m".repeat(70);
    let (l, _) = status(80, &StatusInfo { message: Some(&msg), position: Some((1, 1)), ..info() });
    assert!(l.contains(&msg) && l.ends_with("1:1 ") && !l.contains("LF"), "{l:?}");
    // 80 cells fit nowhere: cut beside line ending and encoding (62 >= 30 cells for it).
    let msg = "m".repeat(80);
    let (l, _) = status(80, &StatusInfo { message: Some(&msg), position: Some((1, 1)), ..info() });
    assert!(l.ends_with("…  1:1  LF  UTF-8 "), "{l:?}");
}

/// A quiet clock stays while message and clock both fit, and goes exactly when they do not.
#[test]
fn a_quiet_clock_stays_exactly_while_the_message_fits_beside_it() {
    // 60 - 15 (position) - 3 = 42 cells: message + " 11:18 " (7) fit up to a 35-cell message.
    let clocked = |n: usize| {
        let msg = "m".repeat(n);
        let (l, _) = status(
            60,
            &StatusInfo { message: Some(&msg), position: Some((1, 1)), clock: Some(("11:18", false)), ..info() },
        );
        assert!(l.contains(&msg), "{n}: {l:?}");
        l.ends_with(" 11:18 ")
    };
    assert!(clocked(11));
    assert!(clocked(35));
    assert!(!clocked(36));
}

/// The free room for hints starts one cell into the bar and ends two cells before the right part,
/// wherever the bar stands.
#[test]
fn the_free_room_lies_between_the_edge_and_the_right_part() {
    let area = Rect::new(3, 2, 60, 1);
    let mut buf = Buffer::empty(Rect::new(0, 0, 70, 4));
    let free =
        chrome::render_status(&mut buf, area, &StatusInfo { position: Some((1, 1)), ..info() }, &Theme::darcula());
    assert_eq!(free, Rect::new(4, 2, 42, 1));
    let row = &buffer_lines(&buf)[2];
    assert_eq!(row.find("1:1"), Some(3 + 60 - 15), "{row:?}");
}

/// A hint is cut with "…" to exactly its room (wide chars count two cells).
#[test]
fn hints_are_cut_to_exactly_their_room() {
    let hint = |w: u16, text: &str| {
        let area = Rect::new(0, 0, w, 1);
        let mut buf = Buffer::empty(area);
        chrome::render_hint(&mut buf, area, text);
        buffer_lines(&buf).remove(0)
    };
    assert_eq!(hint(4, "abcdef"), "abc…");
    assert_eq!(hint(6, "abcdef"), "abcdef");
    // One cell holds no useful hint: no lone "…".
    assert_eq!(hint(1, "abcdef"), " ");
    // The cell after a wide char reads as a blank here.
    assert_eq!(hint(4, "日本語x"), "日 … ");
    assert_eq!(hint(5, "日本語x"), "日 本 …");
}

mod editor {
    use super::*;
    use myde_core::lexer::Highlighter;
    use myde_core::testutil::doc;
    use myde_core::{Document, Settings};
    use myde_tui::editor::{Deco, render_editor};
    use myde_tui::view::ViewState;

    fn draw(d: &Document, area: Rect, view: &mut ViewState, deco: &Deco) -> (Buffer, Option<(u16, u16)>) {
        let mut buf = Buffer::empty(area);
        let mut hl = Highlighter::new(d.lang);
        let cur = render_editor(&mut buf, area, d, view, &mut hl, deco, &Theme::darcula(), &Settings::default());
        (buf, cur)
    }

    /// Search hits, the current one, the bracket pair and a usage each color exactly their chars.
    #[test]
    fn backgrounds_cover_exactly_their_chars() {
        let t = Theme::darcula();
        let d = doc("abcdefghij|");
        let deco = Deco {
            matches: &[(0, 1), (2, 3)],
            current: Some(1),
            brace: Some((4, 6)),
            usages: &[(8, 9, true)],
            ..Deco::default()
        };
        let (buf, _) = draw(&d, Rect::new(0, 0, 20, 2), &mut ViewState::default(), &deco);
        // Gutter " 1 " is three cells wide.
        let bg = |i: u16| buf[(3 + i, 0)].bg;
        assert_eq!(bg(0), t.search_match);
        assert_eq!(bg(2), t.search_current);
        assert_eq!((bg(4), bg(6)), (t.brace, t.brace));
        assert_eq!((bg(5), bg(7)), (t.current_line, t.current_line));
        assert_eq!(bg(8), t.usage_write);
        assert_eq!(bg(9), t.current_line);
    }

    /// Gutter: `✓` and a mnemonic badge on exactly their lines; where a breakpoint takes the first
    /// column, the bookmark shows as the accent-colored line number – only there.
    #[test]
    fn bookmarks_and_breakpoints_share_the_gutter() {
        let t = Theme::darcula();
        let d = doc("|a\nb\nc\nd");
        let deco = Deco { bookmarks: &[(0, None), (1, Some('x')), (3, Some('3'))], marks: &[2, 3], ..Deco::default() };
        let (buf, _) = draw(&d, Rect::new(0, 0, 10, 4), &mut ViewState::default(), &deco);
        let l = buffer_lines(&buf);
        assert_eq!(&l[..], ["✓1 a      ", "x2 b      ", "●3 c      ", "●4 d      "]);
        assert_eq!(buf[(0, 0)].fg, t.accent);
        assert_eq!((buf[(0, 1)].fg, buf[(0, 1)].bg), (t.bg, t.accent), "a mnemonic is a badge");
        assert_eq!(buf[(1, 3)].fg, t.accent, "bookmark under a breakpoint: accent number");
        for y in 0..3 {
            assert_eq!(buf[(1, y)].fg, t.gutter_fg, "line {y}: plain number");
        }
    }

    /// A secondary caret is drawn on its own row only, not at its column on every later row.
    #[test]
    fn a_secondary_caret_stays_on_its_row() {
        let t = Theme::darcula();
        let d = doc("ab|c\nxyz\n|q");
        let (buf, cur) = draw(&d, Rect::new(0, 0, 10, 3), &mut ViewState::default(), &Deco::default());
        assert_eq!(buf[(3 + 2, 0)].bg, t.secondary_caret);
        assert_ne!(buf[(3 + 2, 1)].bg, t.secondary_caret);
        assert_eq!(cur, Some((3, 2)));
    }

    /// A stored first row past the end of the top line (it got shorter) is brought back into it.
    #[test]
    fn a_wrapped_top_row_past_the_line_is_clamped() {
        let d = doc("|aaaa bbbb\nc\n");
        // Width 12 - gutter 3 - 1 = 8: the first line takes two rows.
        let mut view = ViewState::default();
        (view.wrap, view.follow, view.top_sub, view.height, view.width) = (true, false, 9, 3, 8);
        let (buf, _) = draw(&d, Rect::new(0, 0, 12, 3), &mut view, &Deco::default());
        assert_eq!(view.top_sub, 1);
        assert_eq!(buffer_lines(&buf)[0].trim_end(), "   bbbb");
    }

    /// A hint standing right at the start of a wrapped row is not part of the text columns before
    /// it: a tab after it still runs to the stop the text gives it (column 8 to 12).
    #[test]
    fn a_hint_at_a_wrapped_row_start_keeps_the_tab_stops() {
        let d = doc("|aaaaaaaa\tc\n");
        let mut view = ViewState::default();
        (view.wrap, view.inlays, view.height, view.width) = (true, vec![(8, 2)], 3, 8);
        let hints = [(8, "h:".to_string())];
        let deco = Deco { inlays: &hints, ..Deco::default() };
        let (buf, _) = draw(&d, Rect::new(0, 0, 12, 3), &mut view, &deco);
        let l = buffer_lines(&buf);
        assert_eq!(l[0].trim_end(), " 1 aaaaaaaa");
        assert_eq!(l[1].trim_end(), "   h:    c");
    }
}
