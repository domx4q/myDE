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

mod view {
    use myde_core::Rope;
    use myde_core::text::line_start;
    use myde_tui::view::{ViewState, wrap_rows, wrap_starts};

    fn view(height: usize, width: usize) -> ViewState {
        let mut v = ViewState::default();
        (v.height, v.width) = (height, width);
        v
    }

    /// Wrapped rows: strictly growing starts, no row wider than the view unless it is one char
    /// that is wider by itself – for every short text of letters, spaces, tabs and wide chars.
    #[test]
    fn wrapped_rows_never_overflow_or_repeat() {
        let alphabet = ['a', ' ', '日', '\t'];
        let mut texts = vec![String::new()];
        for _ in 0..6 {
            let longer: Vec<String> = texts
                .iter()
                .filter(|t| t.chars().count() == texts.last().unwrap().chars().count())
                .flat_map(|t| alphabet.iter().map(move |c| format!("{t}{c}")))
                .collect();
            texts.extend(longer);
        }
        for text in &texts {
            let rope = Rope::from_str(text);
            let n = text.chars().count();
            // Column after each char (tab stops of 4 from the line start).
            let mut ends = vec![0];
            for c in text.chars() {
                let at = *ends.last().unwrap();
                ends.push(at + myde_core::text::char_cols(c, at, 4));
            }
            for width in 1..7 {
                let rows = wrap_rows(&rope, 0, width, 4);
                assert_eq!(rows[0], (0, 0), "{text:?} {width}");
                for (k, &(from, col)) in rows.iter().enumerate() {
                    let to = rows.get(k + 1).map_or(n, |r| r.0);
                    assert!(from < to || (n == 0 && k == 0), "{text:?} {width}: {rows:?}");
                    assert_eq!(col, ends[from], "{text:?} {width}: {rows:?}");
                    assert!(ends[to] - col <= width || to - from == 1, "{text:?} {width}: row {k} of {rows:?}");
                }
            }
        }
    }

    /// A row is filled exactly to the width before it wraps; wide chars count two cells.
    #[test]
    fn rows_fill_exactly_to_the_width() {
        assert_eq!(wrap_starts(&Rope::from_str("abcdefgh"), 0, 4, 4), [0, 4]);
        assert_eq!(wrap_starts(&Rope::from_str("日日日"), 0, 3, 4), [0, 1, 2]);
        assert_eq!(wrap_starts(&Rope::from_str("日日日"), 0, 4, 4), [0, 2]);
    }

    /// Up and down over a fold: the folded lines are skipped, the ends give `None`.
    #[test]
    fn step_line_skips_folds_and_stops_at_the_ends() {
        let mut v = ViewState::default();
        v.hidden = vec![(2, 3)];
        assert_eq!(v.step_line(0, true, 5), Some(1));
        assert_eq!(v.step_line(1, true, 5), Some(4));
        assert_eq!(v.step_line(4, false, 5), Some(1));
        assert_eq!(v.step_line(3, false, 5), Some(1), "from inside a fold to the line above it");
        assert_eq!(v.step_line(5, true, 5), None);
        assert_eq!(v.step_line(0, false, 5), None);
    }

    /// Moving by rows needs the row mapping exactly when wrap, folds or hints are on.
    #[test]
    fn rows_differ_with_wrap_folds_or_hints() {
        let mut v = ViewState::default();
        assert!(!v.rows_differ());
        v.wrap = true;
        assert!(v.rows_differ());
        v.wrap = false;
        v.hidden = vec![(1, 1)];
        assert!(v.rows_differ());
        v.hidden.clear();
        v.inlays = vec![(0, 2)];
        assert!(v.rows_differ());
    }

    /// The tab width asked for counts, not the one of the last render.
    #[test]
    fn row_counts_use_the_tab_width_asked_for() {
        let rope = Rope::from_str("\t\t\tx\n");
        let mut v = view(5, 8);
        v.wrap = true;
        assert_eq!(v.tab, 4);
        // Tab 8: columns 8, 16, 24, 25 – four rows of 8; tab 4: 4, 8, 12, 13 – two rows.
        assert_eq!(v.line_rows(&rope, 0, 8), 4);
        assert_eq!(v.line_rows(&rope, 0, 4), 2);
    }

