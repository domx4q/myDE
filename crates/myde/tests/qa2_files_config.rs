//! QA round 2 of files, saving, recovery, settings and the command line.

use myde::app::{App, Options};
use myde::overlay::Overlay;
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers as M};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-qa2-fc-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(&d).unwrap();
    d
}

/// myDE on `files` of `<dir>/p`, state and settings beside it.
fn app_in(dir: &Path, files: &[&str]) -> App {
    let cfg = dir.join("config/config.toml");
    if !cfg.exists() {
        fs::create_dir_all(dir.join("config")).unwrap();
        fs::write(cfg, "[lsp]\ncommand = []\n").unwrap();
    }
    fs::create_dir_all(dir.join("p")).unwrap();
    App::new(Options {
        files: files.iter().map(|f| dir.join("p").join(f)).collect(),
        state_dir: dir.join("state"),
        config_dir: dir.join("config"),
        system_clipboard: false,
    })
}

fn key(a: &mut App, code: KeyCode, mods: M) {
    a.handle_event(Event::Key(KeyEvent::new(code, mods)));
    a.after_event();
}

fn ctrl(a: &mut App, c: char) {
    key(a, KeyCode::Char(c), M::CONTROL);
}

fn typ(a: &mut App, s: &str) {
    for c in s.chars() {
        key(a, KeyCode::Char(c), M::NONE);
    }
}

fn screen(a: &mut App, w: u16, h: u16) -> String {
    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(w, h)).unwrap();
    term.draw(|f| a.render(f)).unwrap();
    let buf = term.backend().buffer().clone();
    (0..h).map(|y| (0..w).map(|x| buf[(x, y)].symbol()).collect::<String>()).collect::<Vec<_>>().join("\n")
}

/// Opens the project tree on `rel`.
fn select_tree(a: &mut App, rel: &str) {
    if !a.tree_focused() {
        key(a, KeyCode::Char('1'), M::ALT);
    }
    a.tree.tree.reveal(Path::new(rel));
    a.tree.selected = a.tree.tree.index_of(Path::new(rel)).unwrap_or_else(|| panic!("{rel} not in the tree"));
}

/// `files` (all `int x;`) in `<dir>/p`.
fn project(name: &str, files: &[&str]) -> PathBuf {
    let d = tmp(name);
    fs::create_dir_all(d.join("p")).unwrap();
    for f in files {
        let p = d.join("p").join(f);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, "int x;\n").unwrap();
    }
    d
}

fn later(secs: u64) -> Instant {
    Instant::now() + Duration::from_secs(secs)
}

fn status(a: &App) -> String {
    a.status().unwrap_or_default().to_string()
}

fn names(dir: &Path) -> Vec<std::ffi::OsString> {
    fs::read_dir(dir).unwrap().flatten().map(|e| e.file_name()).collect()
}

#[test]
fn a_deleted_open_file_is_reported_once_and_ctrl_s_writes_it_again() {
    let d = project("deleted", &["a.c"]);
    let mut a = app_in(&d, &["a.c"]);
    fs::remove_file(d.join("p/a.c")).unwrap();
    a.tick(later(5));
    assert!(status(&a).contains("gelöscht") && status(&a).contains("a.c"), "{:?}", a.status());
    key(&mut a, KeyCode::Right, M::NONE);
    a.tick(later(10));
    assert_eq!(a.status(), None, "said once");
    assert!(!d.join("p/a.c").exists(), "only Ctrl+S brings it back (git checkout)");
    ctrl(&mut a, 's');
    assert_eq!(fs::read_to_string(d.join("p/a.c")).unwrap(), "int x;\n", "{:?}", a.status());
}

#[test]
fn ctrl_s_creates_a_new_empty_file() {
    let d = project("empty", &[]);
    let mut a = app_in(&d, &["leer.txt"]);
    ctrl(&mut a, 's');
    assert_eq!(fs::read(d.join("p/leer.txt")).unwrap(), b"", "{:?}", a.status());
}

#[test]
fn an_empty_file_that_cannot_be_created_does_not_pin_its_tab() {
    let d = project("pinned", &["a.c"]);
    let mut a = app_in(&d, &["a.c", "ordner/leer.txt"]);
    a.activate(1);
    // A file took the place of the folder.
    fs::write(d.join("p/ordner"), "").unwrap();
    ctrl(&mut a, 's');
    assert!(status(&a).starts_with("Speichern fehlgeschlagen"), "{:?}", a.status());
    a.close_active();
    assert_eq!(a.docs.len(), 1, "nothing to lose: {:?}", a.status());
}

#[test]
fn reloading_a_missing_file_keeps_the_text() {
    let d = project("missing", &["a.c"]);
    let mut a = app_in(&d, &["a.c"]);
    fs::remove_file(d.join("p/a.c")).unwrap();
    a.reload(0);
    assert_eq!(a.docs[0].doc.rope().to_string(), "int x;\n");
}

