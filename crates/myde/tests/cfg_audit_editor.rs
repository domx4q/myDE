//! Late overrides of the editor's behaviour: `[editor]` switches, keymap.xml without a shortcut,
//! templates.toml/glossary.toml saved in myDE, and what config.toml cannot change while running.

use myde::app::{App, Options};
use myde::overlay::Overlay;
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers as M, ModifierKeyCode};
use std::fs;
use std::path::PathBuf;

fn tmp(name: &str, config: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-cfg-editor-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(d.join("config")).unwrap();
    fs::write(d.join("config/config.toml"), format!("[lsp]\ncommand = []\n{config}")).unwrap();
    d
}

fn open(d: &std::path::Path, file: &str, text: &str) -> App {
    fs::write(d.join(file), text).unwrap();
    App::new(Options {
        files: vec![d.join(file)],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    })
}

fn app(name: &str, config: &str, file: &str, text: &str) -> App {
    open(&tmp(name, config), file, text)
}

fn key(a: &mut App, code: KeyCode, mods: M) {
    a.handle_event(Event::Key(KeyEvent::new(code, mods)));
    a.after_event();
}

fn typ(a: &mut App, s: &str) {
    for c in s.chars() {
        key(a, KeyCode::Char(c), M::NONE);
    }
}

fn text(a: &App) -> String {
    a.docs[a.active].doc.rope().to_string()
}

fn caret(a: &App) -> usize {
    a.docs[a.active].doc.sels().primary().head
}

fn status(a: &App) -> String {
    a.status().unwrap_or_default().to_string()
}

/// Opens `path` in a tab, puts `content` in it and saves it, as the user would.
fn save_in_myde(a: &mut App, path: &std::path::Path, content: &str) {
    if !path.exists() {
        fs::write(path, "").unwrap();
    }
    a.open(path);
    key(a, KeyCode::Char('a'), M::CONTROL);
    a.handle_event(Event::Paste(content.to_string()));
    a.after_event();
    key(a, KeyCode::Char('s'), M::CONTROL);
}

#[test]
fn brackets_and_quotes_pair_by_default_and_each_can_be_switched_off() {
    let mut a = app("pair-default", "", "main.c", "");
    typ(&mut a, "f(\"");
    assert_eq!(text(&a), "f(\"\")");
    let mut a = app("pair-brackets-off", "[editor]\nauto_pair_brackets = false\n", "main.c", "");
    typ(&mut a, "f(\"x");
    assert_eq!(text(&a), "f(\"x\"", "quotes still pair");
    typ(&mut a, "\")");
    assert_eq!(text(&a), "f(\"x\")", "the quote is stepped over, the bracket typed");
    let mut a = app("pair-quotes-off", "[editor]\nauto_pair_quotes = false\n", "main.c", "");
    typ(&mut a, "f(\"");
    assert_eq!(text(&a), "f(\")");
    key(&mut a, KeyCode::Backspace, M::NONE);
    assert_eq!(text(&a), "f()");
}

#[test]
fn home_is_smart_by_default_and_plain_when_switched_off() {
    let mut a = app("home-default", "", "main.c", "    x;\n");
    key(&mut a, KeyCode::End, M::NONE);
    key(&mut a, KeyCode::Home, M::NONE);
    assert_eq!(caret(&a), 4, "first non-blank");
    key(&mut a, KeyCode::Home, M::NONE);
    assert_eq!(caret(&a), 0);
    let mut a = app("home-plain", "[editor]\nsmart_home = false\n", "main.c", "    x;\n");
    key(&mut a, KeyCode::End, M::NONE);
    key(&mut a, KeyCode::Home, M::NONE);
    assert_eq!(caret(&a), 0, "straight to the line start");
    key(&mut a, KeyCode::Home, M::NONE);
    assert_eq!(caret(&a), 0, "and stays there");
    key(&mut a, KeyCode::End, M::SHIFT);
    key(&mut a, KeyCode::Home, M::SHIFT);
    assert_eq!(caret(&a), 0, "Shift+Home too");
}

#[test]
fn completion_opens_while_typing_unless_switched_off() {
    let src = "int zahlwert;\n";
    let mut a = app("popup-default", "", "main.c", src);
    key(&mut a, KeyCode::Down, M::NONE);
    typ(&mut a, "zah");
    assert!(a.completion.is_some(), "opens by itself");
    let mut a = app("popup-off", "[editor]\ncompletion_auto_popup = false\n", "main.c", src);
    key(&mut a, KeyCode::Down, M::NONE);
    typ(&mut a, "zah");
    assert!(a.completion.is_none(), "no list while typing");
    key(&mut a, KeyCode::Char(' '), M::CONTROL);
    assert!(a.completion.is_some(), "Ctrl+Space still opens it");
    typ(&mut a, "l");
    assert!(a.completion.is_some(), "an open list keeps filtering");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(text(&a), "int zahlwert;\nzahlwert");
}

#[test]
fn switches_saved_in_config_toml_apply_at_once() {
    let d = tmp("live", "");
    let mut a = open(&d, "main.c", "");
    let cfg = d.join("config/config.toml");
    save_in_myde(&mut a, &cfg, "[lsp]\ncommand = []\n[editor]\nauto_pair_brackets = false\nsmart_home = false\n");
    assert_eq!(status(&a), "Einstellungen übernommen");
    assert!(!a.config.editor.auto_pair_brackets && !a.config.editor.smart_home);
    assert!(!a.doc_settings().auto_pair_brackets, "the editor's settings follow");
}

