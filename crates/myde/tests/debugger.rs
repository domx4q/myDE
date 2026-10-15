//! Debugger (Spec 11.4): breakpoints, and with gdb ≥ 14 a whole session.
#![cfg(feature = "debugger")]

use myde::app::{App, Options};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers as M, MouseButton, MouseEvent, MouseEventKind};
use std::fs;
use std::path::{Path, PathBuf};

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-debug-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(d.join("config")).unwrap();
    fs::write(d.join("config/config.toml"), "[lsp]\ncommand = []\n").unwrap();
    d
}

fn app(d: &Path, file: &str, text: &str) -> App {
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

fn screen(a: &mut App, w: u16, h: u16) -> Vec<String> {
    let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
    t.draw(|f| a.render(f)).unwrap();
    let buf = t.backend().buffer();
    (0..h).map(|y| (0..w).map(|x| buf[(x, y)].symbol()).collect()).collect()
}

const PROG: &str =
    "#include <stdio.h>\nint main(void) {\n    int x = 1;\n    printf(\"%d\\n\", x);\n    return 0;\n}\n";

#[test]
fn ctrl_f8_toggles_a_breakpoint_shown_in_the_gutter() {
    let d = tmp("toggle");
    let mut a = app(&d, "main.c", PROG);
    for _ in 0..2 {
        key(&mut a, KeyCode::Down, M::NONE);
    }
    key(&mut a, KeyCode::F(8), M::CONTROL);
    assert_eq!(a.active_doc().unwrap().doc.mark_lines(), vec![2]);
    let s = screen(&mut a, 40, 10);
    let row = s.iter().find(|l| l.contains("int x")).unwrap();
    assert!(row.starts_with('●'), "{s:#?}");
    // Lines move with the text: a new line above pushes the breakpoint down.
    key(&mut a, KeyCode::Home, M::CONTROL);
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(a.active_doc().unwrap().doc.mark_lines(), vec![3]);
    // The caret is on line 1 after Enter; two lines down is the breakpoint.
    key(&mut a, KeyCode::Down, M::NONE);
    key(&mut a, KeyCode::Down, M::NONE);
    key(&mut a, KeyCode::F(8), M::CONTROL);
    assert!(a.active_doc().unwrap().doc.mark_lines().is_empty());
}

#[test]
fn a_click_into_the_gutter_toggles_a_breakpoint() {
    let d = tmp("click");
    let mut a = app(&d, "main.c", PROG);
    let s = screen(&mut a, 40, 10);
    let y = s.iter().position(|l| l.contains("printf")).unwrap() as u16;
    let click = |a: &mut App| {
        a.handle_event(Event::Mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 0,
            row: y,
            modifiers: M::NONE,
        }));
        a.after_event();
    };
    click(&mut a);
    assert_eq!(a.active_doc().unwrap().doc.mark_lines(), vec![3]);
    let caret = a.active_doc().unwrap().doc.sels().primary().head;
    assert_eq!(caret, 0, "the gutter click does not move the caret");
    click(&mut a);
    assert!(a.active_doc().unwrap().doc.mark_lines().is_empty());
}

#[test]
fn breakpoints_survive_closing_and_reopening_the_tab() {
    let d = tmp("reopen");
    let mut a = app(&d, "main.c", PROG);
    key(&mut a, KeyCode::Down, M::NONE);
    key(&mut a, KeyCode::F(8), M::CONTROL);
    key(&mut a, KeyCode::F(4), M::CONTROL);
    assert!(a.active_doc().is_none());
    a.open(&d.join("main.c"));
    assert_eq!(a.active_doc().unwrap().doc.mark_lines(), vec![1]);
}