#[test]
fn no_conflict_dialog_pops_up_while_typing() {
    let d = project("typing", &["a.c"]);
    let mut a = app_in(&d, &["a.c"]);
    a.tick(later(5));
    typ(&mut a, "k");
    fs::write(d.join("p/a.c"), "int other;\n").unwrap();
    // The stamp check is due (its clock ran ahead above), the last key is only just pressed.
    let edited = a.docs[0].last_edit.unwrap();
    a.docs[0].last_edit = Some(edited + Duration::from_secs(10));
    a.tick(edited + Duration::from_millis(10_100));
    assert!(matches!(a.overlay, Overlay::None));
    a.tick(edited + Duration::from_millis(11_800));
    assert!(matches!(a.overlay, Overlay::ExternalChange(_)), "asked as soon as the keys rest");
}

#[test]
fn a_byte_order_mark_is_no_text_and_survives_saving() {
    let d = project("bom", &[]);
    fs::write(d.join("p/a.c"), "\u{feff}int x;\n").unwrap();
    let mut a = app_in(&d, &["a.c"]);
    assert_eq!(a.docs[0].doc.rope().to_string(), "int x;\n");
    typ(&mut a, "//");
    ctrl(&mut a, 's');
    assert_eq!(fs::read_to_string(d.join("p/a.c")).unwrap(), "\u{feff}//int x;\n");
}

#[test]
fn chmod_makes_an_open_file_editable() {
    use std::os::unix::fs::PermissionsExt;
    let d = project("chmod", &["a.c"]);
    let set = |m| fs::set_permissions(d.join("p/a.c"), fs::Permissions::from_mode(m)).unwrap();
    set(0o444);
    let mut a = app_in(&d, &["a.c"]);
    assert!(a.docs[0].doc.read_only.is_some());
    set(0o644);
    a.tick(later(5));
    assert_eq!(a.docs[0].doc.read_only, None);
}

#[test]
fn the_tree_says_why_an_entry_does_not_open() {
    let d = project("link", &["a.c", "real/b.c"]);
    std::os::unix::fs::symlink("real", d.join("p/link")).unwrap();
    let mut a = app_in(&d, &["a.c"]);
    select_tree(&mut a, "link");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(status(&a).contains("Link auf einen Ordner"), "{:?}", a.status());
}

#[test]
fn renaming_to_nothing_says_that_the_name_is_missing() {
    let d = project("rename", &["a.c", "real/b.c"]);
    let mut a = app_in(&d, &["a.c"]);
    select_tree(&mut a, "real/b.c");
    key(&mut a, KeyCode::F(6), M::SHIFT);
    for _ in 0..5 {
        key(&mut a, KeyCode::Backspace, M::NONE);
        key(&mut a, KeyCode::Delete, M::NONE);
    }
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(a.status(), Some("Name fehlt"));
}

#[test]
fn pasting_in_the_tree_keeps_unusual_names() {
    use std::os::unix::ffi::OsStrExt;
    let d = project("paste", &["a.c", "real/b.c", " x "]);
    let latin1 = std::ffi::OsStr::from_bytes(b"caf\xe9.c");
    fs::write(d.join("p").join(latin1), "x").unwrap();
    let mut a = app_in(&d, &["a.c"]);
    for (start, k) in [("caf", 'x'), (" x", 'c')] {
        select_tree(&mut a, "a.c");
        a.tree.selected = a.tree.tree.rows.iter().position(|r| r.name.starts_with(start)).unwrap();
        ctrl(&mut a, k);
        select_tree(&mut a, "real");
        ctrl(&mut a, 'v');
    }
    let got = names(&d.join("p/real"));
    assert!(got.iter().any(|n| n == latin1) && got.iter().any(|n| n == " x "), "{got:?}");
}

/// The status bar at 80 columns after starting with this config.toml.
fn config_message(text: &str) -> String {
    let d = project("cfg", &["a.c"]);
    fs::create_dir_all(d.join("config")).unwrap();
    // No language server, unless the text has its own table.
    let lsp = if text.contains("[lsp]") { "" } else { "\n[lsp]\ncommand = []\n" };
    fs::write(d.join("config/config.toml"), format!("{text}{lsp}")).unwrap();
    let mut a = app_in(&d, &["a.c"]);
    screen(&mut a, 80, 24).lines().last().unwrap().to_string()
}

#[test]
fn settings_without_effect_are_named_at_the_start() {
    for (text, part) in [
        ("[editor]\ntab_witdh = 2\n", "[editor] tab_witdh"),
        ("[edtior]\ntab_width = 2\n", "[edtior]"),
        ("[lsp.python]\ncomand = [\"pylsp\"]\n", "[lsp.python] comand"),
        ("[features]\nterminl = false\n", "[features] terminl"),
        ("[editor]\nexam_end = \"25:99\"\n", "25:99"),
        ("[sql]\nengine = \"mysql\"\n", "mysql"),
        ("[editor]\ntab_width = \"2\"\n", "Zeile 2: tab_width"),
    ] {
        let bar = config_message(text);
        assert!(bar.contains(part), "{text:?}: {bar}");
    }
    let fine = "[features]\nfind-in-path = true\n[lsp.rust]\ncommand = []\n[sql]\nengine = \"psql\"\n";
    assert!(!config_message(fine).contains("config.toml"), "{}", config_message(fine));
}

