//! The shipped kitty config must hand every shortcut to myDE, and the launcher must find it.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

const CONF: &str = include_str!("../../../dist/kitty/myde.conf");

#[test]
fn kitty_config_clears_all_terminal_shortcuts() {
    let lines: Vec<&str> = CONF.lines().map(str::trim).filter(|l| !l.starts_with('#') && !l.is_empty()).collect();
    assert!(lines.contains(&"clear_all_shortcuts yes"));
    assert!(lines.iter().all(|l| !l.starts_with("map ") && !l.starts_with("kitty_mod")), "no shortcut may be re-added");
}

const LAUNCHER: &str = include_str!("../../../dist/myde-kitty");

/// A copy of the repository layout with a fake `kitty` that prints its arguments.
fn checkout(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let root = std::env::temp_dir().join(format!("myde-dist-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(root.join("dist/kitty")).unwrap();
    fs::create_dir_all(root.join("bin")).unwrap();
    script(&root.join("dist/myde-kitty"), LAUNCHER);
    fs::write(root.join("dist/kitty/myde.conf"), CONF).unwrap();
    script(&root.join("bin/kitty"), "#!/bin/sh\nprintf '%s\\n' \"$@\"\n");
    root
}

fn script(path: &Path, body: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, body).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

fn launch(root: &Path) -> std::process::Output {
    Command::new(root.join("dist/myde-kitty"))
        .arg("test.c")
        .env("PATH", format!("{}:/usr/bin:/bin", root.join("bin").display()))
        .output()
        .unwrap()
}

#[test]
fn launcher_finds_the_binary_built_in_the_checkout() {
    let root = checkout("built");
    let exe = root.join("target/x86_64-unknown-linux-musl/release/myde");
    script(&exe, "#!/bin/sh\n");
    let out = launch(&root);
    let args = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(args.lines().any(|l| Path::new(l) == exe), "kitty got: {args}");
    assert!(args.lines().any(|l| l == "test.c"));
}

#[test]
fn launcher_explains_a_missing_binary_instead_of_opening_an_empty_window() {
    let root = checkout("missing");
    let out = launch(&root);
    assert!(!out.status.success());
    assert!(out.stdout.is_empty(), "kitty must not start");
    assert!(String::from_utf8_lossy(&out.stderr).contains("cargo build"));
}
