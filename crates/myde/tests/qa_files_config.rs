//! QA of saving, recovery and the user files (config dir): edge cases that once lost data.

use myde::app::{App, Options};
use myde_core::edit;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-qa-fc-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(&d).unwrap();
    d
}

fn app_in(dir: &Path, files: &[&str]) -> App {
    let cfg = dir.join("config/config.toml");
    if !cfg.exists() {
        fs::create_dir_all(dir.join("config")).unwrap();
        fs::write(cfg, "[lsp]\ncommand = []\n").unwrap();
    }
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

/// Every Local History text of `doc`, newest first.
fn history_texts(d: &Path, doc: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let Ok(roots) = fs::read_dir(d.join("state/history")) else { return out };
    for root in roots.flatten() {
        let h = myde_core::local_history::LocalHistory::new(root.path(), 50, 1 << 30);
        for ts in h.list(doc).unwrap() {
            out.push(h.load(doc, ts).unwrap());
        }
    }
    out
}

#[test]
fn first_save_keeps_the_version_it_overwrites_in_local_history() {
    // Opened, a slip (e.g. Ctrl+A and a key), autosave: the file's own text must stay recoverable
    // after the session, not only through undo.
    let d = tmp("first-save");
    fs::write(d.join("a.c"), "int main(void) { return 0; }\n").unwrap();
    let mut a = app_in(&d, &["a.c"]);
    insert(&mut a, "x");
    assert!(a.save_doc(0));
    let texts = history_texts(&d, &d.join("a.c"));
    assert!(texts.contains(&"int main(void) { return 0; }\n".to_string()), "{texts:?}");
    assert_eq!(texts[0], "xint main(void) { return 0; }\n", "newest entry is the saved text");
    // Later saves do not snapshot the (already kept) disk version again.
    insert(&mut a, "y");
    assert!(a.save_doc(0));
    assert_eq!(history_texts(&d, &d.join("a.c")).len(), 3);
}

#[test]
fn save_after_an_external_reload_keeps_the_external_version() {
    let d = tmp("reload-save");
    fs::write(d.join("a.c"), "mine\n").unwrap();
    let mut a = app_in(&d, &["a.c"]);
    insert(&mut a, "1");
    assert!(a.save_doc(0));
    // Another program writes the file; the clean buffer reloads it.
    std::thread::sleep(Duration::from_millis(20));
    fs::write(d.join("a.c"), "external work\n").unwrap();
    a.tick(Instant::now() + Duration::from_secs(5));
    assert_eq!(a.docs[0].doc.rope().to_string(), "external work\n");
    insert(&mut a, "2");
    assert!(a.save_doc(0));
    assert!(history_texts(&d, &d.join("a.c")).contains(&"external work\n".to_string()));
}

#[test]
fn a_new_file_needs_no_disk_snapshot() {
    let d = tmp("new-file");
    let mut a = app_in(&d, &["neu.c"]);
    insert(&mut a, "x");
    assert!(a.save_doc(0));
    assert_eq!(history_texts(&d, &d.join("neu.c")), vec!["x".to_string()]);
}

#[test]
fn an_unreadable_keymap_is_reported() {
    // Invalid UTF-8 (e.g. an export in a legacy encoding) was ignored silently: the user's keys
    // were simply missing.
    let d = tmp("keymap-bad");
    fs::create_dir_all(d.join("config")).unwrap();
    fs::write(d.join("config/keymap.xml"), b"<keymap name=\"x\">\xff</keymap>").unwrap();
    let a = app_in(&d, &[]);
    assert!(a.status().is_some_and(|s| s.contains("keymap.xml")), "{:?}", a.status());
}

#[test]
fn recover_exports_every_journal_even_when_one_cannot_be_written() {
    use myde_core::Change;
    use myde_core::journal::Journal;
    let d = tmp("recover-partial");
    let state = d.join("state");
    // Sorted first: its folder is gone, so its .recovered file cannot be written.
    let mut a = Journal::create(&state.join("journal"), &d.join("gone/a.c"), "lost").unwrap();
    a.append(&[Change { from: 0, to: 0, text: "1".into() }]).unwrap();
    let mut b = Journal::create(&state.join("journal"), &d.join("z.c"), "kept").unwrap();
    b.append(&[Change { from: 0, to: 0, text: "2".into() }]).unwrap();
    drop((a, b));
    let end = Instant::now() + Duration::from_secs(2);
    while myde_core::journal::scan(&state.join("journal")).len() < 2 && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(5));
    }
    let out = Command::new(env!("CARGO_BIN_EXE_myde")).arg("--recover").env("MYDE_STATE_DIR", &state).output().unwrap();
    assert!(!out.status.success(), "a journal that could not be exported is an error");
    assert!(String::from_utf8_lossy(&out.stderr).contains("gone"));
    assert_eq!(fs::read_to_string(d.join("z.c.recovered")).unwrap(), "2kept", "the others are still exported");
}
