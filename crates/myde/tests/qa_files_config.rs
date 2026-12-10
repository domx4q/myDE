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

#[test]
fn release_never_deletes_other_files_in_the_output_folder() {
    // MYDE_PKG_OUT=~/Schreibtisch must not empty the desktop: only what the script makes goes.
    if ["zip", "python3"].iter().any(|t| Command::new(t).arg("--version").output().is_err()) {
        eprintln!("zip/python3 fehlt – Test übersprungen");
        return;
    }
    let root = tmp("release-out");
    let bin = root.join("fake-myde");
    fs::write(&bin, "x").unwrap();
    let out = root.join("out");
    fs::create_dir_all(&out).unwrap();
    fs::write(out.join("meine-arbeit.c"), "wichtig").unwrap();
    // The first package has a note that is gone before the second. (A myde/ folder the script did
    // not make stays: qa2_deploy.rs.)
    let note = root.join("xdg/myde/notes/alt.md");
    fs::create_dir_all(note.parent().unwrap()).unwrap();
    fs::write(&note, "stale").unwrap();
    let repo = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
    let release = || {
        let r = Command::new(format!("{repo}/scripts/release.sh"))
            .env("MYDE_BIN", &bin)
            .env("MYDE_PKG_OUT", &out)
            .env("XDG_CONFIG_HOME", root.join("xdg"))
            .output()
            .unwrap();
        assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
    };
    release();
    assert!(out.join("myde/notes/alt.md").exists());
    fs::remove_file(&note).unwrap();
    release();
    assert_eq!(fs::read_to_string(out.join("meine-arbeit.c")).unwrap(), "wichtig");
    assert!(!out.join("myde/notes/alt.md").exists(), "the old package is replaced");
    assert!(out.join("myde.zip").is_file() && out.join("myde/myde").is_file());
}

#[test]
fn odd_command_line_files_never_panic() {
    let d = tmp("odd-args");
    fs::create_dir_all(d.join("sub")).unwrap();
    let fifo = d.join("pipe");
    let c = std::ffi::CString::new(fifo.as_os_str().as_encoded_bytes()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
    fs::write(d.join("bin.o"), [0u8, 1, 2, 0xff]).unwrap();
    for files in [
        vec![PathBuf::new()],
        vec![d.join("sub")],
        vec![fifo.clone()],
        vec![d.join("bin.o")],
        vec![d.join("neu/"), d.join("-"), d.join("a.c"), d.join("a.c")],
    ] {
        fs::create_dir_all(d.join("config")).unwrap();
        fs::write(d.join("config/config.toml"), "[lsp]\ncommand = []\n").unwrap();
        let mut a = App::new(Options {
            files,
            state_dir: d.join("state"),
            config_dir: d.join("config"),
            system_clipboard: false,
        });
        a.after_event();
        a.tick(Instant::now() + Duration::from_secs(5));
        assert!(a.docs.iter().filter(|x| x.doc.path == d.join("a.c")).count() <= 1, "one tab per file");
        assert!(a.docs.iter().all(|x| x.doc.path != fifo), "a pipe is never opened");
    }
}

#[test]
fn two_instances_editing_one_file_never_overwrite_each_other_silently() {
    let d = tmp("two-instances");
    fs::write(d.join("a.c"), "base\n").unwrap();
    let mut a = app_in(&d, &["a.c"]);
    let mut b = app_in(&d, &["a.c"]);
    insert(&mut a, "A");
    insert(&mut b, "B");
    assert!(a.save_doc(0));
    assert!(!b.save_doc(0), "the other instance's save must not overwrite silently");
    assert!(b.docs[0].conflict);
    assert_eq!(fs::read_to_string(d.join("a.c")).unwrap(), "Abase\n");
    // B keeps its version: A's text stays in Local History.
    b.keep_mine(0);
    assert_eq!(fs::read_to_string(d.join("a.c")).unwrap(), "Bbase\n");
    assert!(history_texts(&d, &d.join("a.c")).contains(&"Abase\n".to_string()));
    // A, clean now, follows the disk.
    a.tick(Instant::now() + Duration::from_secs(5));
    assert_eq!(a.docs[0].doc.rope().to_string(), "Bbase\n");
}

#[test]
fn an_option_after_a_file_is_not_opened_as_a_file() {
    let d = tmp("late-option");
    let out = Command::new(env!("CARGO_BIN_EXE_myde"))
        .arg(d.join("a.c"))
        .arg("--check")
        .current_dir(&d)
        .env("MYDE_STATE_DIR", d.join("state"))
        .env("MYDE_CONFIG_DIR", d.join("config"))
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{err}");
    assert!(err.contains("Unbekannte Option --check"), "{err}");
}

#[test]
fn a_file_write_protected_after_opening_is_not_overwritten() {
    // chmod 444 while the tab is open: chmod changes neither mtime nor size, so only the save
    // itself can notice. The file stays as it is; the edit waits in the buffer and journal.
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    use std::os::unix::fs::PermissionsExt;
    let d = tmp("protected-later");
    fs::write(d.join("a.c"), "abgabe\n").unwrap();
    let mut a = app_in(&d, &["a.c"]);
    fs::set_permissions(d.join("a.c"), fs::Permissions::from_mode(0o444)).unwrap();
    insert(&mut a, "x");
    assert!(!a.save_doc(0));
    assert_eq!(fs::read_to_string(d.join("a.c")).unwrap(), "abgabe\n");
    assert!(a.status().is_some_and(|s| s.contains("schreibgeschützt")), "{:?}", a.status());
    assert!(a.docs[0].doc.is_dirty(), "the edit stays in the buffer");
    // Writable again: the next save goes through.
    fs::set_permissions(d.join("a.c"), fs::Permissions::from_mode(0o644)).unwrap();
    assert!(a.save_doc(0));
    assert_eq!(fs::read_to_string(d.join("a.c")).unwrap(), "xabgabe\n");
}

#[test]
fn a_new_file_in_a_missing_folder_is_saved_there() {
    let d = tmp("new-folder");
    let mut a = app_in(&d, &["neu/aufgabe.c"]);
    insert(&mut a, "int x;\n");
    assert!(a.save_doc(0), "{:?}", a.status());
    assert_eq!(fs::read_to_string(d.join("neu/aufgabe.c")).unwrap(), "int x;\n");
}
