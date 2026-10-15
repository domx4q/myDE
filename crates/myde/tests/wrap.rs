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
