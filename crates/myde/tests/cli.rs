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
    assert!(String::from_utf8_lossy(&out.stdout).contains("GPL-3.0-or-later"), "license notice");
    assert!(String::from_utf8_lossy(&out.stdout).contains("Copyright (C) 2026 Dominik Fuchs"), "copyright notice");
    // Installed once on exam PCs: the version text is where to find the source and the issues.
    assert!(String::from_utf8_lossy(&out.stdout).contains("https://github.com/domx4q/myDE"), "repository");
    let out = Command::new(EXE).arg("--help").output().unwrap();
    assert!(String::from_utf8_lossy(&out.stdout).contains("--recover"));
    assert!(String::from_utf8_lossy(&out.stdout).contains("--check"));
    assert!(!Command::new(EXE).arg("--bogus").output().unwrap().status.success());
}

#[test]
fn non_utf8_arguments_do_not_panic() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::process::CommandExt;
    let out = Command::new(EXE).arg(OsStr::from_bytes(b"--a\xff")).output().unwrap();
    assert_eq!(out.status.code(), Some(1), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(String::from_utf8_lossy(&out.stderr).contains("Unbekannte Option"));
    // A file name: without a terminal (own session) the start fails cleanly instead.
    let d = tmp("nonutf8");
    let mut cmd = Command::new(EXE);
    cmd.arg(d.join(OsStr::from_bytes(b"a\xff.c")))
        .env("MYDE_STATE_DIR", d.join("state"))
        .env("MYDE_CONFIG_DIR", d.join("config"))
        .stdin(std::process::Stdio::null());
    // SAFETY: setsid is async-signal-safe.
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    let out = cmd.output().unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!err.contains("panicked"), "{err}");
    assert_eq!(out.status.code(), Some(1), "{err}");
}

/// After a hang-up stderr is gone (EIO, or EPIPE as here): the error message on the way out must
/// not panic (exit code 101), the exit stays a plain failure.
#[test]
fn a_closed_stderr_does_not_turn_an_error_exit_into_a_panic() {
    use std::os::fd::{FromRawFd, OwnedFd};
    use std::os::unix::process::CommandExt;
    let d = tmp("closed-stderr");
    let missing = format!("{}/", d.join("gibtsnicht").display());
    // A missing folder, and a start without a terminal (run fails).
    for arg in [missing, d.join("a.c").display().to_string()] {
        let mut fds = [0; 2];
        // SAFETY: pipe fills both descriptors; each is owned exactly once below.
        assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0);
        let (read, write) = unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) };
        drop(read);
        let mut cmd = Command::new(EXE);
        cmd.arg(&arg)
            .env("MYDE_STATE_DIR", d.join("state"))
            .env("MYDE_CONFIG_DIR", d.join("config"))
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::from(write));
        // SAFETY: setsid is async-signal-safe.
        unsafe {
            cmd.pre_exec(|| {
                libc::setsid();
                Ok(())
            });
        }
        let status = cmd.status().unwrap();
        assert_eq!(status.code(), Some(1), "{arg}");
    }
}

