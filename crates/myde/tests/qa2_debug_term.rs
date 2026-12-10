//! QA round 2 (area debug-term): the built-in terminal and the debugger in everyday use.

#![cfg(all(feature = "terminal", feature = "debugger"))]

use myde::app::{App, Options};
use myde_term::console::Console;
use myde_term::proc::{Proc, Spec};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{
    Event, KeyCode, KeyEvent, KeyModifiers as M, MouseButton, MouseEvent, MouseEventKind as Mouse,
};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-qa2-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(d.join("config")).unwrap();
    fs::write(d.join("config/config.toml"), "[lsp]\ncommand = []\n").unwrap();
    fs::write(d.join("compile_flags.txt"), "-Wall\n").unwrap();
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

fn mouse(a: &mut App, kind: Mouse, (column, row): (u16, u16)) {
    a.handle_event(Event::Mouse(MouseEvent { kind, column, row, modifiers: M::NONE }));
}

fn screen(a: &mut App) -> Vec<String> {
    let mut t = Terminal::new(TestBackend::new(110, 32)).unwrap();
    t.draw(|f| a.render(f)).unwrap();
    let b = t.backend().buffer().clone();
    (0..b.area.height).map(|y| (0..b.area.width).map(|x| b[(x, y)].symbol()).collect()).collect()
}

fn until(a: &mut App, what: &str, done: impl Fn(&mut App) -> bool) {
    let end = Instant::now() + Duration::from_secs(40);
    while !done(a) {
        if Instant::now() >= end {
            let (run, debug, shown) = (a.run.console.text(), a.debug.console.text(), screen(a).join("\n"));
            panic!("timeout: {what}\nstatus {:?}\nRun:\n{run}\nDebug:\n{debug}\n{shown}", a.status());
        }
        std::thread::sleep(Duration::from_millis(10));
        a.tick(Instant::now());
        a.after_event();
    }
}

// ---- terminal ----

/// The terminal window open and focused, showing `out` without a shell.
fn terminal(name: &str, out: &str) -> App {
    let mut a = app(&tmp(name), "a.txt", "x\n");
    let mut c = Console::new(8, 110);
    c.print(out);
    a.term.console = Some(c);
    a.term.open = true;
    a.term.focused = true;
    screen(&mut a);
    a
}

/// Screen cell of `col` in row `row` of the bottom window's text.
fn cell(a: &mut App, col: u16, row: u16) -> (u16, u16) {
    let title = screen(a).iter().position(|l| l.starts_with(" Terminal ") || l.starts_with(" Debug: ")).unwrap();
    (col, title as u16 + 1 + row)
}

fn drag(a: &mut App, from: (u16, u16), to: (u16, u16)) {
    let (from, to) = (cell(a, from.0, from.1), cell(a, to.0, to.1));
    mouse(a, Mouse::Down(MouseButton::Left), from);
    mouse(a, Mouse::Drag(MouseButton::Left), to);
    mouse(a, Mouse::Up(MouseButton::Left), to);
}

fn copied(a: &mut App) -> String {
    key(a, KeyCode::Char('C'), M::CONTROL | M::SHIFT);
    a.clipboard.get().0
}

#[test]
fn marking_behind_wide_characters_copies_what_is_marked() {
    let mut a = terminal("wide", "你好 abc def\nu\u{308}b xyz");
    drag(&mut a, (5, 0), (8, 0));
    assert_eq!(copied(&mut a), "abc");
    drag(&mut a, (0, 0), (4, 0));
    assert_eq!(copied(&mut a), "你好");
    drag(&mut a, (3, 1), (6, 1));
    assert_eq!(copied(&mut a), "xyz", "behind a combining character");
    // Double click on the last letter of `abc`.
    std::thread::sleep(Duration::from_millis(450));
    let at = cell(&mut a, 7, 0);
    for _ in 0..2 {
        mouse(&mut a, Mouse::Down(MouseButton::Left), at);
        mouse(&mut a, Mouse::Up(MouseButton::Left), at);
    }
    assert_eq!(a.term.sel.and_then(|s| s.cells_in(0)), Some((5, 8)), "the word is highlighted");
    assert_eq!(copied(&mut a), "abc");
}