#[test]
fn saving_config_toml_says_what_needs_a_restart() {
    let d = tmp("restart", "");
    let mut a = open(&d, "main.c", "");
    let cfg = d.join("config/config.toml");
    save_in_myde(&mut a, &cfg, "[lsp]\ncommand = []\n[features]\nterminal = false\n");
    assert_eq!(status(&a), "Einstellungen übernommen – [features] gilt nach Neustart");
    assert!(a.config.features.terminal, "kept as started");
    save_in_myde(&mut a, &cfg, "[lsp]\ncommand = [\"clangd\"]\n[editor]\nfoo = 1\n");
    let s = status(&a);
    assert!(s.contains("[editor] foo") && s.ends_with("[lsp] gilt nach Neustart"), "{s}");
    save_in_myde(&mut a, &cfg, "[lsp]\ncommand = []\n");
    assert_eq!(status(&a), "Einstellungen übernommen", "back to the started values");
}

#[test]
fn templates_saved_in_myde_apply_at_once_and_builtins_can_be_switched_off() {
    if !myde::features::Feature::Templates.built() {
        return;
    }
    let d = tmp("templates", "");
    let mut a = open(&d, "main.c", "");
    let file = d.join("config/templates.toml");
    save_in_myde(&mut a, &file, "[[template]]\nabbr = \"fori\"\ndisabled = true\n");
    assert_eq!(status(&a), "Live Templates übernommen");
    assert!(a.templates.get_in("c", "fori").is_none());
    save_in_myde(&mut a, &file, "[[template]]\nabbr = \"x y\"\ntext = \"a\"\n");
    assert!(status(&a).starts_with("templates.toml: "), "{}", status(&a));
    assert!(a.templates.get_in("c", "fori").is_some(), "built-ins back");
}

#[test]
fn keymap_saved_in_myde_is_checked() {
    let d = tmp("keymap", "");
    let mut a = open(&d, "main.c", "");
    let file = d.join("config/keymap.xml");
    let bad = "<keymap name=\"u\"><action id=\"A\"><keyboard-shortcut first-keystroke=\"ctrl ä\"/></action></keymap>";
    save_in_myde(&mut a, &file, bad);
    assert!(status(&a).contains("unbekannte Taste"), "{}", status(&a));
    save_in_myde(&mut a, &file, "<keymap name=\"u\" parent=\"$default\"><action id=\"Exit\"/></keymap>");
    assert_eq!(status(&a), "keymap.xml in Ordnung – gilt nach Neustart");
}

fn shift_tap(a: &mut App) {
    for kind in [KeyEventKind::Press, KeyEventKind::Release] {
        let mut ev = KeyEvent::new(KeyCode::Modifier(ModifierKeyCode::LeftShift), M::SHIFT);
        ev.kind = kind;
        a.handle_event(Event::Key(ev));
    }
}

#[test]
fn search_everywhere_without_shortcut_also_loses_double_shift_and_alt_shift_s() {
    let d = tmp("no-search-everywhere", "");
    fs::write(
        d.join("config/keymap.xml"),
        "<keymap name=\"u\" parent=\"$default\"><action id=\"SearchEverywhere\"/></keymap>",
    )
    .unwrap();
    let mut a = open(&d, "main.c", "");
    a.use_legacy_keys();
    shift_tap(&mut a);
    shift_tap(&mut a);
    assert!(matches!(a.overlay, Overlay::None), "double Shift does nothing");
    key(&mut a, KeyCode::Char('S'), M::ALT | M::SHIFT);
    assert!(matches!(a.overlay, Overlay::None), "no Alt+Shift+S either");
    // Without the line both work.
    let mut a = app("search-everywhere", "", "main.c", "");
    a.use_legacy_keys();
    shift_tap(&mut a);
    shift_tap(&mut a);
    assert!(matches!(a.overlay, Overlay::Goto(_)));
}

#[test]
fn compare_in_the_project_tree_follows_the_keymap() {
    let d = tmp("tree-compare", "");
    fs::write(
        d.join("config/keymap.xml"),
        "<keymap name=\"u\" parent=\"$default\"><action id=\"CompareTwoFiles\"><keyboard-shortcut first-keystroke=\"alt K\"/></action></keymap>",
    )
    .unwrap();
    fs::write(d.join("b.c"), "b\n").unwrap();
    let mut a = open(&d, "a.c", "a\n");
    key(&mut a, KeyCode::Char('1'), M::ALT);
    assert!(a.tree_focused());
    a.tree.selected = a.tree.tree.rows.iter().position(|r| r.rel.ends_with("b.c")).unwrap();
    key(&mut a, KeyCode::Char('d'), M::CONTROL);
    assert!(matches!(a.overlay, Overlay::None), "Ctrl+D is no longer Compare");
    key(&mut a, KeyCode::Char('k'), M::ALT);
    assert!(matches!(a.overlay, Overlay::Goto(_)), "the user's key chooses the other file");
}
