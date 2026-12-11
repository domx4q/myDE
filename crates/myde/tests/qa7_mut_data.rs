//! QA round 7, mutation testing of the save, journal and recovery paths: tests for mutants that
//! survived the existing tests.

use myde_core::Change;
use myde_core::journal::Journal;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const EXE: &str = env!("CARGO_BIN_EXE_myde");

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-qa7-data-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(&d).unwrap();
    d
}

/// Waits until `--recover` would see the journals in `state` (see cli.rs `journals_settle`).
fn journals_settle(state: &Path) {
    let end = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while myde_core::journal::scan(&state.join("journal")).is_empty() && std::time::Instant::now() < end {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

#[test]
fn recover_names_the_real_reason_when_the_folder_is_not_writable() {
    use std::os::unix::fs::PermissionsExt;
    if unsafe { libc::geteuid() } == 0 {
        return; // root may write anything
    }
    let d = tmp("recover-ro");
    let state = d.join("state");
    let folder = d.join("abgabe");
    fs::create_dir_all(&folder).unwrap();
    let mut j = Journal::create(&state.join("journal"), &folder.join("x.c"), "text").unwrap();
    j.append(&[Change { from: 4, to: 4, text: "!".into() }]).unwrap();
    drop(j);
    journals_settle(&state);
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o555)).unwrap();
    let out = Command::new(EXE).arg("--recover").env("MYDE_STATE_DIR", &state).output().unwrap();
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o755)).unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success());
    // Not "too many .recovered files" after trying 100 names that all fail the same way.
    assert!(err.contains("os error 13"), "{err}");
    assert!(err.contains("Journal bleibt erhalten"), "{err}");
    assert_eq!(myde_core::journal::scan(&state.join("journal")).len(), 1);
}

fn app_in(dir: &Path, files: &[&str]) -> myde::app::App {
    fs::create_dir_all(dir.join("config")).unwrap();
    fs::write(dir.join("config/config.toml"), "[lsp]\ncommand = []\n").unwrap();
    myde::app::App::new(myde::app::Options {
        files: files.iter().map(|f| dir.join(f)).collect(),
        state_dir: dir.join("state"),
        config_dir: dir.join("config"),
        system_clipboard: false,
    })
}

fn insert(a: &mut myde::app::App, s: &str) {
    let i = a.active;
    let e = myde_core::edit::insert_text(&a.docs[i].doc, s);
    a.docs[i].doc.apply(e).unwrap();
    a.after_event();
}

#[test]
fn local_history_entries_carry_the_time_of_the_save() {
    // The history dialog shows how old each version is; the trash orders its entries by it.
    let d = tmp("history-time");
    fs::write(d.join("a.c"), "alt").unwrap();
    let mut a = app_in(&d, &["a.c"]);
    insert(&mut a, "neu ");
    assert!(a.save_doc(0));
    a.open_history();
    let myde::overlay::Overlay::History(h) = &a.overlay else { panic!("history expected") };
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as u64;
    assert!(h.entries.iter().all(|&t| t + 60_000 > now && t <= now), "{:?} vs {now}", h.entries);
}

#[test]
fn after_closing_a_tab_ctrl_tab_still_knows_the_others() {
    let d = tmp("mru");
    for f in ["a.c", "b.c", "c.c"] {
        fs::write(d.join(f), f).unwrap();
    }
    let mut a = app_in(&d, &["a.c", "b.c", "c.c"]);
    for i in 0..3 {
        a.activate(i);
    }
    a.close_active();
    assert_eq!(a.docs.len(), 2);
    let before = a.active;
    a.switch_recent();
    assert_ne!(a.active, before, "the recent list lost the open tabs");
}

#[test]
fn ctrl_s_leaves_a_vanished_read_only_file_alone() {
    use std::os::unix::fs::PermissionsExt;
    if unsafe { libc::geteuid() } == 0 {
        return; // root may write anything: the tab would not be read-only
    }
    let d = tmp("missing-ro");
    let p = d.join("vorgabe.c");
    fs::write(&p, "int x;\n").unwrap();
    fs::set_permissions(&p, fs::Permissions::from_mode(0o444)).unwrap();
    let mut a = app_in(&d, &["vorgabe.c"]);
    assert!(a.docs[0].doc.read_only.is_some());
    fs::remove_file(&p).unwrap();
    assert!(a.create_missing());
    assert!(!p.exists());
    assert!(!a.docs[0].doc.is_dirty(), "a read-only tab must not turn into unsaved changes");
}