#[test]
fn a_wrapped_line_is_copied_as_one_line() {
    let long = format!("/pfad/{}/ende", "x".repeat(150));
    let mut a = terminal("wrap", &format!("{long}\n$ "));
    assert_eq!(copied(&mut a), format!("{long}\n$"));
    drag(&mut a, (6, 0), (60, 1));
    assert_eq!(copied(&mut a), long[6..]);
    // Up to the start of the next line: with the line break.
    drag(&mut a, (0, 1), (0, 2));
    assert_eq!(copied(&mut a), format!("{}\n", &long[110..]));
}

#[test]
fn alt_5_leaves_the_terminal_for_the_debug_window() {
    let mut a = terminal("alt5", "$ ");
    key(&mut a, KeyCode::Char('5'), M::ALT);
    assert!(a.debug.open && a.debug.focused && !a.term.open);
}

/// The terminal running `script` in `sh` until it printed `bereit`.
fn shell(name: &str, script: &str) -> App {
    let mut a = terminal(name, "");
    let argv: Vec<String> = ["sh", "-c", script].map(String::from).to_vec();
    let spec = Spec { argv: &argv, cwd: Path::new("/"), env: &[], env_remove: &[], stdin: None };
    let c = a.term.console.as_mut().unwrap();
    let (rows, cols) = c.size();
    c.attach(Proc::pty(&spec, rows, cols, None).unwrap(), false);
    until(&mut a, "shell", |a| term_text(a).contains("bereit"));
    a
}

fn term_text(a: &mut App) -> String {
    a.term.console.as_mut().map_or_else(String::new, Console::text)
}

#[test]
fn ctrl_slash_and_ctrl_underscore_reach_the_shell() {
    for code in [KeyCode::Char('/'), KeyCode::Char('_'), KeyCode::Char('7')] {
        let mut a = shell("undo", "stty -echo -icanon; echo bereit; cat -v");
        key(&mut a, code, M::CONTROL);
        until(&mut a, "^_", |a| term_text(a).contains("^_"));
    }
}

#[test]
fn the_wheel_scrolls_a_full_screen_program() {
    // Like xterm and VTE: cursor keys while the alternate screen is on (less, man, vim).
    let mut a = shell("wheel", "stty -echo -icanon; printf '\\033[?1049hbereit '; exec cat -v");
    let at = cell(&mut a, 3, 1);
    mouse(&mut a, Mouse::ScrollDown, at);
    until(&mut a, "down", |a| term_text(a).contains("^[[B^[[B^[[B"));
    mouse(&mut a, Mouse::ScrollUp, at);
    until(&mut a, "up", |a| term_text(a).contains("^[[A^[[A^[[A"));
}

#[test]
fn shift_page_up_scrolls_the_terminal() {
    let lines: String = (1..=50).map(|i| format!("z{i}\n")).collect();
    let mut a = terminal("pgup", &lines);
    let top = |a: &mut App| a.term.console.as_mut().unwrap().top_row();
    let end = top(&mut a);
    key(&mut a, KeyCode::PageUp, M::SHIFT);
    let up = top(&mut a);
    assert!(up < end, "{up} {end}");
    key(&mut a, KeyCode::PageDown, M::SHIFT);
    assert_eq!(top(&mut a), end);
    // A full-screen program gets the key itself.
    let mut a = shell("pgup2", "stty -echo -icanon; printf '\\033[?1049hbereit '; exec cat -v");
    key(&mut a, KeyCode::PageUp, M::SHIFT);
    until(&mut a, "key", |a| term_text(a).contains("^[[5;2~"));
}
