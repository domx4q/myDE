//! QA round 4: myde-gui reads its command line like myde: `--` ends the options, a missing folder
//! is refused. Without a graphical session, so no window can open.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-gui-qa4-{name}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Exit code, stdout and stderr of `myde-gui args` in `d`; killed after 10 s.
fn gui(d: &Path, args: &[&str]) -> (Option<i32>, String, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_myde-gui"))
        .args(args)
        .current_dir(d)
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("WAYLAND_SOCKET")
        .env("MYDE_STATE_DIR", d.join("state"))
        .env("MYDE_CONFIG_DIR", d.join("config"))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let start = Instant::now();
    while child.try_wait().unwrap().is_none() {
        if start.elapsed() > Duration::from_secs(10) {
            let _ = child.kill();
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let out = child.wait_with_output().unwrap();
    let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
    (out.status.code(), text(&out.stdout), text(&out.stderr))
}

#[test]
fn a_missing_folder_is_refused_like_in_myde() {
    let d = tmp("folder");
    for args in [&["gibtsnicht/"][..], &["--", "gibtsnicht/"]] {
        let (code, _, err) = gui(&d, args);
        assert_eq!(code, Some(1), "{args:?}: {err}");
        assert_eq!(err.trim_end(), "myde-gui: gibtsnicht/: Ordner gibt es nicht", "{args:?}");
    }
    assert!(!d.join("gibtsnicht").exists());
}

#[test]
fn double_dash_ends_the_options() {
    let d = tmp("dashes");
    for name in ["--check", "-h", "--help", "--version"] {
        let (_, out, err) = gui(&d, &["--", name]);
        assert!(!err.contains("Unbekannte Option"), "{name}: {err}");
        assert!(out.is_empty(), "{name} is a file after --, no help or version: {out}");
    }
    // Before `--` an option stays an option.
    let (code, _, err) = gui(&d, &["--check", "--", "a.c"]);
    assert_eq!(code, Some(1));
    assert!(err.contains("Unbekannte Option --check"), "{err}");
}

/// Installed once on exam PCs: the version text is where to find the source and the issues.
#[test]
fn the_version_names_the_repository() {
    let d = tmp("version");
    let (code, out, _) = gui(&d, &["--version"]);
    assert_eq!(code, Some(0));
    assert!(out.starts_with("myde-gui ") && out.contains("https://github.com/domx4q/myDE"), "{out}");
}
