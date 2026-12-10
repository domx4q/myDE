//! QA round 3: the owner's decisions on open questions of round 2.

use myde::app::{App, Options};
#[allow(unused_imports)]
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers as M};
use std::fs;
use std::path::{Path, PathBuf};
#[allow(unused_imports)]
use std::time::{Duration, Instant};

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-qa3-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(d.join("config")).unwrap();
    fs::write(d.join("config/config.toml"), "[lsp]\ncommand = []\n").unwrap();
    d
}

fn app(d: &Path, file: &str, text: &str) -> App {
    let path = d.join(file);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, text).unwrap();
    App::new(Options {
        files: vec![path],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    })
}

#[allow(dead_code)]
fn key(a: &mut App, code: KeyCode, mods: M) {
    a.handle_event(Event::Key(KeyEvent::new(code, mods)));
    a.after_event();
}

#[allow(dead_code)]
fn until(a: &mut App, what: &str, done: impl Fn(&mut App) -> bool) {
    let end = Instant::now() + Duration::from_secs(20);
    while !done(a) {
        assert!(Instant::now() < end, "timeout: {what}; status {:?}", a.status());
        a.tick(Instant::now());
        std::thread::sleep(Duration::from_millis(20));
    }
}

// ---- 1. A sanitizer error stops the debugger at the faulty line ----

#[cfg(feature = "debugger")]
#[test]
fn an_asan_error_stops_the_debugger_at_the_line_and_says_so() {
    if myde::debug::gdb_check().is_err() {
        return eprintln!("übersprungen: kein gdb ab 14");
    }
    let d = tmp("asan");
    fs::write(d.join("compile_flags.txt"), "-Wall\n").unwrap();
    let prog = "#include <stdlib.h>\nint main(void) {\n    int *p = malloc(4 * sizeof *p);\n    p[4] = 1;\n    \
                free(p);\n    return 0;\n}\n";
    let mut a = app(&d, "main.c", prog);
    key(&mut a, KeyCode::F(9), M::SHIFT);
    until(&mut a, "stop at the overflow", |a| {
        a.debug.phase == myde::debug::Phase::Stopped && !a.debug.frames.is_empty()
    });
    assert_eq!(a.exec_line(&d.join("main.c")), Some(3), "main's line is the selected frame");
    let status = a.status().unwrap_or_default().to_string();
    assert!(status.contains("Sanitizer") && status.contains("heap-buffer-overflow"), "{status}");
    a.stop_debug();
}
