//! QA of the whole frame: every action's dialog drawn at the smallest and at huge sizes, and the
//! Find in Path preview of a very long line.

use myde::app::{App, Options};
use myde::overlay::Overlay;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers as M};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-qa-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(d.join("config")).unwrap();
    d
}

fn app_in(d: &Path, files: &[&str]) -> App {
    fs::write(d.join("config/config.toml"), "[lsp]\ncommand = []\n").unwrap();
    App::new(Options {
        files: files.iter().map(|f| d.join(f)).collect(),
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    })
}

fn key(a: &mut App, code: KeyCode, mods: M) {
    a.handle_event(Event::Key(KeyEvent::new(code, mods)));
    a.after_event();
}

fn draw(a: &mut App, (w, h): (u16, u16)) {
    let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
    a.handle_event(Event::Resize(w, h));
    term.draw(|f| a.render(f)).unwrap();
}

/// Every action (dialogs, popups, tool windows that start no program) drawn at the smallest size
/// that is drawn at all, a few small ones and a huge one: no panic.
#[test]
fn every_action_draws_at_tiny_and_huge_sizes() {
    const SKIP: &[&str] = &[
        "Exit", "Close", "Terminal", "Run", "Compile", "Stop", "Debug", "Step", "Resume", "Evaluate", "Push",
        "Reformat", "Checkin", "Commit", "Rollback",
    ];
    let d = tmp("sizes");
    let text = "int main(void) {\n\tprintf(\"日本語 👍🏽 e\u{301}\\n\");\n    return 0; // TODO\n}\n";
    fs::write(d.join("a.c"), text).unwrap();
    fs::write(d.join("compile_flags.txt"), "-Wall\n").unwrap();
    let mut a = app_in(&d, &["a.c"]);
    a.set_status("Eine sehr lange Meldung mit 日本語 und 👍🏽, die nie in die Statuszeile passt …".repeat(3).as_str());
    let ids: Vec<&str> =
        myde::actions::IMPLEMENTED.iter().copied().filter(|id| !SKIP.iter().any(|s| id.contains(s))).collect();
    for id in ids {
        myde::actions::dispatch(&mut a, id);
        a.after_event();
        for size in [(10, 3), (11, 4), (16, 5), (30, 8), (1000, 400)] {
            draw(&mut a, size);
        }
        a.overlay = Overlay::None;
        key(&mut a, KeyCode::Esc, M::NONE);
        if a.docs.is_empty() {
            a.open(&d.join("a.c"));
        }
    }
    // Below the smallest size nothing is drawn, nothing breaks.
    for size in [(0, 0), (1, 1), (9, 3), (10, 2), (u16::MAX, 1)] {
        draw(&mut a, size);
    }
    let _ = fs::remove_dir_all(&d);
}

/// A hit in a line of most of a megabyte (in a file not open): the preview below the hits is drawn in the time of a short line
/// (only the visible start of the line is coloured, not the whole line on every frame).
#[cfg(feature = "find-in-path")]
#[test]
fn find_in_path_preview_of_a_huge_line_stays_fast() {
    let d = tmp("fip-long");
    let long = format!("int needle = 1; {}\n", "x = y + 1; ".repeat(60_000));
    fs::write(d.join("a.c"), format!("int a;\n{long}int b;\n")).unwrap();
    fs::write(d.join("compile_flags.txt"), "-Wall\n").unwrap();
    // The editor shows a short file: the frame time is the popup's.
    fs::write(d.join("b.c"), "int b;\n").unwrap();
    let mut a = app_in(&d, &["b.c"]);
    key(&mut a, KeyCode::Char('f'), M::CONTROL | M::SHIFT);
    assert!(matches!(a.overlay, Overlay::FindPath(_)));
    for c in "needle".chars() {
        key(&mut a, KeyCode::Char(c), M::NONE);
    }
    let t0 = Instant::now();
    loop {
        a.tick(Instant::now() + Duration::from_secs(1));
        if matches!(&a.overlay, Overlay::FindPath(st) if st.done && st.due.is_none() && !st.hits.is_empty()) {
            break;
        }
        assert!(t0.elapsed() < Duration::from_secs(20), "search did not finish");
        std::thread::sleep(Duration::from_millis(5));
    }
    let mut term = Terminal::new(TestBackend::new(120, 40)).unwrap();
    term.draw(|f| a.render(f)).unwrap();
    let t = Instant::now();
    for _ in 0..5 {
        term.draw(|f| a.render(f)).unwrap();
    }
    let per = t.elapsed() / 5;
    let screen: String = term.backend().buffer().content().iter().map(|c| c.symbol()).collect();
    assert!(screen.contains("int needle = 1;"), "the preview shows the line");
    assert!(per < Duration::from_millis(60), "one frame took {per:?}");
    let _ = fs::remove_dir_all(&d);
}