    /// A stored first row past the end of the top line shows the line's last row first.
    #[test]
    fn visible_rows_start_inside_the_top_line() {
        let rope = Rope::from_str("aaaa bbbb\nc\n");
        let mut v = view(3, 8);
        (v.wrap, v.top_sub) = (true, 9);
        let rows = v.visible_rows(&rope, 4);
        assert_eq!((rows[0].line, rows[0].sub, rows[0].from), (0, 1, 5));
        assert_eq!(rows[1].line, 1);
    }

    /// A click on the column a char is drawn at (hints and tab stops counted) hits that char.
    #[test]
    fn a_click_finds_the_char_after_a_hint_and_a_tab() {
        let rope = Rope::from_str("a\tb\n");
        let mut v = view(3, 20);
        v.inlays = vec![(1, 2)];
        let col = v.display_col(&rope, 2, 4);
        assert_eq!(col, 6, "a, hint (2), tab to the stop at 4, then b");
        assert_eq!(v.pos_at(&rope, col, 0, 4), 2);
        assert_eq!(v.pos_at(&rope, col - 1, 0, 4), 1);
    }

    /// A row step that cannot move (first row, upwards) leaves the caret where it is.
    #[test]
    fn a_row_step_past_the_top_keeps_the_caret() {
        let rope = Rope::from_str("abcdef\nxy\n");
        let v = view(5, 20);
        assert_eq!(v.rows_step(&rope, 3, -1, 0, 4), 3);
        assert_eq!(v.rows_step(&rope, 3, 1, 0, 4), line_start(&rope, 1));
    }

    /// Centering puts the caret's row in the middle: half the height of rows above it.
    #[test]
    fn center_on_puts_half_the_height_above() {
        let rope = Rope::from_str(&"x\n".repeat(30));
        let mut v = view(6, 20);
        v.center_on(&rope, line_start(&rope, 10), 4);
        assert_eq!((v.top, v.top_sub), (7, 0));
    }

    /// A caret in the last visible column does not scroll; one column further does.
    #[test]
    fn sideways_scrolling_starts_exactly_past_the_last_column() {
        let rope = Rope::from_str(&"x".repeat(30));
        let mut v = view(5, 10);
        v.ensure_visible(&rope, 9, 4);
        assert_eq!(v.left, 0);
        v.ensure_visible(&rope, 10, 4);
        assert_eq!(v.left, 5, "the caret plus 4 columns of margin");
    }

    /// The same width again keeps the scroll position; only a wider view scrolls back.
    #[test]
    fn the_same_width_keeps_the_scroll_column() {
        let rope = Rope::from_str(&"x".repeat(60));
        let mut v = view(5, 10);
        v.left = 20;
        v.set_width(10, &rope, 22, 4);
        assert_eq!(v.left, 20);
        v.set_width(11, &rope, 22, 4);
        assert_eq!(v.left, 16, "22 + 1 + 4 margin - 11");
    }

    /// Views compare by what they show: the internal row cache never makes them differ.
    #[test]
    fn views_compare_without_their_row_cache() {
        let rope = Rope::from_str("aaaa bbbb cccc\n");
        let mut v = view(3, 4);
        v.wrap = true;
        let before = v.clone();
        v.ensure_visible(&rope, 12, 4);
        let mut w = before.clone();
        w.ensure_visible(&rope, 12, 4);
        assert_eq!(v, w);
        assert_eq!(before, before.clone());
    }
}

mod field {
    use myde_tui::field::FieldKey::{self, *};
    use myde_tui::field::TextField;

    fn after(mut f: TextField, k: FieldKey) -> (String, usize, bool) {
        let changed = f.apply(k);
        (f.text, f.cursor, changed)
    }

