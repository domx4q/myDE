use myde_core::Change;
use myde_core::journal::Journal;
use std::fs;
use std::process::Command;

const EXE: &str = env!("CARGO_BIN_EXE_myde");

fn tmp(name: &str) -> std::path::PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-cli-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn version_help_and_unknown_option() {
    let out = Command::new(EXE).arg("--version").output().unwrap();
    assert!(String::from_utf8_lossy(&out.stdout).starts_with("myde "));
    let out = Command::new(EXE).arg("--help").output().unwrap();
    assert!(String::from_utf8_lossy(&out.stdout).contains("--recover"));
    assert!(!Command::new(EXE).arg("--bogus").output().unwrap().status.success());
}

#[test]
fn recover_writes_recovered_files() {
    let d = tmp("recover");
    let state = d.join("state");
    let mut j = Journal::create(&state.join("journal"), &d.join("x.c"), "hello").unwrap();
    j.append(&[Change { from: 5, to: 5, text: "!".into() }]).unwrap();
    drop(j);
    let out = Command::new(EXE).arg("--recover").env("MYDE_STATE_DIR", &state).output().unwrap();
    assert!(out.status.success());
    assert_eq!(fs::read_to_string(d.join("x.c.recovered")).unwrap(), "hello!");
}

#[test]
fn list_unbound_shows_unimplemented_actions() {
    let d = tmp("unbound");
    let out = Command::new(EXE).arg("--list-unbound").env("MYDE_CONFIG_DIR", &d).output().unwrap();
    let s = String::from_utf8_lossy(&out.stdout);
    assert!(s.contains("Debug\tShift+F9"), "{s}");
    assert!(!s.lines().any(|l| l.starts_with("ActivateTerminalToolWindow\t")));
    assert!(!s.lines().any(|l| l.starts_with("FindUsages\t")));
    assert!(!s.lines().any(|l| l.starts_with("CodeCompletion\t")));
    assert!(!s.lines().any(|l| l.starts_with("EditorDuplicate\t")));
}

#[test]
fn recover_never_follows_planted_files() {
    use std::os::unix::fs::PermissionsExt;
    let d = tmp("recover-plant");
    let state = d.join("state");
    let mut j = Journal::create(&state.join("journal"), &d.join("x.c"), "secret").unwrap();
    j.append(&[Change { from: 0, to: 0, text: "!".into() }]).unwrap();
    drop(j);
    fs::write(d.join("victim"), "keep").unwrap();
    std::os::unix::fs::symlink(d.join("victim"), d.join("x.c.recovered")).unwrap();
    let out = Command::new(EXE).arg("--recover").env("MYDE_STATE_DIR", &state).output().unwrap();
    assert!(out.status.success());
    assert_eq!(fs::read_to_string(d.join("victim")).unwrap(), "keep");
    let written = d.join("x.c.recovered.1");
    assert_eq!(fs::read_to_string(&written).unwrap(), "!secret");
    assert_eq!(fs::metadata(&written).unwrap().permissions().mode() & 0o777, 0o600);
}

#[test]
fn config_beside_the_program_is_used() {
    let d = tmp("beside");
    fs::create_dir_all(d.join("config")).unwrap();
    fs::copy(EXE, d.join("myde")).unwrap();
    // An empty action entry removes the shortcut, so Debug is no longer listed.
    fs::write(d.join("config/keymap.xml"), r#"<keymap name="k" parent="$default"><action id="Debug"/></keymap>"#)
        .unwrap();
    let out = Command::new(d.join("myde")).arg("--list-unbound").env_remove("MYDE_CONFIG_DIR").output().unwrap();
    let s = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success());
    assert!(!s.lines().any(|l| l.starts_with("Debug\t")), "{s}");
    let plain = Command::new(EXE).arg("--list-unbound").env("MYDE_CONFIG_DIR", d.join("none")).output().unwrap();
    assert!(String::from_utf8_lossy(&plain.stdout).lines().any(|l| l.starts_with("Debug\t")));
}
