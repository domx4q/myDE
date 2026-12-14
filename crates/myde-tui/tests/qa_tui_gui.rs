//! QA sweep of the drawing functions: every widget in every area size (none, tiny, huge, at the
//! buffer's edge) with awkward text (wide chars, accents, tabs, control chars, emoji, long lines)
//! never panics and never draws outside its area; the editor puts the cursor on the caret's char.

use myde_core::diff::diff_lines;
use myde_core::lexer::Highlighter;
use myde_core::markdown::{Line, Look};
use myde_core::textsel::TextSel;
use myde_core::{Document, Selection, Selections, Settings};
use myde_tui::chrome::{self, StatusInfo, TabInfo};
use myde_tui::console;
use myde_tui::debugwin::{self, DebugWin, Pane, VarRow};
use myde_tui::editor::{self, Deco};
use myde_tui::field::TextField;
use myde_tui::findpath::{self, FindPathView, PathRow, PreviewKind, PreviewLine};
use myde_tui::goto::{self, GotoView};
use myde_tui::overlays::{self, FindBar, ListDialog};
use myde_tui::popups::{self, LookupRow};
use myde_tui::reading::{self, ReadingView};
use myde_tui::theme::Theme;
use myde_tui::toolwin::{self, ProblemRow};
use myde_tui::tree::{self, TreeRow, TreeView};
use myde_tui::vcs::{self, CommitRow, CommitView, DiffView};
use myde_tui::view::ViewState;
use proptest::prelude::*;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use std::path::PathBuf;

const NASTY: &[&str] = &[
    "",
    "x",
    "日本語のテキスト",
    "e\u{301}\u{301}a\u{302}",
    "\t\tx\ty",
    "\u{1b}[31mrot\u{7}\u{0}",
    "👍🏽 x\u{200d}y \u{feff}z",
    "a\nb\r\nc",
];

fn long() -> String {
    "lang_".repeat(200)
}

fn texts() -> Vec<String> {
    let mut v: Vec<String> = NASTY.iter().map(|s| s.to_string()).collect();
    v.push(long());
    v.push("日".repeat(300));
    v
}

/// Areas: empty, tiny, normal, huge, and placed at the far corner and in the middle of a bigger buffer.
fn areas() -> Vec<(Rect, Rect)> {
    let mut v = Vec::new();
    for (w, h) in [
        (0, 0),
        (0, 5),
        (5, 0),
        (1, 1),
        (2, 1),
        (1, 2),
        (3, 2),
        (10, 3),
        (13, 4),
        (30, 7),
        (80, 24),
        (400, 120),
        (9000, 4),
        (120, 800),
    ] {
        v.push((Rect::new(0, 0, w, h), Rect::new(0, 0, w, h)));
        // The same size in the bottom right corner of a larger screen (a draw past the screen's
        // edge panics) and in its middle (a draw just right of or below the area shows).
        let screen = Rect::new(0, 0, w + 7, h + 5);
        v.push((screen, Rect::new(7, 5, w, h)));
        v.push((Rect::new(0, 0, w + 14, h + 10), Rect::new(7, 5, w, h)));
    }
    v
}

const SENTINEL: &str = "§";

thread_local! {
    static FAILED: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Runs `draw` on a buffer filled with a sentinel and checks nothing outside `area` changed;
/// failures are collected (`FAILED`) so one run reports all of them.
fn check(name: &str, screen: Rect, area: Rect, draw: impl FnOnce(&mut Buffer, Rect)) {
    let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut buf = Buffer::empty(screen);
        for y in screen.y..screen.bottom() {
            for x in screen.x..screen.right() {
                buf[(x, y)].set_symbol(SENTINEL);
            }
        }
        draw(&mut buf, area);
        for y in screen.y..screen.bottom() {
            for x in screen.x..screen.right() {
                let inside = x >= area.x && x < area.right() && y >= area.y && y < area.bottom();
                if !inside {
                    assert_eq!(buf[(x, y)].symbol(), SENTINEL, "drew outside {area:?} at ({x}, {y})");
                }
            }
        }
    }));
    if run.is_err() {
        let kind = name.split(" Rect").next().unwrap_or(name).to_string();
        FAILED.with_borrow_mut(|f| {
            if !f.iter().any(|k| k.starts_with(&kind)) {
                f.push(name.to_string());
            }
        });
    }
}