    /// An empty range is no selection; a paste or key reports a change only when text changed.
    #[test]
    fn changes_are_reported_exactly() {
        assert!(!TextField::with_selection("abc", 1, 1).selected);
        assert!(TextField::with_selection("abc", 1, 2).selected);
        let mut f = TextField::with_selection("abcd", 1, 3);
        assert!(f.paste(""), "the selection went away");
        assert_eq!((f.text.as_str(), f.cursor), ("ad", 1));
        assert!(!TextField::new("ab").paste(""));
        assert!(TextField::new("ab").paste("x"));
        // A selection flag over an empty range removes nothing.
        let empty = TextField { text: "ab".into(), cursor: 1, selected: true, sel_from: 1 };
        assert!(!empty.clone().paste(""));
        assert_eq!(after(empty, Backspace), ("ab".into(), 1, false));
        assert_eq!(after(TextField::with_selection("abcd", 1, 3), Backspace), ("ad".into(), 1, true));
    }

    /// Arrows, Backspace (multi-byte chars too) and word-wise Backspace.
    #[test]
    fn keys_move_and_delete_by_chars_and_words() {
        let mut f = TextField::new("abc");
        f.apply(Home);
        f.apply(Right);
        assert_eq!(f.cursor, 1);
        assert_eq!(after(TextField::new("aéb"), Backspace), ("aé".into(), 2, true));
        assert_eq!(after(TextField::new("foo bar  "), WordBackspace), ("foo ".into(), 4, true));
        assert_eq!(after(TextField::new("foo"), WordBackspace), ("".into(), 0, true));
        assert_eq!(after(TextField::new("  "), WordBackspace), ("".into(), 0, true), "only spaces");
    }
}

mod console_and_debug {
    use super::*;
    use myde_core::textsel::TextSel;
    use myde_tui::console::{Mark, render_console};
    use myde_tui::debugwin::{DebugWin, Pane, render_debug};
    use ratatui::style::Modifier;

    /// Marked text is given in absolute rows: with row 5 shown first it lands on the right screen
    /// rows and columns (end exclusive); a place is underlined exactly over its columns.
    #[test]
    fn console_marks_land_on_their_cells() {
        let t = Theme::darcula();
        let mut p = vt100::Parser::new(3, 20, 0);
        p.process(b"aaaaaaaa\r\nbbbbbbbb\r\ncccccccc");
        let area = Rect::new(0, 0, 20, 4);
        let mut buf = Buffer::empty(area);
        let sel = TextSel { anchor: (6, 1), head: (7, 3) };
        let marks = [Mark { row: 0, from: 2, to: 4, color: t.error, selected: false }];
        render_console(&mut buf, area, "Run", p.screen(), &marks, Some((&sel, 5)), false, &t);
        let marked = |x: u16, y: u16| buf[(x, y)].bg == t.selection;
        // Screen row r is drawn at y = r + 1 (the header first).
        assert!(!marked(0, 2) && marked(1, 2) && marked(7, 2), "absolute row 6 from column 1");
        assert!(marked(0, 3) && marked(2, 3) && !marked(3, 3), "absolute row 7 up to column 3");
        assert!(!marked(1, 1), "row 5 is not marked");
        let under = |x: u16| buf[(x, 1)].modifier.contains(Modifier::UNDERLINED);
        assert_eq!((under(1), under(2), under(3), under(4)), (false, true, true, false));
    }

    /// The cursor is reported only inside the area.
    #[test]
    fn the_console_cursor_stays_inside_the_area() {
        let t = Theme::darcula();
        let area = Rect::new(0, 0, 10, 4);
        for (col, shown) in [(10, false), (9, true)] {
            let mut p = vt100::Parser::new(3, 30, 0);
            p.process(format!("\x1b[1;{}H", col + 1).as_bytes());
            let cur = render_console(&mut Buffer::empty(area), area, "Run", p.screen(), &[], None, true, &t);
            assert_eq!(cur, shown.then_some((col, 1)), "column {col}");
        }
    }

    fn debug(area: Rect, frames: &[String], frame: usize) -> Vec<String> {
        let mut buf = Buffer::empty(area);
        let w = DebugWin { title: "Debug", frames, frame, vars: &[], var: 0, pane: Pane::Frames, focused: true };
        render_debug(&mut buf, area, &w, &Theme::darcula());
        buffer_lines(&buf)
    }