#[test]
fn the_shipped_config_has_only_known_settings() {
    let text = fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../dist/config.toml")).unwrap();
    let bar = config_message(&text);
    assert!(!bar.contains("config.toml"), "{bar}");
}

#[test]
fn the_settings_dialog_refuses_a_time_that_does_not_exist() {
    let d = project("dialog", &["a.c"]);
    let mut a = app_in(&d, &["a.c"]);
    key(&mut a, KeyCode::Char('s'), M::CONTROL | M::ALT);
    assert!(matches!(a.overlay, Overlay::Settings(_)));
    typ(&mut a, "klausurende");
    key(&mut a, KeyCode::Enter, M::NONE);
    typ(&mut a, "25:99");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(status(&a).contains("keine Uhrzeit"), "{:?}", a.status());
    assert!(!fs::read_to_string(d.join("config/config.toml")).unwrap().contains("25:99"));
}

#[test]
fn recovery_shows_the_names_and_ends_with_the_newest_text() {
    use myde_core::Change;
    use myde_core::journal::Journal;
    let d = project("recover", &["aufgaben/aufgabe1.c", "aufgaben/aufgabe2.c"]);
    let dir = d.join("state/journal");
    // The newer one first: neither the order of writing nor the file name may decide.
    for (file, text, age) in [("aufgabe1.c", "neu ", 10), ("aufgabe1.c", "alt ", 5000), ("aufgabe2.c", "zwei ", 20)] {
        let before: Vec<_> = if dir.exists() { names(&dir) } else { Vec::new() };
        let mut j = Journal::create(&dir, &d.join("p/aufgaben").join(file), "int x;\n").unwrap();
        j.append(&[Change { from: 0, to: 0, text: text.into() }]).unwrap();
        drop(j);
        let new = names(&dir).into_iter().find(|n| !before.contains(n)).unwrap();
        let f = fs::File::options().append(true).open(dir.join(new)).unwrap();
        f.set_modified(std::time::SystemTime::now() - Duration::from_secs(age)).unwrap();
    }
    // A process another test starts right now holds the locks until its exec.
    let until = later(4);
    while myde_core::journal::scan(&dir).len() < 3 && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(5));
    }
    let mut a = app_in(&d, &["aufgaben/aufgabe1.c"]);
    let s = screen(&mut a, 80, 24);
    assert!(s.contains("aufgabe1.c") && s.contains("aufgabe2.c"), "{s}");
    typ(&mut a, "a");
    let dv = a.docs.iter().find(|x| x.doc.path.ends_with("aufgabe1.c")).unwrap();
    assert_eq!(dv.doc.rope().to_string(), "neu int x;\n");
}

#[test]
fn the_conflict_dialog_is_complete_at_80_columns() {
    let deep = format!("{}/a.c", "unterordner".repeat(8));
    let d = project("conflict", &[&deep, "Makefile"]);
    let mut a = app_in(&d, &[&deep]);
    typ(&mut a, "x");
    fs::remove_file(d.join("p").join(&deep)).unwrap();
    ctrl(&mut a, 's');
    assert!(matches!(a.overlay, Overlay::ExternalChange(_)));
    let s = screen(&mut a, 80, 24);
    assert!(s.contains("/a.c") && s.contains("ungespeicherte Änderungen."), "{s}");
}

#[test]
fn a_failed_save_names_the_reason_before_the_path() {
    let d = project("reason", &[]);
    let mut a = app_in(&d, &["ordner/neu.c"]);
    typ(&mut a, "x");
    // A file took the place of the folder.
    fs::write(d.join("p/ordner"), "").unwrap();
    ctrl(&mut a, 's');
    let s = status(&a);
    assert!(s.starts_with("Speichern fehlgeschlagen: ") && s.ends_with("ordner/neu.c"), "{s}");
}

const EXE: &str = env!("CARGO_BIN_EXE_myde");

#[test]
fn text_options_end_quietly_in_a_closed_pipe() {
    use std::os::unix::process::ExitStatusExt;
    let (r, w) = std::os::unix::net::UnixStream::pair().unwrap();
    drop(r);
    let out = std::process::Command::new(EXE)
        .arg("--help")
        .stdout(std::os::fd::OwnedFd::from(w))
        .stderr(std::process::Stdio::piped())
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stderr), "");
    assert_eq!(out.status.signal(), Some(13), "SIGPIPE like cat or ls");
}

#[test]
fn a_relative_xdg_folder_is_ignored() {
    let d = project("xdg", &[]);
    fs::create_dir_all(d.join("home")).unwrap();
    let out = std::process::Command::new(EXE)
        .arg("--recover")
        .current_dir(d.join("home"))
        .env("HOME", d.join("home"))
        .env("MYDE_STATE_DIR", "")
        .env("XDG_STATE_HOME", "relativ")
        .output()
        .unwrap();
    assert!(out.status.success());
    assert!(!d.join("home/relativ").exists());
    assert!(d.join("home/.local/state/myde").exists());
}
