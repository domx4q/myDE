//! Found by the fuzz and coverage pass: deterministic reproductions of bugs at the edges
//! (encodings, odd input) of the app's features.

use myde::app::{App, Options};
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers as M};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-qa-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(d.join("config")).unwrap();
    fs::write(d.join("config/config.toml"), "[lsp]\ncommand = []\n").unwrap();
    d
}

fn app(file: &Path, d: &Path) -> App {
    App::new(Options {
        files: vec![file.to_path_buf()],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    })
}

fn key(a: &mut App, code: KeyCode, mods: M) {
    a.handle_event(Event::Key(KeyEvent::new(code, mods)));
    a.after_event();
}

fn wait(a: &mut App, what: &str, f: impl Fn(&App) -> bool) {
    let end = Instant::now() + Duration::from_secs(20);
    while !f(a) {
        assert!(Instant::now() < end, "timeout: {what}");
        std::thread::sleep(Duration::from_millis(10));
        a.tick(Instant::now());
        a.after_event();
    }
}

#[cfg(feature = "git")]
mod git {
    use super::*;
    use std::process::Command;

    fn git(dir: &Path, args: &[&str]) -> bool {
        Command::new("git").args(args).current_dir(dir).output().is_ok_and(|o| o.status.success())
    }

    /// A Latin-1 file in git (old Windows sources with umlauts): its HEAD text is decoded as the
    /// editor decodes the file, so unchanged lines are no changes and a rollback restores the
    /// umlauts instead of writing U+FFFD into the file.
    #[test]
    fn latin1_files_compare_and_roll_back_against_head() {
        let d = tmp("latin1");
        let r = d.join("repo");
        fs::create_dir_all(&r).unwrap();
        if !git(&r, &["init", "-q", "-b", "main"]) {
            eprintln!("git fehlt – Test übersprungen");
            return;
        }
        for (k, v) in [("user.name", "Ann"), ("user.email", "a@example.org"), ("commit.gpgsign", "false")] {
            assert!(git(&r, &["config", k, v]));
        }
        // "/* Grüße */\nint a;\n" in ISO-8859-1.
        let bytes = b"/* Gr\xfc\xdfe */\nint a;\n";
        fs::write(r.join("a.c"), bytes).unwrap();
        assert!(git(&r, &["add", "."]) && git(&r, &["commit", "-q", "-m", "x"]));
        let mut a = app(&r.join("a.c"), &d);
        wait(&mut a, "HEAD text", |a| a.active_doc().is_some_and(|d| myde::git::base_of(d).is_some()));
        assert_eq!(a.active_doc().unwrap().doc.rope().to_string(), "/* Grüße */\nint a;\n");
        assert_eq!(myde::git::base_of(a.active_doc().unwrap()), Some("/* Grüße */\nint a;\n"));
        // Change line 1, then roll it back with Ctrl+Alt+Z.
        key(&mut a, KeyCode::End, M::NONE);
        key(&mut a, KeyCode::Char('x'), M::NONE);
        key(&mut a, KeyCode::Char('z'), M::CONTROL | M::ALT);
        assert_eq!(a.active_doc().unwrap().doc.rope().to_string(), "/* Grüße */\nint a;\n");
        key(&mut a, KeyCode::Char('s'), M::CONTROL);
        assert_eq!(fs::read(r.join("a.c")).unwrap(), bytes, "status {:?}", a.status());
    }
}