    /// The call stack scrolls so the chosen frame is the last visible row, below the header.
    #[test]
    fn the_call_stack_scrolls_to_the_chosen_frame() {
        let frames: Vec<String> = (0..10).map(|i| format!("f{i}")).collect();
        let l = debug(Rect::new(0, 0, 40, 4), &frames, 8);
        assert!(l[0].starts_with("Debug"));
        let shown: Vec<&str> = l[1..].iter().map(|r| r.split('│').next().unwrap().trim()).collect();
        assert_eq!(shown, ["f6", "f7", "f8"]);
    }

    /// Without room for any variable column there is no separator either.
    #[test]
    fn a_narrow_debug_window_has_no_dangling_separator() {
        let frames = vec!["main".to_string()];
        let l = debug(Rect::new(0, 0, 11, 3), &frames, 0);
        assert!(l.iter().all(|r| !r.contains('│')), "{l:?}");
        let l = debug(Rect::new(0, 0, 12, 3), &frames, 0);
        assert!(l[1..].iter().all(|r| r.chars().nth(10) == Some('│')), "{l:?}");
        assert!(!l[0].contains('│'), "the header stays whole: {l:?}");
    }
}

mod find_in_path {
    use super::*;
    use myde_tui::field::TextField;
    use myde_tui::findpath::{FindPathView, PathRow, render_find_path};
    use myde_tui::shapes::{self, Shape};

