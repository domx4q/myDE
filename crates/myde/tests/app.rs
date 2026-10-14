use myde::app::{App, Options};
use myde::overlay::Overlay;
use myde_core::journal::{Journal, journal_path};
use myde_core::{Selections, edit};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-app-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(&d).unwrap();
    d
}

fn app_in(dir: &Path, files: &[&str]) -> App {
    App::new(Options {
        files: files.iter().map(|f| dir.join(f)).collect(),
        state_dir: dir.join("state"),
        config_dir: dir.join("config"),
        system_clipboard: false,
    })
}

fn insert(a: &mut App, s: &str) {
    let i = a.active;
    let dv = &mut a.docs[i];
    let e = edit::insert_text(&dv.doc, s);
    dv.doc.apply(e).unwrap();
    dv.last_edit = Some(Instant::now());
    a.after_event();
}

fn later(a: &mut App) {
    a.tick(Instant::now() + Duration::from_secs(5));
    a.after_event();
}

fn text(a: &App) -> String {
    a.docs[a.active].doc.rope().to_string()
}

#[test]
fn new_file_created_on_autosave() {
    let d = tmp("new");
    let mut a = app_in(&d, &["neu.c"]);
    insert(&mut a, "int x;");
    assert!(!d.join("neu.c").exists());
    later(&mut a);
    assert_eq!(fs::read_to_string(d.join("neu.c")).unwrap(), "int x;");
}

#[test]
fn journal_exists_while_dirty_and_is_removed_after_save() {
    let d = tmp("journal");
    fs::write(d.join("a.c"), "x").unwrap();
    let mut a = app_in(&d, &["a.c"]);
    insert(&mut a, "y");
    let j = journal_path(&d.join("state/journal"), &d.join("a.c"));
    assert!(j.exists());
    later(&mut a);
    assert!(!j.exists());
}

#[test]
fn crash_recovery_roundtrip() {
    let d = tmp("crash");
    fs::write(d.join("a.c"), "orig").unwrap();
    {
        let mut a = app_in(&d, &["a.c"]);
        a.docs[0].doc.set_sels(Selections::caret(4));
        insert(&mut a, " changed");
        // dropped without saving: simulates a crash
    }
    assert_eq!(fs::read_to_string(d.join("a.c")).unwrap(), "orig");
    let mut b = app_in(&d, &[]);
    assert!(matches!(b.overlay, Overlay::Recovery(_)));
    b.resolve_recovery(true);
    assert!(matches!(b.overlay, Overlay::None));
    assert_eq!(text(&b), "orig changed");
    later(&mut b);
    assert_eq!(fs::read_to_string(d.join("a.c")).unwrap(), "orig changed");
    drop(b);
    assert!(matches!(app_in(&d, &[]).overlay, Overlay::None));
}

#[test]
fn unchanged_journal_is_discarded_silently() {
    let d = tmp("same");
    fs::write(d.join("a.c"), "same").unwrap();
    let j = Journal::create(&d.join("state/journal"), &d.join("a.c"), "same").unwrap();
    let p = j.path().to_path_buf();
    drop(j);
    let a = app_in(&d, &[]);
    assert!(matches!(a.overlay, Overlay::None));
    assert!(!p.exists());
}

#[test]
fn external_change_while_clean_reloads() {
    let d = tmp("ext-clean");
    fs::write(d.join("a.c"), "a").unwrap();
    let mut a = app_in(&d, &["a.c"]);
    fs::write(d.join("a.c"), "bbb").unwrap();
    a.tick(Instant::now() + Duration::from_secs(2));
    assert_eq!(text(&a), "bbb");
    assert!(!a.docs[0].doc.is_dirty());
}

#[test]
fn external_change_while_dirty_asks() {
    let d = tmp("ext-dirty");
    fs::write(d.join("a.c"), "a").unwrap();
    let mut a = app_in(&d, &["a.c"]);
    insert(&mut a, "x");
    fs::write(d.join("a.c"), "other!").unwrap();
    later(&mut a);
    assert!(matches!(a.overlay, Overlay::ExternalChange(0)));
    assert_eq!(fs::read_to_string(d.join("a.c")).unwrap(), "other!");
    a.overlay = Overlay::None;
    a.keep_mine(0);
    assert_eq!(fs::read_to_string(d.join("a.c")).unwrap(), "xa");
}

