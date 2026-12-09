//! Options of myde-gui answer without a window, a font or a display (`myde-gui --version` on a
//! freshly installed exam PC).

use std::process::Command;

const EXE: &str = env!("CARGO_BIN_EXE_myde-gui");

/// No display, no font: whatever the machine has, options must not depend on it.
fn bare() -> Command {
    let mut c = Command::new(EXE);
    c.env_remove("DISPLAY").env_remove("WAYLAND_DISPLAY").env("MYDE_GUI_FONT", "/myde-gibt-es-nicht.ttf");
    c
}

#[test]
fn version_answers_without_a_window() {
    for flag in ["--version", "-V"] {
        let out = bare().arg(flag).output().unwrap();
        let s = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success(), "{flag}: {}", String::from_utf8_lossy(&out.stderr));
        assert!(s.starts_with("myde-gui "), "{s}");
        assert!(s.contains("GPL-3.0-or-later"), "{s}");
    }
}

#[test]
fn unknown_options_are_no_file_names() {
    let out = bare().arg("--bogus").output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("Unbekannte Option --bogus") && err.contains("Aufruf"), "{err}");
}