#[test]
fn every_widget_survives_every_area_and_stays_inside() {
    let t = Theme::darcula();
    let diff = diff_lines("a\nb\tx\n日本\n", "a\nc\n日本語\ne\u{301}\n");
    for (screen, area) in areas() {
        for text in texts() {
            let s = text.as_str();
            let field = TextField::new(s);
            let sel_field = TextField::selected(s);
            let lines: Vec<String> = vec![s.to_string(), "zwei".into(), String::new(), s.to_string()];
            let tag = format!("{area:?} {s:?}");
            check(&format!("tabs {tag}"), screen, area, |b, a| {
                let tabs = [
                    TabInfo { title: s.into(), dirty: true, color: None },
                    TabInfo { title: "b.c".into(), dirty: false, color: None },
                ];
                for active in 0..3 {
                    chrome::render_tabs(b, a, &tabs, active, &t);
                }
            });
            check(&format!("status {tag}"), screen, area, |b, a| {
                let info = StatusInfo {
                    message: Some(s),
                    error: true,
                    position: Some((usize::MAX, 7)),
                    line_ending: "CRLF",
                    encoding: "UTF-8",
                    read_only: true,
                    lsp: Some(s),
                    branch: Some(s),
                    mode: Some("NORMAL"),
                    clock: Some(("11:18 · noch 12 min", false)),
                };
                chrome::render_status(b, a, &info, &t);
            });
            check(&format!("find bar {tag}"), screen, area, |b, a| {
                let fb = FindBar {
                    query: &field,
                    replace: Some(&sel_field),
                    focus_replace: true,
                    focused: true,
                    case_sensitive: true,
                    whole_words: false,
                    regex: true,
                    current: Some(3),
                    total: 9,
                    error: Some(s),
                };
                overlays::render_find_bar(b, a, &fb, &t);
            });
            check(&format!("prompt {tag}"), screen, area, |b, a| {
                let (x, y) = overlays::render_prompt(b, a, s, " Zeile[:Spalte]: ", &sel_field, &t);
                assert!(a.is_empty() || a.contains((x, y).into()), "cursor ({x}, {y}) outside {a:?}");
            });
            check(&format!("form {tag}"), screen, area, |b, a| {
                let rows = vec![("Name ".to_string(), &field), (s.to_string(), &sel_field)];
                overlays::render_form_info(b, a, s, &rows, 1, &lines, s, &t);
                overlays::render_form(b, a, s, &[], 0, s, &t);
            });
            check(&format!("message {tag}"), screen, area, |b, a| overlays::render_message(b, a, s, s, &t));
            check(&format!("picture {tag}"), screen, area, |b, a| {
                let p = myde_core::image::decode(b"P1 30 9 1 0 1", 1000).unwrap();
                let c = myde_core::image::cells(&p, 25, 4).unwrap();
                myde_tui::picture::render_picture(b, a, s, &lines, Some(&c), &t);
                myde_tui::picture::render_cells(b, a, &c, t.bg);
            });
            check(&format!("list dialog {tag}"), screen, area, |b, a| {
                let d = ListDialog { title: s, items: &lines, selected: 3, diff: &diff, help: s };
                overlays::render_list_dialog(b, a, &d, &t);
            });
            check(&format!("lookup {tag}"), screen, area, |b, a| {
                let rows: Vec<LookupRow> = (0..15)
                    .map(|i| LookupRow { kind: 'f', label: if i % 2 == 0 { s } else { "x" }, detail: s })
                    .collect();
                let carets = [(a.x, a.y), (a.right().saturating_sub(1), a.bottom().saturating_sub(1))];
                for caret in carets.into_iter().filter(|c| a.width > 0 && a.height > 0 && c.0 < a.right()) {
                    popups::render_lookup(b, a, caret, &rows, 12, &t);
                }
            });
            check(&format!("signature {tag}"), screen, area, |b, a| {
                let carets = [(a.x, a.y), (a.right().saturating_sub(1), a.bottom().saturating_sub(1))];
                for caret in carets.into_iter().filter(|_| a.width > 0 && a.height > 0) {
                    popups::render_signature(b, a, caret, s, Some((1, 4)), &t);
                }
            });
            check(&format!("doc {tag}"), screen, area, |b, a| {
                let sel = TextSel { anchor: (0, 2), head: (3, usize::MAX) };
                popups::render_doc(b, a, s, &lines, 1, Some(&sel), &t);
            });
            check(&format!("pick {tag}"), screen, area, |b, a| {
                popups::render_pick(b, a, s, &lines, 2, s, &t);
            });
            check(&format!("problems {tag}"), screen, area, |b, a| {
                let rows = [ProblemRow { severity: 1, line: 3, col: 4, message: s }];
                toolwin::render_problems(b, a, s, &rows, 0, true, &t);
            });
            check(&format!("tree {tag}"), screen, area, |b, a| {
                let rows: Vec<TreeRow> = (0..30)
                    .map(|i| TreeRow { depth: i, name: s, dir: i % 2 == 0, expanded: true, dimmed: false, color: None })
                    .collect();
                for border_left in [false, true] {
                    let v = TreeView {
                        title: s,
                        border_left,
                        rows: &rows,
                        selected: 25,
                        focused: true,
                        active: Some(3),
                        speed: "",
                        first: 0,
                    };
                    tree::render_tree(b, a, &v, &t);
                }
            });
            check(&format!("goto {tag}"), screen, area, |b, a| {
                let rows: Vec<(char, &str, &str)> = (0..20).map(|_| ('f', s, s)).collect();
                let v = GotoView {
                    title: s,
                    tabs: &[("Alles", false), (s, true)],
                    field: &field,
                    rows: &rows,
                    selected: 15,
                    footer: s,
                    preview: &lines,
                };
                goto::render_goto(b, a, &v, &t);
            });
            check(&format!("find in path {tag}"), screen, area, |b, a| {
                let rows: Vec<PathRow> = (0..20).map(|_| PathRow { text: s, hl: (1, 400), place: s }).collect();
                let preview: Vec<PreviewLine> = (0..8)
                    .map(|i| PreviewLine {
                        number: usize::MAX - i,
                        text: s,
                        spans: Vec::new(),
                        hl: Some((0, 3)),
                        kind: PreviewKind::Old,
                    })
                    .collect();
                let v = FindPathView {
                    replace_mode: true,
                    scope: s,
                    query: &field,
                    replace: Some(&sel_field),
                    focus_replace: true,
                    case_sensitive: true,
                    whole_words: true,
                    regex: false,
                    error: Some(s),
                    rows: &rows,
                    selected: 19,
                    first: 0,
                    preview: &preview,
                    footer: s,
                };
                findpath::render_find_path(b, a, &v, &t);
            });
            check(&format!("commit {tag}"), screen, area, |b, a| {
                let rows: Vec<CommitRow> =
                    (0..9).map(|i| CommitRow { on: i % 2 == 0, state: 'M', path: s, color: t.fg }).collect();
                let v = CommitView {
                    title: s,
                    rows: &rows,
                    selected: 8,
                    message: &field,
                    amend: true,
                    diff: &diff,
                    note: None,
                };
                vcs::render_commit(b, a, &v, &t);
            });
            check(&format!("diff {tag}"), screen, area, |b, a| {
                for top in [0, 2, 99] {
                    vcs::render_diff(b, a, &DiffView { title: s, diff: &diff, top }, &t);
                }
            });
            check(&format!("debug {tag}"), screen, area, |b, a| {
                let vars: Vec<VarRow> = (0..9)
                    .map(|i| VarRow { depth: i * 3, name: s, value: s, expandable: true, expanded: i % 2 == 0 })
                    .collect();
                let w = DebugWin {
                    title: s,
                    frames: &lines,
                    frame: 2,
                    vars: &vars,
                    var: 7,
                    pane: Pane::Vars,
                    focused: true,
                };
                debugwin::render_debug(b, a, &w, &t);
            });
            check(&format!("reading {tag}"), screen, area, |b, a| {
                let line = |text: &str| Line {
                    spans: vec![(text.to_string(), Look { code: true, ..Look::default() })],
                    ..Line::default()
                };
                let lines: Vec<Line> = (0..12).map(|_| line(s)).collect();
                let v = ReadingView {
                    lines: &lines,
                    cursor: 9,
                    sel: Some((2, 4)),
                    top: 0,
                    hits: &[(2, 0, 3), (9, 1, 99)],
                    current: Some(1),
                    focused: true,
                };
                reading::render_reading(b, a, &v, &t);
            });
            check(&format!("editor {tag}"), screen, area, |b, a| {
                let d = Document::new(PathBuf::from("a.c"), &format!("{s}\n{s}\nint x;\n"));
                for wrap in [false, true] {
                    let mut view = ViewState::default();
                    view.wrap = wrap;
                    // Hints (one cell per char) at a line start, inside and at the end of the text.
                    let hints: Vec<(usize, String)> =
                        [0, 1, d.rope().len_chars()].into_iter().map(|p| (p, format!("{s}: "))).collect();
                    view.inlays = hints.iter().map(|(p, h)| (*p, h.chars().count())).collect();
                    let mut hl = Highlighter::new(d.lang);
                    let blame = vec![s.to_string()];
                    let deco = Deco { blame: &blame, marks: &[0], exec: Some(1), inlays: &hints, ..Deco::default() };
                    let cur = editor::render_editor(b, a, &d, &mut view, &mut hl, &deco, &t, &Settings::default());
                    if let Some((x, y)) = cur {
                        assert!(a.contains((x, y).into()), "cursor ({x}, {y}) outside {a:?}");
                    }
                }
            });
            check(&format!("hint {tag}"), screen, area, |b, a| chrome::render_hint(b, a, s));
            check(&format!("console {tag}"), screen, area, |b, a| {
                // A program screen smaller and one larger than the area, a wide char at its edge.
                for (rows, cols) in [(3, 12), (60, 500)] {
                    let mut p = vt100::Parser::new(rows, cols, 0);
                    p.process(
                        format!("{s}\r\n\x1b[1;31m{s}\x1b[0m\r\n{}日", " ".repeat(usize::from(cols) - 1)).as_bytes(),
                    );
                    let marks = [
                        console::Mark { row: 0, from: 0, to: u16::MAX, color: t.error, selected: true },
                        console::Mark { row: 900, from: 3, to: 1, color: t.error, selected: false },
                    ];
                    let sel = TextSel { anchor: (0, 2), head: (1, 400) };
                    for focused in [false, true] {
                        let cur = console::render_console(b, a, s, p.screen(), &marks, Some((&sel, 0)), focused, &t);
                        if let Some((x, y)) = cur {
                            assert!(a.contains((x, y).into()), "cursor ({x}, {y}) outside {a:?}");
                        }
                    }
                }
            });
        }
    }
    let failed = FAILED.with_borrow(|f| f.clone());
    assert!(failed.is_empty(), "failed: {failed:#?}");
}

