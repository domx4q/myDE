use myde::app::{App, Options};
use myde::overlay::Overlay;
use myde_core::journal::{Journal, journals_for};
use myde_core::{Selections, edit};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use myde_lsp::serde_json::{Value, json};

/// Disables language features unless the test configured a server.
fn no_lsp(d: &Path) {
    let cfg = d.join("config/config.toml");
    if !cfg.exists() {
        fs::create_dir_all(d.join("config")).unwrap();
        fs::write(cfg, "[lsp]\ncommand = []\n").unwrap();
    }
}

/// Uses `examples/fake_lsp` with `script`; returns the record file path.
fn fake_lsp(d: &Path, script: &Value) -> PathBuf {
    // Beside the built myde, not beside the test: with `build.build-dir` the tests run elsewhere.
    let bin = std::path::Path::new(env!("CARGO_BIN_EXE_myde")).with_file_name("examples/fake_lsp");
    let record = d.join("record.txt");
    let mut script = script.clone();
    script["record"] = json!(record.display().to_string());
    fs::write(d.join("script.json"), script.to_string()).unwrap();
    fs::create_dir_all(d.join("config")).unwrap();
    fs::write(
        d.join("config/config.toml"),
        format!(
            "[lsp]\ncommand = [{:?}, {:?}]\n",
            bin.display().to_string(),
            d.join("script.json").display().to_string()
        ),
    )
    .unwrap();
    record
}

fn recorded(record: &Path) -> String {
    fs::read_to_string(record).unwrap_or_default()
}

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-app-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(&d).unwrap();
    d
}

