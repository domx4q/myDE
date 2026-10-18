//! M7a: bookmarks (Spec 12.1).

use myde::actions::dispatch;
use myde::app::{App, Options};
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers as M};
use std::fs;
use std::path::{Path, PathBuf};

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-bm-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(d.join("config")).unwrap();
    fs::write(d.join("config/config.toml"), "[lsp]\ncommand = []\n").unwrap();
    d
}

fn app(d: &Path, files: &[&str]) -> App {
    App::new(Options {
        files: files.iter().map(|f| d.join(f)).collect(),
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    })
}

fn key(a: &mut App, code: KeyCode, mods: M) {
    a.handle_event(Event::Key(KeyEvent::new(code, mods)));
    a.after_event();
}

fn caret_line(a: &App) -> usize {
    let d = &a.docs[a.active].doc;
    d.rope().char_to_line(d.sels().primary().head)
}

fn to_line(a: &mut App, line: usize) {
    for _ in 0..line {
        key(a, KeyCode::Down, M::NONE);
    }
}

fn screen(a: &mut App, w: u16, h: u16) -> Vec<String> {
    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(w, h)).unwrap();
    term.draw(|f| a.render(f)).unwrap();
    myde_tui::buffer_lines(term.backend().buffer())
}

const TEXT: &str = "int a;\nint b;\nint c;\nint d;\n";

#[test]
fn f11_toggles_and_the_gutter_shows_it() {
    let d = tmp("toggle");
    fs::write(d.join("main.c"), TEXT).unwrap();
    let mut a = app(&d, &["main.c"]);
    to_line(&mut a, 1);
    key(&mut a, KeyCode::F(11), M::NONE);
    assert_eq!(a.docs[a.active].doc.bookmarks(), vec![(1, None)]);
    assert_eq!(a.status(), Some("Lesezeichen gesetzt"));
    let lines = screen(&mut a, 40, 8);
    assert!(lines[2].starts_with("✓2 int b;"), "{lines:#?}");
    key(&mut a, KeyCode::F(11), M::NONE);
    assert!(a.docs[a.active].doc.bookmarks().is_empty());
    assert_eq!(a.status(), Some("Lesezeichen entfernt"));
}

#[test]
fn mnemonics_are_unique_and_ctrl_digit_jumps() {
    let d = tmp("mnemonic");
    fs::write(d.join("main.c"), TEXT).unwrap();
    fs::write(d.join("other.c"), TEXT).unwrap();
    let mut a = app(&d, &["main.c", "other.c"]);
    a.open(&d.join("main.c"));
    to_line(&mut a, 2);
    assert!(dispatch(&mut a, "ToggleBookmark3"));
    assert_eq!(a.docs[a.active].doc.bookmarks(), vec![(2, Some('3'))]);
    // The same mnemonic elsewhere moves there; the old bookmark keeps its place without it.
    a.open(&d.join("other.c"));
    to_line(&mut a, 1);
    assert!(dispatch(&mut a, "ToggleBookmark3"));
    let main = a.docs.iter().find(|dv| dv.doc.path.ends_with("main.c")).unwrap();
    assert_eq!(main.doc.bookmarks(), vec![(2, None)]);
    key(&mut a, KeyCode::Up, M::NONE);
    key(&mut a, KeyCode::Char('3'), M::CONTROL);
    assert!(a.docs[a.active].doc.path.ends_with("other.c"));
    assert_eq!(caret_line(&a), 1);
    a.open(&d.join("main.c"));
    assert!(dispatch(&mut a, "GotoBookmark3"));
    assert!(a.docs[a.active].doc.path.ends_with("other.c"), "jumps across files");
    assert!(dispatch(&mut a, "GotoBookmark7"));
    assert_eq!(a.status(), Some("Kein Lesezeichen 7"));
    // Toggling the same mnemonic on its own line removes it.
    assert!(dispatch(&mut a, "ToggleBookmark3"));
    assert!(a.docs[a.active].doc.bookmarks().is_empty());
}

#[test]
fn ctrl_f11_asks_for_the_mnemonic() {
    let d = tmp("ask");
    fs::write(d.join("main.c"), TEXT).unwrap();
    let mut a = app(&d, &["main.c"]);
    key(&mut a, KeyCode::F(11), M::CONTROL);
    assert!(screen(&mut a, 60, 10).iter().any(|l| l.contains("0–9 oder A–Z")));
    key(&mut a, KeyCode::Char('q'), M::NONE);
    assert_eq!(a.docs[a.active].doc.bookmarks(), vec![(0, Some('Q'))], "letters become upper case");
    let lines = screen(&mut a, 40, 8);
    assert!(lines[1].starts_with("Q1 int a;"), "{lines:#?}");
    key(&mut a, KeyCode::F(11), M::CONTROL);
    key(&mut a, KeyCode::Esc, M::NONE);
    assert_eq!(a.docs[a.active].doc.bookmarks(), vec![(0, Some('Q'))], "Esc changes nothing");
    assert_eq!(a.docs[a.active].doc.rope().to_string(), TEXT, "the key is not typed");
}