/// The parts random documents are made of.
const PARTS: &[&str] =
    &["a", "bc ", "日本", "\t", "e\u{301}", "👍", " ", "\n", "x\u{7}", "\u{200b}", "xxxxxxxxxxxxxxxx"];

/// The symbol a terminal cell shows for the caret's char (a tab shows a blank).
fn shown(c: char) -> String {
    if c == '\t' || c == '\n' {
        " ".into()
    } else if let Some(p) = myde_core::text::control_picture(c) {
        p.to_string()
    } else {
        c.to_string()
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(400))]

    /// Any text, size, wrap and caret: the editor never panics, the cursor is inside the area and
    /// on the caret's own char.
    #[test]
    fn editor_cursor_sits_on_the_caret_char(
        parts in prop::collection::vec(0..PARTS.len(), 0..40),
        w in 0u16..40,
        h in 0u16..8,
        wrap in any::<bool>(),
        caret in any::<prop::sample::Index>(),
        tab in 1usize..9,
    ) {
        let text: String = parts.iter().map(|&i| PARTS[i]).collect();
        let mut d = Document::new(PathBuf::from("a.c"), &text);
        let len = d.rope().len_chars();
        let pos = caret.index(len + 1);
        d.set_sels(Selections::single(Selection::caret(pos)));
        let area = Rect::new(2, 1, w, h);
        let mut buf = Buffer::empty(Rect::new(0, 0, w + 4, h + 2));
        let mut view = ViewState::default();
        view.wrap = wrap;
        let mut hl = Highlighter::new(d.lang);
        let st = Settings { tab_width: tab, ..Settings::default() };
        let t = Theme::darcula();
        let cur = editor::render_editor(&mut buf, area, &d, &mut view, &mut hl, &Deco::default(), &t, &st);
        if let Some((x, y)) = cur {
            prop_assert!(area.contains((x, y).into()), "cursor ({x}, {y}) outside {area:?}");
            let c = d.rope().get_char(pos).unwrap_or('\n');
            // Chars without width of their own join the char before (or are not drawn).
            let cw = unicode_width::UnicodeWidthChar::width(c);
            // A wide char fits only into two text columns.
            let fits = cw != Some(2) || w >= editor::gutter_width(d.rope()) + 2;
            if cw != Some(0) && c != '\n' && fits {
                let sym = buf[(x, y)].symbol();
                prop_assert!(sym.starts_with(&shown(c)), "cursor on {sym:?}, caret on {c:?} in {text:?}");
            }
        } else if w > 8 && h > 0 {
            // The view follows the caret on the first frame: it must be on screen.
            prop_assert!(false, "no cursor for caret {pos} in {text:?} ({w}x{h}, wrap {wrap})");
        }
    }
}