#[test]
fn quit_with_failed_save_needs_confirmation() {
    let d = tmp("quit");
    let proj = d.join("proj");
    fs::create_dir_all(&proj).unwrap();
    fs::write(proj.join("a.c"), "a").unwrap();
    let mut a = App::new(Options {
        files: vec![proj.join("a.c")],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    insert(&mut a, "x");
    fs::set_permissions(proj.join("a.c"), fs::Permissions::from_mode(0o444)).unwrap();
    fs::set_permissions(&proj, fs::Permissions::from_mode(0o555)).unwrap();
    a.request_quit();
    let quit_after_first = a.should_exit();
    let showed_message = matches!(a.overlay, Overlay::Message(_));
    a.request_quit();
    fs::set_permissions(&proj, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(!quit_after_first);
    assert!(showed_message);
    assert!(a.should_exit());
    assert!(journal_path(&d.join("state/journal"), &proj.join("a.c")).exists());
}

#[test]
fn invalid_config_is_reported() {
    let d = tmp("cfg");
    fs::create_dir_all(d.join("config")).unwrap();
    fs::write(d.join("config/config.toml"), "[editor\n").unwrap();
    let a = app_in(&d, &[]);
    assert!(a.status().unwrap().contains("config.toml"));
    assert_eq!(a.settings.tab_width, 4);
}
use myde::actions::{IMPLEMENTED, dispatch};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers as M, MouseButton, MouseEvent, MouseEventKind};

fn key(a: &mut App, code: KeyCode, mods: M) {
    a.handle_event(Event::Key(KeyEvent::new(code, mods)));
    a.after_event();
}

fn ch(a: &mut App, c: char) {
    key(a, KeyCode::Char(c), M::NONE);
}

fn typ(a: &mut App, s: &str) {
    for c in s.chars() {
        if c == '\n' { key(a, KeyCode::Enter, M::NONE) } else { ch(a, c) }
    }
}

fn ctrl(a: &mut App, c: char) {
    key(a, KeyCode::Char(c), M::CONTROL);
}

fn file(name: &str, content: &str) -> (PathBuf, App) {
    let d = tmp(name);
    fs::write(d.join("a.c"), content).unwrap();
    let a = app_in(&d, &["a.c"]);
    (d, a)
}

fn sel(a: &App) -> (usize, usize) {
    let p = a.docs[a.active].doc.sels().primary();
    (p.from(), p.to())
}

#[test]
fn typing_with_auto_pairs_and_autosave() {
    let d = tmp("typing");
    let mut a = app_in(&d, &["main.c"]);
    typ(&mut a, "int main() {\n");
    assert_eq!(text(&a), "int main() {\n    \n}");
    later(&mut a);
    assert_eq!(fs::read_to_string(d.join("main.c")).unwrap(), "int main() {\n    \n}");
}

#[test]
fn jetbrains_line_keys_and_undo() {
    let (_, mut a) = file("lines", "foo\nbar");
    ctrl(&mut a, 'd');
    assert_eq!(text(&a), "foo\nfoo\nbar");
    ctrl(&mut a, 'y');
    assert_eq!(text(&a), "foo\nbar");
    ctrl(&mut a, '/');
    assert_eq!(text(&a), "foo\n//bar");
    ctrl(&mut a, 'z');
    assert_eq!(text(&a), "foo\nbar");
    key(&mut a, KeyCode::Char('Z'), M::CONTROL | M::SHIFT);
    assert_eq!(text(&a), "foo\n//bar");
}

#[test]
fn clone_caret_and_type() {
    let (_, mut a) = file("carets", "a\nb");
    key(&mut a, KeyCode::PageDown, M::ALT);
    ch(&mut a, 'x');
    assert_eq!(text(&a), "xa\nxb");
    key(&mut a, KeyCode::Esc, M::NONE);
    assert_eq!(a.docs[0].doc.sels().len(), 1);
}

#[test]
fn find_and_replace_keys() {
    let (_, mut a) = file("find", "foo bar foo");
    ctrl(&mut a, 'f');
    typ(&mut a, "foo");
    assert_eq!(sel(&a), (0, 3));
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(sel(&a), (8, 11));
    key(&mut a, KeyCode::Esc, M::NONE);
    assert!(matches!(a.overlay, Overlay::None));
    key(&mut a, KeyCode::F(3), M::NONE);
    assert_eq!(sel(&a), (0, 3));
    ctrl(&mut a, 'r');
    key(&mut a, KeyCode::Tab, M::NONE);
    typ(&mut a, "baz");
    key(&mut a, KeyCode::Char('a'), M::ALT);
    assert_eq!(text(&a), "baz bar baz");
}

#[test]
fn goto_line_dialog() {
    let (_, mut a) = file("goto", "a\nbb\nccc");
    ctrl(&mut a, 'g');
    typ(&mut a, "3:2");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(sel(&a), (6, 6));
}

#[test]
fn extend_and_shrink_selection() {
    let (_, mut a) = file("ctrlw", "x = (a + bc);");
    a.docs[0].doc.set_sels(Selections::caret(10));
    ctrl(&mut a, 'w');
    ctrl(&mut a, 'w');
    assert_eq!(sel(&a), (5, 11));
    key(&mut a, KeyCode::Char('W'), M::CONTROL | M::SHIFT);
    assert_eq!(sel(&a), (9, 11));
}

#[test]
fn local_history_revert() {
    let (_, mut a) = file("history", "one");
    ch(&mut a, 'X');
    ctrl(&mut a, 's');
    ctrl(&mut a, 'a');
    ch(&mut a, 'Z');
    ctrl(&mut a, 's');
    key(&mut a, KeyCode::Char('h'), M::ALT | M::SHIFT);
    assert!(matches!(a.overlay, Overlay::History(_)));
    key(&mut a, KeyCode::Down, M::NONE);
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(text(&a), "Xone");
}

#[test]
fn recovery_dialog_keys() {
    let d = tmp("reckeys");
    fs::write(d.join("a.c"), "orig").unwrap();
    {
        let mut a = app_in(&d, &["a.c"]);
        insert(&mut a, "new ");
    }
    let mut b = app_in(&d, &[]);
    key(&mut b, KeyCode::Enter, M::NONE);
    assert_eq!(text(&b), "new orig");
}

#[test]
fn read_only_file_refuses_edits() {
    let (_, mut a) = file("ro", "a\0b");
    ch(&mut a, 'x');
    assert_eq!(text(&a), "a\0b");
    assert!(a.status().unwrap().contains("Schreibgeschützt"));
}

#[test]
fn render_tabs_text_and_status() {
    let (_, mut a) = file("render", "int x;");
    let mut term = Terminal::new(TestBackend::new(40, 6)).unwrap();
    term.draw(|f| a.render(f)).unwrap();
    let lines = myde_tui::buffer_lines(term.backend().buffer());
    assert!(lines[0].starts_with(" a.c "));
    assert!(lines[1].starts_with(" 1 int x;"));
    assert!(lines[5].contains("1:1  LF  UTF-8"));
}

#[test]
fn mouse_click_sets_caret() {
    let (_, mut a) = file("mouse", "abcdef");
    let mut term = Terminal::new(TestBackend::new(40, 6)).unwrap();
    term.draw(|f| a.render(f)).unwrap();
    a.handle_event(Event::Mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: 5,
        row: 1,
        modifiers: M::NONE,
    }));
    assert_eq!(sel(&a), (2, 2));
}

#[test]
fn every_action_is_safe() {
    for id in IMPLEMENTED.iter().filter(|id| **id != "Exit") {
        let (_, mut a) = file("all", "int main() {\n    foo(1, \"x\");\n}\n");
        a.docs[0].doc.set_sels(Selections::caret(20));
        dispatch(&mut a, id);
        a.after_event();
        let mut term = Terminal::new(TestBackend::new(60, 10)).unwrap();
        term.draw(|f| a.render(f)).unwrap();

        let d = tmp("none");
        let mut empty = app_in(&d, &[]);
        dispatch(&mut empty, id);
        term.draw(|f| empty.render(f)).unwrap();
    }
}