    fn view<'a>(q: &'a TextField, r: Option<&'a TextField>, rows: &'a [PathRow<'a>]) -> FindPathView<'a> {
        FindPathView {
            replace_mode: r.is_some(),
            scope: "Projekt",
            query: q,
            replace: r,
            focus_replace: false,
            case_sensitive: true,
            whole_words: false,
            regex: false,
            error: None,
            rows,
            selected: 0,
            first: 0,
            preview: &[],
            footer: "F",
        }
    }

    /// Fields, scope and flags, the error line, a hit with its highlighted match, the cursor and the
    /// field shapes for a graphical front end (the focused field in the accent color).
    #[test]
    fn layout_of_fields_error_and_hits() {
        let t = Theme::darcula();
        let (q, r) = (TextField::new("printf"), TextField::new("puts"));
        let rows = [PathRow { text: "p = printf(n);", hl: (4, 10), place: "a.c:1" }];
        let v = FindPathView { error: Some("kaputt\nzwei"), ..view(&q, Some(&r), &rows) };
        let area = Rect::new(0, 0, 60, 16);
        let mut buf = Buffer::empty(area);
        shapes::enable();
        shapes::take();
        let hits = render_find_path(&mut buf, area, &v, &t);
        let shapes = shapes::take();
        let l = buffer_lines(&buf);
        assert_eq!(l[3], "   │ › printf                     Projekt [Aa] [W] [.*] │   ");
        assert_eq!(l[4], "   │ ⇄ puts                                             │   ");
        assert_eq!(l[5], "   │ kaputt                                             │   ");
        assert_eq!(l[6], "   │ p = printf(n);                               a.c:1 │   ");
        assert_eq!(l[12], "   │F                                                   │   ", "no preview rule");
        assert_eq!(hits.cursor, (13, 3));
        assert_eq!(hits.rows, Rect::new(4, 6, 52, 6));
        let found: Vec<bool> = (8..16).map(|x| buf[(x, 6)].bg == t.search_match).collect();
        assert_eq!(found, [false, true, true, true, true, true, true, false], "exactly \"printf\"");
        let picks: Vec<&Shape> = shapes.iter().filter(|s| matches!(s, Shape::Pick { .. })).collect();
        assert_eq!(picks, [&Shape::Pick { area: Rect::new(4, 6, 52, 1), base: t.dialog_bg, fill: t.selection }]);
        let fields: Vec<&Shape> = shapes.iter().filter(|s| matches!(s, Shape::Field { .. })).collect();
        assert_eq!(
            fields,
            [
                &Shape::Field { area: Rect::new(7, 3, 26, 1), color: t.accent },
                &Shape::Field { area: Rect::new(7, 4, 26, 1), color: t.dialog_border },
            ]
        );
    }

    /// A long hit stops one cell before its place.
    #[test]
    fn a_long_hit_stops_before_its_place() {
        let q = TextField::new("x");
        let text = "x".repeat(80);
        let rows = [PathRow { text: &text, hl: (0, 1), place: "a.c:1" }];
        let area = Rect::new(0, 0, 60, 16);
        let mut buf = Buffer::empty(area);
        render_find_path(&mut buf, area, &view(&q, None, &rows), &Theme::darcula());
        let row = buffer_lines(&buf).into_iter().find(|l| l.contains("a.c:1")).unwrap();
        assert_eq!(row, format!("   │ {} a.c:1 │   ", "x".repeat(44)));
    }

    /// The popup needs 20 inner columns and room for the fields plus three rows; one less shows
    /// nothing.
    #[test]
    fn find_in_path_needs_its_minimum_size() {
        let q = TextField::new("x");
        let drawn = |w: u16, h: u16| {
            let area = Rect::new(0, 0, w, h);
            let mut buf = Buffer::empty(area);
            render_find_path(&mut buf, area, &view(&q, None, &[]), &Theme::darcula());
            buffer_lines(&buf).iter().any(|l| l.contains('›'))
        };
        assert!(drawn(22, 20) && !drawn(21, 20));
        assert!(drawn(60, 6) && !drawn(60, 5));
    }

    /// The hit list scrolls just enough to show the chosen hit; below it the preview with its
    /// colors, its highlighted match and the hit line's background; a long error stops at the frame.
    #[test]
    fn hits_scroll_and_the_preview_is_colored() {
        use myde_core::lexer::{Span, Tok};
        use myde_tui::findpath::{PreviewKind, PreviewLine};
        let t = Theme::darcula();
        let q = TextField::new("printf");
        let texts: Vec<String> = (0..20).map(|i| format!("hit {i}")).collect();
        let rows: Vec<PathRow> = texts.iter().map(|t| PathRow { text: t, hl: (0, 3), place: "a.c:1" }).collect();
        let preview = [
            PreviewLine {
                number: 9,
                text: "int x = 1;",
                spans: vec![Span { start: 0, end: 3, tok: Tok::Keyword }],
                hl: Some((4, 5)),
                kind: PreviewKind::Hit,
            },
            PreviewLine { number: 10, text: "y", spans: vec![], hl: None, kind: PreviewKind::Context },
        ];
        let error = "E".repeat(100);
        for (selected, first, want) in [(15, 0, 5), (2, 10, 2), (5, 3, 3)] {
            let v = FindPathView { error: Some(&error), selected, first, preview: &preview, ..view(&q, None, &rows) };
            let area = Rect::new(0, 0, 60, 30);
            let mut buf = Buffer::empty(area);
            let hits = render_find_path(&mut buf, area, &v, &t);
            let l = buffer_lines(&buf);
            assert_eq!((hits.first, hits.rows), (want, Rect::new(4, 6, 52, 11)), "{selected} {first}");
            assert!(l[5].ends_with("EEE│   "), "{:?}", l[5]);
            assert!(l[6].starts_with(&format!("   │ hit {want} ")), "{:?}", l[6]);
            assert!(l[16].starts_with(&format!("   │ hit {} ", want + 10)), "{:?}", l[16]);
            assert!(l[17].starts_with("   │────"), "{:?}", l[17]);
            assert!(l[18].starts_with("   │    9 int x = 1;"), "{:?}", l[18]);
            assert!(l[19].starts_with("   │   10 y "), "{:?}", l[19]);
            assert_eq!((buf[(10, 18)].fg, buf[(12, 18)].fg), (t.tok(Tok::Keyword), t.tok(Tok::Keyword)));
            assert_ne!(buf[(13, 18)].fg, t.tok(Tok::Keyword));
            let hl: Vec<bool> = (13..16).map(|x| buf[(x, 18)].bg == t.search_match).collect();
            assert_eq!(hl, [false, true, false]);
            assert_eq!(buf[(30, 18)].bg, t.current_line);
        }
    }
}

mod dialogs {
    use super::*;
    use myde_tui::field::TextField;
    use myde_tui::goto::{GotoView, render_goto};
    use myde_tui::shapes::{self, Shape};
    use myde_tui::tree::{TreeRow, TreeView, render_tree};
    use myde_tui::vcs::{CommitRow, CommitView, render_commit};
    use ratatui::style::Color;

