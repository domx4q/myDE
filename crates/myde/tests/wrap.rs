//! M5g: soft wrap per tab with Alt+Z (Spec 7.9).

use myde::app::{App, Options};
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers as M};
use std::fs;
use std::path::PathBuf;

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-wrap-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(&d).unwrap();
    d
}

fn key(a: &mut App, code: KeyCode, mods: M) {
    a.handle_event(Event::Key(KeyEvent::new(code, mods)));
    a.after_event();
}

fn screen(a: &mut App, w: u16, h: u16) -> Vec<String> {
    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(w, h)).unwrap();
    term.draw(|f| a.render(f)).unwrap();
    myde_tui::buffer_lines(term.backend().buffer())
}

const LONG: &str = "int x; // eins zwei drei vier fuenf sechs sieben acht neun zehn elf zwoelf\nint y;\n";

fn wrap_app(name: &str) -> (PathBuf, App) {
    let d = tmp(name);
    fs::create_dir_all(d.join("config/notes")).unwrap();
    fs::write(d.join("config/config.toml"), "[lsp]\ncommand = []\n").unwrap();
    fs::write(d.join("config/notes/n.c"), LONG).unwrap();
    fs::write(d.join("config/notes/m.md"), "# M\n").unwrap();
    fs::write(d.join("main.c"), LONG).unwrap();
    fs::write(d.join("other.c"), LONG).unwrap();
    let a = App::new(Options {
        files: vec![d.join("main.c"), d.join("other.c")],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    (d, a)
}

fn active_wrap(a: &App) -> bool {
    a.docs[a.active].view.wrap
}

#[test]
fn alt_z_toggles_soft_wrap_per_tab() {
    let (d, mut a) = wrap_app("toggle");
    a.open(&d.join("main.c"));
    key(&mut a, KeyCode::Char('z'), M::ALT);
    assert!(active_wrap(&a));
    assert_eq!(a.status(), Some("Zeilenumbruch an"));
    let lines = screen(&mut a, 40, 10);
    assert!(lines[1].starts_with(" 1 int x;"), "{lines:#?}");
    assert!(lines[2].starts_with("   ") && lines[2].contains("sechs"), "continuation row: {lines:#?}");
    assert!(lines.iter().any(|l| l.starts_with(" 2 int y;")), "{lines:#?}");
    a.open(&d.join("other.c"));
    assert!(!active_wrap(&a), "per tab");
    a.open(&d.join("main.c"));
    key(&mut a, KeyCode::Char('z'), M::ALT);
    assert!(!active_wrap(&a));
    assert_eq!(a.status(), Some("Zeilenumbruch aus"));
}

#[test]
fn up_and_down_move_screen_rows() {
    let (d, mut a) = wrap_app("updown");
    a.open(&d.join("main.c"));
    key(&mut a, KeyCode::Char('z'), M::ALT);
    screen(&mut a, 40, 10);
    key(&mut a, KeyCode::Down, M::NONE);
    let dv = &a.docs[a.active];
    let head = dv.doc.sels().primary().head;
    assert_eq!(dv.doc.rope().char_to_line(head), 0, "still in line 1, one screen row lower");
    assert!(head > 0);
    key(&mut a, KeyCode::Up, M::NONE);
    assert_eq!(a.docs[a.active].doc.sels().primary().head, 0);
    key(&mut a, KeyCode::Down, M::SHIFT);
    let s = a.docs[a.active].doc.sels().primary();
    assert!(s.anchor == 0 && s.head > 0, "with Shift: selects");
}

#[test]
fn soft_wrap_stays_across_f4() {
    let (_, mut a) = wrap_app("f4");
    assert!(a.open_note("n.c"));
    key(&mut a, KeyCode::Char('z'), M::ALT);
    key(&mut a, KeyCode::F(4), M::NONE);
    assert!(a.docs[a.active].doc.read_only.is_none(), "unlocked");
    assert!(active_wrap(&a), "kept after F4");
}

#[test]
fn reading_view_says_it_always_wraps() {
    let (_, mut a) = wrap_app("reading");
    assert!(a.open_note("m.md"));
    key(&mut a, KeyCode::Char('z'), M::ALT);
    assert_eq!(a.status(), Some("Leseansicht bricht immer um – gilt nach F4"));
    assert!(active_wrap(&a));
    key(&mut a, KeyCode::F(4), M::NONE);
    assert!(active_wrap(&a));
}

/// 60 lines that each take two screen rows at width 40 (36 text columns).
fn paged_app(name: &str) -> App {
    let (d, mut a) = wrap_app(name);
    let line = format!("{}\n", "wort ".repeat(10));
    fs::write(d.join("lang.c"), line.repeat(60)).unwrap();
    a.open(&d.join("lang.c"));
    key(&mut a, KeyCode::Char('z'), M::ALT);
    screen(&mut a, 40, 20);
    a
}

fn caret_line(a: &App) -> usize {
    let dv = &a.docs[a.active];
    dv.doc.rope().char_to_line(dv.doc.sels().primary().head)
}

#[test]
fn page_down_shows_the_next_screen() {
    let mut a = paged_app("pagedown");
    // 18 text rows = 9 lines of 2 rows.
    assert!(myde::actions::dispatch(&mut a, "EditorPageDown"));
    screen(&mut a, 40, 20);
    let top = a.docs[a.active].view.top;
    assert!((8..=9).contains(&top), "no unseen lines skipped: top {top}");
    assert!((9..=10).contains(&caret_line(&a)), "caret one screen lower: {}", caret_line(&a));
    assert!(myde::actions::dispatch(&mut a, "EditorPageUp"));
    screen(&mut a, 40, 20);
    assert_eq!(a.docs[a.active].view.top, 0);
}

#[test]
fn page_bottom_and_center_keep_the_caret_on_screen() {
    let mut a = paged_app("pageedge");
    assert!(myde::actions::dispatch(&mut a, "EditorMoveToPageBottom"));
    assert!((7..=8).contains(&caret_line(&a)), "last visible line: {}", caret_line(&a));
    for _ in 0..30 {
        key(&mut a, KeyCode::Down, M::NONE);
    }
    screen(&mut a, 40, 20);
    let line = caret_line(&a);
    assert!(myde::actions::dispatch(&mut a, "EditorScrollToCenter"));
    screen(&mut a, 40, 20);
    let v = &a.docs[a.active].view;
    assert!(v.top <= line && line <= v.top + 8, "caret line {line} visible from {}", v.top);
    assert!(line - v.top >= 3, "about centered: top {} line {line}", v.top);
}

#[test]
fn alt_z_forgets_the_goal_column() {
    let (d, mut a) = wrap_app("goal");
    fs::write(d.join("g.c"), format!("{}\nint y;\n", "a ".repeat(50))).unwrap();
    a.open(&d.join("g.c"));
    screen(&mut a, 40, 10);
    key(&mut a, KeyCode::End, M::NONE);
    key(&mut a, KeyCode::Down, M::NONE);
    key(&mut a, KeyCode::Char('z'), M::ALT);
    screen(&mut a, 40, 10);
    key(&mut a, KeyCode::Up, M::NONE);
    let dv = &a.docs[a.active];
    let starts = myde_tui::view::wrap_starts(dv.doc.rope(), 0, dv.view.width, dv.view.tab);
    let head = dv.doc.sels().primary().head;
    assert_eq!(head, starts.last().unwrap() + 6, "column of `int y;|`, not the old goal at the line end");
}

#[test]
fn a_very_long_wrapped_line_draws_fast() {
    let (d, mut a) = wrap_app("long");
    fs::write(d.join("long.c"), format!("{}\n", "wort ".repeat(20_000))).unwrap();
    a.open(&d.join("long.c"));
    key(&mut a, KeyCode::Char('z'), M::ALT);
    key(&mut a, KeyCode::End, M::NONE);
    screen(&mut a, 80, 40);
    let t = std::time::Instant::now();
    for _ in 0..5 {
        key(&mut a, KeyCode::Up, M::NONE);
        assert!(myde::actions::dispatch(&mut a, "EditorPageUp"));
        screen(&mut a, 80, 40);
    }
    assert!(t.elapsed() < std::time::Duration::from_secs(1), "5 frames took {:?}", t.elapsed());
}
