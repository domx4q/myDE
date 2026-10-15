//! M6b1: languages besides C in the app (Spec 11.2). Each test needs its language built in.

#![allow(dead_code)]

use myde::app::{App, Options};
use myde::goto::GotoTab;
use myde::overlay::Overlay;
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers as M};
use std::fs;
use std::path::PathBuf;

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-lang-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(d.join("config")).unwrap();
    fs::write(d.join("config/config.toml"), "[lsp]\ncommand = []\n").unwrap();
    d
}

fn app(d: &std::path::Path, file: &str, text: &str) -> App {
    fs::write(d.join(file), text).unwrap();
    App::new(Options {
        files: vec![d.join(file)],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    })
}

fn key(a: &mut App, code: KeyCode, mods: M) {
    a.handle_event(Event::Key(KeyEvent::new(code, mods)));
    a.after_event();
}

fn popup_names(a: &App) -> Vec<String> {
    let Overlay::Goto(st) = &a.overlay else { panic!("no popup: {:?}", a.status()) };
    st.items.iter().map(|i| i.name.trim().to_string()).collect()
}

#[cfg(feature = "lang-python")]
#[test]
fn structure_of_a_python_file_without_a_server() {
    let d = tmp("py-structure");
    let mut a = app(&d, "main.py", "class A:\n    def f(self):\n        pass\n\ndef main():\n    pass\n");
    key(&mut a, KeyCode::F(12), M::CONTROL);
    assert_eq!(popup_names(&a), ["A", "f", "main"]);
}

#[cfg(feature = "lang-rust")]
#[test]
fn goto_symbol_finds_rust_functions_in_the_project() {
    let d = tmp("rs-symbols");
    fs::create_dir_all(d.join("src")).unwrap();
    fs::write(d.join("Cargo.toml"), "[package]\nname = \"x\"\n").unwrap();
    fs::write(d.join("src/util.rs"), "pub fn helper_one() {}\n").unwrap();
    let mut a = app(&d, "src/main.rs", "fn main() {}\n");
    a.open_goto(GotoTab::Symbols);
    let names = popup_names(&a);
    assert!(names.iter().any(|n| n == "helper_one"), "{names:?}");
}