/// A wide char half beyond the right edge: the view scrolls so the caret's char is shown whole,
/// instead of a cursor on an empty cell.
#[test]
fn a_wide_char_at_the_right_edge_scrolls_into_view() {
    // 22 columns - gutter 4 = 18 text columns; `本` would take columns 17 and 18.
    let text = "日本\ta\t\ta日本bc 日本";
    let mut d = Document::new(PathBuf::from("a.c"), text);
    d.set_sels(Selections::single(Selection::caret(8)));
    let area = Rect::new(0, 0, 22, 1);
    let mut buf = Buffer::empty(area);
    let mut view = ViewState::default();
    let mut hl = Highlighter::new(d.lang);
    let st = Settings { tab_width: 5, ..Settings::default() };
    let cur = editor::render_editor(&mut buf, area, &d, &mut view, &mut hl, &Deco::default(), &Theme::darcula(), &st);
    let (x, y) = cur.expect("caret on screen");
    assert_eq!(buf[(x, y)].symbol(), "本", "{:?}", myde_tui::buffer_lines(&buf));
    assert!(view.shows(d.rope(), 8, 5));
}

/// The replace field ends before the key help: the cursor after a long replacement is not under it.
#[test]
fn the_replace_cursor_stays_left_of_the_key_help() {
    let area = Rect::new(0, 0, 60, 2);
    let mut buf = Buffer::empty(area);
    let (q, r) = (TextField::new("foo"), TextField::new(&"x".repeat(80)));
    let fb = FindBar {
        query: &q,
        replace: Some(&r),
        focus_replace: true,
        focused: true,
        case_sensitive: false,
        whole_words: false,
        regex: false,
        current: None,
        total: 0,
        error: None,
    };
    let (x, y) = overlays::render_find_bar(&mut buf, area, &fb, &Theme::darcula());
    let line = &myde_tui::buffer_lines(&buf)[1];
    let help = line.find(" Alt+P ersetzen").expect("help shown") as u16;
    assert!(y == 1 && x < help, "cursor ({x}, {y}) under the help at {help}: {line:?}");
    // Without room for the field the help gives way.
    let narrow = Rect::new(0, 0, 36, 2);
    let mut buf = Buffer::empty(narrow);
    overlays::render_find_bar(&mut buf, narrow, &fb, &Theme::darcula());
    assert!(!myde_tui::buffer_lines(&buf)[1].contains("Alt+P"));
}