/// Waits until `--recover` would see the journals in `state` (at most 2 s): a program another
/// test thread starts holds a copy of a journal's lock until its exec, so the lock can outlive
/// the drop briefly and the journal would count as in use.
fn journals_settle(state: &std::path::Path) {
    let end = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while myde_core::journal::scan(&state.join("journal")).is_empty() && std::time::Instant::now() < end {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

#[test]
fn recover_writes_recovered_files() {
    let d = tmp("recover");
    let state = d.join("state");
    let mut j = Journal::create(&state.join("journal"), &d.join("x.c"), "hello").unwrap();
    j.append(&[Change { from: 5, to: 5, text: "!".into() }]).unwrap();
    drop(j);
    journals_settle(&state);
    let out = Command::new(EXE).arg("--recover").env("MYDE_STATE_DIR", &state).output().unwrap();
    assert!(out.status.success());
    assert_eq!(fs::read_to_string(d.join("x.c.recovered")).unwrap(), "hello!");
}

#[test]
fn list_unbound_shows_unimplemented_actions() {
    let d = tmp("unbound");
    let out = Command::new(EXE).arg("--list-unbound").env("MYDE_CONFIG_DIR", &d).output().unwrap();
    let s = String::from_utf8_lossy(&out.stdout);
    assert!(s.contains("ShowProjectStructureSettings\tCtrl+Alt+Shift+S"), "{s}");
    assert!(!s.lines().any(|l| l.starts_with("Debug\t")), "the debugger is implemented");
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
    journals_settle(&state);
    let out = Command::new(EXE).arg("--recover").env("MYDE_STATE_DIR", &state).output().unwrap();
    assert!(out.status.success());
    assert_eq!(fs::read_to_string(d.join("victim")).unwrap(), "keep");
    let written = d.join("x.c.recovered.1");
    assert_eq!(fs::read_to_string(&written).unwrap(), "!secret");
    assert_eq!(fs::metadata(&written).unwrap().permissions().mode() & 0o777, 0o600);
}

#[test]
fn config_beside_the_program_is_used() {
    use std::os::unix::fs::PermissionsExt;
    let d = tmp("beside");
    fs::create_dir_all(d.join("config")).unwrap();
    // Folders others can write are ignored; under umask 002 (Debian) new ones are group-writable.
    for p in [d.clone(), d.join("config")] {
        fs::set_permissions(p, fs::Permissions::from_mode(0o755)).unwrap();
    }
    fs::copy(EXE, d.join("myde")).unwrap();
    // An empty action entry removes the shortcut, so ShowProjectStructureSettings is no longer listed.
    fs::write(
        d.join("config/keymap.xml"),
        r#"<keymap name="k" parent="$default"><action id="ShowProjectStructureSettings"/></keymap>"#,
    )
    .unwrap();
    fs::set_permissions(d.join("config/keymap.xml"), fs::Permissions::from_mode(0o644)).unwrap();
    // A thread forking while the copy's write handle is open makes exec fail with ETXTBSY: retry.
    let out = (0..100)
        .find_map(|_| match Command::new(d.join("myde")).arg("--list-unbound").env_remove("MYDE_CONFIG_DIR").output() {
            Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy => {
                std::thread::sleep(std::time::Duration::from_millis(10));
                None
            }
            r => Some(r.unwrap()),
        })
        .expect("copied program stays busy");
    let s = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success());
    assert!(!s.lines().any(|l| l.starts_with("ShowProjectStructureSettings\t")), "{s}");
    let plain = Command::new(EXE).arg("--list-unbound").env("MYDE_CONFIG_DIR", d.join("none")).output().unwrap();
    assert!(String::from_utf8_lossy(&plain.stdout).lines().any(|l| l.starts_with("ShowProjectStructureSettings\t")));
}

/// Runs `myde --check` in its own session: no controlling terminal, so the terminal point is skipped.
fn check(path: &str, config: &std::path::Path, state: &std::path::Path) -> std::process::Output {
    use std::os::unix::process::CommandExt;
    let mut c = Command::new(EXE);
    c.arg("--check").env("PATH", path).env("MYDE_CONFIG_DIR", config).env("MYDE_STATE_DIR", state);
    // SAFETY: setsid is async-signal-safe.
    unsafe {
        c.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    c.output().unwrap()
}

#[test]
fn check_names_missing_tools_with_their_apt_package() {
    let d = tmp("check-missing");
    fs::create_dir_all(d.join("empty")).unwrap();
    let out = check(&d.join("empty").display().to_string(), &d.join("config"), &d.join("state"));
    let s = String::from_utf8_lossy(&out.stdout);
    assert_eq!(out.status.code(), Some(1), "{s}");
    assert!(s.contains("✗ gcc "), "{s}");
    assert!(s.contains("kein Bauen und Ausführen (apt: gcc)"), "{s}");
    assert!(!s.contains("Bau-Einstellungen"), "skipped without gcc: {s}");
    assert!(s.contains("⚠ make "), "{s}");
    assert!(s.contains("(apt: cmake)"), "{s}");
    assert!(s.contains("(apt: kitty)"), "{s}");
    assert!(s.contains("Ctrl+Q ohne man-Seiten (apt: man-db manpages-dev)"), "{s}");
    assert!(s.contains("⚠ Terminal "), "{s}");
    assert!(s.contains("nicht geprüft (kein Terminal)"), "{s}");
    assert!(s.contains("✓ Sicherungen "), "{s}");
    assert!(s.contains("✓ Einstellungen "), "{s}");
    let lines: Vec<&str> = s.lines().collect();
    assert!(lines[lines.len() - 2].contains("Problem"), "{s}");
    // Everything missing in one line to pass on.
    let apt = lines[lines.len() - 1];
    // Debian's clangd also lives in /usr/lib/llvm-<n>/bin, which myDE finds without PATH.
    let llvm_clangd = fs::read_dir("/usr/lib")
        .map(|rd| {
            rd.flatten()
                .any(|e| e.file_name().to_string_lossy().starts_with("llvm-") && e.path().join("bin/clangd").is_file())
        })
        .unwrap_or(false);
    let start = if llvm_clangd { "gcc" } else { "gcc clangd" };
    assert!(apt.starts_with(&format!("Fehlende Pakete auf einmal: sudo apt install {start} ")), "{s}");
    assert!(apt.contains(" man-db manpages-dev") && apt.contains(" kitty"), "{s}");
}

#[test]
fn check_builds_and_runs_with_the_configured_flags() {
    if Command::new("gcc").arg("--version").output().is_err() {
        eprintln!("gcc fehlt – Test übersprungen");
        return;
    }
    let d = tmp("check-gcc");
    let out = check(&std::env::var("PATH").unwrap(), &d.join("config"), &d.join("state"));
    let s = String::from_utf8_lossy(&out.stdout);
    assert!(s.contains("✓ gcc "), "{s}");
    assert!(s.lines().any(|l| l.starts_with("✓ Bau-Einstellungen") && l.ends_with("Speicherprüfung aktiv")), "{s}");
}

#[test]
fn check_reports_a_broken_config() {
    let d = tmp("check-config");
    fs::create_dir_all(d.join("config")).unwrap();
    fs::write(d.join("config/config.toml"), "[editor\n").unwrap();
    let out = check("/usr/bin:/bin", &d.join("config"), &d.join("state"));
    let s = String::from_utf8_lossy(&out.stdout);
    assert!(s.contains("✗ Einstellungen "), "{s}");
    assert!(s.contains("config.toml"), "{s}");
}

#[test]
fn check_output_through_a_pipe_has_no_colors() {
    let d = tmp("check-pipe");
    fs::create_dir_all(d.join("config")).unwrap();
    fs::write(d.join("config/config.toml"), "[lsp]\ncommand = [\"myde-clangd-fehlt\"]\n").unwrap();
    let out = check("/usr/bin:/bin", &d.join("config"), &d.join("state"));
    let s = String::from_utf8_lossy(&out.stdout);
    assert!(!s.contains('\x1b'), "{s:?}");
    assert!(s.contains("✗ clangd "), "{s}");
    assert_eq!(out.status.code(), Some(1));
}

/// `myde --check` of a copy of the program in `dir`, without a controlling terminal.
fn check_copy(dir: &std::path::Path, env: &[(&str, &std::path::Path)]) -> String {
    use std::os::unix::process::CommandExt;
    if !dir.join("myde").exists() {
        fs::copy(EXE, dir.join("myde")).unwrap();
    }
    for _ in 0..100 {
        let mut c = Command::new(dir.join("myde"));
        c.arg("--check").env_remove("MYDE_CONFIG_DIR").env("PATH", "/usr/bin:/bin");
        for (k, v) in env {
            c.env(k, v);
        }
        // SAFETY: setsid is async-signal-safe.
        unsafe {
            c.pre_exec(|| {
                libc::setsid();
                Ok(())
            });
        }
        match c.output() {
            Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy => {
                std::thread::sleep(std::time::Duration::from_millis(10))
            }
            r => return String::from_utf8_lossy(&r.unwrap().stdout).into_owned(),
        }
    }
    panic!("copied program stays busy")
}

#[test]
fn check_says_when_config_beside_the_program_is_ignored() {
    use std::os::unix::fs::PermissionsExt;
    let d = tmp("ignored");
    fs::create_dir_all(d.join("prog/config")).unwrap();
    fs::set_permissions(d.join("prog/config"), fs::Permissions::from_mode(0o775)).unwrap();
    let s = check_copy(&d.join("prog"), &[("MYDE_STATE_DIR", &d.join("state")), ("XDG_CONFIG_HOME", &d.join("xdg"))]);
    assert!(s.contains("⚠ Einstellungen "), "{s}");
    assert!(s.contains("wird ignoriert"), "{s}");
    assert!(s.contains("chmod -R go-w"), "{s}");
}

#[test]
fn check_works_without_a_usable_temp_folder() {
    // /tmp may be noexec or full on a locked-down PC: the work folder lives in the backup folder.
    let d = tmp("notmp");
    fs::create_dir_all(d.join("prog")).unwrap();
    fs::write(d.join("not-a-folder"), "").unwrap();
    let s = check_copy(&d.join("prog"), &[("MYDE_STATE_DIR", &d.join("state")), ("TMPDIR", &d.join("not-a-folder"))]);
    assert!(s.contains("✓ Sicherungen "), "{s}");
    assert!(s.lines().any(|l| l.contains(" gcc ")), "{s}");
    assert!(
        !d.join("state").read_dir().unwrap().any(|e| e.unwrap().file_name().to_string_lossy().starts_with("check-"))
    );
}

#[test]
fn check_counts_notes() {
    let d = tmp("check-notes");
    fs::create_dir_all(d.join("config/notes/sub")).unwrap();
    fs::write(d.join("config/notes/a.md"), "# A").unwrap();
    fs::write(d.join("config/notes/sub/b.c"), "int b;").unwrap();
    let out = check("/usr/bin:/bin", &d.join("config"), &d.join("state"));
    let s = String::from_utf8_lossy(&out.stdout);
    assert!(
        s.lines().any(|l| l.starts_with("✓ Notizen") && l.contains("2 Dateien in") && l.ends_with("0 eingebettet")),
        "{s}"
    );
    let empty = tmp("check-nonotes");
    let out = check("/usr/bin:/bin", &empty.join("config"), &empty.join("state"));
    let s = String::from_utf8_lossy(&out.stdout);
    assert!(s.lines().any(|l| l.starts_with("✓ Notizen") && l.ends_with("keine")), "{s}");
}

#[test]
fn check_reports_pdf_tools() {
    let d = tmp("check-pdf");
    fs::create_dir_all(d.join("empty")).unwrap();
    let out = check(&d.join("empty").display().to_string(), &d.join("config"), &d.join("state"));
    let s = String::from_utf8_lossy(&out.stdout);
    assert!(s.contains("⚠ pdftotext "), "{s}");
    assert!(s.contains("PDFs ohne vorbereiteten Text nicht lesbar (apt: poppler-utils)"), "{s}");
    assert!(s.contains("⚠ Betrachter "), "{s}");
    assert!(s.contains("PDFs und Bilder nicht extern zu öffnen (apt: xdg-utils)"), "{s}");
}

#[test]
fn recover_keeps_non_utf8_file_names() {
    use std::os::unix::ffi::OsStrExt;
    let d = tmp("recover-bytes");
    let state = d.join("state");
    let doc = d.join(std::ffi::OsStr::from_bytes(b"caf\xe9.c"));
    Journal::create(&state.join("journal"), &doc, "latin1 name").unwrap();
    journals_settle(&state);
    let out = Command::new(EXE).arg("--recover").env("MYDE_STATE_DIR", &state).output().unwrap();
    assert!(out.status.success());
    let written = d.join(std::ffi::OsStr::from_bytes(b"caf\xe9.c.recovered"));
    assert_eq!(fs::read_to_string(written).unwrap(), "latin1 name");
}
