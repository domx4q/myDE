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
