//! Focus: keys and the terminal cursor go to the same place; Esc returns to the caret (Spec 7.7/7.8).

use myde::app::{App, Options};
use myde::overlay::Overlay;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers as M};
use ratatui::layout::Position;
use std::fs;
use std::path::PathBuf;

/// Where a frame without cursor leaves it: ratatui only hides it then.
const HIDDEN: Position = Position::new(500, 500);

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-focus-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(d.join("config")).unwrap();
    fs::write(d.join("config/config.toml"), "[lsp]\ncommand = []\n").unwrap();
    d
}

fn app(name: &str) -> App {
    let d = tmp(name);
    fs::write(d.join("main.c"), "int main() {\n    int value = 1;\n    return value;\n}\n").unwrap();
    App::new(Options {
        files: vec![d.join("main.c")],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    })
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

fn text(a: &App) -> String {
    a.docs[a.active].doc.rope().to_string()
}

/// The terminal cursor after one frame; `HIDDEN` when the frame hides it.
fn cursor(a: &mut App) -> Position {
    let mut t = Terminal::new(TestBackend::new(100, 30)).unwrap();
    t.set_cursor_position(HIDDEN).unwrap();
    t.draw(|f| a.render(f)).unwrap();
    t.get_cursor_position().unwrap()
}

fn find_query(a: &App) -> String {
    match &a.overlay {
        Overlay::Find(fs) => fs.query.text.clone(),
        _ => panic!("no find bar"),
    }
}

/// Caret on line 2 after `value`; returns the cursor there.
fn caret_in_line_2(a: &mut App) -> Position {
    key(a, KeyCode::Down, M::NONE);
    key(a, KeyCode::End, M::NONE);
    let at = cursor(a);
    assert_ne!(at, HIDDEN);
    at
}

#[cfg(feature = "debugger")]
#[test]
fn a_focused_debug_window_hides_the_editor_caret() {
    let mut a = app("debug");
    let caret = caret_in_line_2(&mut a);
    key(&mut a, KeyCode::Char('5'), M::ALT);
    assert!(a.debug_focused());
    typed(&mut a, "q");
    assert!(!text(&a).contains('q'), "the window swallows typing");
    assert_eq!(cursor(&mut a), HIDDEN, "no caret blinks in the editor while the keys go elsewhere");
    key(&mut a, KeyCode::Esc, M::NONE);
    assert_eq!(cursor(&mut a), caret, "Esc: back at the caret");
    typed(&mut a, "q");
    assert!(text(&a).contains("1;q"), "{}", text(&a));
}

#[test]
fn a_focused_tool_window_takes_the_keys_from_the_find_bar() {
    let mut a = app("findtree");
    caret_in_line_2(&mut a);
    key(&mut a, KeyCode::Char('f'), M::CONTROL);
    typed(&mut a, "va");
    let field = cursor(&mut a);
    key(&mut a, KeyCode::Char('1'), M::ALT);
    assert!(a.tree_focused());
    assert_eq!(cursor(&mut a), HIDDEN, "the tree has the keys, not the find field");
    typed(&mut a, "m");
    a.handle_event(Event::Paste("zz".into()));
    a.after_event();
    assert_eq!(find_query(&a), "va", "typing and pasting do not reach the find field");
    assert!(!text(&a).contains('z'), "nor the editor");
    // Esc leaves the tree: the find bar has the keys again.
    key(&mut a, KeyCode::Esc, M::NONE);
    key(&mut a, KeyCode::Esc, M::NONE);
    assert!(!a.tree_focused());
    // In the find row; the open tree moved it right.
    let back = cursor(&mut a);
    assert!(back != HIDDEN && back.y == field.y && back.x > field.x, "{back:?}");
    typed(&mut a, "l");
    assert_eq!(find_query(&a), "val");
}

#[test]
fn ctrl_f_from_a_tool_window_focuses_the_find_bar() {
    let mut a = app("findfromtool");
    caret_in_line_2(&mut a);
    key(&mut a, KeyCode::Char('6'), M::ALT);
    assert!(a.problems_focused());
    key(&mut a, KeyCode::Char('f'), M::CONTROL);
    typed(&mut a, "va");
    assert_eq!(find_query(&a), "va");
    assert!(!a.problems_focused(), "the bar belongs to the editor");
    assert_eq!(cursor(&mut a).y, 1, "the cursor is in the find row");
}

/// Problems, Run and Debug let global keys through (save, tool windows); caret, selection and
/// refactorings stay away from the editor behind them, as in JetBrains.
#[test]
fn editor_actions_do_not_reach_the_editor_behind_a_bottom_window() {
    for window in ['6', '4', '5'] {
        let mut a = app("bottomkeys");
        caret_in_line_2(&mut a);
        typed(&mut a, "x");
        key(&mut a, KeyCode::Char(window), M::ALT);
        assert!(a.problems_focused() || a.run_focused() || a.debug_focused(), "Alt+{window}");
        let sels = format!("{:?}", a.docs[a.active].doc.sels());
        for (code, m) in [
            (KeyCode::Char('w'), M::CONTROL),
            (KeyCode::Char('a'), M::CONTROL),
            (KeyCode::Right, M::SHIFT),
            (KeyCode::Char('t'), M::CONTROL | M::ALT),
            (KeyCode::Char('j'), M::CONTROL),
        ] {
            key(&mut a, code, m);
            assert!(matches!(a.overlay, Overlay::None), "Alt+{window}, {code:?}: no popup on the editor");
            assert_eq!(format!("{:?}", a.docs[a.active].doc.sels()), sels, "Alt+{window}, {code:?}");
        }
        key(&mut a, KeyCode::Char('s'), M::CONTROL);
        assert!(!a.docs[a.active].doc.is_dirty(), "Alt+{window}: Ctrl+S still saves");
    }
}
