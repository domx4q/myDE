//! QA round 7 (rev-libs): drawing code against inputs the earlier sweeps did not try
//! (combining-mark floods, long unbroken messages, very long lines, the terminal/run console,
//! scroll state beyond the text, the largest configurable tab width).

use myde_core::lexer::Highlighter;
use myde_core::{Document, Selection, Selections, Settings};
use myde_tui::chrome::{self, StatusInfo};
use myde_tui::console;
use myde_tui::editor::{self, Deco};
use myde_tui::overlays;
use myde_tui::theme::Theme;
use myde_tui::view::ViewState;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use std::path::PathBuf;
use std::time::{Duration, Instant};

fn draw_editor(text: &str, caret: usize, area: Rect, view: &mut ViewState, tab: usize) -> (Buffer, Option<(u16, u16)>) {
    let mut d = Document::new(PathBuf::from("a.c"), text);
    let caret = caret.min(d.rope().len_chars());
    d.set_sels(Selections::single(Selection::caret(caret)));
    let mut buf = Buffer::empty(Rect::new(0, 0, area.right(), area.bottom()));
    let mut hl = Highlighter::new(d.lang);
    let st = Settings { tab_width: tab, ..Settings::default() };
    let cur = editor::render_editor(&mut buf, area, &d, view, &mut hl, &Deco::default(), &Theme::darcula(), &st);
    (buf, cur)
}

fn longest_symbol(buf: &Buffer) -> usize {
    buf.content().iter().map(|c| c.symbol().len()).max().unwrap_or(0)
}

/// The editor appended every combining mark to the cell of the char before it without a
/// limit (`editor.rs` render loop, `combining(c)` branch). A line of one letter and N accents
/// ("Zalgo" text) builds a cell symbol of 2·N bytes, rebuilt with `format!` per mark: O(N²) work
/// per frame. `reading.rs` caps the same thing at `MAX_CELL_BYTES` (16).
#[test]
fn editor_combining_flood_keeps_the_cell_small() {
    let text = format!("e{}\nx\n", "\u{301}".repeat(20_000));
    let mut view = ViewState::default();
    let start = Instant::now();
    let (buf, _) = draw_editor(&text, 0, Rect::new(0, 0, 40, 5), &mut view, 4);
    let took = start.elapsed();
    let longest = longest_symbol(&buf);
    assert!(longest <= 64, "one cell holds a {longest}-byte symbol (drawn in {took:?})");
}

/// Same cause, the visible effect: drawing time grew quadratically with the number
/// of accents on screen. Debug: 20 000 → 40 ms, 60 000 → 0.2 s, 120 000 → 1.1 s per frame.
/// Release (`--release`): 120 000 → 0.59 s, 240 000 (a 480 KB file) → 4.1 s per frame, on every key.
#[test]
fn editor_combining_flood_draws_fast() {
    let text = format!("e{}\n", "\u{301}".repeat(120_000));
    let mut view = ViewState::default();
    let start = Instant::now();
    draw_editor(&text, 0, Rect::new(0, 0, 80, 24), &mut view, 4);
    let took = start.elapsed();
    assert!(took < Duration::from_millis(500), "one frame took {took:?}");
}

/// The flood after the caret line scrolled sideways, and wrapped: also capped, also no panic.
#[test]
fn editor_combining_flood_in_every_mode() {
    let text = format!("{}e{}\tb\n", "a".repeat(100), "\u{301}\u{20d7}\u{1dc0}".repeat(2_000));
    for wrap in [false, true] {
        for caret in [0, 100, 101, 6_100, usize::MAX] {
            let mut view = ViewState::default();
            view.wrap = wrap;
            let (buf, cur) = draw_editor(&text, caret, Rect::new(3, 2, 30, 6), &mut view, 16);
            if let Some((x, y)) = cur {
                assert!(Rect::new(3, 2, 30, 6).contains((x, y).into()));
            }
            let longest = longest_symbol(&buf);
            assert!(longest <= 64, "wrap {wrap} caret {caret}: {longest}-byte cell");
        }
    }
}

/// `overlays::wrap` computed `rest.width()` (the whole remaining text) once per output
/// row: O(n²/width). The app shows tool output of up to 64 KiB (`tools.rs` MAX_MESSAGE) and debugger
/// results (unbounded) in `render_message`, and redraws it every frame (every tick).
#[test]
fn message_with_long_unbroken_text_draws_fast() {
    // 16 KiB in one line. Measured with 64 KiB (the tool-output cap), debug: 80x24 0.6 s, 12x24
    // 5.6 s, 5x10 51 s per frame; release: 80x24 81 ms, 40x24 0.1 s, 12x24 0.5 s per frame.
    let text: String = "abcdefghij".repeat(1_639);
    let t = Theme::darcula();
    let mut slow = Vec::new();
    for (w, h) in [(80u16, 24u16), (12, 24)] {
        let area = Rect::new(0, 0, w, h);
        let mut buf = Buffer::empty(area);
        let start = Instant::now();
        overlays::render_message(&mut buf, area, "myDE", &text, &t);
        let took = start.elapsed();
        if took >= Duration::from_millis(100) {
            slow.push(format!("{w}x{h}: one frame took {took:?}"));
        }
    }
    assert!(slow.is_empty(), "{slow:#?}");
}

