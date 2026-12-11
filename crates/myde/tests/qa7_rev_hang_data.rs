//! QA round 7, area rev-hang-data: hangs and data safety under exam conditions.

use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

fn dir(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-qa7-hang-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(&d).unwrap();
    d
}

fn mkfifo(p: &Path) {
    let c = std::ffi::CString::new(p.as_os_str().as_bytes()).unwrap();
    // SAFETY: `c` is a NUL-terminated path that outlives the call.
    assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
}

/// `f` run in a thread; `None` when it hangs for 3 s. Afterwards a writer opens `fifo`, so a
/// reader stuck in `open` gets free and its thread ends.
fn within<T: Send + 'static>(fifo: &Path, f: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    use std::os::unix::fs::OpenOptionsExt;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || tx.send(f()));
    let r = rx.recv_timeout(Duration::from_secs(3)).ok();
    let _ = fs::OpenOptions::new().write(true).custom_flags(libc::O_NONBLOCK).open(fifo);
    r
}

#[test]
fn a_fifo_in_place_of_a_settings_file_does_not_hang_the_start() {
    // Each of these is read before the first screen: myDE hung with a blank terminal.
    let d = dir("cfg");
    mkfifo(&d.join("config.toml"));
    let c = d.clone();
    let (_, err) = within(&d.join("config.toml"), move || myde::config::Config::load(&c)).expect("config.toml hangs");
    assert!(err.is_some_and(|e| e.contains("config.toml")), "the broken file is reported");

    mkfifo(&d.join("keymap.xml"));
    let k = d.join("keymap.xml");
    let (_, err) = within(&k.clone(), move || myde_keymap::Keymap::load_file(&k)).expect("keymap.xml hangs");
    assert!(err.is_some_and(|e| e.contains("keymap.xml")));

    mkfifo(&d.join("glossary.toml"));
    let c = d.clone();
    let (_, err) = within(&d.join("glossary.toml"), move || myde::glossary::load(&c)).expect("glossary.toml hangs");
    assert!(err.is_some_and(|e| e.contains("glossary.toml")));

    #[cfg(feature = "templates")]
    {
        mkfifo(&d.join("templates.toml"));
        let c = d.clone();
        let (_, err) = within(&d.join("templates.toml"), move || myde::templates::Templates::load(&c))
            .expect("templates.toml hangs");
        assert!(err.is_some(), "the broken templates.toml is reported");
    }
}

#[test]
fn a_fifo_named_like_a_project_file_does_not_hang() {
    // .editorconfig of every folder above is read whenever a tab opens or saves.
    let d = dir("proj");
    fs::create_dir_all(d.join("sub")).unwrap();
    fs::write(d.join("sub/a.c"), "int x;\n").unwrap();
    mkfifo(&d.join(".editorconfig"));
    let f = d.join("sub/a.c");
    let props =
        within(&d.join(".editorconfig"), move || myde::editorconfig::properties(&f)).expect(".editorconfig hangs");
    assert!(props.is_empty());

    #[cfg(feature = "run")]
    {
        fs::create_dir_all(d.join(".myde")).unwrap();
        mkfifo(&myde::runconfig::path(&d));
        let r = d.clone();
        let (list, _) = within(&myde::runconfig::path(&d), move || myde::runconfig::load(&r)).expect("run.toml hangs");
        assert!(list.is_empty());
    }
    #[cfg(any(feature = "run", feature = "debugger", feature = "lsp"))]
    {
        fs::create_dir_all(d.join(".myde")).unwrap();
        mkfifo(&d.join(".myde/build.toml"));
        let r = d.clone();
        within(&d.join(".myde/build.toml"), move || myde::buildopts::load(&r)).expect("build.toml hangs");
    }
}

mod app_level {
    use myde::app::{App, Options};
    use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers as M};
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;
    use std::time::{Duration, Instant};

    fn app_in(dir: &Path, files: &[&str]) -> App {
        fs::create_dir_all(dir.join("config")).unwrap();
        fs::write(dir.join("config/config.toml"), "[lsp]\ncommand = []\n").unwrap();
        App::new(Options {
            files: files.iter().map(|f| dir.join("p").join(f)).collect(),
            state_dir: dir.join("state"),
            config_dir: dir.join("config"),
            system_clipboard: false,
        })
    }

    fn typ(a: &mut App, s: &str) {
        for c in s.chars() {
            a.handle_event(Event::Key(KeyEvent::new(KeyCode::Char(c), M::NONE)));
            a.after_event();
        }
    }

    #[test]
    fn a_save_that_works_again_clears_its_failure_message() {
        // Disk full or write-protected, then fixed while the student does not type: autosave
        // writes the file, but "Speichern fehlgeschlagen" stayed on screen as if it still failed.
        if unsafe { libc::geteuid() } == 0 {
            return; // root ignores chmod
        }
        let d = super::dir("stale");
        fs::create_dir_all(d.join("p")).unwrap();
        let f = d.join("p/a.c");
        fs::write(&f, "int x;\n").unwrap();
        let mut a = app_in(&d, &["a.c"]);
        typ(&mut a, "y");
        fs::set_permissions(&f, fs::Permissions::from_mode(0o444)).unwrap();
        let t0 = Instant::now();
        a.tick(t0 + Duration::from_secs(3));
        assert!(a.status().unwrap_or_default().starts_with("Speichern fehlgeschlagen"), "{:?}", a.status());
        fs::set_permissions(&f, fs::Permissions::from_mode(0o644)).unwrap();
        a.tick(t0 + Duration::from_secs(8));
        assert_eq!(fs::read_to_string(&f).unwrap(), "yint x;\n");
        let s = a.status().unwrap_or_default().to_string();
        assert!(!s.contains("fehlgeschlagen"), "stale failure message: {s}");
        assert!(s.contains("a.c gespeichert"), "{s}");
    }
}
