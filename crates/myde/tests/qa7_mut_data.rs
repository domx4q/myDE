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
