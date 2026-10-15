//! M5b: keys for terminals without the kitty keyboard protocol (Spec 7.11).

use myde::app::{App, Options};
use myde::overlay::Overlay;
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers as M};
use std::fs;
use std::path::PathBuf;

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-legacy-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(&d).unwrap();
    d
}

fn key(a: &mut App, code: KeyCode, mods: M) {
    a.handle_event(Event::Key(KeyEvent::new(code, mods)));
    a.after_event();
}

fn legacy_app(name: &str) -> (PathBuf, App) {
    let d = tmp(name);
    fs::create_dir_all(d.join("config")).unwrap();
    fs::write(d.join("config/config.toml"), "[lsp]\ncommand = []\n").unwrap();
    fs::write(d.join("main.c"), "int x;\n").unwrap();
    let mut a = App::new(Options {
        files: vec![d.join("main.c")],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    a.use_legacy_keys();
    (d, a)
}

fn text(a: &App) -> String {
    a.docs[a.active].doc.rope().to_string()
}

/// What crossterm reports for Alt+Shift+<letter> in a legacy terminal: Esc and the capital.
fn alt_shift(a: &mut App, c: char) {
    key(a, KeyCode::Char(c.to_ascii_uppercase()), M::ALT | M::SHIFT);
}

#[test]
fn alt_shift_letters_replace_ctrl_shift() {
    let (_, mut a) = legacy_app("altshift");
    alt_shift(&mut a, 'n');
    assert!(matches!(a.overlay, Overlay::Goto(_)), "Alt+Shift+N: Goto File");
    key(&mut a, KeyCode::Esc, M::NONE);
    alt_shift(&mut a, 'f');
    assert!(matches!(a.overlay, Overlay::FindPath(_)), "Alt+Shift+F: Find in Path");
    key(&mut a, KeyCode::Esc, M::NONE);
    alt_shift(&mut a, 's');
    assert!(matches!(a.overlay, Overlay::Goto(_)), "Alt+Shift+S: Search Everywhere (double Shift)");
    key(&mut a, KeyCode::Esc, M::NONE);
    assert_eq!(text(&a), "int x;\n", "nothing typed");
}

#[test]
fn ctrl_slash_arrives_as_ctrl_7_and_comments() {
    let (_, mut a) = legacy_app("slash");
    key(&mut a, KeyCode::Char('7'), M::CONTROL);
    assert_eq!(text(&a), "//int x;\n");
}

#[test]
fn backspace_sent_as_ctrl_h_deletes() {
    let (_, mut a) = legacy_app("ctrlh");
    key(&mut a, KeyCode::End, M::NONE);
    key(&mut a, KeyCode::Char('h'), M::CONTROL);
    assert_eq!(text(&a), "int x\n");
}

#[test]
fn hint_names_the_main_replacements() {
    let (_, a) = legacy_app("hint");
    let hint = a.hint.clone().unwrap_or_default();
    assert!(hint.starts_with("Ohne kitty: Alt+Shift+N Datei, "), "{hint:?}");
    for k in ["N Datei", "F Suchen", "A Aktion", "S Überall", "Q Ende"] {
        assert!(hint.contains(k), "{k} in {hint:?}");
    }
    assert!(hint.chars().count() <= 80, "fits an 80-column status bar: {hint:?}");
}

#[test]
fn without_legacy_mode_nothing_changes() {
    let d = tmp("plain");
    fs::create_dir_all(d.join("config")).unwrap();
    fs::write(d.join("config/config.toml"), "[lsp]\ncommand = []\n").unwrap();
    fs::write(d.join("main.c"), "int x;\n").unwrap();
    let mut a = App::new(Options {
        files: vec![d.join("main.c")],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    assert_eq!(a.keymap.label("GotoFile").as_deref(), Some("Ctrl+Shift+N"));
    key(&mut a, KeyCode::End, M::NONE);
    key(&mut a, KeyCode::Char('h'), M::CONTROL);
    assert_eq!(text(&a), "int x;\n", "kitty reports Backspace itself; Ctrl+H stays Ctrl+H");
}

#[test]
fn readme_lists_every_replacement() {
    let (_, a) = legacy_app("readme");
    let readme = include_str!("../../../README.md");
    let table: Vec<&str> =
        readme.lines().filter(|l| l.starts_with("| Alt+Shift+")).map(|l| l.split('|').nth(1).unwrap().trim()).collect();
    let mut bound: Vec<String> = a
        .keymap
        .action_ids()
        .iter()
        .filter_map(|id| a.keymap.shortcuts(id).first().map(|(k, _)| (id, *k)))
        .filter(|(id, k)| {
            k.mods == myde_keymap::Mods::ALT.with(myde_keymap::Mods::SHIFT)
                && (a.keymap.shortcuts(id).len() > 1 || id.as_str() == "SearchEverywhere")
        })
        .map(|(_, k)| k.label())
        .collect();
    bound.sort();
    let mut table: Vec<String> = table.into_iter().map(String::from).collect();
    table.sort();
    assert_eq!(table, bound, "README table = fallback keys");
}
