//! M5e: notes panel on the right (Alt+3), own tabs, focus between code and notes (Spec 7.7).

use myde::app::{App, Options};
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers as M};
use std::fs;
use std::path::PathBuf;

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-side-{name}-{}-{nanos}", std::process::id()));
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

fn text(a: &App, i: usize) -> String {
    a.docs[i].doc.rope().to_string()
}

fn active_name(a: &App) -> String {
    a.docs[a.active].doc.path.file_name().unwrap().to_string_lossy().into_owned()
}

/// Project with the given code files; notes in config/notes (a.md, b.md, sub/c.c) and notes/p.md in the project.
fn side_app(name: &str, files: &[&str]) -> (PathBuf, App) {
    let d = tmp(name);
    fs::create_dir_all(d.join("config/notes/sub")).unwrap();
    fs::create_dir_all(d.join("notes")).unwrap();
    fs::write(d.join("config/config.toml"), "[lsp]\ncommand = []\n").unwrap();
    fs::write(d.join("config/notes/a.md"), "# A\n\nText\n").unwrap();
    fs::write(d.join("config/notes/b.md"), "# B\n").unwrap();
    fs::write(d.join("config/notes/sub/c.c"), "int c;\n").unwrap();
    fs::write(d.join("notes/p.md"), "# P\n").unwrap();
    // Marks the project root for tests without code files.
    fs::create_dir_all(d.join(".git")).unwrap();
    for f in files {
        fs::write(d.join(f), format!("// {f}\n")).unwrap();
    }
    let a = App::new(Options {
        files: files.iter().map(|f| d.join(f)).collect(),
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    (d, a)
}

#[test]
fn notes_open_in_the_side_panel() {
    let (_, mut a) = side_app("open", &["main.c"]);
    assert!(a.open_note("a.md"));
    assert!(a.docs[a.active].side);
    assert!(a.side_focused() && a.side_visible());
    assert!(!a.docs[0].side, "code stays in the code area");
    assert_eq!(a.shown_in(false), Some(0));
    assert_eq!(a.shown_in(true), Some(a.active));
}

#[test]
fn alt3_toggles_like_tool_windows() {
    let (_, mut a) = side_app("alt3", &["main.c"]);
    a.open_note("a.md");
    alt(&mut a, '3');
    assert!(!a.side_visible(), "focused → hidden");
    assert_eq!(active_name(&a), "main.c");
    alt(&mut a, '3');
    assert!(a.side_visible() && a.side_focused(), "hidden → shown and focused");
    assert_eq!(active_name(&a), "a.md");
    key(&mut a, KeyCode::Esc, M::NONE);
    assert!(a.side_visible() && !a.side_focused());
    alt(&mut a, '3');
    assert!(a.side_focused(), "shown without focus → focused");
    alt(&mut a, '1');
    assert!(a.tree_focused());
    alt(&mut a, '3');
    assert!(a.side_focused() && !a.tree_focused(), "from the tree: focus, not hide");
    assert!(a.side_visible());
}

#[test]
fn alt3_without_notes_says_so() {
    let (_, mut a) = side_app("alt3none", &["main.c"]);
    alt(&mut a, '3');
    assert_eq!(a.status(), Some("Keine Notiz offen – Alt+2 öffnet den Notizbaum"));
    assert_eq!(active_name(&a), "main.c");
}

#[test]
fn esc_in_reading_view_goes_to_code() {
    let (_, mut a) = side_app("esc", &["main.c"]);
    a.open_note("a.md");
    key(&mut a, KeyCode::Esc, M::NONE);
    assert_eq!(active_name(&a), "main.c");
    assert!(a.side_visible(), "the panel stays");
    // A read-only C note (editor, not reading view) too.
    a.open_note("sub/c.c");
    key(&mut a, KeyCode::Esc, M::NONE);
    assert_eq!(active_name(&a), "main.c");
}

#[test]
fn shift_esc_hides_panel_keeps_tabs() {
    let (_, mut a) = side_app("shiftesc", &["main.c"]);
    a.open_note("a.md");
    a.open_note("b.md");
    key(&mut a, KeyCode::Esc, M::SHIFT);
    assert!(!a.side_visible());
    assert_eq!(active_name(&a), "main.c");
    assert_eq!(a.docs.iter().filter(|d| d.side).count(), 2);
    alt(&mut a, '3');
    assert_eq!(active_name(&a), "b.md", "the last note comes back");
}

#[test]
fn closing_last_note_tab_focuses_code() {
    let (_, mut a) = side_app("closelast", &["main.c"]);
    a.open_note("a.md");
    key(&mut a, KeyCode::F(4), M::CONTROL);
    assert_eq!(a.docs.len(), 1);
    assert_eq!(active_name(&a), "main.c");
    assert!(!a.side_visible());
}

#[test]
fn closing_code_tab_keeps_focus_in_code() {
    let (_, mut a) = side_app("closecode", &["main.c", "x.c"]);
    a.open_note("a.md");
    key(&mut a, KeyCode::Esc, M::NONE);
    let code = active_name(&a);
    key(&mut a, KeyCode::F(4), M::CONTROL);
    assert!(!a.docs[a.active].side, "next code tab, not the note");
    assert_ne!(active_name(&a), code);
    key(&mut a, KeyCode::F(4), M::CONTROL);
    assert!(a.docs[a.active].side, "no code left: the note");
    assert!(a.side_visible(), "never focus a hidden pane");
}

#[test]
fn tab_cycling_stays_in_its_area() {
    let (_, mut a) = side_app("cycle", &["main.c", "x.c"]);
    a.open_note("a.md");
    a.open_note("b.md");
    for _ in 0..4 {
        assert!(myde::actions::dispatch(&mut a, "NextTab"));
        assert!(a.docs[a.active].side, "{}", active_name(&a));
    }
    assert!(myde::actions::dispatch(&mut a, "Switcher"));
    assert!(a.docs[a.active].side);
    key(&mut a, KeyCode::Esc, M::NONE);
    for _ in 0..3 {
        assert!(myde::actions::dispatch(&mut a, "PreviousTab"));
        assert!(!a.docs[a.active].side);
    }
    assert!(myde::actions::dispatch(&mut a, "Switcher"));
    assert!(!a.docs[a.active].side);
}

#[test]
fn f4_edits_in_the_side_panel() {
    let (_, mut a) = side_app("f4", &["main.c"]);
    a.open_note("a.md");
    key(&mut a, KeyCode::F(4), M::NONE);
    let dv = &a.docs[a.active];
    assert!(dv.side && dv.reading.is_none() && dv.doc.read_only.is_none());
    key(&mut a, KeyCode::F(4), M::NONE);
    let dv = &a.docs[a.active];
    assert!(dv.side && dv.reading.is_some());
}

#[test]
fn note_open_in_code_is_activated_not_duplicated() {
    let (d, mut a) = side_app("dupcode", &["main.c"]);
    a.open(&d.join("notes/p.md"));
    let i = a.active;
    assert!(!a.docs[i].side, "from the project tree: an ordinary file in the code area");
    assert!(a.docs[i].doc.read_only.is_none());
    let n = a.docs.len();
    assert!(a.open_note("p.md"));
    assert_eq!((a.active, a.docs.len()), (i, n));
}

#[test]
fn project_tree_open_activates_side_note() {
    let (d, mut a) = side_app("dupside", &["main.c"]);
    a.open_note("p.md");
    let i = a.active;
    assert!(a.docs[i].side);
    key(&mut a, KeyCode::Esc, M::NONE);
    let n = a.docs.len();
    a.open(&d.join("notes/p.md"));
    assert_eq!((a.active, a.docs.len()), (i, n));
}

#[test]
fn hidden_panel_never_receives_keys() {
    let (_, mut a) = side_app("hiddenkeys", &["main.c"]);
    a.open_note("sub/c.c");
    key(&mut a, KeyCode::F(4), M::NONE);
    let note = a.active;
    key(&mut a, KeyCode::Esc, M::SHIFT);
    key(&mut a, KeyCode::Char('x'), M::NONE);
    assert_eq!(text(&a, note), "int c;\n");
    assert!(text(&a, 0).contains('x'));
}

#[test]
fn panel_cannot_hide_without_code_tab() {
    let (_, mut a) = side_app("nocode", &[]);
    a.open_note("a.md");
    key(&mut a, KeyCode::Esc, M::SHIFT);
    assert!(a.side_visible() && a.side_focused());
    assert_eq!(a.status(), Some("Keine Datei im Code offen"));
    alt(&mut a, '3');
    assert!(a.side_visible() && a.side_focused());
    key(&mut a, KeyCode::Esc, M::NONE);
    assert!(a.side_focused(), "Esc has nowhere to go");
}