    fn shapes_of(draw: impl FnOnce()) -> Vec<Shape> {
        shapes::enable();
        shapes::take();
        draw();
        shapes::take()
    }

    /// The inner area of the dialog frame drawn last.
    fn inner(shapes: &[Shape]) -> Rect {
        let Some(Shape::Dialog { area, .. }) = shapes.iter().find(|s| matches!(s, Shape::Dialog { .. })) else {
            panic!("no dialog: {shapes:?}")
        };
        Rect::new(area.x + 1, area.y + 1, area.width - 2, area.height - 2)
    }

    /// Tabs, input line, rows with kind letter and grey detail, the preview (tabs as four spaces)
    /// below a rule, the footer; away from the screen's left edge.
    #[test]
    fn goto_layout() {
        let t = Theme::darcula();
        let f = TextField::new("ma");
        let rows = [('F', "main.c", "src/proj"), ('S', "malloc_wrapper_long_name", "x")];
        let tabs = [("Alles", false), ("Dateien", true)];
        let preview = vec!["\tint a;".to_string(), "b".to_string()];
        let v = GotoView {
            title: "Suchen",
            tabs: &tabs,
            field: &f,
            rows: &rows,
            selected: 1,
            footer: "Enter",
            preview: &preview,
        };
        let area = Rect::new(10, 0, 40, 16);
        let mut buf = Buffer::empty(area);
        let mut hits = None;
        let s = shapes_of(|| hits = Some(render_goto(&mut buf, area, &v, &t)));
        let hits = hits.unwrap();
        assert_eq!(
            buffer_lines(&buf)[2..12],
            [
                "┌─ Suchen ─────────────────────────────┐",
                "│  Alles   Dateien                     │",
                "│ › ma                                 │",
                "│ F main.c                    src/proj │",
                "│ S malloc_wrapper_long_name         x │",
                "│                                      │",
                "│──────────────────────────────────────│",
                "│     int a;                           │",
                "│ b                                    │",
                "│Enter                                 │",
            ]
        );
        assert_eq!((hits.cursor, hits.rows, hits.first), ((16, 4), Rect::new(11, 5, 38, 3), 0));
        assert_eq!(
            s[1..],
            [
                Shape::Pick { area: Rect::new(20, 3, 9, 1), base: t.dialog_bg, fill: t.selection },
                Shape::Field { area: Rect::new(14, 4, 35, 1), color: t.accent },
                Shape::Pick { area: Rect::new(11, 6, 38, 1), base: t.dialog_bg, fill: t.selection },
            ]
        );
    }

    /// An active tab cut by the frame is marked only up to the frame.
    #[test]
    fn goto_active_tab_is_cut_at_the_frame() {
        let t = Theme::darcula();
        let f = TextField::default();
        let tabs = [("Alles", false), ("Dateien", false), ("Symbole", false), ("Aktionen", true)];
        let v = GotoView { title: "S", tabs: &tabs, field: &f, rows: &[], selected: 0, footer: "", preview: &[] };
        let area = Rect::new(0, 0, 40, 12);
        let s = shapes_of(|| {
            render_goto(&mut Buffer::empty(area), area, &v, &t);
        });
        let i = inner(&s);
        let pick = s.iter().find_map(|s| match s {
            Shape::Pick { area, .. } => Some(*area),
            _ => None,
        });
        // " Alles " at 1, " Dateien " at 9, " Symbole " at 19, " Aktionen " from 29 on.
        assert_eq!(pick, Some(Rect::new(i.x + 29, i.y, i.width - 29, 1)));
    }

