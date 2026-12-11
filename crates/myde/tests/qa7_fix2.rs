//! QA round 7 (fix2): regression tests for the owner's decisions on the open findings of the
//! review and mutation areas.

use myde::app::{App, Options};
use myde::overlay::Overlay;
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers as M};
use std::fs;
use std::path::{Path, PathBuf};

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-qa7-fix2-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(d.join("config")).unwrap();
    fs::write(d.join("config/config.toml"), "[lsp]\ncommand = []\n").unwrap();
    d
}

fn app_with(d: &Path, files: &[(&str, &str)]) -> App {
    for (name, text) in files {
        fs::write(d.join(name), text).unwrap();
    }
    App::new(Options {
        files: files.iter().map(|(n, _)| d.join(n)).collect(),
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    })
}

fn key(a: &mut App, code: KeyCode, mods: M) {
    a.handle_event(Event::Key(KeyEvent::new(code, mods)));
    a.after_event();
}

fn typ(a: &mut App, s: &str) {
    s.chars().for_each(|c| key(a, KeyCode::Char(c), M::NONE));
}

fn status_line(a: &mut App, w: u16, h: u16) -> String {
    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(w, h)).unwrap();
    term.draw(|f| a.render(f)).unwrap();
    myde_tui::buffer_lines(term.backend().buffer()).pop().unwrap()
}

/// Puts tab `i` into conflict: typed text, the file changed on disk, saving, Esc.
fn defer_conflict(a: &mut App, d: &Path, i: usize, name: &str) {
    a.active = i;
    typ(a, "x");
    fs::write(d.join(name), "geändert von außen, länger als vorher\n").unwrap();
    // Ctrl+S would show the first open conflict again; saving this tab asks about this one.
    assert!(!a.save_doc(i));
    assert!(matches!(a.overlay, Overlay::ExternalChange(n) if n == i), "{:?}", a.status());
    key(a, KeyCode::Esc, M::NONE);
    assert!(matches!(a.overlay, Overlay::None));
}

/// O1: after Esc in the conflict dialog autosave skips the file until the user decides; the
/// status bar names the conflict for as long as it lasts, not only until the next key.
#[test]
fn a_deferred_conflict_stays_visible_in_the_status_bar() {
    let d = tmp("conflict");
    let mut a = app_with(&d, &[("a.c", "int a;\n"), ("b.c", "int b;\n"), ("c.c", "int c;\n")]);
    assert!(!status_line(&mut a, 100, 24).contains("Konflikt"));
    defer_conflict(&mut a, &d, 0, "a.c");
    // Keys afterwards clear the message of the Esc; the marker stays.
    key(&mut a, KeyCode::Right, M::NONE);
    key(&mut a, KeyCode::Left, M::NONE);
    let s = status_line(&mut a, 100, 24);
    assert!(s.contains("⚠ a.c: Konflikt"), "{s:?}");
    // Several: the first one and how many more.
    defer_conflict(&mut a, &d, 1, "b.c");
    key(&mut a, KeyCode::Right, M::NONE);
    let s = status_line(&mut a, 100, 24);
    assert!(s.contains("⚠ a.c +1: Konflikt"), "{s:?}");
    // Also on another tab and at 80 columns (cut, but there).
    a.active = 2;
    key(&mut a, KeyCode::Right, M::NONE);
    assert!(status_line(&mut a, 80, 24).contains("⚠ a.c"));
    // Resolved by reloading a.c (Ctrl+S asks again) and closing b.c: gone.
    a.active = 0;
    key(&mut a, KeyCode::Char('s'), M::CONTROL);
    assert!(matches!(a.overlay, Overlay::ExternalChange(0)));
    key(&mut a, KeyCode::Char('r'), M::NONE);
    let s = status_line(&mut a, 100, 24);
    assert!(s.contains("⚠ b.c: Konflikt"), "{s:?}");
    a.active = 1;
    a.close_active();
    a.close_active(); // the second request closes the unsaved tab
    assert_eq!(a.docs.len(), 2);
    key(&mut a, KeyCode::Right, M::NONE);
    let s = status_line(&mut a, 100, 24);
    assert!(!s.contains("Konflikt"), "{s:?}");
    let _ = fs::remove_dir_all(&d);
}
