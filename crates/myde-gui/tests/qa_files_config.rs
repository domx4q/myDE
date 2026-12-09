//! QA: options myde-gui does not know must not become file names.

use std::process::Command;

#[test]
fn unknown_options_are_refused_instead_of_opened_as_files() {
    let d = std::env::temp_dir().join(format!("myde-gui-qa-opt-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    // --version is answered (tests/qa_debian.rs); --check is myde's, not myde-gui's.
    for opt in ["--check", "--bogus"] {
        // DISPLAY unset: without the check it would fail later for another reason.
        let out = Command::new(env!("CARGO_BIN_EXE_myde-gui"))
            .arg(opt)
            .current_dir(&d)
            .env_remove("DISPLAY")
            .env_remove("WAYLAND_DISPLAY")
            .env("MYDE_STATE_DIR", d.join("state"))
            .env("MYDE_CONFIG_DIR", d.join("config"))
            .output()
            .unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(1), "{opt}: {err}");
        assert!(err.contains("Unbekannte Option"), "{opt}: {err}");
    }
}