#[test]
fn bookmarks_survive_a_restart_and_follow_edits() {
    let d = tmp("restart");
    fs::write(d.join("main.c"), TEXT).unwrap();
    let mut a = app(&d, &["main.c"]);
    to_line(&mut a, 2);
    assert!(dispatch(&mut a, "ToggleBookmark5"));
    key(&mut a, KeyCode::Home, M::CONTROL);
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(a.docs[a.active].doc.bookmarks(), vec![(3, Some('5'))]);
    a.save_all();
    drop(a);
    let mut a = app(&d, &["main.c"]);
    assert_eq!(a.docs[a.active].doc.bookmarks(), vec![(3, Some('5'))]);
    // A closed tab keeps its bookmarks for the jump and the list.
    assert!(dispatch(&mut a, "CloseContent"));
    assert!(a.docs.is_empty());
    assert!(dispatch(&mut a, "GotoBookmark5"));
    assert!(a.docs[a.active].doc.path.ends_with("main.c"));
    assert_eq!(caret_line(&a), 3);
}

#[test]
fn shift_f11_lists_bookmarks_and_deletes() {
    let d = tmp("list");
    fs::write(d.join("main.c"), TEXT).unwrap();
    let mut a = app(&d, &["main.c"]);
    to_line(&mut a, 1);
    key(&mut a, KeyCode::F(11), M::NONE);
    to_line(&mut a, 2);
    assert!(dispatch(&mut a, "ToggleBookmark2"));
    key(&mut a, KeyCode::F(11), M::SHIFT);
    let lines = screen(&mut a, 70, 14);
    assert!(lines.iter().any(|l| l.contains("main.c:2") && l.contains("int b;")), "{lines:#?}");
    assert!(lines.iter().any(|l| l.contains("2 main.c:4") && l.contains("int d;")), "{lines:#?}");
    // Sorted by file and line: the first one is selected; Entf removes it, Enter jumps to the next.
    key(&mut a, KeyCode::Delete, M::NONE);
    assert_eq!(a.docs[a.active].doc.bookmarks(), vec![(3, Some('2'))], "Entf removes the selected one");
    key(&mut a, KeyCode::Home, M::CONTROL);
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(caret_line(&a), 3);
}

#[test]
fn bookmarks_of_vanished_files_are_dropped_at_the_start() {
    let d = tmp("vanished");
    fs::write(d.join("main.c"), TEXT).unwrap();
    fs::write(d.join("weg.c"), TEXT).unwrap();
    let mut a = app(&d, &["main.c", "weg.c"]);
    to_line(&mut a, 1);
    assert!(dispatch(&mut a, "ToggleBookmark3"));
    a.save_all();
    drop(a);
    fs::remove_file(d.join("weg.c")).unwrap();
    let mut a = app(&d, &["main.c"]);
    key(&mut a, KeyCode::F(11), M::SHIFT);
    let lines = screen(&mut a, 70, 14);
    assert!(!lines.iter().any(|l| l.contains("weg.c")), "{lines:#?}");
    assert!(dispatch(&mut a, "GotoBookmark3"));
    assert!(a.status().unwrap_or_default().contains("Kein Lesezeichen 3"), "{:?}", a.status());
}

#[test]
fn the_list_shows_lines_of_closed_latin1_files() {
    let d = tmp("latin1");
    fs::write(d.join("a.c"), b"int a;\n/* Gr\xf6\xdfe */\nint b;\n").unwrap();
    let mut a = app(&d, &["a.c"]);
    to_line(&mut a, 1);
    key(&mut a, KeyCode::F(11), M::NONE);
    assert!(dispatch(&mut a, "CloseContent"));
    key(&mut a, KeyCode::F(11), M::SHIFT);
    let lines = screen(&mut a, 70, 14);
    assert!(lines.iter().any(|l| l.contains("a.c:2") && l.contains("Größe")), "{lines:#?}");
}

#[test]
fn bookmarks_follow_a_renamed_file() {
    let d = tmp("rename");
    fs::create_dir_all(d.join("p")).unwrap();
    fs::write(d.join("p/a.c"), TEXT).unwrap();
    let mut a = app(&d, &["p/a.c"]);
    to_line(&mut a, 1);
    assert!(dispatch(&mut a, "ToggleBookmark1"));
    assert!(dispatch(&mut a, "CloseContent"));
    key(&mut a, KeyCode::Char('1'), M::ALT);
    key(&mut a, KeyCode::Down, M::NONE); // from p/ to a.c
    key(&mut a, KeyCode::F(6), M::SHIFT);
    key(&mut a, KeyCode::Char('b'), M::NONE);
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(d.join("p/b.c").is_file());
    let list = fs::read_dir(d.join("state/bookmarks")).unwrap().next().unwrap().unwrap().path();
    let saved = fs::read_to_string(list).unwrap();
    assert!(saved.contains("b.c\t2\t1") && !saved.contains("a.c"), "{saved}");
    assert!(dispatch(&mut a, "GotoBookmark1"));
    assert!(a.docs[a.active].doc.path.ends_with("b.c"));
    assert_eq!(caret_line(&a), 1);
}
