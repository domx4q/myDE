//! M5c: notes window (Alt+2), notes opened read-only, reading view, F4, search (Spec 7.5).

use myde::app::{App, Options};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers as M};
use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-notes-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(&d).unwrap();
    d
}

fn key(a: &mut App, code: KeyCode, mods: M) {
    a.handle_event(Event::Key(KeyEvent::new(code, mods)));
    a.after_event();
}

fn alt(a: &mut App, c: char) {
    key(a, KeyCode::Char(c), M::ALT);
}

fn text(a: &App) -> String {
    a.docs[a.active].doc.rope().to_string()
}

fn screen(a: &mut App, w: u16, h: u16) -> Vec<String> {
    let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
    term.draw(|f| a.render(f)).unwrap();
    myde_tui::buffer_lines(term.backend().buffer())
}

const NOTE_MD: &str = "# A\n\nText\n";

/// Project with main.c; notes in config/notes (a.md, sub/b.c, bild.png) plus embedded e.md and a.md.
fn notes_app(name: &str) -> (PathBuf, App) {
    let d = tmp(name);
    fs::create_dir_all(d.join("config/notes/sub")).unwrap();
    fs::write(d.join("config/config.toml"), "[lsp]\ncommand = []\n").unwrap();
    fs::write(d.join("config/notes/a.md"), NOTE_MD).unwrap();
    fs::write(d.join("config/notes/sub/b.c"), "int b;\n").unwrap();
    fs::write(d.join("config/notes/bild.png"), [0x89, b'P', b'N', b'G', 0, 1]).unwrap();
    fs::write(d.join("main.c"), "int main(void) { return 0; }\n").unwrap();
    let mut a = App::new(Options {
        files: vec![d.join("main.c")],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    a.set_embedded_notes(vec![("e.md".into(), b"# Eingebettet\n".to_vec()), ("a.md".into(), b"# alt\n".to_vec())]);
    (d, a)
}

#[test]
fn alt2_opens_focuses_and_closes_the_notes() {
    let (_, mut a) = notes_app("alt2");
    assert!(!a.notes.open);
    alt(&mut a, '2');
    assert!(a.notes.open && a.notes.focused);
    key(&mut a, KeyCode::Esc, M::NONE);
    assert!(a.notes.open && !a.notes.focused);
    alt(&mut a, '2');
    assert!(a.notes.focused);
    alt(&mut a, '2');
    assert!(!a.notes.open);
}

#[test]
fn notes_window_lists_folder_and_embedded() {
    let (_, mut a) = notes_app("list");
    alt(&mut a, '1');
    alt(&mut a, '2');
    let lines = screen(&mut a, 100, 12);
    let names: Vec<&str> = a.notes.rows.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, ["sub", "a.md", "bild.png", "e.md (eingebettet)"]);
    assert!(lines.iter().any(|l| l.contains(" Notizen")), "{lines:#?}");
    assert!(lines.iter().any(|l| l.contains("e.md (eingebettet)")), "{lines:#?}");
    assert!(lines.iter().any(|l| l.contains(" Projekt")), "tree still open: {lines:#?}");
    let (t, n) = (a.layout_tree(), a.layout_notes());
    assert_eq!((t.x, n.x + n.width), (0, 100), "tree left, notes right");
    assert!(n.width >= 20);
}

#[test]
fn both_tree_windows_leave_room_for_the_editor() {
    let (_, mut a) = notes_app("narrow");
    alt(&mut a, '1');
    alt(&mut a, '2');
    screen(&mut a, 50, 12);
    let (t, n) = (a.layout_tree(), a.layout_notes());
    assert!(n.width == 0 || 50 - t.width - n.width >= 20, "tree {t:?}, notes {n:?}");
}

#[test]
fn opening_notes_locks_them() {
    let (d, mut a) = notes_app("open");
    assert!(a.open_note("sub/b.c"));
    assert_eq!(a.docs[a.active].title(), "Notiz: b.c");
    assert_eq!(a.docs[a.active].doc.path, d.join("config/notes/sub/b.c"));
    key(&mut a, KeyCode::Char('x'), M::NONE);
    assert_eq!(text(&a), "int b;\n");
    assert_eq!(a.status(), Some("Schreibgeschützt: Notiz – F4 zum Bearbeiten"));
    assert!(a.open_note("e.md"));
    assert_eq!(text(&a), "# Eingebettet\n");
    assert!(!a.open_note("bild.png"));
    assert!(a.status().unwrap().contains("kann noch nicht angezeigt werden"), "{:?}", a.status());
    let n = a.docs.len();
    assert!(a.open_note("sub/b.c"));
    assert_eq!(a.docs.len(), n, "an open note is only activated");
}

#[test]
fn notes_window_keys_open_a_note() {
    let (d, mut a) = notes_app("keys");
    alt(&mut a, '2');
    a.notes.selected = 0;
    key(&mut a, KeyCode::Right, M::NONE);
    key(&mut a, KeyCode::Down, M::NONE);
    assert_eq!(a.notes.rows[a.notes.selected].name, "b.c");
    key(&mut a, KeyCode::Char('x'), M::NONE);
    key(&mut a, KeyCode::Esc, M::NONE);
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(a.docs[a.active].doc.path, d.join("config/notes/sub/b.c"));
    assert!(!a.notes.focused, "Enter on a note moves the focus to the editor");
}

#[test]
fn reloaded_note_stays_read_only() {
    let (d, mut a) = notes_app("reload");
    assert!(a.open_note("sub/b.c"));
    fs::write(d.join("config/notes/sub/b.c"), "int neu;\n").unwrap();
    a.tick(Instant::now() + Duration::from_secs(2));
    assert_eq!(text(&a), "int neu;\n");
    assert!(a.docs[a.active].doc.read_only.is_some(), "still locked after the reload");
}

#[test]
fn empty_notes_window_explains_where_notes_go() {
    let d = tmp("empty");
    fs::create_dir_all(d.join("config")).unwrap();
    fs::write(d.join("config/config.toml"), "[lsp]\ncommand = []\n").unwrap();
    let mut a = App::new(Options {
        files: vec![],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    alt(&mut a, '2');
    let lines = screen(&mut a, 120, 10);
    assert!(lines.iter().any(|l| l.contains("Keine Notizen")), "{lines:#?}");
}
