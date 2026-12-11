//! QA round 7, corrections after the cross-check: soft fails (crate::health) and fixes of the
//! review areas. One test (or a few) per finding, each failed before its fix.

use myde::app::{App, Options};
use myde::health::RenderFault;
use myde::overlay::Overlay;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers as M};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

fn tmp(name: &str, config: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-qa7-fix-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(d.join("config")).unwrap();
    fs::write(
        d.join("config/config.toml"),
        format!("[lsp]\ncommand = []\n[terminal]\nshell = [\"/bin/sh\"]\n{config}"),
    )
    .unwrap();
    fs::write(d.join("main.c"), "int main() {\n    return 0;\n}\n").unwrap();
    d
}

fn app_with(name: &str, config: &str) -> (PathBuf, App) {
    let d = tmp(name, config);
    let a = App::new(Options {
        files: vec![d.join("main.c")],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    (d, a)
}

fn app(name: &str) -> (PathBuf, App) {
    app_with(name, "")
}

fn key(a: &mut App, code: KeyCode, mods: M) {
    a.handle_event(Event::Key(KeyEvent::new(code, mods)));
    a.after_event();
}

fn typed(a: &mut App, s: &str) {
    for c in s.chars() {
        key(a, KeyCode::Char(c), M::NONE);
    }
}

#[allow(dead_code)]
fn tick(a: &mut App) {
    a.tick(Instant::now());
    a.after_event();
}

/// One frame as the program draws it (`render_safe`), as text rows.
fn screen(a: &mut App) -> Vec<String> {
    let mut t = Terminal::new(TestBackend::new(100, 30)).unwrap();
    t.draw(|f| a.render_safe(f)).unwrap();
    let buf = t.backend().buffer();
    (0..buf.area.height)
        .map(|y| (0..buf.area.width).map(|x| buf[(x, y)].symbol()).collect::<String>().trim_end().to_string())
        .collect()
}

fn saved_text(d: &Path) -> String {
    fs::read_to_string(d.join("main.c")).unwrap()
}

/// Brings `a` onto the emergency screen (every render panics).
fn emergency(a: &mut App) {
    a.health.inject_render(Some(RenderFault::Frames(u32::MAX)));
    screen(a);
    screen(a);
    assert!(a.health.emergency());
}

// ---- SF-R1: a dialog opened on the emergency screen swallowed saving and quitting ----

/// The emergency screen promises "<SaveAll> speichert alles, <Exit> beendet". A dialog opened by a
/// key there (Goto Action, Goto Line, Settings …) is not drawn; it must neither eat Ctrl+S nor
/// Ctrl+Shift+Q, and the screen names it and how to close it.
#[test]
fn sf_r1_an_invisible_dialog_on_the_emergency_screen_lets_save_and_quit_through() {
    for (label, code, mods) in [
        ("GotoAction", KeyCode::Char('a'), M::CONTROL | M::SHIFT),
        ("GotoLine", KeyCode::Char('g'), M::CONTROL),
        ("Settings", KeyCode::Char('s'), M::CONTROL | M::ALT),
    ] {
        let (d, mut a) = app(&format!("sf-r1-{label}"));
        emergency(&mut a);
        key(&mut a, KeyCode::Home, M::CONTROL);
        typed(&mut a, "notfall");
        key(&mut a, code, mods);
        assert!(!matches!(a.overlay, Overlay::None), "{label}: the key opens a dialog");
        let rows = screen(&mut a);
        assert!(rows.iter().any(|r| r.contains("Esc schließt")), "{label}: {rows:?}");
        key(&mut a, KeyCode::Char('s'), M::CONTROL);
        assert!(saved_text(&d).starts_with("notfall"), "{label}: Ctrl+S saves");
        key(&mut a, KeyCode::Char('q'), M::CONTROL | M::SHIFT);
        if !a.should_exit() {
            key(&mut a, KeyCode::Char('q'), M::CONTROL | M::SHIFT);
        }
        assert!(a.should_exit(), "{label}: Ctrl+Shift+Q quits");
    }
}

// ---- SF-R2: failing resets recursed until a time window closed (stack overflow) ----

/// part_failed retried a failing reset recursively until `max_failures` failures fell inside
/// `window_secs`. With slow panic reports (backtrace, crash.log on a slow PC) and allowed values
/// that never happens: the stack overflowed and myDE aborted without saving. A reset that fails
/// now switches the part off at once.
#[test]
fn sf_r2_a_failing_reset_switches_the_part_off_without_recursion() {
    use myde::health::Part;
    let me = std::thread::current().name().map(str::to_string);
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        // A slow machine: each panic report of this test takes 15 ms.
        if std::thread::current().name().map(str::to_string) == me {
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
        prev(info);
    }));
    let (d, mut a) = app_with("sf-r2", "[robust]\nmax_failures = 100\nwindow_secs = 1\n");
    a.health.inject(Part::Tree, 1);
    a.health.inject_reset(Part::Tree, u32::MAX);
    let start = Instant::now();
    tick(&mut a);
    assert!(a.health.is_disabled(Part::Tree));
    assert!(start.elapsed() < std::time::Duration::from_secs(3), "{:?}", start.elapsed());
    key(&mut a, KeyCode::Home, M::CONTROL);
    typed(&mut a, "r2");
    key(&mut a, KeyCode::Char('s'), M::CONTROL);
    assert!(saved_text(&d).starts_with("r2"));
}