/// In a narrow Find in Path popup the query stays visible: the scope (then the flags) give way.
#[test]
fn find_in_path_keeps_the_query_visible_when_narrow() {
    let query = TextField::new("printf");
    for w in [40u16, 46, 60, 70, 100] {
        let area = Rect::new(0, 0, w, 20);
        let mut buf = Buffer::empty(area);
        let v = FindPathView {
            replace_mode: false,
            scope: "Bereich: Projekt (Alt+N)",
            query: &query,
            replace: None,
            focus_replace: false,
            case_sensitive: true,
            whole_words: false,
            regex: false,
            error: None,
            rows: &[],
            selected: 0,
            first: 0,
            preview: &[],
            footer: "",
        };
        findpath::render_find_path(&mut buf, area, &v, &Theme::darcula());
        let lines = myde_tui::buffer_lines(&buf);
        let head = lines.iter().find(|l| l.contains('›')).expect("query row");
        assert!(head.contains("printf"), "width {w}: {head:?}");
        assert!(head.starts_with('│') || head.starts_with(' '), "nothing over the left border: {head:?}");
        if w >= 70 {
            assert!(head.contains("[Aa]") && head.contains("Bereich"), "width {w}: {head:?}");
        }
    }
}

/// The right part of the status bar is placed by its cells: a branch with wide chars neither runs
/// into the clock nor leaves a gap.
#[test]
fn status_right_part_counts_cells() {
    let area = Rect::new(0, 0, 70, 1);
    let mut buf = Buffer::empty(area);
    let info = StatusInfo {
        message: None,
        error: false,
        position: Some((1, 1)),
        line_ending: "LF",
        encoding: "UTF-8",
        read_only: false,
        lsp: None,
        branch: Some("übung-日本"),
        mode: None,
        clock: Some(("11:18", false)),
    };
    chrome::render_status(&mut buf, area, &info, &Theme::darcula());
    let line = myde_tui::buffer_lines(&buf).remove(0);
    assert!(line.ends_with("UTF-8  11:18 "), "{line:?}");
}