    /// Goto and commit draw their content exactly from their minimum inner size on.
    #[test]
    fn dialogs_need_their_minimum_inner_size() {
        let t = Theme::darcula();
        let f = TextField::new("x");
        let tabs = [("A", true)];
        for (w, h) in (4..30).flat_map(|w| (3..12).map(move |h| (w, h))) {
            let area = Rect::new(0, 0, w, h);
            let mut buf = Buffer::empty(area);
            let v = GotoView { title: "S", tabs: &tabs, field: &f, rows: &[], selected: 0, footer: "", preview: &[] };
            let s = shapes_of(|| {
                render_goto(&mut buf, area, &v, &t);
            });
            let i = inner(&s);
            let drawn = buffer_lines(&buf).iter().any(|l| l.contains('›'));
            assert_eq!(drawn, i.width >= 8 && i.height >= 4, "goto {w}x{h}");
            let mut buf = Buffer::empty(area);
            let v = CommitView { title: "C", rows: &[], selected: 0, message: &f, amend: false, diff: &[], note: None };
            let s = shapes_of(|| {
                render_commit(&mut buf, area, &v, &t);
            });
            let i = inner(&s);
            let drawn = buffer_lines(&buf).iter().any(|l| l.contains("Nachricht"));
            assert_eq!(drawn, i.width >= 20 && i.height >= 4, "commit {w}x{h}");
        }
    }

    /// Commit dialog: message field beside the Amend flag, the file list a third wide (at least 16)
    /// scrolled to the chosen file, the note right of it.
    #[test]
    fn commit_layout_and_scrolling() {
        let t = Theme::darcula();
        let m = TextField::new("fix");
        let paths: Vec<String> = (0..20).map(|i| format!("f{i}.c")).collect();
        let rows: Vec<CommitRow> =
            paths.iter().map(|p| CommitRow { on: true, state: 'M', path: p, color: Color::Red }).collect();
        let v = CommitView {
            title: "Commit",
            rows: &rows,
            selected: 15,
            message: &m,
            amend: false,
            diff: &[],
            note: Some("Notiz"),
        };
        let area = Rect::new(0, 0, 60, 12);
        let mut buf = Buffer::empty(area);
        let mut cursor = (0, 0);
        let s = shapes_of(|| cursor = render_commit(&mut buf, area, &v, &t));
        let l = buffer_lines(&buf);
        assert_eq!(l[2], "   │ Nachricht: fix                               Amend │   ");
        assert_eq!(l[4], "   │ [x] M f11.c      Notiz                             │   ");
        assert_eq!(l[8], "   │ [x] M f15.c                                        │   ");
        assert!(l[9].starts_with("   │ Enter Commit"), "{:?}", l[9]);
        assert_eq!(cursor, (19, 2));
        assert!(s.contains(&Shape::Field { area: Rect::new(16, 2, 32, 1), color: t.accent }), "{s:?}");
        assert!(s.contains(&Shape::Pick { area: Rect::new(4, 8, 17, 1), base: t.dialog_bg, fill: t.selection }));
    }

    /// The tree scrolls up to a hit above the first row and marks the chosen row.
    #[test]
    fn tree_scrolls_up_to_the_selection() {
        let t = Theme::darcula();
        let names: Vec<String> = (0..30).map(|i| format!("n{i}")).collect();
        let rows: Vec<TreeRow> = names
            .iter()
            .map(|n| TreeRow { depth: 0, name: n, dir: false, expanded: false, dimmed: false, color: None })
            .collect();
        let v = TreeView {
            title: "Projekt",
            border_left: false,
            rows: &rows,
            selected: 2,
            focused: true,
            active: None,
            speed: "",
            first: 10,
        };
        let area = Rect::new(0, 0, 20, 6);
        let mut buf = Buffer::empty(area);
        let mut first = 0;
        let s = shapes_of(|| first = render_tree(&mut buf, area, &v, &t));
        assert_eq!(first, 2);
        assert!(buffer_lines(&buf)[1].starts_with("   n2"));
        assert_eq!(s, [Shape::Pick { area: Rect::new(0, 1, 19, 1), base: t.gutter_bg, fill: t.selection }]);
    }

    /// The reading view moves its top line to a cursor above it.
    #[test]
    fn reading_top_follows_the_cursor_up() {
        use myde_tui::reading::visible_top;
        assert_eq!(visible_top(10, 5, 3), 5);
        assert_eq!(visible_top(10, 10, 3), 10);
        assert_eq!(visible_top(10, 13, 3), 11);
    }
}

mod diff_view {
    use super::*;
    use myde_core::diff::{DiffLine, Tag};
    use myde_tui::vcs::{DiffView, diff_rows, render_diff};