/// Very long lines (1 MB, minified code): a frame must stay fast with the caret at the end,
/// with and without wrap, also with wide chars and tabs at the largest tab width (16).
#[test]
fn editor_one_megabyte_line_frames() {
    let ascii = "x".repeat(1 << 20);
    let wide = "日本\t".repeat(1 << 17);
    for text in [&ascii, &wide] {
        for wrap in [false, true] {
            let mut view = ViewState::default();
            view.wrap = wrap;
            let start = Instant::now();
            let (_, cur) = draw_editor(text, usize::MAX, Rect::new(0, 0, 120, 40), &mut view, 16);
            let took = start.elapsed();
            assert!(cur.is_some(), "caret shown (wrap {wrap})");
            assert!(took < Duration::from_secs(3), "wrap {wrap}: {took:?}");
        }
    }
}

/// Scroll state from before the document shrank (reload, undo of a big paste): `top`, `top_sub`,
/// folds and hints past the end of the text never panic and draw inside the area.
#[test]
fn editor_with_scroll_state_beyond_the_text() {
    let text = "a\n日本\n\tb\n";
    for wrap in [false, true] {
        for follow in [false, true] {
            let mut view = ViewState::default();
            view.wrap = wrap;
            view.follow = follow;
            view.top = 1_000_000;
            view.top_sub = 1_000_000;
            view.left = 1_000_000;
            view.height = 6;
            view.width = 26;
            view.hidden = vec![(1, 1), (5, 1_000_000)];
            view.inlays = vec![(2, 3), (500, 7)];
            let area = Rect::new(2, 1, 30, 6);
            let (_, cur) = draw_editor(text, 4, area, &mut view, 16);
            if let Some((x, y)) = cur {
                assert!(area.contains((x, y).into()), "cursor ({x}, {y}) outside {area:?}");
            }
        }
    }
}

/// The largest tab width the config allows (16, `config.rs` clamps 1..=16) in tiny and wrapped
/// views, tabs between wide chars and accents.
#[test]
fn editor_tab_width_extremes_in_tiny_views() {
    let text = "\t日\te\u{301}\t\t👍🏽\tx\n\t\t\t\t\t\t\t\t\t\t\n";
    for tab in [1, 2, 7, 16] {
        for (w, h) in [(1u16, 1u16), (4, 2), (5, 3), (6, 3), (17, 2), (21, 4)] {
            for wrap in [false, true] {
                for caret in 0..text.chars().count() + 1 {
                    let area = Rect::new(1, 1, w, h);
                    let mut view = ViewState::default();
                    view.wrap = wrap;
                    let (_, cur) = draw_editor(text, caret, area, &mut view, tab);
                    if let Some((x, y)) = cur {
                        assert!(area.contains((x, y).into()), "tab {tab} {w}x{h} wrap {wrap} caret {caret}");
                    }
                }
            }
        }
    }
}

/// The terminal and Run console were not in the earlier sweeps: vt100 screens with wide chars,
/// accents, colors, a screen larger or smaller than the area, at the buffer's corner.
#[test]
fn console_survives_every_area_and_stays_inside() {
    let mut p = vt100::Parser::new(30, 300, 100);
    let mut bytes: Vec<u8> = Vec::new();
    for i in 0..40 {
        bytes.extend_from_slice(format!("\x1b[3{}m{i}: 日本語 e\u{301}\u{301}\u{301}\u{301}\u{301}\u{301}\u{301}\u{301} 👍🏽\x1b[0m\t|\x1b[7mrev\x1b[0m\r\n", i % 8).as_bytes());
    }
    bytes.extend_from_slice("日".repeat(200).as_bytes());
    p.process(&bytes);
    let sel = myde_core::textsel::TextSel { anchor: (0, 3), head: (usize::MAX / 2, usize::MAX) };
    let t = Theme::darcula();
    for (w, h) in [(0u16, 0u16), (1, 1), (2, 1), (1, 2), (3, 2), (80, 24), (400, 40), (9000, 4)] {
        let screen = Rect::new(0, 0, w + 7, h + 5);
        let area = Rect::new(7, 5, w, h);
        let mut buf = Buffer::empty(screen);
        for c in buf.content.iter_mut() {
            c.set_symbol("§");
        }
        let marks = [console::Mark { row: 1, from: 0, to: u16::MAX, color: t.error, selected: true }];
        let cur = console::render_console(
            &mut buf,
            area,
            "日本 \x1b[31m",
            p.screen(),
            &marks,
            Some((&sel, usize::MAX / 2)),
            true,
            &t,
        );
        if let Some((x, y)) = cur {
            assert!(area.contains((x, y).into()), "{w}x{h}: cursor ({x}, {y})");
        }
        for y in screen.y..screen.bottom() {
            for x in screen.x..screen.right() {
                if !area.contains((x, y).into()) {
                    assert_eq!(buf[(x, y)].symbol(), "§", "{w}x{h}: drew outside at ({x}, {y})");
                }
            }
        }
    }
}

/// `render_hint` in every free area the status bar can return.
#[test]
fn status_hint_survives_tiny_and_wide_areas() {
    let t = Theme::darcula();
    for w in [0u16, 1, 2, 3, 10, 80, 9000] {
        let area = Rect::new(0, 0, w, 1);
        let mut buf = Buffer::empty(Rect::new(0, 0, w.max(1), 1));
        let info = StatusInfo {
            message: None,
            error: false,
            position: Some((1, 1)),
            line_ending: "LF",
            encoding: "UTF-8",
            read_only: false,
            lsp: None,
            branch: Some("日本"),
            mode: None,
            clock: Some(("11:02", true)),
        };
        let free = chrome::render_status(&mut buf, area, &info, &t);
        chrome::render_hint(&mut buf, free, &"日本e\u{301}\t\x1b".repeat(50));
    }
}