fn app_in(dir: &Path, files: &[&str]) -> App {
    no_lsp(dir);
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
    let jdir = d.join("state/journal");
    assert_eq!(journals_for(&jdir, &d.join("a.c")).len(), 1);
    later(&mut a);
    assert!(journals_for(&jdir, &d.join("a.c")).is_empty());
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
    no_lsp(&d);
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
    assert_eq!(journals_for(&d.join("state/journal"), &proj.join("a.c")).len(), 1);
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

#[test]
fn invalid_templates_file_is_reported() {
    let d = tmp("tpl-invalid");
    fs::create_dir_all(d.join("config")).unwrap();
    fs::write(d.join("config/templates.toml"), "[[template]]\nabbr = \"x\"\ntext = \"$oops\"\n").unwrap();
    let a = app_in(&d, &[]);
    assert!(a.status().unwrap().contains("templates.toml"));
    assert!(a.templates.get("main").is_some());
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

/// A binary file as read-only lossy text (`hex_view_binary = false`; else it opens as hex dump).
fn lossy(name: &str, content: &str) -> (PathBuf, App) {
    let d = tmp(name);
    fs::create_dir_all(d.join("config")).unwrap();
    fs::write(d.join("config/config.toml"), "[lsp]\ncommand = []\n[editor]\nhex_view_binary = false\n").unwrap();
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
fn replace_all_in_a_read_only_file_reports_no_success() {
    let (_, mut a) = lossy("rall-ro", "aa\0");
    ctrl(&mut a, 'r');
    typ(&mut a, "a");
    key(&mut a, KeyCode::Tab, M::NONE);
    typ(&mut a, "b");
    key(&mut a, KeyCode::Char('a'), M::ALT);
    assert_eq!(text(&a), "aa\0");
    assert!(a.status().unwrap_or("").contains("Schreibgeschützt"), "{:?}", a.status());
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
fn latin1_file_keeps_its_encoding_until_a_char_does_not_fit() {
    let d = tmp("latin1");
    fs::write(d.join("a.c"), b"// Gr\xfc\xdfe\n").unwrap();
    let mut a = app_in(&d, &["a.c"]);
    ch(&mut a, 'X');
    ctrl(&mut a, 's');
    assert_eq!(fs::read(d.join("a.c")).unwrap(), b"X// Gr\xfc\xdfe\n");
    let mut term = Terminal::new(TestBackend::new(80, 6)).unwrap();
    term.draw(|f| a.render(f)).unwrap();
    assert!(format!("{:?}", term.backend().buffer()).contains("ISO-8859-1"));
    ch(&mut a, '€');
    ctrl(&mut a, 's');
    assert_eq!(fs::read_to_string(d.join("a.c")).unwrap(), "X€// Grüße\n", "saved as UTF-8 instead");
    assert!(a.status().unwrap().contains("UTF-8"));
}

#[test]
fn the_same_file_by_another_spelling_opens_one_tab() {
    let d = tmp("spelling");
    fs::create_dir_all(d.join("build")).unwrap();
    fs::write(d.join("a.c"), "x").unwrap();
    let mut a = app_in(&d, &["build/../a.c"]);
    a.open(&d.join("./a.c"));
    a.open(&d.join("a.c"));
    assert_eq!(a.docs.len(), 1);
    assert_eq!(a.docs[0].doc.path, d.join("a.c"));
}

#[test]
fn mixed_line_endings_are_announced() {
    let (_, a) = file("mixed", "a\r\nb\nc\n");
    assert!(a.status().unwrap().contains("gemischte Zeilenenden"), "{:?}", a.status());
}

#[test]
fn paste_with_cr_line_breaks_becomes_lines() {
    // GNOME Terminal and xterm send pasted line breaks as CR.
    let (_, mut a) = file("paste-cr", "");
    a.handle_event(Event::Paste("int a;\rint b;\r\nint c;\r".to_string()));
    assert_eq!(text(&a), "int a;\nint b;\nint c;\n");
}

#[test]
fn local_history_restore_keeps_crlf_single() {
    let (d, mut a) = file("history-crlf", "one\r\ntwo\r\n");
    ch(&mut a, 'X');
    ctrl(&mut a, 's');
    ch(&mut a, 'Y');
    ctrl(&mut a, 's');
    key(&mut a, KeyCode::Char('h'), M::ALT | M::SHIFT);
    key(&mut a, KeyCode::Down, M::NONE);
    key(&mut a, KeyCode::Enter, M::NONE);
    ctrl(&mut a, 's');
    assert_eq!(fs::read_to_string(d.join("a.c")).unwrap(), "Xone\r\ntwo\r\n");
}

#[test]
fn unreadable_history_entry_is_not_restored_as_empty() {
    let (d, mut a) = file("history-bad", "one");
    ch(&mut a, 'X');
    ctrl(&mut a, 's');
    for e in fs::read_dir(d.join("state").join("history")).unwrap().flatten() {
        for f in fs::read_dir(e.path()).unwrap().flatten() {
            for z in fs::read_dir(f.path()).into_iter().flatten().flatten() {
                fs::write(z.path(), [0x28, 0xb5]).unwrap();
            }
        }
    }
    key(&mut a, KeyCode::Char('h'), M::ALT | M::SHIFT);
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(text(&a), "Xone");
}

#[test]
fn second_close_closes_tab_whose_save_keeps_failing() {
    let d = tmp("close-fail");
    let proj = d.join("proj");
    fs::create_dir_all(&proj).unwrap();
    fs::write(proj.join("a.c"), "a").unwrap();
    fs::write(proj.join("b.c"), "b").unwrap();
    let mut a = app_in(&d, &["proj/a.c", "proj/b.c"]);
    a.activate(0);
    ch(&mut a, 'X');
    a.after_event();
    // Folder and file become read-only (e.g. a USB stick remounted read-only): saving fails.
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    fs::set_permissions(proj.join("a.c"), fs::Permissions::from_mode(0o444)).unwrap();
    fs::set_permissions(&proj, fs::Permissions::from_mode(0o555)).unwrap();
    key(&mut a, KeyCode::F(4), M::CONTROL);
    assert_eq!(a.docs.len(), 2, "first Ctrl+F4 keeps the tab and reports the error");
    assert!(a.status().unwrap().contains("trotzdem schließen"));
    key(&mut a, KeyCode::F(4), M::CONTROL);
    assert_eq!(a.docs.len(), 1, "second Ctrl+F4 closes it");
    drop(a);
    let b = app_in(&d, &[]);
    fs::set_permissions(&proj, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(matches!(b.overlay, Overlay::Recovery(_)), "edits stay in the journal");
}

#[test]
fn deleted_file_conflict_never_empties_the_buffer() {
    let (d, mut a) = file("deleted", "keep me");
    ch(&mut a, 'X');
    fs::remove_file(d.join("a.c")).unwrap();
    ctrl(&mut a, 's');
    assert!(matches!(a.overlay, Overlay::ExternalChange(0)));
    key(&mut a, KeyCode::Char('r'), M::NONE);
    assert_eq!(text(&a), "Xkeep me", "reloading a deleted file must not empty the buffer");
    ctrl(&mut a, 's');
    key(&mut a, KeyCode::Char('k'), M::NONE);
    assert_eq!(fs::read_to_string(d.join("a.c")).unwrap(), "Xkeep me", "K writes the file again");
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
    let (_, mut a) = lossy("ro", "a\0b");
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

// ---- review findings ----

fn crash_with(d: &Path, file: &str, typed: &str) {
    let mut a = app_in(d, &[file]);
    insert(&mut a, typed);
}

#[test]
fn postponed_recovery_survives_editing_and_paste() {
    let d = tmp("postpone");
    fs::write(d.join("a.c"), "orig").unwrap();
    crash_with(&d, "a.c", "QQ");
    let mut b = app_in(&d, &["a.c"]);
    assert!(matches!(b.overlay, Overlay::Recovery(_)));
    b.handle_event(Event::Paste("zz".into()));
    b.after_event();
    assert_eq!(text(&b), "orig", "paste must not reach the buffer behind a modal dialog");
    key(&mut b, KeyCode::Esc, M::NONE);
    ch(&mut b, 'z');
    drop(b);
    let c = app_in(&d, &[]);
    let Overlay::Recovery(st) = &c.overlay else { panic!("recovery expected") };
    assert!(st.items.iter().any(|r| r.text == "QQorig"), "postponed edits must still be recoverable");
}

#[test]
fn failed_journal_makes_quit_warning_honest() {
    let d = tmp("nojournal");
    let proj = d.join("proj");
    fs::create_dir_all(&proj).unwrap();
    fs::write(proj.join("a.c"), "a").unwrap();
    fs::create_dir_all(d.join("state")).unwrap();
    fs::write(d.join("state/journal"), "not a directory").unwrap();
    no_lsp(&d);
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
    fs::set_permissions(&proj, fs::Permissions::from_mode(0o755)).unwrap();
    let Overlay::Message(m) = &a.overlay else { panic!("message expected") };
    assert!(m.contains("NUR im Speicher"), "got: {m}");
}

#[test]
fn failed_restore_keeps_journal() {
    let d = tmp("restorefail");
    fs::write(d.join("a.c"), "orig").unwrap();
    crash_with(&d, "a.c", "QQ");
    fs::write(d.join("a.c"), "x\0binary").unwrap();
    let mut b = app_in(&d, &[]);
    b.resolve_recovery(true);
    assert_eq!(journals_for(&d.join("state/journal"), &d.join("a.c")).len(), 1);
}

#[test]
fn live_journal_of_other_instance_is_not_recovery() {
    let d = tmp("twoinst");
    fs::write(d.join("a.c"), "orig").unwrap();
    let mut a = app_in(&d, &["a.c"]);
    insert(&mut a, "A");
    let b = app_in(&d, &["a.c"]);
    assert!(matches!(b.overlay, Overlay::None));
    assert_eq!(journals_for(&d.join("state/journal"), &d.join("a.c")).len(), 1);
}

#[test]
fn find_bar_owns_paste_and_blocks_editing_keys() {
    let (_, mut a) = file("findpaste", "foo bar");
    ctrl(&mut a, 'f');
    a.handle_event(Event::Paste("bar".into()));
    a.after_event();
    let Overlay::Find(fs) = &a.overlay else { panic!() };
    assert_eq!(fs.query.text, "bar");
    a.clipboard.set("PASTED".into(), false);
    ctrl(&mut a, 'v');
    ctrl(&mut a, 'z');
    ctrl(&mut a, 'd');
    assert_eq!(text(&a), "foo bar");
    let Overlay::Find(fs) = &a.overlay else { panic!() };
    assert_eq!(fs.query.text, "barPASTED");
}

#[test]
fn esc_in_conflict_defers_without_overwriting() {
    let d = tmp("conflict-esc");
    fs::write(d.join("a.c"), "a").unwrap();
    let mut a = app_in(&d, &["a.c"]);
    insert(&mut a, "x");
    fs::write(d.join("a.c"), "external work").unwrap();
    later(&mut a);
    assert!(matches!(a.overlay, Overlay::ExternalChange(0)));
    key(&mut a, KeyCode::Esc, M::NONE);
    later(&mut a);
    later(&mut a);
    assert_eq!(fs::read_to_string(d.join("a.c")).unwrap(), "external work");
    assert!(a.docs[0].doc.is_dirty());
    key(&mut a, KeyCode::Char('s'), M::CONTROL);
    assert!(matches!(a.overlay, Overlay::ExternalChange(0)), "explicit save asks again");
    key(&mut a, KeyCode::Char('k'), M::NONE);
    assert_eq!(fs::read_to_string(d.join("a.c")).unwrap(), "xa");
    key(&mut a, KeyCode::Char('h'), M::ALT | M::SHIFT);
    let Overlay::History(h) = &a.overlay else { panic!("history expected") };
    assert!(h.entries.len() >= 2, "overwritten external version is kept in Local History");
}

#[test]
fn quit_saves_again_after_earlier_failure() {
    let d = tmp("quit-retry");
    let proj = d.join("proj");
    fs::create_dir_all(&proj).unwrap();
    fs::write(proj.join("a.c"), "a").unwrap();
    no_lsp(&d);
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
    ch(&mut a, 'y');
    fs::set_permissions(&proj, fs::Permissions::from_mode(0o755)).unwrap();
    fs::set_permissions(proj.join("a.c"), fs::Permissions::from_mode(0o644)).unwrap();
    a.request_quit();
    assert!(a.should_exit());
    assert_eq!(fs::read_to_string(proj.join("a.c")).unwrap(), text(&a));
}

#[test]
fn close_tab_twice_quits_without_terminal_shortcuts() {
    let (d, mut a) = file("closequit", "x");
    ch(&mut a, 'y');
    key(&mut a, KeyCode::F(4), M::CONTROL);
    assert!(a.docs.is_empty());
    assert!(!a.should_exit());
    key(&mut a, KeyCode::F(4), M::CONTROL);
    assert!(a.should_exit());
    assert_eq!(fs::read_to_string(d.join("a.c")).unwrap(), "yx");
}

/// Processes language server messages until `cond` holds (max. 5 s).
fn pump(a: &mut App, cond: impl Fn(&App) -> bool) -> bool {
    for _ in 0..500 {
        a.poll_lsp();
        a.after_event();
        if cond(a) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}

#[test]
fn lsp_open_and_change_are_synced() {
    let d = tmp("lsp-sync");
    fs::write(d.join("a.c"), "int x;").unwrap();
    let rec = fake_lsp(&d, &json!({}));
    let mut a = App::new(Options {
        files: vec![d.join("a.c")],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    assert!(pump(&mut a, |a| a.lsp.is_ready()));
    assert!(pump(&mut a, |_| recorded(&rec).contains("textDocument/didOpen\tint x;")));
    ch(&mut a, 'y');
    assert!(pump(&mut a, |_| recorded(&rec).contains("textDocument/didChange\tyint x;")));
    assert_eq!(a.lsp.label_for(&a.docs[0]).as_deref(), Some("fake_lsp"), "the server program by name");
}

/// rust-analyzer runs `cargo check` (the compiler's errors) only on `didSave`: every save tells
/// the server, after the saved text itself.
#[test]
fn saving_tells_the_server_after_the_saved_text() {
    let d = tmp("lsp-save");
    fs::write(d.join("a.c"), "int x;").unwrap();
    let rec = fake_lsp(&d, &json!({}));
    let mut a = App::new(Options {
        files: vec![d.join("a.c")],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    assert!(pump(&mut a, |a| a.lsp.is_ready()));
    ch(&mut a, 'y');
    ctrl(&mut a, 's');
    assert!(pump(&mut a, |_| recorded(&rec).contains("textDocument/didSave")), "{}", recorded(&rec));
    let r = recorded(&rec);
    let change = r.find("textDocument/didChange\tyint x;").expect("saved text sent");
    assert!(change < r.find("textDocument/didSave").unwrap(), "{r}");
    // Nothing changed: no second save, no second notice.
    ctrl(&mut a, 's');
    pump(&mut a, |_| false);
    assert_eq!(recorded(&rec).matches("textDocument/didSave").count(), 1);
}

#[test]
fn crashed_server_restarts() {
    let d = tmp("lsp-crash");
    fs::write(d.join("a.c"), "int x;").unwrap();
    let rec = fake_lsp(&d, &json!({"exit_on": "textDocument/didChange"}));
    let mut a = App::new(Options {
        files: vec![d.join("a.c")],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    assert!(pump(&mut a, |a| a.lsp.is_ready()));
    ch(&mut a, 'y');
    assert!(pump(&mut a, |a| !a.lsp.is_ready()));
    assert_eq!(text(&a), "yint x;", "editing continues while the server is down");
    a.tick(Instant::now() + Duration::from_secs(31));
    assert!(pump(&mut a, |a| a.lsp.is_ready()));
    assert!(pump(&mut a, |_| recorded(&rec).matches("textDocument/didOpen").count() == 2));
}

fn lsp_label(a: &App) -> String {
    a.lsp.label_for(&a.docs[0]).unwrap_or_default()
}

#[test]
fn server_crashing_at_every_start_is_given_up() {
    let d = tmp("lsp-crashloop");
    fs::write(d.join("a.c"), "int x;").unwrap();
    let rec = fake_lsp(&d, &json!({"exit_on": "textDocument/didOpen"}));
    let mut a = App::new(Options {
        files: vec![d.join("a.c")],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    for n in 1..=5 {
        let down = pump(&mut a, |a| lsp_label(a).ends_with("neu…") || lsp_label(a).contains("abgestürzt"));
        assert!(down, "crash {n}: {}", lsp_label(&a));
        if n < 5 {
            assert!(lsp_label(&a).ends_with("neu…"), "crash {n}: {}", lsp_label(&a));
            a.tick(Instant::now() + Duration::from_secs(31));
        }
    }
    assert_eq!(lsp_label(&a), "fake_lsp abgestürzt (Sprachserver neu starten)");
    a.tick(Instant::now() + Duration::from_secs(120));
    a.after_event();
    assert_eq!(lsp_label(&a), "fake_lsp abgestürzt (Sprachserver neu starten)", "no further start");
    assert_eq!(recorded(&rec).matches("textDocument/didOpen").count(), 5);
}

#[test]
fn server_that_ran_a_while_is_restarted_again() {
    let d = tmp("lsp-stable");
    fs::write(d.join("a.c"), "int x;").unwrap();
    fake_lsp(&d, &json!({"exit_on": "textDocument/didChange"}));
    let mut a = App::new(Options {
        files: vec![d.join("a.c")],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    for n in 1..=7 {
        assert!(pump(&mut a, |a| a.lsp.is_ready()), "start {n}: {}", lsp_label(&a));
        // A minute of service: the crashes before do not count against it.
        a.tick(Instant::now() + Duration::from_secs(61));
        ch(&mut a, 'y');
        assert!(pump(&mut a, |a| !a.lsp.is_ready()));
        assert!(lsp_label(&a).ends_with("neu…"), "crash {n}: {}", lsp_label(&a));
        a.tick(Instant::now() + Duration::from_secs(31));
    }
}

#[test]
fn missing_server_reported() {
    let d = tmp("lsp-missing");
    fs::write(d.join("a.c"), "int x;").unwrap();
    fs::create_dir_all(d.join("config")).unwrap();
    fs::write(d.join("config/config.toml"), "[lsp]\ncommand = [\"myde-no-such-server\"]\n").unwrap();
    let a = App::new(Options {
        files: vec![d.join("a.c")],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    assert!(a.lsp.label_for(&a.docs[0]).unwrap().contains("fehlt"));
}

#[test]
fn plain_text_files_start_no_server() {
    let d = tmp("lsp-plain");
    fs::write(d.join("notes.md"), "x").unwrap();
    let rec = fake_lsp(&d, &json!({}));
    let mut a = App::new(Options {
        files: vec![d.join("notes.md")],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    pump(&mut a, |_| false);
    assert_eq!(recorded(&rec), "");
    assert_eq!(a.lsp.label_for(&a.docs[0]), None);
}

fn diag_script() -> Value {
    json!({"diagnostics": [{"range": {"start": {"line": 0, "character": 4}, "end": {"line": 0, "character": 5}},
                            "severity": 1, "message": "use of undeclared identifier 'x'"}]})
}

#[test]
fn diagnostics_shown_mapped_and_navigable() {
    let d = tmp("diag");
    fs::write(d.join("a.c"), "int x;\nint y;").unwrap();
    fake_lsp(&d, &diag_script());
    let mut a = App::new(Options {
        files: vec![d.join("a.c")],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    assert!(pump(&mut a, |a| !a.docs[0].diags.is_empty()));
    assert_eq!((a.docs[0].diags[0].from, a.docs[0].diags[0].to), (4, 5));
    a.docs[0].doc.set_sels(Selections::caret(10));
    key(&mut a, KeyCode::F(2), M::NONE);
    assert_eq!(sel(&a), (4, 4));
    assert!(a.status().unwrap().contains("undeclared"));
    a.handle_event(Event::Key(KeyEvent::new(KeyCode::Home, M::NONE)));
    a.handle_event(Event::Key(KeyEvent::new(KeyCode::Char('z'), M::NONE)));
    a.after_event();
    assert_eq!((a.docs[0].diags[0].from, a.docs[0].diags[0].to), (5, 6), "shifted with the edit");
}

#[test]
fn diagnostic_after_umlaut_is_placed_correctly() {
    let d = tmp("diag-umlaut");
    fs::write(d.join("a.c"), "/*ä*/x;").unwrap();
    fake_lsp(
        &d,
        &json!({"diagnostics": [{"range": {"start": {"line": 0, "character": 5}, "end": {"line": 0, "character": 6}}, "severity": 1, "message": "m"}]}),
    );
    let mut a = App::new(Options {
        files: vec![d.join("a.c")],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    assert!(pump(&mut a, |a| !a.docs[0].diags.is_empty()));
    let dg = &a.docs[0].diags[0];
    assert_eq!(a.docs[0].doc.rope().slice(dg.from..dg.to).to_string(), "x");
}

#[test]
fn diagnostic_message_in_status_bar() {
    let d = tmp("diag-status");
    fs::write(d.join("a.c"), "int x;").unwrap();
    fake_lsp(&d, &diag_script());
    let mut a = App::new(Options {
        files: vec![d.join("a.c")],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    assert!(pump(&mut a, |a| !a.docs[0].diags.is_empty()));
    a.docs[0].doc.set_sels(Selections::caret(4));
    let mut term = Terminal::new(TestBackend::new(70, 4)).unwrap();
    term.draw(|f| a.render(f)).unwrap();
    assert!(myde_tui::buffer_lines(term.backend().buffer())[3].contains("use of undeclared identifier"));
}

fn completion_script() -> Value {
    json!({
        "textDocument/completion": {"isIncomplete": false, "items": [
            {"label": "printf(const char *restrict format, ...)", "filterText": "printf", "insertText": "printf($0)",
             "insertTextFormat": 2, "kind": 3, "detail": "int", "sortText": "1"},
            {"label": "print_point", "filterText": "print_point", "insertText": "print_point", "kind": 3, "detail": "void", "sortText": "2"},
            {"label": "x", "filterText": "x", "insertText": "x", "kind": 5, "detail": "int", "sortText": "3"}]}
    })
}

/// App on `d/a.c` (already written) with the fake server; caret at the end.
fn lsp_app_at(d: &Path, script: Value) -> (PathBuf, App) {
    let rec = fake_lsp(d, &script);
    let mut a = App::new(Options {
        files: vec![d.join("a.c")],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    assert!(pump(&mut a, |a| a.lsp.is_ready()));
    let end = a.docs[0].doc.rope().len_chars();
    a.docs[0].doc.set_sels(Selections::caret(end));
    (rec, a)
}

fn lsp_app(name: &str, content: &str, script: Value) -> (PathBuf, PathBuf, App) {
    let d = tmp(name);
    fs::write(d.join("a.c"), content).unwrap();
    let (rec, a) = lsp_app_at(&d, script);
    (d, rec, a)
}

fn shown(a: &App) -> Vec<String> {
    a.completion.as_ref().map_or_else(Vec::new, |c| c.shown.iter().map(|&i| c.items[i].label.clone()).collect())
}

#[test]
fn typing_opens_filtered_popup_and_enter_accepts() {
    let (_, _, mut a) = lsp_app("compl", "", completion_script());
    typ(&mut a, "pr");
    assert!(pump(&mut a, |a| a.completion.as_ref().is_some_and(|c| c.waiting.is_none())));
    assert_eq!(shown(&a), vec!["printf(const char *restrict format, ...)", "print_point", "prog"]);
    key(&mut a, KeyCode::Down, M::NONE);
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(text(&a), "print_point");
    assert!(a.completion.is_none());
}

#[test]
fn function_snippet_inserts_call_with_caret_inside() {
    let (_, _, mut a) = lsp_app("compl-fn", "", completion_script());
    typ(&mut a, "prin");
    assert!(pump(&mut a, |a| !shown(a).is_empty()));
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(text(&a), "printf()");
    assert_eq!(sel(&a), (7, 7));
}

/// clangd's `while` keyword snippet: no indentation of its own, the word at `line` from `col`.
fn while_snippet(line: u32, col: u32) -> Value {
    json!({"textDocument/completion": {"isIncomplete": false, "items": [
        {"label": " while (expression) {statements}", "filterText": "while", "kind": 15, "insertTextFormat": 2,
         "sortText": "1", "textEdit": {"newText": "while (${1:expression}) {\n${0:statements}\n}",
         "range": {"start": {"line": line, "character": col}, "end": {"line": line, "character": col + 3}}}}]}})
}

#[test]
fn keyword_snippet_takes_the_indentation_of_its_line() {
    for (indent, step) in [("        ", "    "), ("\t\t", "\t")] {
        let content = format!("int f(void) {{\n    if (x) {{\n{indent}\n    }}\n}}\n");
        let (_, _, mut a) = lsp_app("compl-while", &content, while_snippet(2, indent.len() as u32));
        let p = a.docs[0].doc.rope().line_to_char(2) + indent.len();
        a.docs[0].doc.set_sels(Selections::caret(p));
        typ(&mut a, "whi");
        assert!(pump(&mut a, |a| shown(a).first().is_some_and(|s| s.contains("while"))), "{:?}", shown(&a));
        key(&mut a, KeyCode::Enter, M::NONE);
        let want = format!("{indent}while () {{\n{indent}{step}\n{indent}}}");
        assert!(text(&a).contains(&format!("    if (x) {{\n{want}\n    }}")), "{:?}", text(&a));
        assert_eq!(sel(&a).0, p + "while (".len(), "the caret between the parentheses");
    }
}

#[test]
fn tab_replaces_rest_of_identifier() {
    let (_, _, mut a) = lsp_app("compl-tab", "fooo", completion_script());
    a.docs[0].doc.set_sels(Selections::caret(0));
    typ(&mut a, "x");
    assert!(pump(&mut a, |a| shown(a) == vec!["x"]));
    key(&mut a, KeyCode::Tab, M::NONE);
    assert_eq!(text(&a), "x");
}

#[test]
fn enter_accepts_only_when_popup_open() {
    let (_, _, mut a) = lsp_app("compl-enter", "", completion_script());
    typ(&mut a, "zz");
    assert!(pump(&mut a, |a| a.completion.is_none()), "no match closes the popup");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(text(&a), "zz\n", "no matching items: Enter inserts a newline");
}

/// One completion item whose edit starts at `start` (line, character).
fn ranged_completion(start: (u32, u32)) -> Value {
    json!({"textDocument/completion": {"isIncomplete": false, "items": [
        {"label": "print_point", "filterText": "print_point", "kind": 3,
         "textEdit": {"newText": "print_point", "range": {"start": {"line": start.0, "character": start.1},
                                                         "end": {"line": 9, "character": 0}}}}]}})
}

#[test]
fn completion_range_reaching_into_other_lines_never_deletes_them() {
    let (_, _, mut a) = lsp_app("compl-far", "int keep = 1;\n", ranged_completion((0, 0)));
    typ(&mut a, "pr");
    assert!(pump(&mut a, |a| shown(a).first().is_some_and(|s| s == "print_point")), "{:?}", shown(&a));
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(text(&a), "int keep = 1;\nprint_point");
}

#[test]
fn completion_range_wider_than_linked_fields_does_not_crash() {
    let (_, _, mut a) = lsp_app("compl-far-linked", "", ranged_completion((0, 0)));
    typ(&mut a, "fori");
    key(&mut a, KeyCode::Tab, M::NONE);
    typ(&mut a, "pr");
    assert!(pump(&mut a, |a| shown(a).first().is_some_and(|s| s == "print_point")), "{:?}", shown(&a));
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(text(&a), "for (int print_point = 0; print_point < n; print_point++) {\n    \n}");
}

#[test]
fn typing_space_and_esc_close_popup() {
    let (_, _, mut a) = lsp_app("compl-close", "", completion_script());
    typ(&mut a, "pr");
    assert!(pump(&mut a, |a| !shown(a).is_empty()));
    ch(&mut a, ' ');
    assert!(a.completion.is_none());
    typ(&mut a, "pr");
    assert!(pump(&mut a, |a| !shown(a).is_empty()));
    key(&mut a, KeyCode::Esc, M::NONE);
    assert!(a.completion.is_none());
    assert_eq!(text(&a), "pr pr");
}

#[test]
fn member_access_triggers_completion_but_comments_do_not() {
    let (_, rec, mut a) = lsp_app("compl-trigger", "", completion_script());
    typ(&mut a, "// pr");
    pump(&mut a, |_| false);
    assert!(!recorded(&rec).contains("textDocument/completion"));
    key(&mut a, KeyCode::Enter, M::NONE);
    typ(&mut a, "p.");
    assert!(pump(&mut a, |_| recorded(&rec).contains("textDocument/completion")));
}

#[test]
fn late_completion_uses_current_prefix() {
    let (_, _, mut a) = lsp_app("compl-late", "", completion_script());
    a.handle_event(Event::Key(KeyEvent::new(KeyCode::Char('p'), M::NONE)));
    a.handle_event(Event::Key(KeyEvent::new(KeyCode::Char('r'), M::NONE)));
    a.handle_event(Event::Key(KeyEvent::new(KeyCode::Char('i'), M::NONE)));
    a.handle_event(Event::Key(KeyEvent::new(KeyCode::Char('n'), M::NONE)));
    a.handle_event(Event::Key(KeyEvent::new(KeyCode::Char('t'), M::NONE)));
    a.handle_event(Event::Key(KeyEvent::new(KeyCode::Char('_'), M::NONE)));
    assert!(pump(&mut a, |a| a.completion.as_ref().is_some_and(|c| c.waiting.is_none())));
    assert_eq!(shown(&a), vec!["print_point"]);
}

#[test]
fn ctrl_space_without_server_says_so() {
    let (_, mut a) = file("compl-off", "x");
    a.docs[0].doc.set_sels(Selections::caret(1));
    key(&mut a, KeyCode::Char(' '), M::CONTROL);
    assert!(a.status().unwrap().contains("clangd"));
}

fn sig_script() -> Value {
    json!({"textDocument/signatureHelp": {"activeParameter": 0, "signatures": [
        {"label": "add(int a, int b) -> int", "parameters": [{"label": [4, 9]}, {"label": [11, 16]}]}]}})
}

#[test]
fn parameter_info_opens_on_paren_and_closes_on_close_paren() {
    let (_, _, mut a) = lsp_app("sig", "", sig_script());
    typ(&mut a, "add(");
    assert!(pump(&mut a, |a| a.signature.as_ref().is_some_and(|s| s.sig.is_some())));
    assert_eq!(a.signature.as_ref().unwrap().sig.as_ref().unwrap().label, "add(int a, int b) -> int");
    ch(&mut a, ')');
    assert!(a.signature.is_none());
}

#[test]
fn ctrl_p_shows_parameter_info() {
    let (_, _, mut a) = lsp_app("sig-ctrlp", "add(1, 2)", sig_script());
    a.docs[0].doc.set_sels(Selections::caret(5));
    key(&mut a, KeyCode::Char('p'), M::CONTROL);
    assert!(pump(&mut a, |a| a.signature.as_ref().is_some_and(|s| s.sig.is_some())));
    key(&mut a, KeyCode::Esc, M::NONE);
    assert!(a.signature.is_none());
}

#[test]
fn quick_doc_shows_hover_and_scrolls() {
    let hover = json!({"textDocument/hover": {"contents": {"kind": "plaintext", "value": "function add\n\n→ int\n\nParameters:\n- int a\n- int b"}}});
    let (_, _, mut a) = lsp_app("doc", "add(1, 2);", hover);
    a.docs[0].doc.set_sels(Selections::caret(1));
    key(&mut a, KeyCode::Char('q'), M::CONTROL);
    assert!(pump(&mut a, |a| matches!(a.overlay, Overlay::Doc(_))));
    let Overlay::Doc(d) = &a.overlay else { unreachable!() };
    assert_eq!(d.title, "add");
    assert_eq!(d.lines[0], "function add");
    key(&mut a, KeyCode::Down, M::NONE);
    let Overlay::Doc(d) = &a.overlay else { panic!("still open") };
    assert_eq!(d.scroll, 1);
    key(&mut a, KeyCode::Esc, M::NONE);
    assert!(matches!(a.overlay, Overlay::None));
}

#[test]
fn quick_doc_without_server_uses_man() {
    if std::process::Command::new("man").arg("-w").arg("3").arg("printf").output().map_or(true, |o| !o.status.success())
    {
        return;
    }
    let (_, mut a) = file("doc-man", "printf");
    a.docs[0].doc.set_sels(Selections::caret(2));
    key(&mut a, KeyCode::Char('q'), M::CONTROL);
    let Overlay::Doc(d) = &a.overlay else { panic!("man page expected") };
    assert!(d.lines.iter().any(|l| l.contains("man 3 printf")));
}

#[test]
fn goto_declaration_and_back_forward() {
    let d = tmp("goto");
    fs::write(d.join("a.c"), "int main(void) {\n    helper();\n}\n").unwrap();
    fs::write(d.join("b.c"), "\nvoid helper(void) {}\n").unwrap();
    let target = myde_lsp::protocol::path_to_uri(&d.join("b.c"));
    let script = json!({"textDocument/definition": [{"uri": target, "range": {"start": {"line": 1, "character": 5}, "end": {"line": 1, "character": 11}}}]});
    fake_lsp(&d, &script);
    let mut a = App::new(Options {
        files: vec![d.join("a.c")],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    assert!(pump(&mut a, |a| a.lsp.is_ready()));
    a.docs[0].doc.set_sels(Selections::caret(22));
    key(&mut a, KeyCode::Char('b'), M::CONTROL);
    assert!(pump(&mut a, |a| a.docs.len() == 2 && a.active == 1));
    assert_eq!(sel(&a), (6, 6));
    key(&mut a, KeyCode::Left, M::CONTROL | M::ALT);
    assert_eq!((a.active, sel(&a)), (0, (22, 22)));
    key(&mut a, KeyCode::Right, M::CONTROL | M::ALT);
    assert_eq!((a.active, sel(&a)), (1, (6, 6)));
}

#[test]
fn ctrl_click_goes_to_declaration() {
    let d = tmp("ctrlclick");
    fs::write(d.join("a.c"), "int x;\nint y = x;\n").unwrap();
    let uri = myde_lsp::protocol::path_to_uri(&d.join("a.c"));
    fake_lsp(
        &d,
        &json!({"textDocument/definition": {"uri": uri, "range": {"start": {"line": 0, "character": 4}, "end": {"line": 0, "character": 5}}}}),
    );
    let mut a = App::new(Options {
        files: vec![d.join("a.c")],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    assert!(pump(&mut a, |a| a.lsp.is_ready()));
    let mut term = Terminal::new(TestBackend::new(40, 6)).unwrap();
    term.draw(|f| a.render(f)).unwrap();
    a.handle_event(Event::Mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: 11,
        row: 2,
        modifiers: M::CONTROL,
    }));
    assert!(pump(&mut a, |a| sel(a) == (4, 4)));
}

/// A stand-in for clang-format that records its arguments and input and prints `xml`.
fn fake_format(d: &Path, xml: &str) -> String {
    let exe = d.join("clang-format");
    fs::write(d.join("fmt-out.xml"), xml).unwrap();
    let script = format!(
        "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{0}/fmt-args.txt'\ncat > '{0}/fmt-stdin.txt'\ncat '{0}/fmt-out.xml'\n",
        d.display()
    );
    fs::write(&exe, script).unwrap();
    fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).unwrap();
    format!("[format]\ncommand = [{:?}]\n", exe.display().to_string())
}

/// An app on `a.c` with a silent language server and `format_toml` appended to the config.
fn format_app(name: &str, content: &str, format_toml: &str) -> (PathBuf, App) {
    let d = tmp(name);
    fs::write(d.join("a.c"), content).unwrap();
    fake_lsp(&d, &json!({}));
    let mut cfg = fs::read_to_string(d.join("config/config.toml")).unwrap();
    cfg.push_str(format_toml);
    fs::write(d.join("config/config.toml"), cfg).unwrap();
    let a = App::new(Options {
        files: vec![d.join("a.c")],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    (d, a)
}

fn xml(repls: &[(usize, usize, &str)]) -> String {
    let body: String =
        repls.iter().map(|(o, l, t)| format!("<replacement offset='{o}' length='{l}'>{t}</replacement>\n")).collect();
    format!(
        "<?xml version='1.0'?>\n<replacements xml:space='preserve' incomplete_format='false'>\n{body}</replacements>\n"
    )
}

#[test]
fn reformat_runs_clang_format_with_the_configured_indent_as_one_undo_step() {
    let d = tmp("fmt-dir");
    let fmt = fake_format(&d, &xml(&[(3, 2, " "), (6, 1, " = ")]));
    let (d, mut a) = format_app("fmt", "int  x=1;", &format!("[editor]\nindent_size = 3\n{fmt}"));
    key(&mut a, KeyCode::Char('l'), M::CONTROL | M::ALT);
    assert_eq!(text(&a), "int x = 1;");
    let fd = fmt.split('"').nth(1).map(|p| Path::new(p).parent().unwrap().to_path_buf()).unwrap();
    let args = fs::read_to_string(fd.join("fmt-args.txt")).unwrap();
    assert!(args.lines().any(|l| l == format!("--assume-filename={}", d.join("a.c").display())), "{args}");
    assert!(args.lines().any(|l| l.starts_with("--style={BasedOnStyle: LLVM, IndentWidth: 3,")), "{args}");
    assert!(args.lines().any(|l| l == "--output-replacements-xml"), "{args}");
    assert_eq!(fs::read_to_string(fd.join("fmt-stdin.txt")).unwrap(), "int  x=1;");
    ctrl(&mut a, 'z');
    assert_eq!(text(&a), "int  x=1;");
}

#[test]
fn reformat_selection_passes_byte_offsets() {
    let d = tmp("fmt-sel-dir");
    let fmt = fake_format(&d, &xml(&[(12, 2, " ")]));
    let (_, mut a) = format_app("fmt-sel", "/* \u{e4} */ int  x=1;", &fmt);
    a.docs[0].doc.set_sels(Selections::single(myde_core::Selection::new(8, 17)));
    key(&mut a, KeyCode::Char('l'), M::CONTROL | M::ALT);
    assert_eq!(text(&a), "/* \u{e4} */ int x=1;");
    let args = fs::read_to_string(d.join("fmt-args.txt")).unwrap();
    assert!(args.lines().any(|l| l == "--offset=9") && args.lines().any(|l| l == "--length=9"), "{args}");
}

#[test]
fn missing_clang_format_says_how_to_install_it() {
    let (_, mut a) = format_app("fmt-missing", "int  x=1;", "[format]\ncommand = [\"/nonexistent/clang-format\"]\n");
    key(&mut a, KeyCode::Char('l'), M::CONTROL | M::ALT);
    assert_eq!(text(&a), "int  x=1;");
    assert!(a.status().unwrap().contains("apt install clang-format"), "{:?}", a.status());
}

#[test]
fn clang_format_errors_are_shown_and_change_nothing() {
    let d = tmp("fmt-err-dir");
    let exe = d.join("clang-format");
    fs::write(&exe, "#!/bin/sh\ncat >/dev/null\necho 'Invalid value for -style' >&2\nexit 1\n").unwrap();
    fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).unwrap();
    let (_, mut a) =
        format_app("fmt-err", "int  x=1;", &format!("[format]\ncommand = [{:?}]\n", exe.display().to_string()));
    key(&mut a, KeyCode::Char('l'), M::CONTROL | M::ALT);
    assert_eq!(text(&a), "int  x=1;");
    assert!(a.status().unwrap().contains("Invalid value for -style"), "{:?}", a.status());
}

#[test]
fn real_clang_format_indents_with_four_spaces() {
    if !std::process::Command::new("clang-format").arg("--version").output().is_ok_and(|o| o.status.success()) {
        eprintln!("clang-format missing, skipped");
        return;
    }
    let (_, mut a) = format_app("fmt-real", "int main(void){\nif(1){return 0;}\n}\n", "");
    key(&mut a, KeyCode::Char('l'), M::CONTROL | M::ALT);
    assert_eq!(text(&a), "int main(void) {\n    if (1) {\n        return 0;\n    }\n}\n");
}
fn clangd_available() -> bool {
    std::process::Command::new("clangd").arg("--version").output().is_ok_and(|o| o.status.success())
}

#[test]
fn real_clangd_completes_members_and_reports_errors() {
    if !clangd_available() {
        eprintln!("clangd fehlt – Test übersprungen");
        return;
    }
    let d = tmp("real-clangd");
    fs::write(
        d.join("main.c"),
        "struct point { int x; int y; };\nint main(void) {\n    struct point p;\n    \n    return undefined_var;\n}\n",
    )
    .unwrap();
    let mut a = App::new(Options {
        files: vec![d.join("main.c")],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    let ready = |a: &App| a.lsp.is_ready() && a.docs[0].diags.iter().any(|g| g.message.contains("undefined_var"));
    for _ in 0..30 {
        if pump(&mut a, ready) {
            break;
        }
    }
    assert!(ready(&a), "clangd liefert Diagnosen");
    let line3 = a.docs[0].doc.rope().line_to_char(3) + 4;
    a.docs[0].doc.set_sels(Selections::caret(line3));
    typ(&mut a, "p.");
    let mut ok = false;
    for _ in 0..30 {
        if pump(&mut a, |a| shown(a).contains(&"x".to_string())) {
            ok = true;
            break;
        }
    }
    assert!(ok, "Member-Completion: {:?}", shown(&a));
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(text(&a).contains("    p.x\n"));
}

// ---- M2a review findings ----

#[test]
fn click_and_paste_close_completion_so_enter_cannot_delete_text() {
    let (_, _, mut a) = lsp_app("compl-click", "\nint keep_me = 1;", completion_script());
    a.docs[0].doc.set_sels(Selections::caret(0));
    typ(&mut a, "pr");
    assert!(pump(&mut a, |a| !shown(a).is_empty()));
    let mut term = Terminal::new(TestBackend::new(40, 6)).unwrap();
    term.draw(|f| a.render(f)).unwrap();
    a.handle_event(Event::Mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: 20,
        row: 2,
        modifiers: M::NONE,
    }));
    assert!(a.completion.is_none());
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(text(&a).contains("int keep_me = 1;"), "got {:?}", text(&a));

    typ(&mut a, "pr");
    assert!(pump(&mut a, |a| !shown(a).is_empty()));
    a.handle_event(Event::Paste("intf(\"x\");\nint important = 42;".into()));
    a.after_event();
    assert!(a.completion.is_none());
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(text(&a).contains("int important = 42;"));
}

#[test]
fn drag_in_an_editor_without_rows_does_not_panic() {
    let (_, mut a) = file("drag-tiny", "one\ntwo\n");
    let mut term = Terminal::new(TestBackend::new(47, 10)).unwrap();
    term.draw(|f| a.render(f)).unwrap();
    let mouse = |kind, row| Event::Mouse(MouseEvent { kind, column: 20, row, modifiers: M::NONE });
    a.handle_event(mouse(MouseEventKind::Down(MouseButton::Left), 3));
    ctrl(&mut a, 'f');
    let mut term = Terminal::new(TestBackend::new(47, 3)).unwrap();
    term.draw(|f| a.render(f)).unwrap();
    a.handle_event(mouse(MouseEventKind::Drag(MouseButton::Left), 1));
}

#[test]
fn accepting_a_stale_popup_does_nothing() {
    let (_, _, mut a) = lsp_app("compl-stale", "\nkeep", completion_script());
    a.docs[0].doc.set_sels(Selections::caret(0));
    typ(&mut a, "pr");
    assert!(pump(&mut a, |a| !shown(a).is_empty()));
    a.docs[0].doc.set_sels(Selections::caret(7));
    assert!(!a.accept_completion(false));
    assert_eq!(text(&a), "pr\nkeep");
}

#[test]
fn include_completion_triggers_and_filters_paths() {
    let script = json!({"textDocument/completion": {"isIncomplete": false, "items": [
        {"label": "stdio.h>", "filterText": "stdio.h", "insertText": "stdio.h>", "kind": 17},
        {"label": "sys/", "filterText": "sys/", "insertText": "sys/", "kind": 19}]}});
    let (_, rec, mut a) = lsp_app("compl-include", "", script);
    typ(&mut a, "#include <");
    assert!(pump(&mut a, |_| recorded(&rec).contains("textDocument/completion")));
    typ(&mut a, "st");
    assert!(pump(&mut a, |a| shown(a) == vec!["stdio.h>"]));
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(text(&a), "#include <stdio.h>");
}

#[test]
fn late_hover_never_replaces_a_dialog_or_steals_keys() {
    let hover = json!({"textDocument/hover": {"contents": {"kind": "plaintext", "value": "function add"}}});
    let (_, _, mut a) = lsp_app("hover-late", "add(1, 2);", hover);
    a.docs[0].doc.set_sels(Selections::caret(1));
    a.handle_event(Event::Key(KeyEvent::new(KeyCode::Char('q'), M::CONTROL)));
    a.handle_event(Event::Key(KeyEvent::new(KeyCode::Char('x'), M::NONE)));
    pump(&mut a, |_| false);
    assert!(matches!(a.overlay, Overlay::None), "answer for an old caret position is dropped");

    a.docs[0].doc.set_sels(Selections::caret(1));
    a.handle_event(Event::Key(KeyEvent::new(KeyCode::Char('q'), M::CONTROL)));
    a.overlay = Overlay::Message("wichtig".into());
    pump(&mut a, |_| false);
    assert!(matches!(a.overlay, Overlay::Message(_)), "an open dialog stays");
}

// ---- live templates ----

fn ranges(a: &App) -> Vec<(usize, usize)> {
    a.docs[a.active].doc.sels().ranges().iter().map(|s| (s.from(), s.to())).collect()
}

#[test]
fn tab_expands_template_with_linked_fields() {
    let (_, mut a) = file("tpl-fori", "");
    typ(&mut a, "fori");
    key(&mut a, KeyCode::Tab, M::NONE);
    assert_eq!(text(&a), "for (int i = 0; i < n; i++) {\n    \n}");
    assert_eq!(ranges(&a), vec![(9, 10), (16, 17), (23, 24)]);
    typ(&mut a, "k");
    assert_eq!(text(&a), "for (int k = 0; k < n; k++) {\n    \n}");
    key(&mut a, KeyCode::Tab, M::NONE);
    assert_eq!(sel(&a), (20, 21));
    typ(&mut a, "len");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(text(&a), "for (int k = 0; k < len; k++) {\n    \n}");
    assert_eq!(ranges(&a), vec![(36, 36)], "after the last field the caret is at $END$");
    assert!(a.docs[0].template.is_none());
}

#[test]
fn cutting_the_line_from_a_template_field_removes_it() {
    let (_, mut a) = file("tpl-cut", "");
    typ(&mut a, "fori");
    key(&mut a, KeyCode::Tab, M::NONE);
    key(&mut a, KeyCode::Right, M::NONE);
    assert!(a.docs[0].template.is_some(), "the caret is still in the field");
    ctrl(&mut a, 'x');
    assert_eq!(text(&a), "    \n}");
    assert_eq!(a.clipboard.get(), ("for (int i = 0; i < n; i++) {\n".to_string(), true));
}

#[test]
fn shift_tab_goes_back_to_the_previous_field() {
    let (_, mut a) = file("tpl-back", "");
    typ(&mut a, "pf");
    key(&mut a, KeyCode::Tab, M::NONE);
    assert_eq!(text(&a), "printf(\"%d\\n\", value);");
    assert_eq!(sel(&a), (8, 12));
    key(&mut a, KeyCode::Tab, M::NONE);
    assert_eq!(sel(&a), (15, 20));
    key(&mut a, KeyCode::BackTab, M::SHIFT);
    assert_eq!(sel(&a), (8, 12));
    assert_eq!(text(&a), "printf(\"%d\\n\", value);", "Shift+Tab must not unindent");
}

#[test]
fn template_keeps_indentation() {
    let (_, mut a) = file("tpl-indent", "int main(void) {\n    \n}");
    a.docs[0].doc.set_sels(Selections::caret(21));
    typ(&mut a, "if");
    key(&mut a, KeyCode::Tab, M::NONE);
    assert_eq!(text(&a), "int main(void) {\n    if (condition) {\n        \n    }\n}");
    assert_eq!(sel(&a), (25, 34));
}

#[test]
fn nested_template_closes_under_its_line_with_tabs_too() {
    for (indent, step) in [("        ", "    "), ("\t\t", "\t")] {
        let content = format!("int main(void) {{\n    if (x) {{\n{indent}\n    }}\n}}");
        // Tab expands; Enter picks the entry from the list.
        for accept in [KeyCode::Tab, KeyCode::Enter] {
            let (_, mut a) = file("tpl-nested", &content);
            let p = a.docs[0].doc.rope().line_to_char(2) + indent.len();
            a.docs[0].doc.set_sels(Selections::caret(p));
            typ(&mut a, "while");
            key(&mut a, accept, M::NONE);
            let want = format!("    if (x) {{\n{indent}while (condition) {{\n{indent}{step}\n{indent}}}\n    }}");
            assert!(text(&a).contains(&want), "{accept:?}: {:?}", text(&a));
        }
    }
}

#[test]
fn undo_ends_session_and_restores_abbreviation() {
    let (_, mut a) = file("tpl-undo", "int main(void) {\n    \n}");
    a.docs[0].doc.set_sels(Selections::caret(21));
    typ(&mut a, "if");
    key(&mut a, KeyCode::Tab, M::NONE);
    ctrl(&mut a, 'z');
    assert_eq!(text(&a), "int main(void) {\n    if\n}", "expansion is one undo step");
    assert!(a.docs[0].template.is_none());
}

#[test]
fn first_key_replaces_field_value_and_brackets_still_pair() {
    let (_, mut a) = file("tpl-replace", "");
    typ(&mut a, "while");
    key(&mut a, KeyCode::Tab, M::NONE);
    assert_eq!(sel(&a), (7, 16));
    ch(&mut a, '(');
    assert_eq!(text(&a), "while (()) {\n    \n}", "no wrapping of the selected start value");
    ctrl(&mut a, 'z');
    assert_eq!(text(&a), "while (condition) {\n    \n}", "replacing the value is one undo step");
}

#[test]
fn esc_and_leaving_the_field_end_the_session() {
    let (_, mut a) = file("tpl-esc", "");
    typ(&mut a, "pf");
    key(&mut a, KeyCode::Tab, M::NONE);
    key(&mut a, KeyCode::Esc, M::NONE);
    assert!(a.docs[0].template.is_none());
    assert_eq!(sel(&a), (12, 12));

    let (_, mut b) = file("tpl-leave", "");
    typ(&mut b, "fori");
    key(&mut b, KeyCode::Tab, M::NONE);
    key(&mut b, KeyCode::Down, M::NONE);
    assert!(b.docs[0].template.is_none());
    assert_eq!(b.docs[0].doc.sels().len(), 1, "field carets are dropped");
}

#[test]
fn mouse_click_ends_session() {
    let (_, mut a) = file("tpl-click", "");
    typ(&mut a, "fori");
    key(&mut a, KeyCode::Tab, M::NONE);
    a.handle_event(Event::Mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: 5,
        row: 2,
        modifiers: M::NONE,
    }));
    a.after_event();
    assert!(a.docs[0].template.is_none());
}

#[test]
fn tab_without_template_still_indents() {
    let (_, mut a) = file("tpl-none", "");
    typ(&mut a, "foo");
    key(&mut a, KeyCode::Tab, M::NONE);
    assert_eq!(text(&a), "foo ", "Tab indents to the next tab stop");

    let (_, mut b) = file("tpl-comment", "// fori");
    b.docs[0].doc.set_sels(Selections::caret(7));
    key(&mut b, KeyCode::Tab, M::NONE);
    assert!(!text(&b).contains("for ("), "no templates in comments: {:?}", text(&b));

    let d = tmp("tpl-plain");
    fs::write(d.join("notes.txt"), "fori").unwrap();
    let mut c = app_in(&d, &["notes.txt"]);
    c.docs[0].doc.set_sels(Selections::caret(4));
    key(&mut c, KeyCode::Tab, M::NONE);
    assert!(!text(&c).contains("for ("), "templates are for C files only");
}

#[test]
fn read_only_file_gets_no_template_session() {
    let (_, mut a) = lossy("tpl-ro", "fori\0");
    a.docs[0].doc.set_sels(Selections::caret(4));
    key(&mut a, KeyCode::Tab, M::NONE);
    assert_eq!(text(&a), "fori\0");
    assert!(a.docs[0].template.is_none());
    assert!(a.status().unwrap().contains("Schreibgeschützt"));
}

#[test]
fn typing_shows_templates_without_server_and_enter_expands() {
    let (_, mut a) = file("tpl-popup", "");
    typ(&mut a, "mai");
    assert_eq!(shown(&a), vec!["main", "maina"]);
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(text(&a), "int main(void) {\n    \n    return 0;\n}");
    assert_eq!(sel(&a), (21, 21));
}

#[test]
fn templates_join_clangd_items_but_not_member_access() {
    let (_, _, mut a) = lsp_app("tpl-merge", "", completion_script());
    typ(&mut a, "pr");
    assert!(pump(&mut a, |a| a.completion.as_ref().is_some_and(|c| c.waiting.is_none())));
    assert_eq!(shown(&a), vec!["printf(const char *restrict format, ...)", "print_point", "prog"]);
    key(&mut a, KeyCode::Esc, M::NONE);
    typ(&mut a, " p.");
    assert!(pump(&mut a, |a| a.completion.as_ref().is_some_and(|c| c.waiting.is_none())));
    assert!(!shown(&a).is_empty());
    assert!(!shown(&a).iter().any(|s| s == "prog" || s == "main"), "{:?}", shown(&a));
}

#[test]
fn ctrl_j_lists_templates_and_filters() {
    let (_, mut a) = file("tpl-ctrlj", "");
    ctrl(&mut a, 'j');
    assert_eq!(shown(&a).len(), 68, "all C templates");
    typ(&mut a, "wh");
    assert_eq!(shown(&a), vec!["while"]);
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(text(&a), "while (condition) {\n    \n}");
    assert_eq!(sel(&a), (7, 16));
}

#[test]
fn no_template_popup_in_comments_or_plain_text() {
    let (_, mut a) = file("tpl-nocomment", "// ");
    a.docs[0].doc.set_sels(Selections::caret(3));
    typ(&mut a, "ma");
    assert!(a.completion.is_none());

    let d = tmp("tpl-noplain");
    let mut b = app_in(&d, &["notes.txt"]);
    typ(&mut b, "ma");
    assert!(b.completion.is_none());
}

#[test]
fn template_session_hint_in_status_bar() {
    let (_, mut a) = file("tpl-hint", "");
    typ(&mut a, "fori");
    key(&mut a, KeyCode::Tab, M::NONE);
    let mut term = Terminal::new(TestBackend::new(70, 6)).unwrap();
    term.draw(|f| a.render(f)).unwrap();
    let lines = myde_tui::buffer_lines(term.backend().buffer());
    assert!(lines[5].contains("Tab nächstes Feld"), "{:?}", lines[5]);
}

// ---- live templates review findings ----

#[test]
fn field_values_that_start_like_a_template_stay_plain_text() {
    let (_, mut a) = file("tpl-c1-pf", "");
    typ(&mut a, "pf");
    key(&mut a, KeyCode::Tab, M::NONE);
    key(&mut a, KeyCode::Tab, M::NONE);
    typ(&mut a, "i");
    key(&mut a, KeyCode::Tab, M::NONE);
    assert_eq!(text(&a), "printf(\"%d\\n\", i);");
    assert_eq!(sel(&a), (18, 18));

    let (_, mut b) = file("tpl-c1-m", "");
    typ(&mut b, "fori");
    key(&mut b, KeyCode::Tab, M::NONE);
    key(&mut b, KeyCode::Tab, M::NONE);
    typ(&mut b, "m");
    key(&mut b, KeyCode::Enter, M::NONE);
    assert_eq!(text(&b), "for (int i = 0; i < m; i++) {\n    \n}");

    let (_, mut c) = file("tpl-c1-f", "");
    typ(&mut c, "fori");
    key(&mut c, KeyCode::Tab, M::NONE);
    typ(&mut c, "f");
    key(&mut c, KeyCode::Tab, M::NONE);
    assert_eq!(text(&c), "for (int f = 0; f < n; f++) {\n    \n}");
    assert_eq!(sel(&c), (20, 21));
}

#[test]
fn tab_in_a_field_never_expands_a_nested_template() {
    let (_, mut a) = file("tpl-i1", "");
    typ(&mut a, "pf");
    key(&mut a, KeyCode::Tab, M::NONE);
    key(&mut a, KeyCode::Tab, M::NONE);
    typ(&mut a, "inc");
    key(&mut a, KeyCode::Tab, M::NONE);
    assert_eq!(text(&a), "printf(\"%d\\n\", inc);");
    assert!(a.docs[0].template.is_none());
}

#[test]
fn tab_takes_the_entry_chosen_with_arrow_keys() {
    let (_, mut a) = file("tpl-i2", "");
    typ(&mut a, "if");
    assert_eq!(shown(&a), vec!["if", "ife"]);
    key(&mut a, KeyCode::Down, M::NONE);
    key(&mut a, KeyCode::Tab, M::NONE);
    assert_eq!(text(&a), "if (condition) {\n    \n} else {\n    \n}");
}

#[test]
fn accepting_completion_in_a_linked_field_updates_every_occurrence() {
    let (_, _, mut a) = lsp_app("tpl-i3", "", completion_script());
    typ(&mut a, "fori");
    key(&mut a, KeyCode::Tab, M::NONE);
    assert_eq!(text(&a), "for (int i = 0; i < n; i++) {\n    \n}");
    typ(&mut a, "print_p");
    assert!(pump(&mut a, |a| shown(a) == vec!["print_point"]));
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(text(&a), "for (int print_point = 0; print_point < n; print_point++) {\n    \n}");
    assert!(a.docs[0].template.is_some());
}

#[test]
fn deleting_past_the_field_edge_ends_the_session_first() {
    let (_, mut a) = file("tpl-i4", "");
    typ(&mut a, "fori");
    key(&mut a, KeyCode::Tab, M::NONE);
    for _ in 0..3 {
        key(&mut a, KeyCode::Backspace, M::NONE);
    }
    assert_eq!(text(&a), "for (in = 0;  < n; ++) {\n    \n}");
    assert!(a.docs[0].template.is_none());
    assert_eq!(a.docs[0].doc.sels().len(), 1);
}

// ---- M2b-2: refactoring ----

use myde_lsp::protocol::{FileEdits, path_to_uri};

fn lsp_range(l: u32, a: u32, b: u32) -> Value {
    json!({"start": {"line": l, "character": a}, "end": {"line": l, "character": b}})
}

/// `total` → `sum` in a.c (line 0 col 4, line 1 col 21) and b.c (line 0 col 21).
fn rename_edits(d: &Path) -> Vec<FileEdits> {
    vec![
        (d.join("a.c"), vec![(((0, 4), (0, 9)), "sum".into()), (((1, 21), (1, 26)), "sum".into())]),
        (d.join("b.c"), vec![(((0, 21), (0, 26)), "sum".into())]),
    ]
}

const A_C: &str = "int total = 1;\nint f(void) { return total; }\n";
const B_C: &str = "int g(void) { return total; }\n";

#[test]
fn workspace_edit_changes_open_and_closed_files_with_one_undo_each() {
    let d = tmp("wsedit");
    fs::write(d.join("a.c"), A_C).unwrap();
    fs::write(d.join("b.c"), B_C).unwrap();
    let mut a = app_in(&d, &["a.c"]);
    a.docs[0].doc.set_sels(Selections::caret(6));
    assert_eq!(a.apply_workspace_edit(&rename_edits(&d)), Ok(3));
    assert_eq!(a.docs.len(), 2, "b.c was opened as a tab");
    assert_eq!(a.active_doc().unwrap().doc.path, d.join("a.c"), "the user stays in a.c");
    assert_eq!(text(&a), "int sum = 1;\nint f(void) { return sum; }\n");
    assert_eq!(sel(&a), (4, 4), "caret inside the renamed word moves to its start");
    let b = a.docs.iter().position(|x| x.doc.path == d.join("b.c")).unwrap();
    assert_eq!(a.docs[b].doc.rope().to_string(), "int g(void) { return sum; }\n");
    ctrl(&mut a, 'z');
    assert_eq!(text(&a), A_C, "one undo step per file");
    assert_eq!(a.docs[b].doc.rope().to_string(), "int g(void) { return sum; }\n");
    later(&mut a);
    assert_eq!(fs::read_to_string(d.join("b.c")).unwrap(), "int g(void) { return sum; }\n", "autosave writes b.c");
}

#[test]
fn workspace_edit_refuses_all_when_one_file_is_read_only() {
    let d = tmp("wsedit-ro");
    fs::write(d.join("a.c"), A_C).unwrap();
    fs::write(d.join("b.c"), "int g(void) { return total; }\0\n").unwrap();
    let mut a = app_in(&d, &["a.c"]);
    let err = a.apply_workspace_edit(&rename_edits(&d)).unwrap_err();
    assert!(err.contains("b.c"), "{err}");
    assert_eq!(text(&a), A_C, "nothing changed");
}

#[test]
fn workspace_edit_naming_a_file_twice_changes_nothing() {
    let d = tmp("wsedit-twice");
    fs::write(d.join("a.c"), A_C).unwrap();
    let mut a = app_in(&d, &["a.c"]);
    // Both lists are relative to the same text: one after the other would hit the wrong places.
    for other in ["a.c", "sub/../a.c"] {
        let edit = vec![
            (d.join("a.c"), vec![(((0, 4), (0, 9)), "s".to_string())]),
            (d.join(other), vec![(((1, 21), (1, 26)), "s".to_string())]),
        ];
        let err = a.apply_workspace_edit(&edit).unwrap_err();
        assert!(err.contains("mehrfach"), "{err}");
        assert_eq!(text(&a), A_C, "nothing changed");
    }
}

#[test]
fn workspace_edit_for_a_missing_file_creates_nothing() {
    let d = tmp("wsedit-missing");
    fs::write(d.join("a.c"), A_C).unwrap();
    let mut a = app_in(&d, &["a.c"]);
    let edit = vec![
        (d.join("a.c"), vec![(((0, 4), (0, 9)), "sum".to_string())]),
        (d.join("gone.c"), vec![(((3, 0), (3, 5)), "sum".to_string())]),
    ];
    let err = a.apply_workspace_edit(&edit).unwrap_err();
    assert!(err.contains("gone.c"), "{err}");
    assert_eq!(text(&a), A_C, "nothing changed");
    later(&mut a);
    assert!(!d.join("gone.c").exists(), "autosave must not create the file");
}

#[test]
fn whole_text_replacement_up_to_the_line_count_keeps_no_old_last_line() {
    let d = tmp("wsedit-whole");
    fs::write(d.join("a.c"), "int a;\nint b;").unwrap();
    let mut a = app_in(&d, &["a.c"]);
    // pylsp's rename: one edit from (0, 0) to (number of lines, 0).
    let edit = vec![(d.join("a.c"), vec![(((0, 0), (2, 0)), "int x;\nint b;\n".to_string())])];
    assert_eq!(a.apply_workspace_edit(&edit), Ok(1));
    assert_eq!(text(&a), "int x;\nint b;\n");
    let back = vec![(d.join("a.c"), vec![(((0, 5), (0, 4)), "y".to_string())])];
    assert!(a.apply_workspace_edit(&back).is_err(), "a range running backwards is refused");
}

#[test]
fn overlapping_server_edits_change_nothing() {
    let d = tmp("wsedit-overlap");
    fs::write(d.join("a.c"), A_C).unwrap();
    let mut a = app_in(&d, &["a.c"]);
    let edit =
        vec![(d.join("a.c"), vec![(((0, 4), (0, 9)), "sum".to_string()), (((0, 6), (0, 13)), "x = 2".to_string())])];
    assert!(a.apply_workspace_edit(&edit).is_err(), "half of it would leave broken code");
    assert_eq!(text(&a), A_C);
    // The same edit twice is one edit.
    let twice = vec![(d.join("a.c"), vec![(((0, 4), (0, 9)), "sum".to_string()); 2])];
    assert_eq!(a.apply_workspace_edit(&twice), Ok(1));
    assert_eq!(text(&a), "int sum = 1;\nint f(void) { return total; }\n");
}

#[test]
fn server_apply_edit_request_is_applied_and_answered() {
    let d = tmp("applyedit");
    fs::write(d.join("a.c"), "int x = 1;\n").unwrap();
    let uri = path_to_uri(&d.join("a.c"));
    let edit = json!({"changes": {uri: [{"range": lsp_range(0, 4, 5), "newText": "y"}]}});
    let (rec, mut a) = lsp_app_at(
        &d,
        json!({"then": {"workspace/executeCommand": {"method": "workspace/applyEdit", "params": {"edit": edit}}}}),
    );
    let action = myde_lsp::protocol::CodeAction {
        title: "x".into(),
        edit: Vec::new(),
        command: Some(json!({"command": "x"})),
        preferred: false,
    };
    a.run_code_action(&d.join("a.c"), action);
    assert!(pump(&mut a, |a| text(a) == "int y = 1;\n"));
    assert!(pump(&mut a, |_| recorded(&rec).contains("response\t{\"applied\":true}")), "{}", recorded(&rec));
}

#[test]
fn server_edit_nobody_asked_for_is_refused() {
    let d = tmp("applyedit-unasked");
    fs::write(d.join("a.c"), "int x = 1;\n").unwrap();
    let uri = path_to_uri(&d.join("a.c"));
    let edit = json!({"changes": {uri: [{"range": lsp_range(0, 4, 5), "newText": "y"}]}});
    let (rec, mut a) = lsp_app_at(
        &d,
        json!({"then": {"textDocument/hover": {"method": "workspace/applyEdit", "params": {"edit": edit}}}}),
    );
    a.quick_doc();
    assert!(pump(&mut a, |_| recorded(&rec).contains("response\t{\"applied\":false")), "{}", recorded(&rec));
    assert_eq!(text(&a), "int x = 1;\n");
}

fn usages_app(name: &str) -> (PathBuf, PathBuf, App) {
    let d = tmp(name);
    fs::write(d.join("a.c"), A_C).unwrap();
    fs::write(d.join("b.c"), B_C).unwrap();
    let (ua, ub) = (path_to_uri(&d.join("a.c")), path_to_uri(&d.join("b.c")));
    let refs = json!([{"uri": ub, "range": lsp_range(0, 21, 26)}, {"uri": ua, "range": lsp_range(1, 21, 26)},
                      {"uri": ua, "range": lsp_range(0, 4, 9)}]);
    let (rec, mut a) = lsp_app_at(&d, json!({"textDocument/references": refs}));
    a.docs[0].doc.set_sels(Selections::caret(5));
    (d, rec, a)
}

fn pick_rows(a: &App) -> Vec<String> {
    match &a.overlay {
        Overlay::Pick(p) => p.rows.clone(),
        _ => Vec::new(),
    }
}

#[test]
fn find_usages_lists_places_and_enter_jumps() {
    let (d, _, mut a) = usages_app("usages");
    key(&mut a, KeyCode::F(7), M::ALT);
    assert!(pump(&mut a, |a| matches!(a.overlay, Overlay::Pick(_))));
    assert_eq!(
        pick_rows(&a),
        vec!["a.c:1  int total = 1;", "a.c:2  int f(void) { return total; }", "b.c:1  int g(void) { return total; }"]
    );
    typ(&mut a, "x");
    assert_eq!(text(&a), A_C, "typing in the list does not edit");
    key(&mut a, KeyCode::Down, M::NONE);
    key(&mut a, KeyCode::Down, M::NONE);
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(matches!(a.overlay, Overlay::None));
    assert_eq!(a.active_doc().unwrap().doc.path, d.join("b.c"));
    assert_eq!(sel(&a), (21, 21));
    key(&mut a, KeyCode::Left, M::CONTROL | M::ALT);
    assert_eq!(a.active_doc().unwrap().doc.path, d.join("a.c"), "Back returns to the start");
    assert_eq!(sel(&a), (5, 5));
}

#[test]
fn usages_in_a_closed_latin1_file_show_their_code() {
    let (d, _, mut a) = usages_app("usages-latin1");
    fs::write(d.join("b.c"), b"int g(void) { return total; } /* Gr\xf6\xdfe */\n").unwrap();
    key(&mut a, KeyCode::F(7), M::ALT);
    assert!(pump(&mut a, |a| matches!(a.overlay, Overlay::Pick(_))));
    assert_eq!(pick_rows(&a)[2], "b.c:1  int g(void) { return total; } /* Größe */");
}

#[test]
fn show_usages_and_esc() {
    let (_, _, mut a) = usages_app("usages-esc");
    key(&mut a, KeyCode::Char('7'), M::CONTROL | M::ALT);
    assert!(pump(&mut a, |a| matches!(a.overlay, Overlay::Pick(_))));
    key(&mut a, KeyCode::Esc, M::NONE);
    assert!(matches!(a.overlay, Overlay::None));
    assert_eq!(sel(&a), (5, 5));
}

#[test]
fn usages_without_server_say_so() {
    let (_, mut a) = file("usages-off", "int x;");
    key(&mut a, KeyCode::F(7), M::ALT);
    assert!(a.status().unwrap().contains("clangd"));
}

fn rename_app(name: &str, prepare: Value) -> (PathBuf, PathBuf, App) {
    let d = tmp(name);
    fs::write(d.join("a.c"), A_C).unwrap();
    fs::write(d.join("b.c"), B_C).unwrap();
    // Written long before the rename: a closed file changed right before it counts as changed.
    let old = std::time::SystemTime::now() - Duration::from_secs(10);
    fs::File::options().append(true).open(d.join("b.c")).unwrap().set_modified(old).unwrap();
    let (ua, ub) = (path_to_uri(&d.join("a.c")), path_to_uri(&d.join("b.c")));
    let edit = json!({"changes": {
        ua: [{"range": lsp_range(0, 4, 9), "newText": "sum"}, {"range": lsp_range(1, 21, 26), "newText": "sum"}],
        ub: [{"range": lsp_range(0, 21, 26), "newText": "sum"}]}});
    let (rec, mut a) = lsp_app_at(&d, json!({"textDocument/prepareRename": prepare, "textDocument/rename": edit}));
    a.docs[0].doc.set_sels(Selections::caret(5));
    (d, rec, a)
}

fn rename_field(a: &App) -> Option<String> {
    match &a.overlay {
        Overlay::Rename(r) => Some(r.field.text.clone()),
        _ => None,
    }
}

#[test]
fn rename_renames_everywhere() {
    let (d, _, mut a) = rename_app("rename", json!({"range": lsp_range(0, 4, 9), "placeholder": "total"}));
    key(&mut a, KeyCode::F(6), M::SHIFT);
    assert!(pump(&mut a, |a| rename_field(a).is_some()));
    assert_eq!(rename_field(&a).unwrap(), "total");
    assert!(matches!(&a.overlay, Overlay::Rename(r) if r.field.selected), "typing replaces the old name");
    typ(&mut a, "sum");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(pump(&mut a, |a| text(a).contains("sum")));
    assert_eq!(text(&a), "int sum = 1;\nint f(void) { return sum; }\n");
    let b = a.docs.iter().position(|x| x.doc.path == d.join("b.c")).unwrap();
    assert_eq!(a.docs[b].doc.rope().to_string(), "int g(void) { return sum; }\n");
    assert!(a.status().unwrap().contains("3 Stellen in 2 Dateien"), "{:?}", a.status());
}

#[test]
fn rename_rejects_invalid_names_and_reports_server_errors() {
    let (_, rec, mut a) = rename_app("rename-bad", json!({"range": lsp_range(0, 4, 9), "placeholder": "total"}));
    key(&mut a, KeyCode::F(6), M::SHIFT);
    assert!(pump(&mut a, |a| rename_field(a).is_some()));
    typ(&mut a, "!");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(a.status().unwrap().contains("kein gültiger C-Bezeichner"));
    pump(&mut a, |_| false);
    assert!(!recorded(&rec).contains("textDocument/rename"));

    let (_, _, mut b) = rename_app("rename-err", json!({"__error": "Cannot rename symbol: it is a keyword"}));
    key(&mut b, KeyCode::F(6), M::SHIFT);
    assert!(pump(&mut b, |a| a.status().is_some_and(|s| s.contains("keyword"))));
    assert!(rename_field(&b).is_none());
    assert_eq!(text(&b), A_C);

    let (_, _, mut c) = rename_app("rename-null", Value::Null);
    key(&mut c, KeyCode::F(6), M::SHIFT);
    assert!(pump(&mut c, |a| a.status().is_some_and(|s| s.contains("nichts umzubenennen"))));
}

#[test]
fn stale_rename_is_dropped() {
    let (_, _, mut a) = rename_app("rename-stale", json!({"range": lsp_range(0, 4, 9), "placeholder": "total"}));
    key(&mut a, KeyCode::F(6), M::SHIFT);
    assert!(pump(&mut a, |a| rename_field(a).is_some()));
    key(&mut a, KeyCode::End, M::NONE);
    typ(&mut a, "2");
    key(&mut a, KeyCode::Enter, M::NONE);
    insert(&mut a, "/* edit */");
    assert!(pump(&mut a, |a| a.status().is_some_and(|s| s.contains("inzwischen geändert"))));
    assert!(!text(&a).contains("sum"), "the stale rename was not applied");
}

#[test]
fn rename_without_server_says_so() {
    let (_, mut a) = file("rename-off", "int x;");
    key(&mut a, KeyCode::F(6), M::SHIFT);
    assert!(a.status().unwrap().contains("clangd"));
}

/// a.c with an in-place rename of `total` running (Shift+F6), b.c on disk.
fn inplace_app(name: &str) -> (PathBuf, PathBuf, App) {
    let d = tmp(name);
    fs::write(d.join("a.c"), A_C).unwrap();
    fs::write(d.join("b.c"), B_C).unwrap();
    let (ua, ub) = (path_to_uri(&d.join("a.c")), path_to_uri(&d.join("b.c")));
    let refs = json!([{"uri": ub, "range": lsp_range(0, 21, 26)}, {"uri": ua, "range": lsp_range(1, 21, 26)},
                      {"uri": ua, "range": lsp_range(0, 4, 9)}]);
    let completion = json!({"isIncomplete": false, "items": [{"label": "summary", "kind": 6}]});
    let (rec, mut a) = lsp_app_at(
        &d,
        json!({"textDocument/prepareRename": {"range": lsp_range(0, 4, 9), "placeholder": "total"},
               "textDocument/references": refs, "textDocument/completion": completion}),
    );
    a.docs[0].doc.set_sels(Selections::caret(5));
    key(&mut a, KeyCode::F(6), M::SHIFT);
    assert!(pump(&mut a, |a| a.docs[0].rename.is_some()));
    (d, rec, a)
}

#[test]
fn inplace_rename_ignores_server_places_inside_other_words() {
    let d = tmp("inplace-overlap");
    fs::write(d.join("a.c"), "int aaa = 1;\n").unwrap();
    let ua = path_to_uri(&d.join("a.c"));
    // Both ranges hold the text "aa", but neither is the whole name: they overlap.
    let refs = json!([{"uri": ua, "range": lsp_range(0, 4, 6)}, {"uri": ua, "range": lsp_range(0, 5, 7)}]);
    let (rec, mut a) = lsp_app_at(
        &d,
        json!({"textDocument/prepareRename": {"range": lsp_range(0, 4, 6), "placeholder": "aa"},
               "textDocument/references": refs}),
    );
    a.docs[0].doc.set_sels(Selections::caret(5));
    key(&mut a, KeyCode::F(6), M::SHIFT);
    assert!(pump(&mut a, |_| recorded(&rec).contains("textDocument/references")));
    pump(&mut a, |a| a.docs[0].rename.is_some() || matches!(a.overlay, Overlay::Rename(_)));
    assert!(a.docs[0].rename.is_none(), "no linked places inside a longer name");
    assert!(matches!(a.overlay, Overlay::Rename(_)), "the dialog takes over");
}

fn doc_text(a: &App, p: &Path) -> Option<String> {
    a.docs.iter().find(|x| x.doc.path == p).map(|x| x.doc.rope().to_string())
}

#[test]
fn inplace_rename_types_at_every_place_and_enter_renames_other_files() {
    let (d, rec, mut a) = inplace_app("inplace");
    let ranges: Vec<_> = a.docs[0].doc.sels().ranges().iter().map(|r| (r.from(), r.to())).collect();
    assert_eq!(ranges, vec![(4, 9), (36, 41)], "the name is selected at both places in a.c");
    assert_eq!(sel(&a), (4, 9));
    typ(&mut a, "sum");
    assert_eq!(text(&a), "int sum = 1;\nint f(void) { return sum; }\n");
    assert_eq!(a.docs.len(), 1, "other files wait for Enter");
    pump(&mut a, |_| true);
    assert!(!recorded(&rec).contains("textDocument/completion"), "no completion popup while renaming");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(text(&a), "int sum = 1;\nint f(void) { return sum; }\n", "Enter inserts no line break");
    assert_eq!(doc_text(&a, &d.join("b.c")).as_deref(), Some("int g(void) { return sum; }\n"));
    assert!(a.docs[0].rename.is_none() && a.docs[0].template.is_none());
    assert_eq!(a.active_doc().unwrap().doc.path, d.join("a.c"));
    assert_eq!(sel(&a), (7, 7));
    assert!(a.status().unwrap().contains("3 Stellen in 2 Dateien"), "{:?}", a.status());
}

/// Typing the new name before the server answered Shift+F6 (pylsp, rust-analyzer take a moment):
/// the keys wait for the rename instead of editing the old name in place.
#[test]
fn keys_typed_before_the_server_answers_go_into_the_rename() {
    let d = tmp("inplace-early");
    fs::write(d.join("a.c"), A_C).unwrap();
    fs::write(d.join("b.c"), B_C).unwrap();
    let (ua, ub) = (path_to_uri(&d.join("a.c")), path_to_uri(&d.join("b.c")));
    let refs = json!([{"uri": ub, "range": lsp_range(0, 21, 26)}, {"uri": ua, "range": lsp_range(1, 21, 26)},
                      {"uri": ua, "range": lsp_range(0, 4, 9)}]);
    let (_, mut a) = lsp_app_at(
        &d,
        json!({"textDocument/prepareRename": {"range": lsp_range(0, 4, 9), "placeholder": "total"},
               "textDocument/references": refs}),
    );
    a.docs[0].doc.set_sels(Selections::caret(5));
    key(&mut a, KeyCode::F(6), M::SHIFT);
    typ(&mut a, "sum");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(text(&a), A_C, "nothing typed into the old name");
    assert!(a.status().unwrap().contains("warte auf"), "{:?}", a.status());
    assert!(pump(&mut a, |a| doc_text(a, &d.join("b.c")).is_some()), "{:?}", a.status());
    assert_eq!(text(&a), "int sum = 1;\nint f(void) { return sum; }\n");
    assert_eq!(doc_text(&a, &d.join("b.c")).as_deref(), Some("int g(void) { return sum; }\n"));
    assert!(a.status().unwrap().contains("3 Stellen in 2 Dateien"), "{:?}", a.status());

    // Esc while waiting: no rename, nothing typed.
    a.docs[0].doc.set_sels(Selections::caret(5));
    key(&mut a, KeyCode::F(6), M::SHIFT);
    key(&mut a, KeyCode::Esc, M::NONE);
    typ(&mut a, "x");
    pump(&mut a, |_| false);
    assert!(a.docs[0].rename.is_none());
    assert_eq!(text(&a), "int sxum = 1;\nint f(void) { return sum; }\n", "after Esc keys edit again");
}

/// pylsp announces `renameProvider: true` and knows no `prepareRename`: the word at the caret is
/// the name, the places come from `references`.
#[test]
fn rename_without_prepare_rename_uses_the_word_at_the_caret() {
    let d = tmp("inplace-noprepare");
    fs::write(d.join("a.c"), A_C).unwrap();
    let ua = path_to_uri(&d.join("a.c"));
    let refs = json!([{"uri": ua, "range": lsp_range(1, 21, 26)}, {"uri": ua, "range": lsp_range(0, 4, 9)}]);
    let (rec, mut a) = lsp_app_at(
        &d,
        json!({"capabilities": {"positionEncoding": "utf-32", "renameProvider": true},
               "textDocument/prepareRename": {"__error": "Method Not Found: textDocument/prepareRename"},
               "textDocument/references": refs}),
    );
    a.docs[0].doc.set_sels(Selections::caret(5));
    key(&mut a, KeyCode::F(6), M::SHIFT);
    typ(&mut a, "sum");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(pump(&mut a, |a| a.status().is_some_and(|s| s.contains("umbenannt"))), "{:?}", a.status());
    assert_eq!(text(&a), "int sum = 1;\nint f(void) { return sum; }\n");
    assert!(!recorded(&rec).contains("textDocument/prepareRename"), "not asked");
}

/// A server that does not say so but answers "Method not found": the same way.
#[test]
fn an_unknown_prepare_rename_falls_back_to_the_word() {
    let d = tmp("inplace-unknown");
    fs::write(d.join("a.c"), A_C).unwrap();
    let ua = path_to_uri(&d.join("a.c"));
    let refs = json!([{"uri": ua, "range": lsp_range(1, 21, 26)}, {"uri": ua, "range": lsp_range(0, 4, 9)}]);
    let (_, mut a) = lsp_app_at(
        &d,
        json!({"textDocument/prepareRename": {"__error": "Method Not Found: textDocument/prepareRename"},
               "textDocument/references": refs}),
    );
    a.docs[0].doc.set_sels(Selections::caret(5));
    key(&mut a, KeyCode::F(6), M::SHIFT);
    typ(&mut a, "sum\n");
    assert!(pump(&mut a, |a| a.status().is_some_and(|s| s.contains("umbenannt"))), "{:?}", a.status());
    assert_eq!(text(&a), "int sum = 1;\nint f(void) { return sum; }\n");
}

/// The server never answers (crashed): the waiting keys are dropped with a message, never typed.
#[test]
fn a_lost_rename_answer_drops_the_waiting_keys() {
    let d = tmp("inplace-lost");
    fs::write(d.join("a.c"), A_C).unwrap();
    let (_, mut a) = lsp_app_at(&d, json!({"exit_on": "textDocument/prepareRename"}));
    a.docs[0].doc.set_sels(Selections::caret(5));
    key(&mut a, KeyCode::F(6), M::SHIFT);
    typ(&mut a, "sum");
    let gone = |a: &App| a.status().is_some_and(|s| s.contains("Umbenennen abgebrochen"));
    for _ in 0..300 {
        a.poll_lsp();
        a.tick(Instant::now());
        if gone(&a) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(gone(&a), "{:?}", a.status());
    assert!(a.status().unwrap().contains("Getipptes verworfen"), "{:?}", a.status());
    assert_eq!(text(&a), A_C);
    typ(&mut a, "y");
    assert_ne!(text(&a), A_C, "keys edit again");
}

#[test]
fn inplace_rename_esc_and_undo_restore_the_old_name() {
    let (_, _, mut a) = inplace_app("inplace-esc");
    typ(&mut a, "sum");
    key(&mut a, KeyCode::Esc, M::NONE);
    assert_eq!(text(&a), A_C);
    assert!(a.docs[0].rename.is_none() && a.docs[0].template.is_none());
    assert_eq!(a.docs.len(), 1);
    a.docs[0].doc.set_sels(Selections::caret(5));
    key(&mut a, KeyCode::F(6), M::SHIFT);
    assert!(pump(&mut a, |a| a.docs[0].rename.is_some()));
    typ(&mut a, "x");
    ctrl(&mut a, 'z');
    assert_eq!(text(&a), A_C);
    assert!(a.docs[0].rename.is_none() && a.docs[0].template.is_none());
}

#[test]
fn inplace_rename_commits_when_the_caret_leaves() {
    let (d, _, mut a) = inplace_app("inplace-leave");
    typ(&mut a, "sum");
    key(&mut a, KeyCode::Down, M::NONE);
    a.after_event();
    assert!(a.docs[0].rename.is_none());
    assert_eq!(doc_text(&a, &d.join("b.c")).as_deref(), Some("int g(void) { return sum; }\n"));
    assert_eq!(text(&a), "int sum = 1;\nint f(void) { return sum; }\n");
}

#[test]
fn inplace_rename_refuses_when_another_file_changed() {
    let (d, _, mut a) = inplace_app("inplace-stale");
    typ(&mut a, "sum");
    fs::write(d.join("b.c"), "int g(void) { return other; }\n").unwrap();
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(text(&a), A_C, "this file is restored too");
    assert!(a.status().unwrap().contains("b.c"), "{:?}", a.status());
    assert_eq!(fs::read_to_string(d.join("b.c")).unwrap(), "int g(void) { return other; }\n");
}

#[test]
fn inplace_rename_rejects_an_invalid_name() {
    let (_, _, mut a) = inplace_app("inplace-invalid");
    typ(&mut a, "1x");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(text(&a), A_C);
    assert!(a.status().unwrap().contains("kein gültiger C-Bezeichner"), "{:?}", a.status());
    assert_eq!(a.docs.len(), 1);
}

#[test]
fn shift_f6_again_opens_the_dialog_with_the_typed_name_selected() {
    let (_, _, mut a) = inplace_app("inplace-dialog");
    typ(&mut a, "sum");
    key(&mut a, KeyCode::F(6), M::SHIFT);
    assert_eq!(text(&a), A_C, "the dialog renames from the original text");
    let Overlay::Rename(st) = &a.overlay else { panic!("no dialog") };
    assert_eq!((st.field.text.as_str(), st.field.selected, st.pos), ("sum", true, 4));
    key(&mut a, KeyCode::Right, M::NONE);
    typ(&mut a, "2");
    assert_eq!(rename_field(&a).as_deref(), Some("sum2"));
}

#[test]
fn inplace_rename_hint_in_status_bar() {
    let (_, _, mut a) = inplace_app("inplace-hint");
    let mut term = Terminal::new(TestBackend::new(80, 6)).unwrap();
    term.draw(|f| a.render(f)).unwrap();
    let lines = myde_tui::buffer_lines(term.backend().buffer());
    assert!(lines[5].contains("Enter übernehmen") && lines[5].contains("Esc abbrechen"), "{:?}", lines[5]);
}

#[test]
fn inplace_rename_ended_by_an_edit_elsewhere_never_damages_text() {
    let (_, _, mut a) = inplace_app("inplace-ctrl-y");
    typ(&mut a, "1x");
    ctrl(&mut a, 'y');
    a.after_event();
    assert_eq!(text(&a), "int f(void) { return 1x; }\n", "the deleted line stays deleted, nothing is inserted");
    assert!(a.status().unwrap().contains("kein gültiger C-Bezeichner"), "{:?}", a.status());
    assert!(a.docs[0].rename.is_none());
}

#[test]
fn reloading_during_an_inplace_rename_ends_it_without_renaming() {
    let (d, _, mut a) = inplace_app("inplace-reload");
    typ(&mut a, "summary");
    fs::write(d.join("a.c"), "int t;\n").unwrap();
    a.reload(0);
    a.after_event();
    assert_eq!(text(&a), "int t;\n");
    assert!(a.docs[0].rename.is_none() && a.docs[0].template.is_none());
    assert_eq!(a.docs.len(), 1, "b.c is not renamed");
}

#[test]
fn closing_the_tab_during_an_inplace_rename_finishes_it() {
    let (d, _, mut a) = inplace_app("inplace-close");
    typ(&mut a, "sum");
    a.close_active();
    assert!(a.docs.iter().all(|x| x.doc.path != d.join("a.c")));
    assert_eq!(fs::read_to_string(d.join("a.c")).unwrap(), "int sum = 1;\nint f(void) { return sum; }\n");
    assert_eq!(doc_text(&a, &d.join("b.c")).as_deref(), Some("int g(void) { return sum; }\n"));
}

#[test]
fn overlapping_or_crlf_format_replacements_are_handled() {
    let d = tmp("fmt-overlap-dir");
    let fmt = fake_format(&d, &xml(&[(0, 5, "a"), (3, 4, "b")]));
    let (_, mut a) = format_app("fmt-overlap", "int  x=1;", &fmt);
    key(&mut a, KeyCode::Char('l'), M::CONTROL | M::ALT);
    assert_eq!(text(&a), "int  x=1;");
    assert!(a.status().unwrap().contains("passt nicht"), "{:?}", a.status());
    let d = tmp("fmt-crlf-dir");
    let fmt = fake_format(&d, &xml(&[(9, 0, "&#13;&#10;")]));
    let (_, mut a) = format_app("fmt-crlf", "int  x=1;", &fmt);
    key(&mut a, KeyCode::Char('l'), M::CONTROL | M::ALT);
    assert_eq!(text(&a), "int  x=1;\n", "documents keep LF inside");
}

const PRINTF_C: &str = "int main(void) {\n    printf(\"x\");\n}\n";

fn actions_app(name: &str, actions: Value, then: Value) -> (PathBuf, PathBuf, App) {
    let d = tmp(name);
    fs::write(d.join("a.c"), PRINTF_C).unwrap();
    let uri = path_to_uri(&d.join("a.c"));
    // The file URI is only known at run time: fill the `$URI` placeholder of the scripts.
    let actions = serde_json_from(&actions.to_string().replace("$URI", &uri));
    let then = serde_json_from(&then.to_string().replace("$URI", &uri));
    let diag = json!([{"range": lsp_range(1, 4, 10), "severity": 1, "code": "-Wimplicit-function-declaration",
                       "message": "Call to undeclared library function 'printf'"}]);
    let (rec, mut a) = lsp_app_at(&d, json!({"diagnostics": diag, "textDocument/codeAction": actions, "then": then}));
    assert!(pump(&mut a, |a| !a.docs[0].diags.is_empty()));
    a.docs[0].doc.set_sels(Selections::caret(22));
    (d, rec, a)
}

fn serde_json_from(s: &str) -> Value {
    myde_lsp::serde_json::from_str(s).unwrap()
}

fn include_fix() -> Value {
    json!({"title": "Include <stdio.h> for symbol printf", "kind": "quickfix", "isPreferred": true,
           "edit": {"changes": {"$URI": [{"range": lsp_range(0, 0, 0), "newText": "#include <stdio.h>\n"}]}}})
}

#[test]
fn alt_enter_lists_fixes_and_applies_the_chosen_edit() {
    let swap = json!({"title": "Swap operands", "kind": "refactor", "command": {"title": "Swap", "command": "clangd.applyTweak", "arguments": []}});
    let (_, _, mut a) = actions_app("actions", json!([swap, include_fix()]), json!({}));
    key(&mut a, KeyCode::Enter, M::ALT);
    assert!(pump(&mut a, |a| matches!(a.overlay, Overlay::Pick(_))));
    assert_eq!(pick_rows(&a), vec!["Include <stdio.h> for symbol printf", "Swap operands"]);
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(text(&a), format!("#include <stdio.h>\n{PRINTF_C}"));
    ctrl(&mut a, 'z');
    assert_eq!(text(&a), PRINTF_C, "a fix is one undo step");
}

#[test]
fn code_action_command_runs_on_the_server() {
    let tweak = json!({"title": "Extract", "kind": "refactor",
                       "command": {"title": "Extract", "command": "clangd.applyTweak", "arguments": [{"tweakID": "X"}]}});
    let then = json!({"workspace/executeCommand": {"method": "workspace/applyEdit",
        "params": {"edit": {"changes": {"$URI": [{"range": lsp_range(1, 11, 14), "newText": "msg"}]}}}}});
    let (_, rec, mut a) = actions_app("actions-cmd", json!([tweak]), then);
    key(&mut a, KeyCode::Enter, M::ALT);
    assert!(pump(&mut a, |a| matches!(a.overlay, Overlay::Pick(_))));
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(pump(&mut a, |a| text(a).contains("printf(msg);")), "{:?}", text(&a));
    assert!(recorded(&rec).contains("workspace/executeCommand"));
}

#[test]
fn stale_code_actions_are_dropped_and_empty_lists_say_so() {
    let (_, _, mut a) = actions_app("actions-stale", json!([include_fix()]), json!({}));
    key(&mut a, KeyCode::Enter, M::ALT);
    insert(&mut a, " ");
    pump(&mut a, |_| false);
    assert!(matches!(a.overlay, Overlay::None), "the caret moved: no list");

    let (_, _, mut b) = actions_app("actions-none", json!([]), json!({}));
    key(&mut b, KeyCode::Enter, M::ALT);
    assert!(pump(&mut b, |a| a.status().is_some_and(|s| s.contains("Keine Aktionen"))));
}

#[test]
fn code_action_chosen_after_the_file_changed_does_nothing() {
    let fix = json!({"title": "Use puts", "kind": "quickfix",
                     "edit": {"changes": {"$URI": [{"range": lsp_range(1, 4, 10), "newText": "puts"}]}}});
    let (d, _, mut a) = actions_app("actions-reload", json!([fix]), json!({}));
    key(&mut a, KeyCode::Enter, M::ALT);
    assert!(pump(&mut a, |a| matches!(a.overlay, Overlay::Pick(_))));
    // While the list is open the file changes on disk and is reloaded.
    let changed = "int main(void) {\n    return 0;\n}\n";
    fs::write(d.join("a.c"), changed).unwrap();
    a.reload(0);
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(text(&a), changed, "the fix was made for the old text");
}

#[test]
fn diagnostics_for_another_document_version_are_dropped() {
    let d = tmp("diag-stale");
    fs::write(d.join("a.c"), "int x;\n").unwrap();
    let diags = json!({"diagnostics": [{"range": lsp_range(0, 4, 5), "severity": 1, "message": "boom"}],
                       "diagnostics_version": 77});
    let (rec, mut a) = lsp_app_at(&d, diags);
    assert!(pump(&mut a, |_| recorded(&rec).contains("didOpen")));
    pump(&mut a, |a| !a.docs[0].diags.is_empty());
    assert!(a.docs[0].diags.is_empty(), "positions of version 77 do not fit version 0");
}

#[test]
fn problems_window_lists_diagnostics_and_jumps() {
    let d = tmp("problems");
    fs::write(d.join("a.c"), "int x;\nint y;").unwrap();
    let diags = json!({"diagnostics": [
        {"range": lsp_range(1, 4, 5), "severity": 2, "message": "unused variable 'y'"},
        {"range": lsp_range(0, 4, 5), "severity": 1, "message": "use of undeclared identifier 'x'"}]});
    let (_, mut a) = lsp_app_at(&d, diags);
    assert!(pump(&mut a, |a| a.docs[0].diags.len() == 2));
    a.docs[0].doc.set_sels(Selections::caret(0));
    key(&mut a, KeyCode::Char('6'), M::ALT);
    assert!(a.problems.as_ref().is_some_and(|p| p.focused));
    let mut term = Terminal::new(TestBackend::new(60, 12)).unwrap();
    term.draw(|f| a.render(f)).unwrap();
    let screen = myde_tui::buffer_lines(term.backend().buffer()).join("\n");
    assert!(screen.contains("Problems: a.c") && screen.contains("1:5  use of undeclared identifier 'x'"), "{screen}");

    typ(&mut a, "zz");
    key(&mut a, KeyCode::Tab, M::NONE);
    a.handle_event(Event::Paste("pasted".into()));
    a.after_event();
    assert_eq!(text(&a), "int x;\nint y;", "the focused panel never edits");

    key(&mut a, KeyCode::Down, M::NONE);
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(sel(&a), (11, 11), "jumped to the warning in line 2");
    assert!(a.problems.as_ref().is_some_and(|p| !p.focused), "focus back in the editor, panel stays");
    ch(&mut a, 'q');
    assert!(text(&a).contains('q'), "editor has the focus again");

    key(&mut a, KeyCode::Char('6'), M::ALT);
    assert!(a.problems.as_ref().is_some_and(|p| p.focused));
    key(&mut a, KeyCode::Esc, M::NONE);
    assert!(a.problems.as_ref().is_some_and(|p| !p.focused));
    key(&mut a, KeyCode::Char('6'), M::ALT);
    key(&mut a, KeyCode::Char('6'), M::ALT);
    assert!(a.problems.is_none(), "Alt+6 on the focused panel closes it");
    key(&mut a, KeyCode::Char('6'), M::ALT);
    key(&mut a, KeyCode::Esc, M::SHIFT);
    assert!(a.problems.is_none(), "Shift+Esc closes");
}

#[test]
fn error_messages_and_quick_doc_copy_with_ctrl_c() {
    let d = tmp("copy-errors");
    fs::write(d.join("a.c"), "int x;\nint y;\n").unwrap();
    let diags = json!({"diagnostics": [
        {"range": lsp_range(1, 4, 5), "severity": 2, "message": "unused variable 'y'"},
        {"range": lsp_range(0, 4, 5), "severity": 1, "message": "use of undeclared identifier 'x'\nnote: second line"}]});
    let (_, mut a) = lsp_app_at(&d, diags);
    assert!(pump(&mut a, |a| a.docs[0].diags.len() == 2));

    // Problems panel: the selected entry, compiler style.
    a.docs[0].doc.set_sels(Selections::caret(0));
    key(&mut a, KeyCode::Char('6'), M::ALT);
    key(&mut a, KeyCode::Down, M::NONE);
    ctrl(&mut a, 'c');
    assert_eq!(a.clipboard.get().0, "a.c:2:5: Warnung: unused variable 'y'");
    assert!(a.problems.as_ref().is_some_and(|p| p.focused), "the panel keeps the focus");
    key(&mut a, KeyCode::Esc, M::NONE);
    assert_eq!(text(&a), "int x;\nint y;\n");

    // Ctrl+F1: the full message at the caret in a popup; Ctrl+C copies it, the popup stays.
    a.docs[0].doc.set_sels(Selections::caret(4));
    key(&mut a, KeyCode::F(1), M::CONTROL);
    let Overlay::Doc(dc) = &a.overlay else { panic!("error description expected") };
    assert_eq!(dc.lines, ["Fehler · Zeile 1, Spalte 5", "use of undeclared identifier 'x'", "note: second line"]);
    ctrl(&mut a, 'c');
    assert_eq!(a.clipboard.get().0, "Fehler · Zeile 1, Spalte 5\nuse of undeclared identifier 'x'\nnote: second line");
    assert!(matches!(a.overlay, Overlay::Doc(_)), "still open after copying");
    key(&mut a, KeyCode::Esc, M::NONE);
    assert!(matches!(a.overlay, Overlay::None));
    assert_eq!(text(&a), "int x;\nint y;\n", "nothing was edited");

    // A line without errors: a hint instead of a popup.
    a.docs[0].doc.set_sels(Selections::caret(14));
    a.set_status("ok");
    key(&mut a, KeyCode::F(1), M::CONTROL);
    assert!(matches!(a.overlay, Overlay::None));
    assert_eq!(a.status(), Some("Kein Fehler am Caret"));

    // Quick-Doc and messages copy the same way.
    a.overlay = Overlay::Doc(myde::overlay::DocState::new(
        "printf",
        vec!["int printf(const char *format, ...);".into(), "writes output".into()],
    ));
    ctrl(&mut a, 'c');
    assert_eq!(a.clipboard.get().0, "int printf(const char *format, ...);\nwrites output");
    assert!(matches!(a.overlay, Overlay::Doc(_)));
    a.overlay = Overlay::Message("x = 42".into());
    ctrl(&mut a, 'c');
    assert_eq!(a.clipboard.get().0, "x = 42");
    assert!(matches!(a.overlay, Overlay::Message(_)), "the message stays open");
}

fn mouse_at(a: &mut App, kind: MouseEventKind, column: u16, row: u16) {
    a.handle_event(Event::Mouse(MouseEvent { kind, column, row, modifiers: M::NONE }));
    a.after_event();
}

/// Screen position (column, row) of `needle` after drawing the frame.
fn find_on_screen(a: &mut App, needle: &str) -> (u16, u16) {
    let mut t = Terminal::new(TestBackend::new(80, 24)).unwrap();
    t.draw(|f| a.render(f)).unwrap();
    let rows = myde_tui::buffer_lines(t.backend().buffer());
    let (y, line) = rows.iter().enumerate().find(|(_, r)| r.contains(needle)).unwrap_or_else(|| panic!("{rows:#?}"));
    let x = line[..line.find(needle).unwrap()].chars().count();
    (x as u16, y as u16)
}

#[test]
fn doc_popup_marks_text_with_keys_and_mouse() {
    let (_, mut a) = file("doc-mark", "x\n");
    let lines = vec!["error: use of undeclared identifier 'foo'".to_string(), "note: here".to_string()];
    a.overlay = Overlay::Doc(myde::overlay::DocState::new("Fehlerbeschreibung", lines));

    // Shift+→ marks from the first visible line, Ctrl+C copies only that.
    for _ in 0..5 {
        key(&mut a, KeyCode::Right, M::SHIFT);
    }
    ctrl(&mut a, 'c');
    assert_eq!(a.clipboard.get().0, "error");
    key(&mut a, KeyCode::Down, M::SHIFT);
    ctrl(&mut a, 'c');
    assert_eq!(a.clipboard.get().0, "error: use of undeclared identifier 'foo'\nnote:");
    key(&mut a, KeyCode::Esc, M::NONE);
    assert!(matches!(&a.overlay, Overlay::Doc(d) if d.sel.is_none()), "first Esc drops the mark");
    ctrl(&mut a, 'c');
    assert!(a.clipboard.get().0.ends_with("note: here"), "without a mark: everything");

    // Mouse: drag over "use of", double click on "foo".
    let (x, y) = find_on_screen(&mut a, "use of");
    mouse_at(&mut a, MouseEventKind::Down(MouseButton::Left), x, y);
    mouse_at(&mut a, MouseEventKind::Drag(MouseButton::Left), x + 6, y);
    mouse_at(&mut a, MouseEventKind::Up(MouseButton::Left), x + 6, y);
    ctrl(&mut a, 'c');
    assert_eq!(a.clipboard.get().0, "use of");
    let (fx, fy) = find_on_screen(&mut a, "foo");
    std::thread::sleep(std::time::Duration::from_millis(450)); // no triple click with the press above
    mouse_at(&mut a, MouseEventKind::Down(MouseButton::Left), fx + 1, fy);
    mouse_at(&mut a, MouseEventKind::Up(MouseButton::Left), fx + 1, fy);
    mouse_at(&mut a, MouseEventKind::Down(MouseButton::Left), fx + 1, fy);
    mouse_at(&mut a, MouseEventKind::Up(MouseButton::Left), fx + 1, fy);
    ctrl(&mut a, 'c');
    assert_eq!(a.clipboard.get().0, "foo");
    let (sx, sy) = find_on_screen(&mut a, "Ctrl+C kopiert Markierung");
    assert!(sx > 0 && sy > 0);

    // Ctrl+A marks everything; Esc twice closes.
    ctrl(&mut a, 'a');
    ctrl(&mut a, 'c');
    assert_eq!(a.clipboard.get().0, "error: use of undeclared identifier 'foo'\nnote: here");
    key(&mut a, KeyCode::Esc, M::NONE);
    key(&mut a, KeyCode::Esc, M::NONE);
    assert!(matches!(a.overlay, Overlay::None));
    assert_eq!(text(&a), "x\n", "nothing typed into the file");
}

fn sem_legend_caps() -> Value {
    json!({"positionEncoding": "utf-32", "semanticTokensProvider": {"full": true, "legend": {
        "tokenTypes": ["variable", "function", "macro"], "tokenModifiers": ["declaration", "globalScope"]}}})
}

#[test]
fn semantic_tokens_color_and_follow_edits() {
    let d = tmp("semantic");
    fs::write(d.join("a.c"), "int total;\nint f(void);\n").unwrap();
    // total: global variable (0,4,5); f: function (1,4,1); a bogus token beyond the line end is clamped.
    let data = json!({"data": [0, 4, 5, 0, 2, 1, 4, 1, 1, 1, 0, 20, 9, 2, 0]});
    let (_, mut a) =
        lsp_app_at(&d, json!({"capabilities": sem_legend_caps(), "textDocument/semanticTokens/full": data}));
    assert_eq!(a.lsp.legend_of(&a.docs[0].doc.path).unwrap().0.len(), 3);
    a.tick(Instant::now() + Duration::from_secs(1));
    assert!(pump(&mut a, |a| !a.docs[0].sem.is_empty()));
    assert_eq!(a.docs[0].sem[0], (4, 9, myde_core::lexer::Sem::GlobalVar));
    assert_eq!(a.docs[0].sem[1], (15, 16, myde_core::lexer::Sem::Function));
    assert_eq!(a.docs[0].sem.len(), 2, "unknown kinds and empty ranges are skipped");
    a.docs[0].doc.set_sels(Selections::caret(0));
    insert(&mut a, "//\n");
    assert_eq!(a.docs[0].sem[0], (7, 12, myde_core::lexer::Sem::GlobalVar), "shifted with the edit");
    let mut term = Terminal::new(TestBackend::new(30, 6)).unwrap();
    term.draw(|f| a.render(f)).unwrap();
    let t = myde_tui::theme::Theme::darcula();
    assert_eq!(term.backend().buffer()[(3 + 4, 2)].fg, t.sem(myde_core::lexer::Sem::GlobalVar).0);
}

#[test]
fn semantic_tokens_and_hints_past_the_last_line_are_dropped() {
    let d = tmp("semantic-past");
    fs::write(d.join("a.c"), "int total;").unwrap();
    // A function token in line 5 of a one-line file (an answer for a longer text).
    let data = json!({"data": [5, 0, 3, 1, 0]});
    let mut caps = sem_legend_caps();
    caps["inlayHintProvider"] = json!(true);
    let hints = json!([{"position": {"line": 5, "character": 0}, "label": "n:", "kind": 2}]);
    let (_, mut a) = lsp_app_at(
        &d,
        json!({"capabilities": caps, "textDocument/semanticTokens/full": data, "textDocument/inlayHint": hints}),
    );
    a.tick(Instant::now() + Duration::from_secs(1));
    assert!(pump(&mut a, |a| a.docs[0].sem_version.is_some() && a.docs[0].inlay_version.is_some()));
    assert!(a.docs[0].sem.is_empty(), "{:?}", a.docs[0].sem);
    assert!(a.docs[0].inlays.is_empty(), "{:?}", a.docs[0].inlays);
}

#[test]
fn ctrl_w_uses_clangd_selection_ranges() {
    let d = tmp("selrange");
    fs::write(d.join("a.c"), "x = add(1, 2) * 3;").unwrap();
    let ranges = json!([{"range": lsp_range(0, 4, 7), "parent": {"range": lsp_range(0, 4, 13),
                         "parent": {"range": lsp_range(0, 4, 17), "parent": {"range": lsp_range(0, 0, 18)}}}}]);
    let (_, mut a) = lsp_app_at(&d, json!({"textDocument/selectionRange": ranges}));
    a.docs[0].doc.set_sels(Selections::caret(5));
    ctrl(&mut a, 'w');
    assert_eq!(sel(&a), (4, 7), "first press: word, immediately");
    assert!(pump(&mut a, |a| a.docs[0].lsp_ranges.is_some()));
    ctrl(&mut a, 'w');
    assert_eq!(sel(&a), (4, 13));
    ctrl(&mut a, 'w');
    assert_eq!(sel(&a), (4, 17));
    key(&mut a, KeyCode::Char('w'), M::CONTROL | M::SHIFT);
    assert_eq!(sel(&a), (4, 13), "Ctrl+Shift+W goes back");
}

#[test]
fn real_clangd_usages_rename_fix_and_colors() {
    if !clangd_available() {
        eprintln!("clangd fehlt – Test übersprungen");
        return;
    }
    let d = tmp("real-m2b");
    let src = "int add(int a, int b) { return a + b; }\nint main(void) {\n    int total = add(1, 2);\n    printf(\"%d\", total);\n    return total;\n}\n";
    fs::write(d.join("main.c"), src).unwrap();
    let mut a = App::new(Options {
        files: vec![d.join("main.c")],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    let ready = |a: &App| a.lsp.is_ready() && a.docs[0].diags.iter().any(|g| g.message.contains("printf"));
    let wait = |a: &mut App, cond: &dyn Fn(&App) -> bool| (0..30).any(|_| pump(a, cond));
    assert!(wait(&mut a, &ready), "clangd liefert Diagnosen");

    // Usages of `total`.
    let total = a.docs[0].doc.rope().line_to_char(2) + 9;
    a.docs[0].doc.set_sels(Selections::caret(total));
    key(&mut a, KeyCode::F(7), M::ALT);
    assert!(wait(&mut a, &|a| matches!(a.overlay, Overlay::Pick(_))));
    assert_eq!(pick_rows(&a).len(), 3, "{:?}", pick_rows(&a));
    key(&mut a, KeyCode::Esc, M::NONE);

    // Rename total → sum, in place.
    key(&mut a, KeyCode::F(6), M::SHIFT);
    assert!(wait(&mut a, &|a| a.docs[0].rename.is_some()));
    assert_eq!(a.docs[0].doc.sels().len(), 3, "all three places are linked");
    typ(&mut a, "sum");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(text(&a).contains("int sum = add(1, 2);"), "{}", text(&a));
    assert!(text(&a).contains("printf(\"%d\", sum);") && text(&a).contains("return sum;"));

    // Alt+Enter on the printf line: include fix.
    let line3 = a.docs[0].doc.rope().line_to_char(3) + 6;
    a.docs[0].doc.set_sels(Selections::caret(line3));
    assert!(wait(&mut a, &|a| a.docs[0].diags.iter().any(|g| g.message.contains("printf"))));
    key(&mut a, KeyCode::Enter, M::ALT);
    assert!(wait(&mut a, &|a| pick_rows(a).iter().any(|r| r.contains("stdio.h"))), "{:?}", pick_rows(&a));
    let idx = pick_rows(&a).iter().position(|r| r.contains("stdio.h")).unwrap();
    for _ in 0..idx {
        key(&mut a, KeyCode::Down, M::NONE);
    }
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(text(&a).starts_with("#include <stdio.h>\n"), "{}", text(&a));

    // Semantic tokens: `add` is a function.
    let mut colored = false;
    for _ in 0..30 {
        a.tick(Instant::now() + Duration::from_secs(1));
        if pump(&mut a, |a| a.docs[0].sem.iter().any(|s| s.2 == myde_core::lexer::Sem::Function)) {
            colored = true;
            break;
        }
    }
    assert!(colored, "semantic tokens arrive");
}

// ---- M2b-2 review findings ----

#[test]
fn server_edit_after_further_typing_is_refused() {
    let tweak = json!({"title": "Extract", "kind": "refactor",
                       "command": {"title": "Extract", "command": "clangd.applyTweak", "arguments": [{"tweakID": "X"}]}});
    let then = json!({"workspace/executeCommand": {"method": "workspace/applyEdit",
        "params": {"edit": {"changes": {"$URI": [{"range": lsp_range(1, 11, 14), "newText": "msg"}]}}}}});
    let (_, rec, mut a) = actions_app("actions-cmd-stale", json!([tweak]), then);
    key(&mut a, KeyCode::Enter, M::ALT);
    assert!(pump(&mut a, |a| matches!(a.overlay, Overlay::Pick(_))));
    key(&mut a, KeyCode::Enter, M::NONE);
    typ(&mut a, "ab");
    assert!(pump(&mut a, |_| recorded(&rec).contains("response\t")));
    assert_eq!(text(&a), "int main(void) {\n    pabrintf(\"x\");\n}\n", "the late edit is not applied");
    assert!(recorded(&rec).contains("\"applied\":false"), "{}", recorded(&rec));
    assert!(a.status().unwrap().contains("geändert"));
}

#[test]
fn focused_problems_panel_blocks_reformat() {
    let d = tmp("problems-format-dir");
    let fmt = fake_format(&d, &xml(&[(0, 0, "// formatted&#10;")]));
    let (_, mut a) = format_app("problems-format", "int x;\n", &fmt);
    key(&mut a, KeyCode::Char('l'), M::CONTROL | M::ALT);
    assert_eq!(text(&a), "// formatted\nint x;\n", "the stand-in formats outside the panel");
    ctrl(&mut a, 'z');
    key(&mut a, KeyCode::Char('6'), M::ALT);
    key(&mut a, KeyCode::Char('l'), M::CONTROL | M::ALT);
    assert_eq!(text(&a), "int x;\n");
}

#[test]
fn ctrl_w_asks_clangd_again_at_a_new_place() {
    let d = tmp("selrange-2");
    fs::write(d.join("a.c"), "x = add(1, 2) * 3;\ny = add(3, 4);").unwrap();
    let ranges = json!([{"range": lsp_range(0, 4, 7), "parent": {"range": lsp_range(0, 4, 13)}}]);
    let (rec, mut a) = lsp_app_at(&d, json!({"textDocument/selectionRange": ranges}));
    a.docs[0].doc.set_sels(Selections::caret(5));
    ctrl(&mut a, 'w');
    assert!(pump(&mut a, |a| a.docs[0].lsp_ranges.is_some()));
    key(&mut a, KeyCode::Down, M::NONE);
    ctrl(&mut a, 'w');
    assert!(pump(&mut a, |_| recorded(&rec).matches("textDocument/selectionRange").count() == 2), "{}", recorded(&rec));
}
// ---- M3a: search popup ----

use myde::goto::GotoTab;

fn goto_names(a: &App) -> Vec<String> {
    match &a.overlay {
        Overlay::Goto(st) => st.shown.iter().map(|&i| st.items[i].name.clone()).collect(),
        _ => Vec::new(),
    }
}

fn goto_tab(a: &App) -> Option<GotoTab> {
    match &a.overlay {
        Overlay::Goto(st) => Some(st.tab),
        _ => None,
    }
}

const MAIN_C: &str = "int main(void) {\n    return 0;\n}\n";

/// A Makefile project: main.c (open), src/free_my_cache.c, src/fmc_old.txt, build output, ignored files.
fn project(name: &str) -> (PathBuf, App) {
    let d = tmp(name);
    fs::write(d.join("Makefile"), "all:\n").unwrap();
    fs::write(d.join("main.c"), MAIN_C).unwrap();
    fs::create_dir_all(d.join("src")).unwrap();
    fs::create_dir_all(d.join("build")).unwrap();
    fs::write(d.join("src/free_my_cache.c"), "void free_my_cache(void) {}\n").unwrap();
    fs::write(d.join("src/fmc_old.txt"), "old\n").unwrap();
    fs::write(d.join("build/free_my_cache.o"), "obj").unwrap();
    fs::write(d.join(".gitignore"), "*.log\nstate/\nconfig/\n").unwrap();
    fs::write(d.join("debug.log"), "log").unwrap();
    let a = app_in(&d, &["main.c"]);
    (d, a)
}

fn ctrl_shift(a: &mut App, c: char) {
    key(a, KeyCode::Char(c), M::CONTROL | M::SHIFT);
}

#[test]
fn goto_file_ranks_initials_and_opens_with_back() {
    let (d, mut a) = project("goto-file");
    ctrl_shift(&mut a, 'n');
    assert_eq!(goto_tab(&a), Some(GotoTab::Files));
    assert_eq!(goto_names(&a)[0], "main.c", "open files first");
    assert!(!goto_names(&a).iter().any(|n| n.ends_with(".o") || n.ends_with(".log")), "{:?}", goto_names(&a));
    typ(&mut a, "fmc");
    assert_eq!(goto_names(&a), vec!["free_my_cache.c", "fmc_old.txt"]);
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(matches!(a.overlay, Overlay::None));
    assert_eq!(a.active_doc().unwrap().doc.path, d.join("src/free_my_cache.c"));
    key(&mut a, KeyCode::Left, M::CONTROL | M::ALT);
    assert_eq!(a.active_doc().unwrap().doc.path, d.join("main.c"), "Back returns");
}

#[test]
fn goto_file_with_path_query_and_line() {
    let (d, mut a) = project("goto-line");
    ctrl_shift(&mut a, 'n');
    typ(&mut a, "src/");
    assert_eq!(goto_names(&a), vec!["fmc_old.txt", "free_my_cache.c"]);
    for _ in 0..4 {
        key(&mut a, KeyCode::Backspace, M::NONE);
    }
    typ(&mut a, "main.c:3");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(a.active_doc().unwrap().doc.path, d.join("main.c"));
    assert_eq!(sel(&a), (31, 31), "start of line 3");
    ctrl_shift(&mut a, 'n');
    typ(&mut a, "main.c:4294967297");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(sel(&a).0 > 31, "a huge line number means the end, not line 1: {:?}", sel(&a));
}

#[test]
fn goto_file_that_vanished_says_so() {
    let (d, mut a) = project("goto-gone");
    ctrl_shift(&mut a, 'n');
    typ(&mut a, "free");
    fs::remove_file(d.join("src/free_my_cache.c")).unwrap();
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(a.docs.len(), 1);
    assert!(a.status().unwrap().contains("gibt es nicht mehr"), "{:?}", a.status());
}

#[test]
fn goto_without_hits_and_esc_change_nothing() {
    let (_, mut a) = project("goto-empty");
    ctrl_shift(&mut a, 'n');
    typ(&mut a, "zzzz");
    assert!(goto_names(&a).is_empty());
    for k in [KeyCode::Up, KeyCode::Down, KeyCode::PageDown, KeyCode::PageUp, KeyCode::Enter] {
        key(&mut a, k, M::NONE);
    }
    assert!(matches!(a.overlay, Overlay::None), "Enter without a hit closes the popup");
    ctrl_shift(&mut a, 'n');
    key(&mut a, KeyCode::Esc, M::NONE);
    assert!(matches!(a.overlay, Overlay::None));
    assert_eq!(text(&a), MAIN_C, "nothing was typed into the file");
}

#[test]
fn goto_click_opens_the_hit() {
    let (d, mut a) = project("goto-click");
    ctrl_shift(&mut a, 'n');
    typ(&mut a, "fmc");
    let mut term = Terminal::new(TestBackend::new(80, 20)).unwrap();
    term.draw(|f| a.render(f)).unwrap();
    let lines = myde_tui::buffer_lines(term.backend().buffer());
    let y = lines.iter().position(|l| l.contains("fmc_old.txt")).unwrap();
    let x = lines[y][..lines[y].find("fmc_old").unwrap()].chars().count() as u16;
    a.handle_event(Event::Mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: x,
        row: y as u16,
        modifiers: M::NONE,
    }));
    assert_eq!(a.active_doc().unwrap().doc.path, d.join("src/fmc_old.txt"));
}
/// main.c (open), geo.h, geo.c and an unreadable file in a Makefile project.
fn symbol_project(name: &str) -> (PathBuf, App) {
    let d = tmp(name);
    fs::write(d.join("Makefile"), "all:\n").unwrap();
    fs::write(d.join(".gitignore"), "state/\nconfig/\n").unwrap();
    fs::write(
        d.join("geo.h"),
        "typedef struct point { int x, y; } Point;\nint area(Point p);\n#define MAX_POINTS 64\n",
    )
    .unwrap();
    fs::write(
        d.join("geo.c"),
        "#include \"geo.h\"\nint area(Point p) {\n    return p.x * p.y;\n}\nint points_used = 0;\n",
    )
    .unwrap();
    fs::write(d.join("broken.c"), [0xff, 0xfe, b'{']).unwrap();
    fs::write(d.join("main.c"), MAIN_C).unwrap();
    let a = app_in(&d, &["main.c"]);
    (d, a)
}

#[test]
fn goto_class_lists_only_types() {
    let (d, mut a) = symbol_project("goto-class");
    ctrl(&mut a, 't');
    assert_eq!(goto_tab(&a), Some(GotoTab::Types));
    assert_eq!(goto_names(&a), vec!["Point", "point"]);
    typ(&mut a, "poi");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(a.active_doc().unwrap().doc.path, d.join("geo.h"));
    assert_eq!(sel(&a), (35, 35), "at the name Point");
}

#[test]
fn goto_symbol_finds_functions_macros_globals_and_unsaved_code() {
    let (d, mut a) = symbol_project("goto-symbol");
    insert(&mut a, "int fresh_helper(void) { return 1; }\n");
    key(&mut a, KeyCode::Char('n'), M::CONTROL | M::SHIFT | M::ALT);
    assert_eq!(goto_tab(&a), Some(GotoTab::Symbols));
    let all = goto_names(&a);
    for n in ["MAX_POINTS", "Point", "area", "fresh_helper", "main", "points_used"] {
        assert!(all.contains(&n.to_string()), "{n} missing in {all:?}");
    }
    assert_eq!(all.iter().filter(|n| *n == "area").count(), 1, "prototype dropped: {all:?}");
    typ(&mut a, "ptsu");
    assert_eq!(goto_names(&a), vec!["points_used"]);
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(a.active_doc().unwrap().doc.path, d.join("geo.c"));
    assert_eq!(a.active_doc().unwrap().doc.rope().char_to_line(sel(&a).0), 4);
}

#[test]
fn find_action_shows_shortcuts_and_runs_the_action() {
    let (_, mut a) = project("goto-action");
    ctrl_shift(&mut a, 'a');
    assert_eq!(goto_tab(&a), Some(GotoTab::Actions));
    typ(&mut a, "reformat code");
    let Overlay::Goto(st) = &a.overlay else { panic!("no popup") };
    let first = st.current().unwrap();
    assert_eq!((first.name.as_str(), first.detail.as_str()), ("Reformat Code", "Ctrl+Alt+L"));
    for _ in 0.."reformat code".len() {
        key(&mut a, KeyCode::Backspace, M::NONE);
    }
    typ(&mut a, "goto line");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(matches!(a.overlay, Overlay::GotoLine(_)), "the action ran after the popup closed");
}

#[test]
fn find_action_finds_actions_by_their_shortcut() {
    let (_, mut a) = project("goto-action-key");
    ctrl_shift(&mut a, 'a');
    typ(&mut a, "ctrl alt l");
    let Overlay::Goto(st) = &a.overlay else { panic!("no popup") };
    assert_eq!(st.current().map(|i| i.name.as_str()), Some("Reformat Code"));
    for _ in 0.."ctrl alt l".len() {
        key(&mut a, KeyCode::Backspace, M::NONE);
    }
    typ(&mut a, "ctrl+#");
    let Overlay::Goto(st) = &a.overlay else { panic!("no popup") };
    let first = st.current().unwrap();
    assert_eq!(
        (first.name.as_str(), first.detail.as_str()),
        ("Comment By Line Comment", "Ctrl+#"),
        "a later shortcut that matched is the one shown"
    );
}

#[test]
fn search_everywhere_tabs_and_all() {
    let (_, mut a) = symbol_project("goto-all");
    ctrl_shift(&mut a, 'a');
    key(&mut a, KeyCode::Tab, M::NONE);
    assert_eq!(goto_tab(&a), Some(GotoTab::All), "Actions → All (wraps)");
    typ(&mut a, "area");
    let names = goto_names(&a);
    assert!(names.contains(&"area".to_string()), "{names:?}");
    key(&mut a, KeyCode::Tab, M::NONE);
    assert_eq!(goto_tab(&a), Some(GotoTab::Types));
    assert!(matches!(&a.overlay, Overlay::Goto(st) if st.field.text == "area"), "the query is kept");
    key(&mut a, KeyCode::BackTab, M::SHIFT);
    assert_eq!(goto_tab(&a), Some(GotoTab::All));
    ctrl_shift(&mut a, 'a');
    assert_eq!(goto_tab(&a), Some(GotoTab::All), "keys go to the popup, not to the keymap");
    for _ in 0..4 {
        key(&mut a, KeyCode::Backspace, M::NONE);
    }
    typ(&mut a, "geo.c");
    assert_eq!(goto_names(&a)[0], "geo.c", "files are in All too");
}

#[test]
fn recent_files_preselect_the_previous_file_and_survive_a_restart() {
    let d = tmp("recent");
    for f in ["a.c", "b.c", "c.c"] {
        fs::write(d.join(f), "").unwrap();
    }
    let mut a = app_in(&d, &["a.c"]);
    a.open(&d.join("b.c"));
    a.open(&d.join("c.c"));
    ctrl(&mut a, 'e');
    assert_eq!(goto_tab(&a), Some(GotoTab::Recent));
    assert_eq!(goto_names(&a), vec!["c.c", "b.c", "a.c"]);
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(a.active_doc().unwrap().doc.path, d.join("b.c"), "Ctrl+E Enter goes back to the previous file");
    drop(a);
    fs::remove_file(d.join("a.c")).unwrap();
    let mut b = app_in(&d, &["c.c"]);
    ctrl(&mut b, 'e');
    assert_eq!(goto_names(&b), vec!["c.c", "b.c"], "kept across restarts, missing files left out");
}

const GEO_C: &str = "struct point {\n    int x;\n    int y;\n};\nint add(int a, int b) {\n    return a + b;\n}\nint main(void) {\n    return add(1, 2);\n}\n";

fn structure_script() -> Value {
    json!({"textDocument/documentSymbol": [
        {"name": "point", "kind": 23, "range": lsp_range(0, 0, 1), "selectionRange": lsp_range(0, 7, 12),
         "children": [{"name": "x", "kind": 8, "range": lsp_range(1, 4, 10), "selectionRange": lsp_range(1, 8, 9)},
                      {"name": "y", "kind": 8, "range": lsp_range(2, 4, 10), "selectionRange": lsp_range(2, 8, 9)}]},
        {"name": "add", "detail": "int (int, int)", "kind": 12, "range": lsp_range(4, 0, 1), "selectionRange": lsp_range(4, 4, 7)},
        {"name": "main", "detail": "int (void)", "kind": 12, "range": lsp_range(7, 0, 1), "selectionRange": lsp_range(7, 4, 8)}]})
}

#[test]
fn file_structure_from_clangd_preselects_the_symbol_at_the_caret() {
    let d = tmp("structure");
    fs::write(d.join("a.c"), GEO_C).unwrap();
    let (_, mut a) = lsp_app_at(&d, structure_script());
    let caret = a.docs[0].doc.rope().line_to_char(8) + 6;
    a.docs[0].doc.set_sels(Selections::caret(caret));
    key(&mut a, KeyCode::F(12), M::CONTROL);
    assert!(pump(&mut a, |a| goto_tab(a) == Some(GotoTab::Structure)));
    assert_eq!(goto_names(&a), vec!["point", "  x", "  y", "add", "main"]);
    let Overlay::Goto(st) = &a.overlay else { panic!("no popup") };
    let cur = st.current().unwrap();
    assert_eq!((cur.name.as_str(), cur.detail.as_str()), ("main", "int (void)"), "the symbol around the caret");
    typ(&mut a, "ad");
    key(&mut a, KeyCode::Enter, M::NONE);
    let add = a.docs[0].doc.rope().line_to_char(4) + 4;
    assert_eq!(sel(&a), (add, add));
}

#[test]
fn late_file_structure_is_dropped() {
    let d = tmp("structure-late");
    fs::write(d.join("a.c"), GEO_C).unwrap();
    let (_, mut a) = lsp_app_at(&d, structure_script());
    key(&mut a, KeyCode::F(12), M::CONTROL);
    ch(&mut a, 'x');
    pump(&mut a, |_| false);
    assert!(goto_tab(&a).is_none(), "the user typed meanwhile");
}

#[test]
fn file_structure_without_clangd_uses_the_scanner() {
    let (_, mut a) = file("structure-off", GEO_C);
    let caret = a.docs[0].doc.rope().line_to_char(5);
    a.docs[0].doc.set_sels(Selections::caret(caret));
    key(&mut a, KeyCode::F(12), M::CONTROL);
    assert_eq!(goto_names(&a), vec!["point", "add", "main"]);
    let Overlay::Goto(st) = &a.overlay else { panic!("no popup") };
    assert_eq!(st.current().unwrap().name, "add");
    assert!(!GotoTab::CYCLE.contains(&st.tab), "no tabs here");
}

#[test]
fn real_clangd_file_structure() {
    if !clangd_available() {
        eprintln!("clangd fehlt – Test übersprungen");
        return;
    }
    let d = tmp("real-structure");
    fs::write(d.join("geo.c"), GEO_C).unwrap();
    let mut a = App::new(Options {
        files: vec![d.join("geo.c")],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    let wait = |a: &mut App, cond: &dyn Fn(&App) -> bool| (0..30).any(|_| pump(a, cond));
    assert!(wait(&mut a, &|a| a.lsp.is_ready()));
    key(&mut a, KeyCode::F(12), M::CONTROL);
    assert!(wait(&mut a, &|a| goto_tab(a) == Some(GotoTab::Structure)));
    let names = goto_names(&a);
    for n in ["point", "  x", "add", "main"] {
        assert!(names.contains(&n.to_string()), "{n} missing in {names:?}");
    }
}

use ratatui::crossterm::event::{KeyEventKind, ModifierKeyCode};

fn modifier(a: &mut App, m: ModifierKeyCode, kind: KeyEventKind) {
    let mut ev = KeyEvent::new(KeyCode::Modifier(m), M::SHIFT);
    ev.kind = kind;
    a.handle_event(Event::Key(ev));
}

fn shift_tap(a: &mut App) {
    modifier(a, ModifierKeyCode::LeftShift, KeyEventKind::Press);
    modifier(a, ModifierKeyCode::LeftShift, KeyEventKind::Release);
}

#[test]
fn double_shift_opens_search_everywhere() {
    let (_, mut a) = project("double-shift");
    shift_tap(&mut a);
    assert!(goto_tab(&a).is_none());
    shift_tap(&mut a);
    assert_eq!(goto_tab(&a), Some(GotoTab::All));
}

#[test]
fn shift_with_a_key_between_or_too_slow_is_no_double_shift() {
    let (_, mut a) = project("double-shift-no");
    shift_tap(&mut a);
    key(&mut a, KeyCode::Char('A'), M::SHIFT);
    shift_tap(&mut a);
    assert!(goto_tab(&a).is_none(), "a key in between");
    assert!(text(&a).starts_with('A'));
    a.last_shift = Some(Instant::now() - Duration::from_millis(400));
    shift_tap(&mut a);
    assert!(goto_tab(&a).is_none(), "too slow");
    modifier(&mut a, ModifierKeyCode::LeftControl, KeyEventKind::Press);
    shift_tap(&mut a);
    assert!(goto_tab(&a).is_none(), "another modifier in between");
}

#[test]
fn lone_modifiers_change_nothing() {
    let (_, mut a) = project("modifiers");
    a.set_status("Hallo");
    shift_tap(&mut a);
    modifier(&mut a, ModifierKeyCode::LeftAlt, KeyEventKind::Press);
    assert_eq!(a.status(), Some("Hallo"), "status kept");
    key(&mut a, KeyCode::Char('6'), M::ALT | M::SHIFT);
    let prefix = a.status().map(str::to_string);
    shift_tap(&mut a);
    assert_eq!(a.status().map(str::to_string), prefix, "a chord prefix stays armed");
    a.overlay = Overlay::Message("Text".into());
    shift_tap(&mut a);
    assert!(matches!(a.overlay, Overlay::Message(_)), "dialogs stay open");
    assert_eq!(text(&a), MAIN_C, "nothing typed");
}

use ratatui::crossterm::event::KeyEventState;

fn caps(a: &mut App, code: KeyCode, mods: M) {
    let mut ev = KeyEvent::new(code, mods);
    ev.state = KeyEventState::CAPS_LOCK;
    a.handle_event(Event::Key(ev));
    a.after_event();
}

#[test]
fn caps_lock_types_capitals_but_keeps_shortcuts() {
    let (_, mut a) = file("capslock", "");
    // kitty with all keys as escape codes sends the unshifted key plus the Caps Lock state.
    for c in "max".chars() {
        caps(&mut a, KeyCode::Char(c), M::NONE);
    }
    caps(&mut a, KeyCode::Char('_'), M::NONE);
    caps(&mut a, KeyCode::Char('ä'), M::NONE);
    assert_eq!(text(&a), "MAX_Ä");
    caps(&mut a, KeyCode::Char('a'), M::CONTROL);
    assert!(goto_tab(&a).is_none(), "Ctrl+A stays Ctrl+A, not Ctrl+Shift+A");
    assert_eq!(sel(&a), (0, 5), "select all");
}

#[test]
fn lock_and_media_keys_change_nothing() {
    let (_, mut a) = project("lock-keys");
    a.set_status("Hallo");
    for code in [KeyCode::CapsLock, KeyCode::NumLock, KeyCode::ScrollLock, KeyCode::PrintScreen, KeyCode::Pause] {
        key(&mut a, code, M::NONE);
    }
    key(&mut a, KeyCode::Media(ratatui::crossterm::event::MediaKeyCode::RaiseVolume), M::NONE);
    assert_eq!(a.status(), Some("Hallo"));
    a.overlay = Overlay::Message("Achtung".into());
    key(&mut a, KeyCode::CapsLock, M::NONE);
    assert!(matches!(a.overlay, Overlay::Message(_)), "the quit warning stays open");
    assert_eq!(text(&a), MAIN_C);
}

// ---- M3b: mouse wheel ----

fn wheel(a: &mut App, down: bool, col: u16, row: u16) {
    let kind = if down { MouseEventKind::ScrollDown } else { MouseEventKind::ScrollUp };
    a.handle_event(Event::Mouse(MouseEvent { kind, column: col, row, modifiers: M::NONE }));
    a.after_event();
}

fn goto_selected(a: &App) -> usize {
    match &a.overlay {
        Overlay::Goto(st) => st.selected,
        _ => usize::MAX,
    }
}

#[test]
fn wheel_moves_the_popup_selection_and_stops_at_the_ends() {
    let (_, mut a) = project("wheel-goto");
    ctrl_shift(&mut a, 'n');
    let n = goto_names(&a).len();
    assert!(n >= 3, "{:?}", goto_names(&a));
    wheel(&mut a, true, 0, 0); // anywhere: the popup takes the wheel
    assert_eq!(goto_selected(&a), 1);
    wheel(&mut a, false, 0, 0);
    wheel(&mut a, false, 0, 0);
    assert_eq!(goto_selected(&a), 0, "no wrap at the top");
    for _ in 0..n + 3 {
        wheel(&mut a, true, 0, 0);
    }
    assert_eq!(goto_selected(&a), n - 1, "no wrap at the end");
    assert_eq!(a.docs[0].view.top, 0, "the editor did not scroll");
}

#[test]
fn wheel_in_pick_and_completion_lists() {
    use myde::overlay::{PickKind, PickState};
    let (d, mut a) = file("wheel-pick", "int x;\n");
    a.overlay = Overlay::Pick(PickState {
        title: "Usages".into(),
        rows: vec!["a".into(), "b".into(), "c".into()],
        selected: 0,
        kind: PickKind::Usages(vec![]),
    });
    wheel(&mut a, true, 0, 0);
    wheel(&mut a, true, 0, 0);
    wheel(&mut a, true, 0, 0);
    assert!(matches!(&a.overlay, Overlay::Pick(p) if p.selected == 2));
    a.overlay = Overlay::None;
    let item = |l: &str| myde_lsp::protocol::CompletionItem { label: l.into(), ..Default::default() };
    a.completion = Some(myde::completion::CompletionState {
        doc: d.join("a.c"),
        anchor: 0,
        items: vec![item("one"), item("two")],
        shown: vec![0, 1],
        selected: 0,
        waiting: None,
        incomplete: false,
        serverless: false,
    });
    wheel(&mut a, true, 5, 2);
    wheel(&mut a, true, 5, 2);
    assert_eq!(a.completion.as_ref().unwrap().selected, 1);
}

#[test]
fn wheel_scrolls_quick_doc_and_is_swallowed_by_dialogs() {
    let (_, mut a) = file("wheel-doc", &"x\n".repeat(100));
    a.overlay = Overlay::Doc(myde::overlay::DocState::new("doc", (0..50).map(|i| i.to_string()).collect()));
    wheel(&mut a, true, 5, 2);
    assert!(matches!(&a.overlay, Overlay::Doc(d) if d.scroll == 3));
    a.overlay = Overlay::Message("x".into());
    wheel(&mut a, true, 5, 2);
    assert_eq!(a.docs[0].view.top, 0);
    a.overlay = Overlay::None;
    let mut term = Terminal::new(TestBackend::new(40, 10)).unwrap();
    term.draw(|f| a.render(f)).unwrap();
    wheel(&mut a, true, 5, 2);
    assert_eq!(a.docs[0].view.top, 3, "without popup the editor scrolls as before");
}

#[test]
fn wheel_over_problems_moves_its_selection() {
    let (_, mut a) = file("wheel-problems", "a\nb\nc\nd\n");
    for (i, from) in [0usize, 2, 4].into_iter().enumerate() {
        a.docs[0].diags.push(myde::docview::Diag {
            from,
            to: from + 1,
            severity: 1,
            message: format!("m{i}"),
            lsp: Value::Null,
        });
    }
    a.toggle_problems();
    a.problems.as_mut().unwrap().focused = false; // open, not focused: the wheel works under the pointer
    let mut term = Terminal::new(TestBackend::new(60, 20)).unwrap();
    term.draw(|f| a.render(f)).unwrap();
    let row = (0..20u16).find(|&y| myde_tui::buffer_lines(term.backend().buffer())[y as usize].contains("m0")).unwrap();
    wheel(&mut a, true, 10, row);
    assert_eq!(a.problems.as_ref().unwrap().selected, 1);
    assert_eq!(a.docs[0].view.top, 0);
}

#[test]
fn find_prefills_the_selection_selected() {
    let (_, mut a) = file("find-prefill", "int total = 1;\n");
    a.docs[0].doc.set_sels(Selections::single(myde_core::Selection::new(4, 9)));
    ctrl(&mut a, 'f');
    let Overlay::Find(fs) = &a.overlay else { panic!() };
    assert_eq!((fs.query.text.as_str(), fs.query.selected), ("total", true));
    ch(&mut a, 'x');
    let Overlay::Find(fs) = &a.overlay else { panic!() };
    assert_eq!(fs.query.text, "x", "typing replaces the prefilled text");
    key(&mut a, KeyCode::Esc, M::NONE);
    a.docs[0].doc.set_sels(Selections::caret(0));
    ctrl(&mut a, 'r');
    let Overlay::Find(fs) = &a.overlay else { panic!() };
    assert_eq!((fs.query.text.as_str(), fs.query.selected), ("x", true), "last query, selected");
}

// ---- M3b: project tree ----

fn alt(a: &mut App, c: char) {
    key(a, KeyCode::Char(c), M::ALT);
}

fn tree_sel(a: &App) -> String {
    a.tree.tree.rows[a.tree.selected].rel.display().to_string()
}

fn select_tree(a: &mut App, rel: &str) {
    a.tree.tree.reveal(Path::new(rel));
    a.tree.selected = a.tree.tree.index_of(Path::new(rel)).unwrap();
}

#[test]
fn tree_keys_survive_rows_removed_on_disk() {
    let (d, mut a) = project("tree-shrink");
    for i in 0..10 {
        fs::write(d.join(format!("src/f{i}.c")), "").unwrap();
    }
    fs::create_dir_all(d.join("zz")).unwrap();
    alt(&mut a, '1');
    select_tree(&mut a, "src/f0.c");
    a.tree.tree.refresh();
    a.tree.selected = a.tree.tree.index_of(Path::new("zz")).unwrap();
    fs::remove_dir_all(d.join("src")).unwrap();
    // Opening `zz` reads the folders again: the list is shorter than the selected index.
    key(&mut a, KeyCode::Enter, M::NONE);
    for k in [KeyCode::Right, KeyCode::Left, KeyCode::Enter] {
        key(&mut a, k, M::NONE);
    }
    let mut term = Terminal::new(TestBackend::new(40, 10)).unwrap();
    term.draw(|f| a.render(f)).unwrap();
}

#[test]
fn alt1_opens_focuses_and_closes_the_tree() {
    let (_, mut a) = project("tree-alt1");
    assert!(!a.tree.open, "started with a file: closed");
    alt(&mut a, '1');
    assert!(a.tree.open && a.tree.focused);
    key(&mut a, KeyCode::Esc, M::NONE);
    assert!(a.tree.open && !a.tree.focused);
    alt(&mut a, '1');
    assert!(a.tree.focused);
    alt(&mut a, '1');
    assert!(!a.tree.open);
    let d = tmp("tree-dir");
    no_lsp(&d);
    let b = App::new(Options {
        files: vec![d.clone()],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    assert!(b.tree.open, "started with a folder: open");
}

#[test]
fn tree_keys_expand_open_and_never_edit() {
    let (d, mut a) = project("tree-keys");
    alt(&mut a, '1');
    select_tree(&mut a, "src");
    a.tree.tree.set_expanded(Path::new("src"), false);
    key(&mut a, KeyCode::Right, M::NONE);
    assert!(a.tree.tree.rows[a.tree.selected].expanded);
    key(&mut a, KeyCode::Right, M::NONE);
    assert_eq!(tree_sel(&a), "src/fmc_old.txt");
    key(&mut a, KeyCode::Left, M::NONE);
    assert_eq!(tree_sel(&a), "src");
    key(&mut a, KeyCode::Left, M::NONE);
    assert!(!a.tree.tree.rows[a.tree.selected].expanded);
    ch(&mut a, 'x');
    ctrl(&mut a, 'd');
    assert_eq!(text(&a), MAIN_C, "typing in the tree never edits the file");
    select_tree(&mut a, "src/free_my_cache.c");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(a.docs[a.active].doc.path, d.join("src/free_my_cache.c"));
    assert!(!a.tree.focused, "Enter on a file moves the focus to the editor");
}

#[test]
fn speed_search_jumps_and_esc_twice_leaves() {
    let (_, mut a) = project("tree-speed");
    alt(&mut a, '1');
    select_tree(&mut a, "src/fmc_old.txt");
    a.tree.selected = 0;
    typ(&mut a, "free");
    assert_eq!(tree_sel(&a), "src/free_my_cache.c");
    assert_eq!(a.tree.speed, "free");
    key(&mut a, KeyCode::Esc, M::NONE);
    assert!(a.tree.speed.is_empty() && a.tree.focused);
    key(&mut a, KeyCode::Esc, M::NONE);
    assert!(!a.tree.focused);
}

#[test]
fn select_in_reveals_the_current_file() {
    let (d, mut a) = project("tree-selectin");
    a.open(&d.join("src/free_my_cache.c"));
    key(&mut a, KeyCode::F(1), M::ALT);
    assert!(a.tree.open && a.tree.focused);
    assert_eq!(tree_sel(&a), "src/free_my_cache.c");
}

#[test]
fn tree_mouse_click_double_click_wheel_and_layout() {
    let (d, mut a) = project("tree-mouse");
    alt(&mut a, '1');
    let mut term = Terminal::new(TestBackend::new(90, 12)).unwrap();
    term.draw(|f| a.render(f)).unwrap();
    let lines = myde_tui::buffer_lines(term.backend().buffer());
    assert!(lines[2].contains("▸ src") || lines.iter().any(|l| l.contains("▸ src")), "{lines:?}");
    assert!(
        lines.iter().any(|l| l.contains("│ 1 int main")) || lines.iter().any(|l| l.contains("1 int main")),
        "{lines:?}"
    );
    let t = a.layout_tree();
    assert!(t.width == 30 && t.x == 0, "{t:?}");
    let row = lines.iter().position(|l| l.contains("▸ src")).unwrap() as u16;
    let click = |a: &mut App, col: u16, row: u16| {
        a.handle_event(Event::Mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: col,
            row,
            modifiers: M::NONE,
        }));
        a.after_event();
    };
    click(&mut a, 3, row); // marker column: toggles
    assert!(a.tree.tree.rows[a.tree.selected].expanded);
    term.draw(|f| a.render(f)).unwrap();
    let lines = myde_tui::buffer_lines(term.backend().buffer());
    let frow = lines.iter().position(|l| l.contains("free_my_cache.c")).unwrap() as u16;
    click(&mut a, 10, frow);
    click(&mut a, 10, frow);
    assert_eq!(a.docs[a.active].doc.path, d.join("src/free_my_cache.c"), "double click opens");
    let before = a.tree.selected;
    wheel(&mut a, false, 5, 3);
    assert_eq!(a.tree.selected, before - 1);
}

#[test]
fn tree_refreshes_every_two_seconds_while_open() {
    let (d, mut a) = project("tree-refresh");
    alt(&mut a, '1');
    fs::write(d.join("neu.c"), "").unwrap();
    assert!(a.tree.tree.index_of(Path::new("neu.c")).is_none());
    a.tick(Instant::now() + Duration::from_secs(3));
    assert!(a.tree.tree.index_of(Path::new("neu.c")).is_some());
}

#[test]
fn tree_survives_unreadable_and_vanished_entries() {
    let (d, mut a) = project("tree-robust");
    fs::create_dir_all(d.join("locked")).unwrap();
    fs::set_permissions(d.join("locked"), fs::Permissions::from_mode(0o000)).unwrap();
    alt(&mut a, '1');
    select_tree(&mut a, "locked");
    key(&mut a, KeyCode::Right, M::NONE);
    fs::set_permissions(d.join("locked"), fs::Permissions::from_mode(0o755)).unwrap();
    select_tree(&mut a, "src/fmc_old.txt");
    fs::remove_file(d.join("src/fmc_old.txt")).unwrap();
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(a.status().unwrap_or("").contains("gibt es nicht mehr"), "{:?}", a.status());
}

// ---- M3b: file operations ----

fn fileop_text(a: &App) -> Option<(String, bool)> {
    match &a.overlay {
        Overlay::FileOp(st) => Some((st.field.text.clone(), st.field.selected)),
        _ => None,
    }
}

#[test]
fn ctrl_n_creates_files_and_folders_relative_to_the_root() {
    let (d, mut a) = project("new-file");
    ctrl(&mut a, 'n');
    assert_eq!(fileop_text(&a), Some((String::new(), false)), "main.c lies in the root");
    typ(&mut a, "lib/util.c");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(d.join("lib/util.c").is_file());
    assert_eq!(a.docs[a.active].doc.path, d.join("lib/util.c"), "the new file opens");
    ctrl(&mut a, 'n');
    assert_eq!(fileop_text(&a).unwrap().0, "lib/", "prefilled with the folder of the current file");
    typ(&mut a, "inc/");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(d.join("lib/inc").is_dir());
    ctrl(&mut a, 'n');
    typ(&mut a, "../x.c");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(fileop_text(&a).is_some(), "dialog stays open");
    assert!(a.status().unwrap().contains(".."), "{:?}", a.status());
    key(&mut a, KeyCode::Esc, M::NONE);
    ctrl(&mut a, 'n');
    let Overlay::FileOp(st) = &mut a.overlay else { panic!() };
    st.field = myde_tui::field::TextField::new("main.c"); // the field starts with "lib/"
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(a.status().unwrap().contains("existiert schon"));
    assert_eq!(fs::read_to_string(d.join("main.c")).unwrap(), MAIN_C);
}

#[test]
fn alt_insert_in_the_tree_uses_the_selected_folder_and_tab_completes() {
    let (_, mut a) = project("new-tree");
    alt(&mut a, '1');
    select_tree(&mut a, "src/fmc_old.txt");
    key(&mut a, KeyCode::Insert, M::ALT);
    assert_eq!(fileop_text(&a).unwrap().0, "src/");
    key(&mut a, KeyCode::Esc, M::NONE);
    ctrl(&mut a, 'n');
    let Overlay::FileOp(st) = &mut a.overlay else { panic!() };
    st.field = myde_tui::field::TextField::new("sr");
    key(&mut a, KeyCode::Tab, M::NONE);
    assert_eq!(fileop_text(&a).unwrap().0, "src/");
}

#[test]
fn rename_selects_the_stem_and_open_tabs_follow() {
    let (d, mut a) = project("rename-file");
    a.open(&d.join("src/free_my_cache.c"));
    insert(&mut a, "// edit\n");
    alt(&mut a, '1');
    select_tree(&mut a, "src/free_my_cache.c");
    key(&mut a, KeyCode::F(6), M::SHIFT);
    let Overlay::FileOp(st) = &a.overlay else { panic!("{:?}", a.status()) };
    assert_eq!((st.field.text.as_str(), st.field.sel_from, st.field.cursor), ("free_my_cache.c", 0, 13));
    typ(&mut a, "cache");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(!d.join("src/free_my_cache.c").exists());
    assert!(fs::read_to_string(d.join("src/cache.c")).unwrap().starts_with("// edit"), "edits saved before the move");
    assert!(a.docs.iter().any(|dv| dv.doc.path == d.join("src/cache.c")));
    assert_eq!(tree_sel(&a), "src/cache.c");
}

#[test]
fn rename_folder_with_dirty_tab_keeps_edits() {
    let (d, mut a) = project("rename-dir");
    a.open(&d.join("src/free_my_cache.c"));
    insert(&mut a, "/* dirty */");
    alt(&mut a, '1');
    select_tree(&mut a, "src");
    key(&mut a, KeyCode::F(6), M::SHIFT);
    typ(&mut a, "lib");
    key(&mut a, KeyCode::Enter, M::NONE);
    let p = d.join("lib/free_my_cache.c");
    assert!(fs::read_to_string(&p).unwrap().starts_with("/* dirty */"));
    assert!(a.docs.iter().any(|dv| dv.doc.path == p && !dv.doc.is_dirty()));
    ctrl(&mut a, 'z'); // tree still focused: undo the move
    assert!(d.join("src/free_my_cache.c").is_file() && !d.join("lib").join("free_my_cache.c").exists());
    assert!(a.docs.iter().any(|dv| dv.doc.path == d.join("src/free_my_cache.c")));
}

#[test]
fn copy_f5_and_move_f6_never_overwrite() {
    let (d, mut a) = project("copy-move");
    alt(&mut a, '1');
    select_tree(&mut a, "src/fmc_old.txt");
    key(&mut a, KeyCode::F(5), M::NONE);
    assert_eq!(fileop_text(&a).unwrap().0, "src/fmc_old.txt");
    let Overlay::FileOp(st) = &mut a.overlay else { panic!() };
    st.field = myde_tui::field::TextField::new("old.txt");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(fs::read_to_string(d.join("old.txt")).unwrap(), "old\n");
    select_tree(&mut a, "src/fmc_old.txt");
    key(&mut a, KeyCode::F(6), M::NONE);
    let Overlay::FileOp(st) = &mut a.overlay else { panic!() };
    st.field = myde_tui::field::TextField::new("old.txt");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(a.status().unwrap().contains("existiert schon"));
    assert!(d.join("src/fmc_old.txt").exists());
}

#[test]
fn root_cannot_be_renamed() {
    let (_, mut a) = project("root-rename");
    alt(&mut a, '1');
    a.tree.selected = 0;
    key(&mut a, KeyCode::F(6), M::SHIFT);
    assert!(fileop_text(&a).is_none());
    assert!(a.status().unwrap().contains("Projektwurzel"));
}

#[test]
fn delete_folder_with_dirty_tab_then_undo() {
    let (d, mut a) = project("delete-dir");
    a.open(&d.join("src/free_my_cache.c"));
    insert(&mut a, "/* keep */");
    alt(&mut a, '1');
    select_tree(&mut a, "src");
    key(&mut a, KeyCode::Delete, M::NONE);
    assert!(matches!(&a.overlay, Overlay::Confirm(c) if c.text.contains("src")));
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(!d.join("src").exists());
    assert!(!a.docs.iter().any(|dv| dv.doc.path.starts_with(d.join("src"))), "tabs closed");
    assert!(fs::read_dir(d.join("state/trash")).unwrap().count() == 1);
    ctrl(&mut a, 'z');
    assert!(fs::read_to_string(d.join("src/free_my_cache.c")).unwrap().starts_with("/* keep */"));
}

#[test]
fn delete_asks_and_esc_keeps_the_file_root_is_refused() {
    let (d, mut a) = project("delete-esc");
    alt(&mut a, '1');
    select_tree(&mut a, "Makefile");
    key(&mut a, KeyCode::Delete, M::NONE);
    key(&mut a, KeyCode::Esc, M::NONE);
    assert!(d.join("Makefile").exists());
    a.tree.selected = 0;
    key(&mut a, KeyCode::Delete, M::NONE);
    assert!(matches!(a.overlay, Overlay::None));
    assert!(a.status().unwrap().contains("Projektwurzel"));
}

#[test]
fn undo_of_new_and_copy_moves_them_to_the_trash() {
    let (d, mut a) = project("undo-new");
    ctrl(&mut a, 'n');
    typ(&mut a, "tmp.c");
    key(&mut a, KeyCode::Enter, M::NONE);
    alt(&mut a, '1');
    ctrl(&mut a, 'z');
    assert!(!d.join("tmp.c").exists());
    assert!(!a.docs.iter().any(|dv| dv.doc.path == d.join("tmp.c")));
    ctrl(&mut a, 'z');
    assert!(d.join("tmp.c").exists(), "a second Ctrl+Z brings the file back");
    ctrl(&mut a, 'z');
    assert!(d.join("tmp.c").exists() && a.status().unwrap().contains("Nichts"), "{:?}", a.status());
}

#[test]
fn tree_clipboard_copy_cut_paste_with_name_clash() {
    let (d, mut a) = project("tree-clip");
    alt(&mut a, '1');
    select_tree(&mut a, "Makefile");
    ctrl(&mut a, 'c');
    select_tree(&mut a, "src");
    ctrl(&mut a, 'v');
    assert_eq!(fs::read_to_string(d.join("src/Makefile")).unwrap(), "all:\n");
    select_tree(&mut a, "src");
    ctrl(&mut a, 'v');
    assert_eq!(fileop_text(&a).unwrap().0, "src/Makefile_2", "clash: copy dialog with a new name");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(d.join("src/Makefile_2").is_file());
    select_tree(&mut a, "src/fmc_old.txt");
    ctrl(&mut a, 'x');
    a.tree.selected = 0;
    ctrl(&mut a, 'v');
    assert!(d.join("fmc_old.txt").is_file() && !d.join("src/fmc_old.txt").exists());
}

#[test]
fn copy_carries_unsaved_edits_of_open_files() {
    // Focusing the tree saves, but an edit can still arrive while it has the focus (a rename in
    // other files, a workspace edit); autosave waits 2 s, so the copy must save first.
    let (d, mut a) = project("copy-unsaved");
    a.open(&d.join("src/free_my_cache.c"));
    alt(&mut a, '1');
    insert(&mut a, "/* new */");
    select_tree(&mut a, "src/free_my_cache.c");
    ctrl(&mut a, 'c');
    a.tree.selected = 0;
    ctrl(&mut a, 'v');
    assert!(fs::read_to_string(d.join("free_my_cache.c")).unwrap().starts_with("/* new */"), "{:?}", a.status());
    insert(&mut a, "/* more */");
    select_tree(&mut a, "src");
    key(&mut a, KeyCode::F(5), M::NONE);
    let Overlay::FileOp(st) = &mut a.overlay else { panic!() };
    st.field = myde_tui::field::TextField::new("src2");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(fs::read_to_string(d.join("src2/free_my_cache.c")).unwrap().contains("/* more */"));
}

#[test]
fn copy_paths_in_editor_and_tree() {
    let (d, mut a) = project("copy-path");
    ctrl_shift(&mut a, 'c');
    assert_eq!(a.clipboard.get().0, d.join("main.c").display().to_string());
    alt(&mut a, '1');
    select_tree(&mut a, "src");
    ctrl_shift(&mut a, 'c');
    assert_eq!(a.clipboard.get().0, d.join("src").display().to_string());
}

// ---- M3b: find in path ----

fn wait_find(a: &mut App) {
    let t0 = Instant::now();
    loop {
        a.tick(Instant::now() + Duration::from_secs(1));
        if let Overlay::FindPath(st) = &a.overlay {
            if st.done && st.due.is_none() {
                return;
            }
        }
        assert!(t0.elapsed() < Duration::from_secs(10), "search did not finish");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn find_hits(a: &App) -> Vec<String> {
    match &a.overlay {
        Overlay::FindPath(st) => st
            .hits
            .iter()
            .map(|h| format!("{}:{}", h.path.file_name().unwrap().to_string_lossy(), h.line + 1))
            .collect(),
        _ => Vec::new(),
    }
}

#[test]
fn find_in_path_searches_live_skips_ignored_and_opens_the_hit() {
    let (d, mut a) = project("fip");
    fs::write(d.join("src/free_my_cache.c"), "void free_my_cache(void) {}\nint main_count;\n").unwrap();
    fs::write(d.join("debug.log"), "main\n").unwrap();
    fs::write(d.join("build/x.c"), "main\n").unwrap();
    ctrl_shift(&mut a, 'f');
    assert!(matches!(&a.overlay, Overlay::FindPath(st) if st.query.text.is_empty()), "nothing to prefill");
    typ(&mut a, "main");
    wait_find(&mut a);
    assert_eq!(find_hits(&a), vec!["main.c:1", "free_my_cache.c:2"]);
    key(&mut a, KeyCode::Down, M::NONE);
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(matches!(a.overlay, Overlay::None));
    assert_eq!(a.docs[a.active].doc.path, d.join("src/free_my_cache.c"));
    let p = a.docs[a.active].doc.sels().primary();
    let line_start = a.docs[a.active].doc.rope().line_to_char(1);
    assert_eq!((p.from(), p.to()), (line_start + 4, line_start + 8), "match selected");
    ctrl_alt(&mut a, KeyCode::Left);
    assert_eq!(a.docs[a.active].doc.path, d.join("main.c"), "Back returns");
}

fn ctrl_alt(a: &mut App, code: KeyCode) {
    key(a, code, M::CONTROL | M::ALT);
}

#[test]
fn find_in_path_uses_unsaved_text_selection_and_tree_scope() {
    let (d, mut a) = project("fip-scope");
    insert(&mut a, "// cache_me\n");
    a.docs[0].doc.set_sels(Selections::single(myde_core::Selection::new(3, 11)));
    ctrl_shift(&mut a, 'f');
    wait_find(&mut a);
    assert_eq!(find_hits(&a), vec!["main.c:1"], "unsaved buffer searched; selection prefilled");
    key(&mut a, KeyCode::Esc, M::NONE);
    alt(&mut a, '1');
    select_tree(&mut a, "src/free_my_cache.c");
    ctrl_shift(&mut a, 'f');
    typ(&mut a, "void");
    wait_find(&mut a);
    let Overlay::FindPath(st) = &a.overlay else { panic!() };
    assert_eq!(st.scope.as_deref(), Some(Path::new("src")));
    assert!(st.hits.iter().all(|h| h.path.starts_with(d.join("src"))));
}

#[test]
fn find_in_path_options_regex_errors_and_restart() {
    let (_, mut a) = project("fip-opts");
    ctrl_shift(&mut a, 'f');
    typ(&mut a, "MAIN");
    wait_find(&mut a);
    assert_eq!(find_hits(&a).len(), 1, "case-insensitive by default");
    alt(&mut a, 'c');
    wait_find(&mut a);
    assert!(find_hits(&a).is_empty());
    alt(&mut a, 'c');
    alt(&mut a, 'x');
    key(&mut a, KeyCode::Backspace, M::NONE);
    typ(&mut a, "N(");
    a.tick(Instant::now() + Duration::from_secs(1));
    let Overlay::FindPath(st) = &a.overlay else { panic!() };
    assert!(st.error.is_some());
}

// ---- M3b: replace in path ----

fn two_files(name: &str) -> (PathBuf, App) {
    let (d, a) = project(name);
    fs::write(d.join("src/free_my_cache.c"), "int count;\nint count2 = count;\n").unwrap();
    fs::write(d.join("Makefile"), "count:\n").unwrap();
    (d, a)
}

#[test]
fn replace_in_path_one_hit_then_undo() {
    let (d, mut a) = two_files("rip-one");
    ctrl_shift(&mut a, 'r');
    typ(&mut a, "count");
    wait_find(&mut a);
    key(&mut a, KeyCode::Tab, M::NONE);
    typ(&mut a, "total");
    key(&mut a, KeyCode::Enter, M::NONE);
    let i = a.docs.iter().position(|dv| dv.doc.path == d.join("Makefile")).expect("opened as tab");
    assert_eq!(a.docs[i].doc.rope().to_string(), "total:\n");
    assert_eq!(a.docs[a.active].doc.path, d.join("main.c"), "the active tab stays");
    wait_find(&mut a);
    assert_eq!(find_hits(&a).len(), 3, "search restarted");
    key(&mut a, KeyCode::Esc, M::NONE);
    a.active = i;
    ctrl(&mut a, 'z');
    assert_eq!(text(&a), "count:\n");
}

#[test]
fn a_hit_starting_in_the_indent_highlights_only_the_match() {
    let (d, mut a) = project("fip-indent");
    fs::write(d.join("src/r.c"), "    return xyz;\n").unwrap();
    ctrl_shift(&mut a, 'f');
    typ(&mut a, "  return");
    wait_find(&mut a);
    let mut term = Terminal::new(TestBackend::new(100, 30)).unwrap();
    term.draw(|f| a.render(f)).unwrap();
    let buf = term.backend().buffer();
    let lines = myde_tui::buffer_lines(buf);
    let y = lines.iter().position(|l| l.contains("return xyz;")).unwrap();
    let x = lines[y][..lines[y].find("return xyz;").unwrap()].chars().count() as u16;
    assert_eq!(buf[(x, y as u16)].bg, a.theme.search_match);
    assert_ne!(buf[(x + 7, y as u16)].bg, a.theme.search_match, "`xyz` is not part of the match");
}

#[test]
fn replacing_the_last_hit_keeps_a_selection_inside_the_new_list() {
    let (_, mut a) = two_files("rip-last");
    ctrl_shift(&mut a, 'r');
    typ(&mut a, "count");
    wait_find(&mut a);
    let n = find_hits(&a).len();
    if let Overlay::FindPath(st) = &mut a.overlay {
        st.selected = n - 1;
    }
    key(&mut a, KeyCode::Tab, M::NONE);
    typ(&mut a, "total");
    key(&mut a, KeyCode::Enter, M::NONE);
    wait_find(&mut a);
    let Overlay::FindPath(st) = &a.overlay else { panic!() };
    assert_eq!(st.hits.len(), n - 1);
    assert!(st.selected < st.hits.len(), "Enter and the preview use the selected hit");
}

#[test]
fn replace_in_path_during_an_inplace_rename_finishes_it() {
    let (d, _, mut a) = inplace_app("inplace-rip");
    typ(&mut a, "sum");
    ctrl_shift(&mut a, 'r');
    typ(&mut a, "f(void)");
    wait_find(&mut a);
    key(&mut a, KeyCode::Tab, M::NONE);
    typ(&mut a, "h(void)");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(doc_text(&a, &d.join("a.c")).as_deref(), Some("int sum = 1;\nint h(void) { return sum; }\n"));
    assert_eq!(doc_text(&a, &d.join("b.c")).as_deref(), Some("int g(void) { return sum; }\n"), "the rename went on");
}

#[test]
fn replace_all_asks_then_replaces_with_groups_and_skips_changed_places() {
    let (d, mut a) = two_files("rip-all");
    ctrl_shift(&mut a, 'r');
    alt(&mut a, 'x');
    typ(&mut a, r"count(\d?)");
    wait_find(&mut a);
    key(&mut a, KeyCode::Tab, M::NONE);
    typ(&mut a, "n$1");
    // change one place after the search: it must be skipped
    a.open_background(&d.join("Makefile")).unwrap();
    let i = a.docs.iter().position(|dv| dv.doc.path == d.join("Makefile")).unwrap();
    let e = edit::insert_text(&a.docs[i].doc, "x");
    a.docs[i].doc.apply(e).unwrap();
    key(&mut a, KeyCode::Enter, M::CONTROL | M::ALT);
    assert!(matches!(&a.overlay, Overlay::Confirm(c) if c.text.contains("4 Treffer in 2 Dateien")), "{:?}", a.status());
    key(&mut a, KeyCode::Enter, M::NONE);
    let j = a.docs.iter().position(|dv| dv.doc.path == d.join("src/free_my_cache.c")).unwrap();
    assert_eq!(a.docs[j].doc.rope().to_string(), "int n;\nint n2 = n;\n");
    assert!(a.status().unwrap().contains("übersprungen"), "{:?}", a.status());
    later(&mut a);
    assert_eq!(fs::read_to_string(d.join("src/free_my_cache.c")).unwrap(), "int n;\nint n2 = n;\n");
}

#[test]
fn replace_all_esc_returns_to_the_popup() {
    let (_, mut a) = two_files("rip-esc");
    ctrl_shift(&mut a, 'r');
    typ(&mut a, "count");
    wait_find(&mut a);
    key(&mut a, KeyCode::Enter, M::CONTROL | M::ALT);
    key(&mut a, KeyCode::Esc, M::NONE);
    assert!(matches!(&a.overlay, Overlay::FindPath(st) if st.query.text == "count"));
}

#[test]
fn replace_preview_shows_the_line_before_and_after() {
    let (_, mut a) = two_files("rip-preview");
    ctrl_shift(&mut a, 'r');
    typ(&mut a, "count2");
    wait_find(&mut a);
    key(&mut a, KeyCode::Tab, M::NONE);
    typ(&mut a, "total");
    let mut term = Terminal::new(TestBackend::new(100, 30)).unwrap();
    term.draw(|f| a.render(f)).unwrap();
    let t = myde_tui::buffer_lines(term.backend().buffer()).join("\n");
    assert!(t.contains("int count2 = count;") && t.contains("int total = count;"), "{t}");
    assert!(t.contains("Ctrl+Alt+Enter alle ersetzen"), "{t}");
}

#[test]
fn find_in_path_finds_and_replaces_in_a_closed_latin1_file() {
    let (d, mut a) = project("rip-latin1");
    fs::write(d.join("src/alt.c"), b"int a;\n/* Gr\xf6\xdfe */\nint b;\n").unwrap();
    ctrl_shift(&mut a, 'r');
    typ(&mut a, "Größe");
    wait_find(&mut a);
    assert_eq!(find_hits(&a).len(), 1, "{:?}", find_hits(&a));
    let mut term = Terminal::new(TestBackend::new(100, 30)).unwrap();
    term.draw(|f| a.render(f)).unwrap();
    let t = myde_tui::buffer_lines(term.backend().buffer()).join("\n");
    assert!(t.contains("int a;") && t.contains("int b;"), "preview of the file: {t}");
    key(&mut a, KeyCode::Tab, M::NONE);
    typ(&mut a, "Maß");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(a.save_all());
    assert_eq!(fs::read(d.join("src/alt.c")).unwrap(), b"int a;\n/* Ma\xdf */\nint b;\n", "still ISO-8859-1");
}

// ---- M3b: review fixes ----

#[test]
fn undo_of_a_new_file_keeps_its_content_restorable() {
    let (d, mut a) = project("undo-content");
    ctrl(&mut a, 'n');
    typ(&mut a, "sol.c");
    key(&mut a, KeyCode::Enter, M::NONE);
    insert(&mut a, "int answer = 42;\n");
    alt(&mut a, '1');
    ctrl(&mut a, 'z');
    assert!(!d.join("sol.c").exists());
    ctrl(&mut a, 'z');
    assert_eq!(fs::read_to_string(d.join("sol.c")).unwrap(), "int answer = 42;\n");
}

#[test]
fn rename_and_delete_save_a_dirty_tab_while_the_tree_has_the_focus() {
    let (d, mut a) = project("dirty-really");
    a.open(&d.join("src/free_my_cache.c"));
    alt(&mut a, '1');
    insert(&mut a, "/* typed */");
    assert!(a.docs[a.active].doc.is_dirty());
    select_tree(&mut a, "src/free_my_cache.c");
    key(&mut a, KeyCode::F(6), M::SHIFT);
    typ(&mut a, "x");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(fs::read_to_string(d.join("src/x.c")).unwrap().starts_with("/* typed */"));
    insert(&mut a, "/* more */");
    select_tree(&mut a, "src/x.c");
    key(&mut a, KeyCode::Delete, M::NONE);
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(!d.join("src/x.c").exists());
    ctrl(&mut a, 'z');
    assert!(
        fs::read_to_string(d.join("src/x.c")).unwrap().contains("/* more */"),
        "edits typed after the rename were saved before the delete"
    );
}

#[test]
fn rename_is_refused_when_the_dirty_tab_cannot_be_saved() {
    let (d, mut a) = project("dirty-conflict");
    a.open(&d.join("src/free_my_cache.c"));
    alt(&mut a, '1');
    insert(&mut a, "/* mine */");
    std::thread::sleep(Duration::from_millis(20));
    fs::write(d.join("src/free_my_cache.c"), "external\n").unwrap();
    select_tree(&mut a, "src/free_my_cache.c");
    key(&mut a, KeyCode::F(6), M::SHIFT);
    typ(&mut a, "y");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(d.join("src/free_my_cache.c").exists() && !d.join("src/y.c").exists());
    assert!(a.docs.iter().any(|dv| dv.doc.is_dirty() && dv.doc.rope().to_string().starts_with("/* mine */")));
}

#[test]
fn altgr_characters_reach_the_find_in_path_fields() {
    let (_, mut a) = project("fip-altgr");
    ctrl_shift(&mut a, 'f');
    for c in ['a', 'r', 'r', '[', 'i', ']', '\\', '@'] {
        if c.is_ascii_alphanumeric() { ch(&mut a, c) } else { key(&mut a, KeyCode::Char(c), M::CONTROL | M::ALT) }
    }
    let Overlay::FindPath(st) = &a.overlay else { panic!() };
    assert_eq!(st.query.text, "arr[i]\\@");
}

#[test]
fn replace_all_waits_for_the_search_of_the_current_text() {
    let (_, mut a) = two_files("rip-stale");
    ctrl_shift(&mut a, 'r');
    typ(&mut a, "coun");
    wait_find(&mut a);
    ch(&mut a, 't'); // search for "count" not started yet
    key(&mut a, KeyCode::Enter, M::CONTROL | M::ALT);
    assert!(matches!(a.overlay, Overlay::FindPath(_)), "no confirmation for hits of an older query");
    assert!(a.status().unwrap_or("").contains("Suche läuft"), "{:?}", a.status());
}
// ---- M4: terminal, build and run ----

fn config(d: &Path, extra: &str) {
    fs::create_dir_all(d.join("config")).unwrap();
    fs::write(d.join("config/config.toml"), format!("[lsp]\ncommand = []\n{extra}")).unwrap();
}

fn wait_for(a: &mut App, what: &str, f: impl Fn(&mut App) -> bool) {
    let end = Instant::now() + Duration::from_secs(30);
    while !f(a) {
        assert!(Instant::now() < end, "timeout: {what}\nRun:\n{}", a.run.console.text());
        std::thread::sleep(Duration::from_millis(10));
        a.tick(Instant::now());
        a.after_event();
    }
}

fn term_text(a: &mut App) -> String {
    a.term.console.as_mut().map(|c| c.text()).unwrap_or_default()
}

fn alt_f12(a: &mut App) {
    key(a, KeyCode::F(12), M::ALT);
}

fn with_sh(name: &str) -> (PathBuf, App) {
    let d = tmp(name);
    config(&d, "[terminal]\nshell = [\"/bin/sh\"]\n");
    fs::write(d.join("a.c"), "int x;\n").unwrap();
    let a = app_in(&d, &["a.c"]);
    (d, a)
}

#[test]
fn alt_f12_runs_a_shell_that_keeps_running_while_hidden() {
    let (d, mut a) = with_sh("term-shell");
    alt_f12(&mut a);
    assert!(a.term.open && a.term.focused);
    typ(&mut a, "echo hi$((1+1))\n");
    wait_for(&mut a, "shell output", |a| term_text(a).contains("hi2"));
    assert!(!a.docs[0].doc.is_dirty(), "keys went to the shell");
    alt_f12(&mut a);
    assert!(!a.term.open && a.term.console.is_some(), "hidden, still running");
    alt_f12(&mut a);
    assert!(a.term.open && a.term.focused);
    typ(&mut a, "pwd\n");
    wait_for(&mut a, "pwd", |a| term_text(a).contains(&d.display().to_string()));
    typ(&mut a, "exit\n");
    wait_for(&mut a, "exit closes the terminal", |a| a.term.console.is_none());
    assert!(!a.term.open && !a.term.focused);
}

#[test]
fn esc_goes_to_the_shell_and_the_bottom_slot_shows_one_window() {
    let (_d, mut a) = with_sh("term-slot");
    alt_f12(&mut a);
    key(&mut a, KeyCode::Esc, M::NONE);
    assert!(a.term.focused, "Esc belongs to the shell");
    alt(&mut a, '6');
    assert!(a.problems.is_some() && !a.term.open);
    alt_f12(&mut a);
    assert!(a.problems.is_none() && a.term.open && a.term.focused);
    // Shift+Esc (HideActiveWindow) hides it like any tool window (JetBrains); the shell keeps running.
    key(&mut a, KeyCode::Esc, M::SHIFT);
    assert!(!a.term.open && !a.term.focused && a.term.console.is_some());
}

#[test]
fn terminal_panel_renders_and_mouse_moves_the_focus() {
    let (_d, mut a) = with_sh("term-render");
    alt_f12(&mut a);
    typ(&mut a, "echo marker$((40+2))\n");
    wait_for(&mut a, "output", |a| term_text(a).contains("marker42"));
    let mut t = Terminal::new(TestBackend::new(80, 24)).unwrap();
    t.draw(|f| a.render(f)).unwrap();
    let rows = myde_tui::buffer_lines(t.backend().buffer());
    let head = rows.iter().position(|r| r.contains("Terminal") && r.contains("Alt+F12")).expect("header");
    assert!(rows[head..].iter().any(|r| r.contains("marker42")));
    let click = |a: &mut App, row: u16| {
        a.handle_event(Event::Mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 10,
            row,
            modifiers: M::NONE,
        }));
        a.after_event();
    };
    click(&mut a, 2);
    assert!(!a.term.focused, "editor click");
    click(&mut a, head as u16 + 2);
    assert!(a.term.focused, "terminal click");
}

/// Alt+Shift+F10 → „Compiler-Optionen …“: `-m32` and a macro go into the automatic build, a
/// global flag can be left out; the form shows the resulting command; empty fields remove the file.
#[test]
fn compiler_options_per_project_change_the_automatic_build() {
    if !has("gcc") {
        return;
    }
    let (d, mut a) = c_project(
        "buildopts",
        &[(
            "main.c",
            "#include <stdio.h>\nint main(void) { printf(\"ptr %zu zwei %d\\n\", sizeof(void *), ZWEI); return 0; }\n",
        )],
        "cflags = [\"-Wall\", \"-O3\"]\n",
    );
    key(&mut a, KeyCode::F(10), M::ALT | M::SHIFT);
    let Overlay::Pick(p) = &a.overlay else { panic!("run configuration list") };
    let at = p.rows.iter().position(|r| r.starts_with("Compiler-Optionen")).expect("entry in the list");
    for _ in 0..at {
        key(&mut a, KeyCode::Down, M::NONE);
    }
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(matches!(&a.overlay, Overlay::RunConfig(f) if f.build), "form");
    typ(&mut a, "-m32 -DZWEI=2");
    key(&mut a, KeyCode::Down, M::NONE);
    typ(&mut a, "-O3");
    let mut t = Terminal::new(TestBackend::new(100, 30)).unwrap();
    t.draw(|f| a.render(f)).unwrap();
    let screen = myde_tui::buffer_lines(t.backend().buffer()).join("\n");
    assert!(screen.contains("Ergebnis: gcc -Wall -m32 -DZWEI=2 main.c"), "{screen}");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(fs::read_to_string(d.join(".myde/build.toml")).unwrap().contains("\"-m32\""));
    shift_f10(&mut a);
    wait_for(&mut a, "build and run", |a| a.run.phase == Phase::Idle && !run_text(a).is_empty());
    let text = run_text(&mut a);
    let cmd = text.lines().find(|l| l.starts_with("$ gcc")).unwrap_or_else(|| panic!("{text}"));
    assert!(cmd.contains("-m32") && cmd.contains("-DZWEI=2") && !cmd.contains("-O3"), "{cmd}");
    // With gcc-multilib the program is 32-bit; without it the Run window says what is missing.
    assert!(text.contains("ptr 4 zwei 2") || text.contains("sudo apt install gcc-multilib"), "{text}");
    // Clearing the fields removes the file: the global flags again.
    key(&mut a, KeyCode::F(10), M::ALT | M::SHIFT);
    for _ in 0..at {
        key(&mut a, KeyCode::Down, M::NONE);
    }
    key(&mut a, KeyCode::Enter, M::NONE);
    for _ in 0..3 {
        key(&mut a, KeyCode::End, M::NONE);
        for _ in 0..20 {
            key(&mut a, KeyCode::Backspace, M::NONE);
        }
        key(&mut a, KeyCode::Down, M::NONE);
    }
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(!d.join(".myde/build.toml").exists());
}

/// Shift+F1: the glossary finds a command by a rough description; Enter shows the whole text,
/// Ctrl+C copies it; own entries from glossary.toml come along.
#[test]
fn glossary_finds_a_command_by_description_and_copies_it() {
    let d = tmp("glossary");
    fs::create_dir_all(d.join("config")).unwrap();
    fs::write(
        d.join("config/glossary.toml"),
        "[[entry]]\nname = \"bitinv\"\ntopic = \"C\"\nsummary = \"Bits invertieren\"\nkeywords = \"umdrehen\"\ntext = \"x = ~x;\"\n",
    )
    .unwrap();
    fs::write(d.join("a.c"), "int x;\n").unwrap();
    let mut a = app_in(&d, &["a.c"]);
    key(&mut a, KeyCode::F(1), M::SHIFT);
    let Overlay::Goto(st) = &a.overlay else { panic!("glossary popup") };
    assert_eq!(st.tab, myde::goto::GotoTab::Glossary);
    assert!(st.shown.len() > 1, "built-in entries");
    typ(&mut a, "bits umdrehen");
    let Overlay::Goto(st) = &a.overlay else { panic!() };
    assert!(st.current().unwrap().name.starts_with("bitinv"), "{:?}", st.current());
    let mut t = Terminal::new(TestBackend::new(100, 30)).unwrap();
    t.draw(|f| a.render(f)).unwrap();
    let rows = myde_tui::buffer_lines(t.backend().buffer());
    assert!(rows.iter().any(|r| r.contains("x = ~x;")), "preview of the entry:\n{}", rows.join("\n"));
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(matches!(&a.overlay, Overlay::Doc(s) if s.title == "C · bitinv"));
    key(&mut a, KeyCode::Char('c'), M::CONTROL);
    assert!(a.clipboard.get().0.contains("x = ~x;"), "{:?}", a.clipboard.get().0);
    assert!(!a.docs[0].doc.is_dirty());
}

/// Terminal: drag marks text, Ctrl+Shift+C copies the mark; without one the whole terminal.
#[test]
fn terminal_text_is_marked_with_the_mouse_and_copied() {
    let (_d, mut a) = with_sh("term-copy");
    alt_f12(&mut a);
    // Typed before the prompt, the echo of the keys and the prompt mix (dash on Debian).
    wait_for(&mut a, "prompt", |a| term_text(a).contains('$'));
    typ(&mut a, "echo erg$((6*7))\n");
    wait_for(&mut a, "output", |a| term_text(a).lines().any(|l| l.trim() == "erg42"));
    let mut t = Terminal::new(TestBackend::new(80, 24)).unwrap();
    t.draw(|f| a.render(f)).unwrap();
    let rows = myde_tui::buffer_lines(t.backend().buffer());
    let y = rows.iter().rposition(|r| r.trim() == "erg42").expect("output row") as u16;
    // Double click marks the word.
    for _ in 0..2 {
        mouse_at(&mut a, MouseEventKind::Down(MouseButton::Left), 1, y);
        mouse_at(&mut a, MouseEventKind::Up(MouseButton::Left), 1, y);
    }
    key(&mut a, KeyCode::Char('C'), M::CONTROL | M::SHIFT);
    assert_eq!(a.clipboard.get().0, "erg42");
    // A drag over part of it.
    mouse_at(&mut a, MouseEventKind::Down(MouseButton::Left), 3, y);
    mouse_at(&mut a, MouseEventKind::Drag(MouseButton::Left), 5, y);
    mouse_at(&mut a, MouseEventKind::Up(MouseButton::Left), 5, y);
    key(&mut a, KeyCode::Char('C'), M::CONTROL | M::SHIFT);
    assert_eq!(a.clipboard.get().0, "42");
    assert!(!a.docs[0].doc.is_dirty() && term_text(&mut a).contains("erg42"), "the shell got no C");
    // Typing drops the mark: Ctrl+Shift+C (Alt+Shift+C without kitty) then takes everything.
    typ(&mut a, " ");
    key(&mut a, KeyCode::Char('C'), M::ALT | M::SHIFT);
    let all = a.clipboard.get().0;
    assert!(all.contains("echo erg$((6*7))") && all.contains("\nerg42"), "{all}");
}

/// The Run window copies as a record: build command with every flag, run command, output, exit
/// code – so a reader sees where a warning came from.
#[test]
fn run_output_copies_build_command_run_command_and_output() {
    if !has("gcc") {
        return;
    }
    let (_d, mut a) = c_project(
        "run-copy",
        &[("main.c", "#include <stdio.h>\nint main(void) { int u; printf(\"wert %d\\n\", 7); return 0; }\n")],
        FAST,
    );
    shift_f10(&mut a);
    wait_for(&mut a, "run", |a| a.run.phase == Phase::Idle && run_text(a).contains("Code 0"));
    key(&mut a, KeyCode::Char('c'), M::CONTROL);
    let all = a.clipboard.get().0;
    let gcc = all.lines().find(|l| l.starts_with("$ ") && l.contains("main.c")).unwrap_or_else(|| panic!("{all}"));
    assert!(gcc.contains("-Wall"), "flags shown: {gcc}");
    assert!(all.lines().any(|l| l.starts_with("$ ") && l.contains("build/main")), "{all}");
    assert!(all.contains("wert 7") && all.contains("Code 0"), "{all}");
    assert!(a.status().is_some_and(|s| s.contains("Ausgabe")), "{:?}", a.status());
}

use myde::run::Phase;
use ratatui::style::Modifier;

fn has(cmd: &str) -> bool {
    std::process::Command::new(cmd).arg("--version").output().is_ok()
}

fn run_text(a: &mut App) -> String {
    a.run.console.text()
}

fn shift_f10(a: &mut App) {
    key(a, KeyCode::F(10), M::SHIFT);
}

fn ctrl_f(a: &mut App, n: u8) {
    key(a, KeyCode::F(n), M::CONTROL);
}

fn caret_line(a: &App) -> usize {
    let dv = &a.docs[a.active];
    dv.doc.rope().char_to_line(dv.doc.sels().primary().head)
}

const FAST: &str = "cflags = [\"-Wall\"]\n";

/// A C project; `compile_flags.txt` exists, so Shift+F10 builds without asking. Opens `files[0]`.
fn c_project(name: &str, files: &[(&str, &str)], build: &str) -> (PathBuf, App) {
    let d = tmp(name);
    config(&d, &format!("[build]\n{build}"));
    fs::write(d.join("compile_flags.txt"), "-Wall\n").unwrap();
    for (f, text) in files {
        if let Some(p) = Path::new(f).parent() {
            fs::create_dir_all(d.join(p)).unwrap();
        }
        fs::write(d.join(f), text).unwrap();
    }
    let a = app_in(&d, &[files[0].0]);
    (d, a)
}

#[test]
fn shift_f10_builds_with_included_sources_and_runs_with_input() {
    if !has("gcc") {
        return;
    }
    let (d, mut a) = c_project(
        "run-auto",
        &[
            (
                "main.c",
                "#include <stdio.h>\n#include \"liste.h\"\n\nint main(void)\n{\n    int x;\n    printf(\"Zahl: \");\n    if (scanf(\"%d\", &x) != 1)\n        return 1;\n    printf(\"doppelt %d\\n\", doppelt(x));\n    return 0;\n}\n",
            ),
            ("liste.h", "int doppelt(int x);\n"),
            ("liste.c", "#include \"liste.h\"\nint doppelt(int x) { return 2 * x; }\n"),
            ("anders.c", "int main(void) { return 7; }\n"),
        ],
        FAST,
    );
    shift_f10(&mut a);
    assert!(a.run.open && a.run.focused);
    wait_for(&mut a, "prompt without newline", |a| run_text(a).ends_with("Zahl:"));
    let text = run_text(&mut a);
    assert!(text.contains("$ gcc -Wall main.c liste.c -o build/main -lm"), "{text}");
    assert!(!text.contains("anders.c"));
    typ(&mut a, "21\n");
    wait_for(&mut a, "end", |a| run_text(a).contains("Prozess beendet mit Code 0"));
    assert!(run_text(&mut a).contains("doppelt 42"));
    assert!(d.join("build/main").is_file());
    assert!(!a.docs[0].doc.is_dirty(), "input went to the program");
}

#[test]
fn the_automatic_build_follows_includes_of_closed_latin1_files() {
    if !has("gcc") {
        return;
    }
    let (d, mut a) = c_project(
        "run-latin1",
        &[
            ("main.c", "#include \"liste.h\"\nint main(void) { return doppelt(0) + halb(0); }\n"),
            ("liste.c", "#include \"liste.h\"\nint doppelt(int x) { return 2 * x; }\n"),
            ("werkzeug.h", "int halb(int x);\n"),
            ("werkzeug.c", "int halb(int x) { return x / 2; }\n"),
        ],
        FAST,
    );
    // ISO-8859-1 (umlaut in a comment): not UTF-8.
    fs::write(d.join("liste.h"), b"/* f\xfcr main.c */\n#include \"werkzeug.h\"\nint doppelt(int x);\n").unwrap();
    shift_f10(&mut a);
    wait_for(&mut a, "end", |a| ["Prozess beendet", "fehlgeschlagen"].iter().any(|t| run_text(a).contains(t)));
    let text = run_text(&mut a);
    assert!(text.contains("$ gcc -Wall main.c liste.c werkzeug.c -o build/main -lm"), "{text}");
    assert!(text.contains("Prozess beendet mit Code 0"), "{text}");
}

#[test]
fn build_errors_are_counted_selected_and_open_on_enter() {
    if !has("gcc") {
        return;
    }
    let (_d, mut a) = c_project("run-error", &[("main.c", "int main(void)\n{\n    return 0;\n}\n")], FAST);
    // An unsaved edit: Ctrl+F9 saves before building.
    let at = a.docs[0].doc.rope().line_to_char(2);
    a.docs[0].doc.set_sels(Selections::caret(at));
    typ(&mut a, "    int y = ;\n");
    ctrl_f(&mut a, 9);
    wait_for(&mut a, "build end", |a| a.run.phase == Phase::Idle);
    let text = run_text(&mut a);
    assert!(text.contains("Bauen fehlgeschlagen: 1 Fehler"), "{text}");
    assert!(a.run.open && a.run.focused, "errors take the focus");
    let row = a.run.selected.expect("first error selected");
    assert!(a.run.console.lines()[row].contains("main.c:3:"), "{text}");
    ctrl(&mut a, 'c');
    let copied = a.clipboard.get().0;
    assert!(copied.contains("main.c:3:") && copied.contains("Bauen fehlgeschlagen"), "{copied}");
    assert!(a.run.focused, "copying keeps the focus");

    // Shift+↓ marks whole rows from the selected error on; Ctrl+C copies just those.
    key(&mut a, KeyCode::Down, M::SHIFT);
    ctrl(&mut a, 'c');
    let lines = a.run.console.lines();
    let want = format!("{}\n{}", lines[row].trim_end(), lines[row + 1].trim_end());
    assert_eq!(a.clipboard.get().0, want);
    key(&mut a, KeyCode::Esc, M::NONE);
    assert!(a.run.sel.is_none() && a.run.focused, "first Esc drops the mark");

    // Mouse: dragging over the error marks part of it and opens nothing.
    let (x, y) = find_on_screen(&mut a, "main.c:3:");
    mouse_at(&mut a, MouseEventKind::Down(MouseButton::Left), x, y);
    mouse_at(&mut a, MouseEventKind::Drag(MouseButton::Left), x + 6, y);
    mouse_at(&mut a, MouseEventKind::Up(MouseButton::Left), x + 6, y);
    assert!(a.run.focused, "a drag opens no place");
    ctrl(&mut a, 'c');
    assert_eq!(a.clipboard.get().0, "main.c");

    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(!a.run.focused);
    assert_eq!(caret_line(&a), 2);

    // A plain click on the error opens it on release.
    a.docs[0].doc.set_sels(Selections::caret(0));
    std::thread::sleep(std::time::Duration::from_millis(450));
    mouse_at(&mut a, MouseEventKind::Down(MouseButton::Left), x + 2, y);
    assert_eq!(caret_line(&a), 0, "not yet on press");
    mouse_at(&mut a, MouseEventKind::Up(MouseButton::Left), x + 2, y);
    assert_eq!(caret_line(&a), 2);
}

#[test]
fn a_build_error_after_tabs_and_umlauts_opens_at_its_column() {
    if !has("gcc") {
        return;
    }
    // gcc counts a tab up to the next multiple of 8 unless told to count bytes.
    let line = "\t\tconst char *s = \"ä\"; int x = y;";
    let (_d, mut a) =
        c_project("run-col", &[("main.c", &format!("int main(void)\n{{\n{line}\n\treturn 0;\n}}\n"))], FAST);
    ctrl_f(&mut a, 9);
    wait_for(&mut a, "build end", |a| a.run.phase == Phase::Idle);
    let text = run_text(&mut a);
    assert!(text.contains("Bauen fehlgeschlagen"), "{text}");
    key(&mut a, KeyCode::Enter, M::NONE);
    let dv = &a.docs[a.active];
    let head = dv.doc.sels().primary().head;
    let y = line.chars().position(|c| c == 'y').unwrap();
    assert_eq!(head - dv.doc.rope().line_to_char(2), y, "{text}");
}

#[test]
fn ctrl_alt_down_walks_the_places_from_the_editor() {
    if !has("gcc") {
        return;
    }
    let (_d, mut a) =
        c_project("run-next", &[("main.c", "int main(void)\n{\n    int a;\n    int b;\n    return 0;\n}\n")], FAST);
    ctrl_f(&mut a, 9);
    wait_for(&mut a, "build end", |a| a.run.phase == Phase::Idle);
    let text = run_text(&mut a);
    assert!(text.contains("Gebaut: 2 Warnungen"), "{text}");
    assert!(a.run.open && !a.run.focused, "a successful build leaves the focus in the editor");
    ctrl_alt(&mut a, KeyCode::Down);
    let first = caret_line(&a);
    ctrl_alt(&mut a, KeyCode::Down);
    let second = caret_line(&a);
    let mut both = [first, second];
    both.sort();
    assert_eq!(both, [2, 3]);
    ctrl_alt(&mut a, KeyCode::Up);
    assert_eq!(caret_line(&a), first);
}

#[test]
fn ctrl_f2_stops_endless_output() {
    if !has("gcc") {
        return;
    }
    let (_d, mut a) = c_project(
        "run-endless",
        &[("main.c", "#include <stdio.h>\nint main(void)\n{\n    for (;;)\n        printf(\"x\");\n}\n")],
        FAST,
    );
    shift_f10(&mut a);
    wait_for(&mut a, "running", |a| a.run.phase == Phase::Running);
    for _ in 0..20 {
        a.tick(Instant::now());
    }
    let t = Instant::now();
    ctrl_f(&mut a, 2);
    wait_for(&mut a, "stopped", |a| a.run.phase == Phase::Idle);
    assert!(t.elapsed() < Duration::from_secs(3));
    assert!(run_text(&mut a).contains("Prozess beendet durch Signal 15 (Terminated)"));
}

#[test]
fn output_of_a_forked_child_after_the_parent_exited_still_shows() {
    if !has("gcc") {
        return;
    }
    let (_d, mut a) = c_project(
        "run-fork",
        &[(
            "main.c",
            "#include <stdio.h>\n#include <unistd.h>\nint main(void)\n{\n    if (fork() == 0) {\n        usleep(300000);\n        printf(\"Kind %d\\n\", 42);\n        return 0;\n    }\n    puts(\"Eltern\");\n    return 5;\n}\n",
        )],
        FAST,
    );
    shift_f10(&mut a);
    wait_for(&mut a, "end", |a| run_text(a).contains("Prozess beendet"));
    let text = run_text(&mut a);
    assert!(text.contains("Eltern") && text.contains("Kind 42"), "{text}");
    assert!(text.contains("Prozess beendet mit Code 5"), "{text}");
    let child = text.find("Kind 42").unwrap();
    assert!(child < text.find("Prozess beendet").unwrap(), "the run ends after the child: {text}");
}

#[test]
fn stop_while_only_a_child_runs_says_stopped() {
    if !has("gcc") {
        return;
    }
    let (_d, mut a) = c_project(
        "run-fork-stop",
        &[(
            "main.c",
            "#include <stdio.h>\n#include <unistd.h>\nint main(void)\n{\n    if (fork() == 0) {\n        sleep(30);\n        return 0;\n    }\n    puts(\"Eltern fertig\");\n    return 0;\n}\n",
        )],
        FAST,
    );
    shift_f10(&mut a);
    wait_for(&mut a, "parent output", |a| run_text(a).contains("Eltern fertig"));
    ctrl_f(&mut a, 2);
    wait_for(&mut a, "end", |a| run_text(a).contains("Prozess beendet"));
    let text = run_text(&mut a);
    assert!(text.contains("(abgebrochen)"), "Stop ended the child, not a normal end: {text}");
}

#[test]
fn shift_f10_while_running_restarts() {
    if !has("gcc") {
        return;
    }
    let (_d, mut a) = c_project(
        "run-again",
        &[(
            "main.c",
            "#include <stdio.h>\n#include <unistd.h>\nint main(void)\n{\n    puts(\"start\");\n    fflush(stdout);\n    pause();\n}\n",
        )],
        FAST,
    );
    shift_f10(&mut a);
    wait_for(&mut a, "first run", |a| run_text(a).contains("start"));
    let first = a.run.console.pid().expect("running");
    // The title promises Shift+Esc: it hides the window also while the program runs.
    assert!(a.run_focused());
    key(&mut a, KeyCode::Esc, M::SHIFT);
    assert!(!a.run.open && a.run.console.pid() == Some(first), "hidden, still running");
    shift_f10(&mut a);
    wait_for(&mut a, "second run", |a| run_text(a).contains("start"));
    assert_ne!(a.run.console.pid(), Some(first));
    assert_eq!(run_text(&mut a).matches("$ gcc").count(), 1, "fresh output");
    let end = Instant::now() + Duration::from_secs(5);
    // SAFETY: probing with signal 0.
    while unsafe { libc::kill(first as i32, 0) } == 0 {
        assert!(Instant::now() < end, "old program still alive");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn shift_f10_without_main_runs_the_last_program() {
    if !has("gcc") {
        return;
    }
    let (d, mut a) = c_project(
        "run-last",
        &[
            ("liste.h", "int f(void);\n"),
            ("main.c", "#include <stdio.h>\nint main(void) { puts(\"hallo\"); return 0; }\n"),
        ],
        FAST,
    );
    shift_f10(&mut a);
    assert_eq!(a.status(), Some("Keine main()-Funktion in dieser Datei"));
    a.open(&d.join("main.c"));
    shift_f10(&mut a);
    wait_for(&mut a, "first run", |a| a.run.phase == Phase::Idle && run_text(a).contains("Code 0"));
    a.open(&d.join("liste.h"));
    shift_f10(&mut a);
    wait_for(&mut a, "last program again", |a| a.run.phase == Phase::Idle && run_text(a).contains("hallo"));
    assert!(run_text(&mut a).contains("build/main"));
}

#[test]
fn missing_compiler_names_the_apt_package() {
    let (_d, mut a) =
        c_project("run-nocc", &[("main.c", "int main(void) { return 0; }\n")], "cc = \"myde-gcc-fehlt\"\n");
    shift_f10(&mut a);
    let text = run_text(&mut a);
    assert!(text.contains("myde-gcc-fehlt nicht gefunden (sudo apt install myde-gcc-fehlt)"), "{text}");
    assert!(text.contains("Bauen fehlgeschlagen"));
    assert_eq!(a.run.phase, Phase::Idle);
}

#[test]
fn sanitizer_report_selects_the_project_line() {
    if !has("gcc") {
        return;
    }
    let (_d, mut a) = c_project(
        "run-asan",
        &[(
            "main.c",
            "#include <stdio.h>\n#include <stdlib.h>\nint main(int argc, char **argv)\n{\n    int *p = malloc(3 * sizeof *p);\n    p[argc + 2] = 7;\n    printf(\"%d %s\\n\", p[argc + 2], argv[0]);\n    free(p);\n    return 0;\n}\n",
        )],
        "cflags = [\"-g\", \"-fsanitize=address,undefined\"]\n",
    );
    shift_f10(&mut a);
    wait_for(&mut a, "program end", |a| run_text(a).contains("Prozess beendet mit Code"));
    let text = run_text(&mut a);
    assert!(text.contains("heap-buffer-overflow"), "{text}");
    let row = a.run.selected.expect("place selected");
    assert!(a.run.console.lines()[row].contains("main.c:6"), "{text}");
}

/// `cargo run` prints the compiler's warnings (`--> src/main.rs:14:9`) before the program's own
/// output; the end of a run must not scroll back to them and hide the output.
#[test]
fn compiler_pointers_before_the_output_are_no_jump_target() {
    if !has("gcc") {
        return;
    }
    let src = "#include <stdio.h>\nint main(void)\n{\n    puts(\"  --> main.c:3:1\");\n    for (int i = 0; i < 60; i++)\n        printf(\"Zeile %d\\n\", i);\n    puts(\"ENDE\");\n    return 0;\n}\n";
    let (_d, mut a) = c_project("run-cargo-warn", &[("main.c", src)], FAST);
    shift_f10(&mut a);
    wait_for(&mut a, "program end", |a| run_text(a).contains("Prozess beendet mit Code"));
    let text = run_text(&mut a);
    assert_eq!(a.run.selected, None, "{text}");
    let mut t = Terminal::new(TestBackend::new(100, 30)).unwrap();
    t.draw(|f| a.render(f)).unwrap();
    let rows = myde_tui::buffer_lines(t.backend().buffer());
    assert!(rows.iter().any(|r| r.contains("ENDE")), "the end of the output stays visible:\n{}", rows.join("\n"));
}

#[test]
fn run_window_renders_header_and_underlines_places() {
    if !has("gcc") {
        return;
    }
    let (_d, mut a) = c_project("run-render", &[("main.c", "int main(void)\n{\n    int y = ;\n}\n")], FAST);
    ctrl_f(&mut a, 9);
    wait_for(&mut a, "build end", |a| a.run.phase == Phase::Idle);
    let mut t = Terminal::new(TestBackend::new(100, 30)).unwrap();
    t.draw(|f| a.render(f)).unwrap();
    let buf = t.backend().buffer().clone();
    let rows = myde_tui::buffer_lines(&buf);
    assert!(rows.iter().any(|r| r.contains("Run: ") && r.contains("Ctrl+F2")));
    let y = rows.iter().position(|r| r.contains("main.c:3:")).expect("place row");
    let x = rows[y].find("main.c").unwrap() as u16;
    assert!(buf[(x, y as u16)].modifier.contains(Modifier::UNDERLINED));
}

const EINS: &str = "#include <stdio.h>\nint main(void) { puts(\"eins\"); return 0; }\n";
const ZWEI: &str = "#include <stdio.h>\nint main(void) { puts(\"zwei\"); return 0; }\n";

#[test]
fn make_project_runs_the_program_named_like_the_file() {
    if !has("gcc") || !has("make") {
        return;
    }
    let (_d, mut a) = c_project(
        "run-make",
        &[("aufgabe2.c", ZWEI), ("aufgabe1.c", EINS), ("Makefile", "all: aufgabe1 aufgabe2\n")],
        FAST,
    );
    shift_f10(&mut a);
    wait_for(&mut a, "end", |a| run_text(a).contains("Prozess beendet"));
    let text = run_text(&mut a);
    assert!(text.contains("$ make") && text.contains("zwei") && !text.contains("eins"), "{text}");
}

#[test]
fn make_with_several_programs_asks_once() {
    if !has("gcc") || !has("make") {
        return;
    }
    let (_d, mut a) = c_project(
        "run-pick",
        &[("hilfe.h", "\n"), ("aufgabe1.c", EINS), ("aufgabe2.c", ZWEI), ("Makefile", "all: aufgabe1 aufgabe2\n")],
        FAST,
    );
    shift_f10(&mut a);
    wait_for(&mut a, "question", |a| matches!(a.overlay, Overlay::Pick(_)));
    let Overlay::Pick(p) = &mut a.overlay else { unreachable!() };
    p.selected = p.rows.iter().position(|r| r == "aufgabe1").expect("listed");
    key(&mut a, KeyCode::Enter, M::NONE);
    wait_for(&mut a, "eins", |a| a.run.phase == Phase::Idle && run_text(a).contains("eins"));
    shift_f10(&mut a);
    wait_for(&mut a, "again", |a| a.run.phase == Phase::Idle && run_text(a).contains("eins"));
    assert!(matches!(a.overlay, Overlay::None), "asked only once");
}

#[test]
fn cmake_project_configures_once_and_runs() {
    if !has("gcc") || !has("cmake") {
        return;
    }
    let (d, mut a) = c_project(
        "run-cmake",
        &[
            ("hallo.c", "#include <stdio.h>\nint main(void) { puts(\"hallo welt\"); return 0; }\n"),
            ("CMakeLists.txt", "cmake_minimum_required(VERSION 3.10)\nproject(p C)\nadd_executable(hallo hallo.c)\n"),
        ],
        FAST,
    );
    shift_f10(&mut a);
    wait_for(&mut a, "end", |a| run_text(a).contains("Prozess beendet"));
    let text = run_text(&mut a);
    assert!(text.contains("$ cmake -S . -B build") && text.contains("hallo welt"), "{text}");
    assert!(d.join("build/compile_commands.json").is_file());
    shift_f10(&mut a);
    wait_for(&mut a, "again", |a| a.run.phase == Phase::Idle && run_text(a).contains("hallo welt"));
    assert!(!run_text(&mut a).contains("cmake -S"), "configured once");
}

#[test]
fn undefined_reference_names_the_file_not_built() {
    if !has("gcc") {
        return;
    }
    let (_d, mut a) = c_project(
        "run-undef",
        &[
            ("main.c", "int hilfe(void);\nint main(void) { return hilfe(); }\n"),
            ("werkzeug.c", "int hilfe(void) { return 0; }\n"),
        ],
        FAST,
    );
    shift_f10(&mut a);
    wait_for(&mut a, "build end", |a| a.run.phase == Phase::Idle);
    let text = run_text(&mut a);
    assert!(
        text.contains("`hilfe` steht in werkzeug.c, die nicht mitgebaut wurde – fehlt #include \"werkzeug.h\"?"),
        "{text}"
    );
    assert!(text.contains("Bauen fehlgeschlagen: 1 Fehler"), "{text}");
}

fn flags_project(name: &str) -> (PathBuf, App) {
    let d = tmp(name);
    config(&d, &format!("[build]\n{FAST}"));
    fs::write(d.join("main.c"), "int main(void) { return 0; }\n").unwrap();
    let a = app_in(&d, &["main.c"]);
    (d, a)
}

#[test]
fn compile_flags_are_offered_and_written() {
    if !has("gcc") {
        return;
    }
    let (d, mut a) = flags_project("run-flags-yes");
    shift_f10(&mut a);
    assert!(matches!(a.overlay, Overlay::Confirm(_)));
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(fs::read_to_string(d.join("compile_flags.txt")).unwrap(), "-Wall\n-Wextra\n-I.\n");
    wait_for(&mut a, "run", |a| run_text(a).contains("Prozess beendet mit Code 0"));
}

#[test]
fn compile_flags_are_never_written_through_a_link() {
    // A project may bring compile_flags.txt as a dangling link to a file elsewhere.
    let (d, mut a) = flags_project("run-flags-link");
    std::os::unix::fs::symlink(d.join("anderswo.txt"), d.join("compile_flags.txt")).unwrap();
    shift_f10(&mut a);
    assert!(matches!(a.overlay, Overlay::Confirm(_)));
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(!d.join("anderswo.txt").exists(), "written through the link");
    assert!(fs::symlink_metadata(d.join("compile_flags.txt")).unwrap().file_type().is_symlink());
}

#[test]
fn declined_compile_flags_still_build_and_are_not_asked_again() {
    if !has("gcc") {
        return;
    }
    let (d, mut a) = flags_project("run-flags-no");
    shift_f10(&mut a);
    assert!(matches!(a.overlay, Overlay::Confirm(_)), "asked first");
    key(&mut a, KeyCode::Esc, M::NONE);
    assert!(!d.join("compile_flags.txt").exists());
    wait_for(&mut a, "run", |a| run_text(a).contains("Prozess beendet mit Code 0"));
    shift_f10(&mut a);
    assert!(matches!(a.overlay, Overlay::None), "asked once per session");
}

/// `d/a.c` with a Makefile whose recipe for `a` runs `recipe` (gengtk's Makefile writes
/// compile_flags.txt that way), and the fake server under the name `server`: only clangd hears
/// of new compile flags. Returns the record file and the app with the server ready.
fn make_with_server(d: &Path, recipe: &str, server: &str, script: Value) -> (PathBuf, App) {
    fs::write(d.join("a.c"), "int main(void) { return 0; }\n").unwrap();
    fs::write(d.join("Makefile"), format!("a: a.c\n\t{recipe}\n\tcc -o a a.c\n")).unwrap();
    let rec = fake_lsp(d, &script);
    let bin = Path::new(env!("CARGO_BIN_EXE_myde")).with_file_name("examples/fake_lsp");
    std::os::unix::fs::symlink(bin, d.join(server)).unwrap();
    let cmd = format!("[lsp]\ncommand = [{:?}, {:?}]\n", d.join(server).display(), d.join("script.json").display());
    fs::write(d.join("config/config.toml"), cmd).unwrap();
    let mut a = App::new(Options {
        files: vec![d.join("a.c")],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    assert!(pump(&mut a, |a| a.lsp.is_ready()));
    (rec, a)
}

/// Ctrl+F9 and the wait for the build's end.
fn build_only(a: &mut App) {
    ctrl_f(a, 9);
    wait_for(a, "build", |a| a.run.phase == Phase::Idle && run_text(a).contains("Gebaut"));
}

fn opens(rec: &Path) -> usize {
    recorded(rec).matches("textDocument/didOpen").count()
}

/// Runs the app (server answers and ticks: a restarted server starts on a tick) until `cond`
/// holds, at most 10 s.
fn until(a: &mut App, cond: impl Fn(&App) -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs(10);
    while Instant::now() < end {
        a.poll_lsp();
        a.tick(Instant::now());
        a.after_event();
        if cond(a) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}

/// Runs the app for `ms` milliseconds (a restart would open the file again meanwhile).
fn settle(a: &mut App, ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        a.poll_lsp();
        a.tick(Instant::now());
        a.after_event();
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_build_writing_compile_flags_restarts_clangd() {
    if !has("make") || !has("cc") {
        return;
    }
    let d = tmp("flags-by-make");
    let (rec, mut a) = make_with_server(&d, "printf -- '-I.\\n' > compile_flags.txt", "clangd", json!({}));
    // The server records didOpen a moment after it is ready.
    assert!(until(&mut a, |_| opens(&rec) == 1));
    build_only(&mut a);
    assert!(until(&mut a, |_| opens(&rec) == 2), "clangd sees the new flags without an edit");
    // Built again: make leaves the file as it is, clangd keeps running.
    fs::write(d.join("Makefile"), "a: a.c\n\tcc -o a a.c\n").unwrap();
    build_only(&mut a);
    settle(&mut a, 1000);
    assert_eq!(opens(&rec), 2, "unchanged flags: no restart");
}

#[test]
fn a_failed_build_that_wrote_compile_flags_restarts_clangd_too() {
    if !has("make") {
        return;
    }
    let d = tmp("flags-by-make-failed");
    let (rec, mut a) = make_with_server(&d, "printf -- '-I.\\n' > compile_flags.txt; false", "clangd", json!({}));
    ctrl_f(&mut a, 9);
    wait_for(&mut a, "build", |a| a.run.phase == Phase::Idle && run_text(a).contains("fehlgeschlagen"));
    assert!(until(&mut a, |_| opens(&rec) == 2), "gengtk writes the flags before compiling");
}

#[test]
fn new_compile_flags_restart_no_other_server() {
    if !has("make") || !has("cc") {
        return;
    }
    let d = tmp("flags-other-server");
    let (rec, mut a) = make_with_server(&d, "printf -- '-I.\\n' > compile_flags.txt", "ccls", json!({}));
    build_only(&mut a);
    settle(&mut a, 1000);
    assert_eq!(opens(&rec), 1);
}

#[test]
fn new_compile_flags_do_not_bring_back_a_given_up_clangd() {
    if !has("make") {
        return;
    }
    let d = tmp("flags-crashed");
    fs::write(d.join("a.c"), "int main(void) { return 0; }\n").unwrap();
    let script = json!({"exit_on": "textDocument/didOpen"});
    let (rec, mut a) = {
        // Ready is never reached: the server dies on every didOpen.
        fs::write(d.join("Makefile"), "a: a.c\n\tprintf -- '-I.\\n' > compile_flags.txt\n").unwrap();
        let rec = fake_lsp(&d, &script);
        let bin = Path::new(env!("CARGO_BIN_EXE_myde")).with_file_name("examples/fake_lsp");
        std::os::unix::fs::symlink(bin, d.join("clangd")).unwrap();
        let cmd =
            format!("[lsp]\ncommand = [{:?}, {:?}]\n", d.join("clangd").display(), d.join("script.json").display());
        fs::write(d.join("config/config.toml"), cmd).unwrap();
        let a = App::new(Options {
            files: vec![d.join("a.c")],
            state_dir: d.join("state"),
            config_dir: d.join("config"),
            system_clipboard: false,
        });
        (rec, a)
    };
    for _ in 1..5 {
        assert!(pump(&mut a, |a| lsp_label(a).ends_with("neu…")));
        a.tick(Instant::now() + Duration::from_secs(31));
    }
    assert!(pump(&mut a, |a| lsp_label(a).contains("abgestürzt")), "{}", lsp_label(&a));
    build_only(&mut a);
    settle(&mut a, 1000);
    assert!(lsp_label(&a).contains("abgestürzt"), "only „Sprachserver neu starten“ brings it back");
    assert_eq!(opens(&rec), 5);
}

/// Without clangd the gcc check reads compile_flags.txt, but only after an edit: a build that
/// writes it checks the open files again.
#[test]
fn a_build_writing_compile_flags_rechecks_without_clangd() {
    if !has("make") || !has("gcc") {
        return;
    }
    let d = tmp("flags-offline");
    config(&d, "");
    fs::write(d.join("a.c"), "#ifndef MIT\n#error ohne -DMIT\n#endif\nint main(void) { return 0; }\n").unwrap();
    fs::write(d.join("Makefile"), "a: a.c\n\tprintf -- '-DMIT\\n' > compile_flags.txt\n\tcc -DMIT -o a a.c\n").unwrap();
    let mut a = app_in(&d, &["a.c"]);
    wait_for(&mut a, "gcc check", |a| !a.docs[0].diags.is_empty());
    build_only(&mut a);
    wait_for(&mut a, "check with the new flags", |a| a.docs[0].diags.is_empty());
}

/// Saving compile_flags.txt in myDE checks the open C files again without clangd too.
#[test]
fn saving_compile_flags_rechecks_without_clangd() {
    if !has("gcc") {
        return;
    }
    let d = tmp("flags-saved-offline");
    config(&d, "");
    fs::write(d.join("a.c"), "#ifndef MIT\n#error ohne -DMIT\n#endif\nint main(void) { return 0; }\n").unwrap();
    fs::write(d.join("compile_flags.txt"), "-Wall\n").unwrap();
    let mut a = app_in(&d, &["a.c"]);
    wait_for(&mut a, "gcc check", |a| !a.docs[0].diags.is_empty());
    a.open(&d.join("compile_flags.txt"));
    typ(&mut a, "-DMIT\n");
    key(&mut a, KeyCode::Char('s'), M::CONTROL);
    assert!(fs::read_to_string(d.join("compile_flags.txt")).unwrap().contains("-DMIT"));
    wait_for(&mut a, "check with the new flags", |a| a.docs[0].diags.is_empty());
}

// ---- M4 review fixes ----

#[test]
fn alt1_and_opening_a_file_take_the_focus_from_terminal_and_run() {
    let (d, mut a) = with_sh("focus-move");
    alt_f12(&mut a);
    alt(&mut a, '1');
    assert!(a.tree_focused() && !a.term.focused, "Alt+1 from the terminal");
    alt_f12(&mut a);
    assert!(a.term.focused && !a.tree_focused());
    fs::write(d.join("b.c"), "int b;\n").unwrap();
    a.open(&d.join("b.c"));
    assert!(!a.term.focused, "an opened file takes the focus");
    a.run.open = true;
    a.run.focused = true;
    alt(&mut a, '1');
    assert!(a.tree_focused() && !a.run.focused, "Alt+1 from the Run window");
}

#[test]
fn rerun_builds_the_current_include_list() {
    if !has("gcc") {
        return;
    }
    let (d, mut a) = c_project(
        "run-rerun",
        &[("main.c", "#include <stdio.h>\nint main(void) { puts(\"eins\"); return 0; }\n")],
        FAST,
    );
    shift_f10(&mut a);
    wait_for(&mut a, "first run", |a| a.run.phase == Phase::Idle && run_text(a).contains("Code 0"));
    fs::write(d.join("liste.h"), "int doppelt(int x);\n").unwrap();
    fs::write(d.join("liste.c"), "#include \"liste.h\"\nint doppelt(int x) { return 2 * x; }\n").unwrap();
    fs::write(
        d.join("main.c"),
        "#include <stdio.h>\n#include \"liste.h\"\nint main(void) { printf(\"%d\\n\", doppelt(21)); return 0; }\n",
    )
    .unwrap();
    a.reload(0);
    a.open(&d.join("liste.c"));
    ctrl_f(&mut a, 5);
    wait_for(&mut a, "rerun", |a| a.run.phase == Phase::Idle && run_text(a).contains("Prozess beendet"));
    let text = run_text(&mut a);
    assert!(text.contains("main.c liste.c") && text.contains("42"), "{text}");
}

#[test]
fn unwritable_state_dir_is_reported() {
    let d = tmp("nostate");
    no_lsp(&d);
    let locked = d.join("locked");
    fs::create_dir(&locked).unwrap();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o500)).unwrap();
    let app = App::new(Options {
        files: vec![],
        state_dir: locked.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    assert_eq!(app.status(), Some(myde_core::paths::NO_BACKUPS));
}

// ---- audit: core data integrity ----

fn read_only_project(name: &str) -> (PathBuf, App) {
    let d = tmp(name);
    let proj = d.join("proj");
    fs::create_dir_all(&proj).unwrap();
    fs::write(proj.join("a.c"), "a").unwrap();
    no_lsp(&d);
    let a = App::new(Options {
        files: vec![proj.join("a.c")],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    (proj, a)
}

#[test]
fn undo_after_quit_warning_disarms_quit() {
    let (proj, mut a) = read_only_project("quit-undo");
    insert(&mut a, "xy");
    insert(&mut a, "z");
    fs::set_permissions(proj.join("a.c"), fs::Permissions::from_mode(0o444)).unwrap();
    fs::set_permissions(&proj, fs::Permissions::from_mode(0o555)).unwrap();
    a.request_quit();
    assert!(matches!(a.overlay, Overlay::Message(_)));
    // Any key closes the message and still acts: here it changes the buffer.
    ctrl(&mut a, 'z');
    a.request_quit();
    fs::set_permissions(&proj, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(!a.should_exit(), "a changed buffer needs a fresh confirmation");
    assert!(matches!(a.overlay, Overlay::Message(_)));
}

/// A regular file where the Local History directory should be: every snapshot fails.
fn break_history(d: &Path) {
    let h = d.join("state/history");
    let _ = fs::remove_dir_all(&h);
    fs::create_dir_all(d.join("state")).unwrap();
    fs::write(h, "not a directory").unwrap();
}

#[test]
fn reload_without_backup_keeps_unsaved_buffer() {
    let d = tmp("reload-nobackup");
    fs::write(d.join("a.c"), "a").unwrap();
    let mut a = app_in(&d, &["a.c"]);
    insert(&mut a, "x");
    fs::write(d.join("a.c"), "external").unwrap();
    later(&mut a);
    assert!(matches!(a.overlay, Overlay::ExternalChange(0)));
    break_history(&d);
    key(&mut a, KeyCode::Char('r'), M::NONE);
    assert_eq!(text(&a), "xa", "unsaved edits must not be dropped without a Local History copy");
    assert!(a.docs[0].conflict);
    assert!(a.status().unwrap().contains("Local History"));
    // Asked again and confirmed: goes ahead (no backup folder must not block the decision forever).
    ctrl(&mut a, 's');
    assert!(matches!(a.overlay, Overlay::ExternalChange(0)));
    key(&mut a, KeyCode::Char('r'), M::NONE);
    assert_eq!(text(&a), "external");
}

#[test]
fn keep_mine_without_backup_keeps_external_version() {
    let d = tmp("keep-nobackup");
    fs::write(d.join("a.c"), "a").unwrap();
    let mut a = app_in(&d, &["a.c"]);
    insert(&mut a, "x");
    fs::write(d.join("a.c"), "external work").unwrap();
    later(&mut a);
    assert!(matches!(a.overlay, Overlay::ExternalChange(0)));
    break_history(&d);
    key(&mut a, KeyCode::Char('k'), M::NONE);
    assert_eq!(fs::read_to_string(d.join("a.c")).unwrap(), "external work");
    assert!(a.docs[0].conflict);
    assert!(a.status().unwrap().contains("Local History"));
    ctrl(&mut a, 's');
    assert!(matches!(a.overlay, Overlay::ExternalChange(0)));
    key(&mut a, KeyCode::Char('k'), M::NONE);
    assert_eq!(fs::read_to_string(d.join("a.c")).unwrap(), "xa");
}

fn history_texts(d: &Path, doc: &Path) -> Vec<String> {
    let mut out = Vec::new();
    for root in fs::read_dir(d.join("state/history")).unwrap().flatten() {
        let h = myde_core::local_history::LocalHistory::new(root.path(), 50, 1 << 30);
        for ts in h.list(doc).unwrap() {
            out.push(h.load(doc, ts).unwrap());
        }
    }
    out
}

#[test]
fn restoring_a_journal_keeps_the_newer_disk_version_in_history() {
    let d = tmp("restore-ext");
    fs::write(d.join("a.c"), "orig").unwrap();
    crash_with(&d, "a.c", "QQ");
    fs::write(d.join("a.c"), "external work").unwrap();
    let mut b = app_in(&d, &[]);
    assert!(matches!(b.overlay, Overlay::Recovery(_)));
    b.resolve_recovery(true);
    later(&mut b);
    assert_eq!(fs::read_to_string(d.join("a.c")).unwrap(), "QQorig");
    assert!(history_texts(&d, &d.join("a.c")).contains(&"external work".to_string()));
}

#[test]
fn failed_save_does_not_switch_a_latin1_file_to_utf8() {
    let d = tmp("latin1-fail");
    let proj = d.join("proj");
    fs::create_dir_all(&proj).unwrap();
    fs::write(proj.join("a.c"), b"// Gr\xfc\xdfe\n").unwrap();
    no_lsp(&d);
    let mut a = App::new(Options {
        files: vec![proj.join("a.c")],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    ch(&mut a, '€');
    fs::set_permissions(proj.join("a.c"), fs::Permissions::from_mode(0o444)).unwrap();
    fs::set_permissions(&proj, fs::Permissions::from_mode(0o555)).unwrap();
    ctrl(&mut a, 's');
    fs::set_permissions(&proj, fs::Permissions::from_mode(0o755)).unwrap();
    fs::set_permissions(proj.join("a.c"), fs::Permissions::from_mode(0o644)).unwrap();
    // The € is gone again: the file still fits Latin-1 and must stay byte for byte.
    ctrl(&mut a, 'z');
    ctrl(&mut a, 's');
    assert_eq!(fs::read(proj.join("a.c")).unwrap(), b"// Gr\xfc\xdfe\n");
}