    fn diff() -> Vec<DiffLine> {
        let d = |tag, s: &str| DiffLine { tag, text: s.into() };
        (0..10)
            .map(|i| d(Tag::Equal, &format!("e{i}")))
            .chain([d(Tag::Delete, "old"), d(Tag::Insert, "new"), d(Tag::Equal, "z")])
            .collect()
    }

    /// The frame drawn inside a larger screen at (2, 1).
    fn drawn(w: u16, h: u16, top: usize) -> Vec<String> {
        let diff = diff();
        let mut buf = Buffer::empty(Rect::new(0, 0, w + 4, h + 2));
        render_diff(&mut buf, Rect::new(2, 1, w, h), &DiffView { title: "D", diff: &diff, top }, &Theme::darcula());
        buffer_lines(&buf).iter().map(|l| l.trim_end().to_string()).collect()
    }

    /// Narrow: old and new line numbers counted from `top` on, the help on the last inner row.
    #[test]
    fn a_narrow_diff_numbers_old_and_new_lines() {
        assert_eq!(
            drawn(30, 6, 9)[2..6],
            [
                "  │10 10   e9                  │",
                "  │11    - old                 │",
                "  │   11 + new                 │",
                "  │ ↑/↓ PgUp/PgDn blättern · F7│",
            ]
        );
        assert_eq!(diff_rows(Rect::new(0, 0, 10, 9)), 6);
        // In a wide frame the help row keeps nothing of a diff line behind its text.
        let help = drawn(100, 6, 0)[5].clone();
        assert!(help.trim_end_matches('│').trim_end().ends_with("Esc zurück"), "{help:?}");
        // Not even the background of an inserted line under it.
        let (diff, t) = (diff(), Theme::darcula());
        let mut buf = Buffer::empty(Rect::new(0, 0, 100, 6));
        render_diff(&mut buf, Rect::new(0, 0, 100, 6), &DiffView { title: "D", diff: &diff, top: 8 }, &t);
        assert_eq!(buffer_lines(&buf)[3].trim_end_matches([' ', '│']), "│11    - old");
        assert_ne!(buf[(95, 4)].bg, t.diff_insert, "the help row");
    }

    /// From 120 inner columns old and new stand side by side, the changed lines beside each other.
    #[test]
    fn a_wide_diff_shows_both_sides() {
        let l = drawn(124, 6, 9);
        let half = (122 - 1) / 2;
        assert_eq!(l[2], format!("  │{:<half$}│{:<61}│", "10   e9", "10   e9"));
        assert_eq!(l[3], format!("  │{:<half$}│{:<61}│", "11 - old", "11 + new"));
        assert_eq!(l[4], format!("  │{:<half$}│{:<61}│", "12   z", "12   z"));
        assert!(drawn(122, 6, 9)[3].contains("old") && drawn(122, 6, 9)[3].contains("new"));
        // A long line fills each side up to the separator and the frame.
        let long = vec![DiffLine { tag: Tag::Equal, text: "y".repeat(100) }];
        let mut buf = Buffer::empty(Rect::new(0, 0, 124, 4));
        render_diff(
            &mut buf,
            Rect::new(0, 0, 124, 4),
            &DiffView { title: "D", diff: &long, top: 0 },
            &Theme::darcula(),
        );
        let row = &buffer_lines(&buf)[1];
        assert_eq!(*row, format!("│1   {}│1   {}│", "y".repeat(56), "y".repeat(57)));
        let narrow = drawn(121, 6, 9);
        assert!(narrow[3].contains("- old") && !narrow[3].contains("new"), "{:?}", narrow[3]);
    }

    /// The diff needs 12 inner columns and two inner rows.
    #[test]
    fn the_diff_needs_its_minimum_size() {
        assert_eq!(drawn(14, 6, 0)[2], "  │ 1  1   e0  │");
        assert_eq!(drawn(13, 6, 0)[2], "  │           │");
        assert_eq!(drawn(20, 4, 0)[2], "  │ 1  1   e0        │");
        assert_eq!(drawn(20, 3, 0)[2], "  │                  │");
    }
}
