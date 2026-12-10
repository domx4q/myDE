//! QA round 2 (area debug-term): the built-in terminal and the debugger in everyday use.

#![cfg(all(feature = "terminal", feature = "debugger"))]

use myde::app::{App, Options};
use myde::debug::{Phase, View};
use myde::overlay::Overlay;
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

// ---- debugger ----

/// A debug session on `text`, started with breakpoints on `lines` (1-based); `None` without gdb.
fn debug(name: &str, file: &str, text: &str, lines: &[usize]) -> Option<App> {
    if let Err(e) = myde::debug::gdb_check() {
        eprintln!("übersprungen: {e}");
        return None;
    }
    let mut a = app(&tmp(name), file, text);
    for &l in lines {
        caret_to(&mut a, l);
        key(&mut a, KeyCode::F(8), M::CONTROL);
    }
    key(&mut a, KeyCode::F(9), M::SHIFT);
    Some(a)
}

fn caret_to(a: &mut App, line: usize) {
    key(a, KeyCode::Esc, M::NONE);
    key(a, KeyCode::Home, M::CONTROL);
    for _ in 1..line {
        key(a, KeyCode::Down, M::NONE);
    }
}

/// Waits for a stop in function `name`, its variables loaded.
fn stopped_in(a: &mut App, name: &str) {
    until(a, &format!("stop in {name}"), |a| {
        a.debug.phase == Phase::Stopped
            && a.debug.frames.get(a.debug.frame).is_some_and(|f| f.name.starts_with(name))
            && a.debug.vars.iter().all(|v| v.depth > 0 || v.loaded)
    });
}

fn ended(a: &mut App) -> String {
    until(a, "end of the session", |a| !a.debug_active());
    a.debug.console.text()
}

const SHORT: &str = "int main(void) {\n    int a = 1;\n    a++;\n    return a;\n}\n";

#[test]
fn stepping_past_the_end_of_main_ends_the_program() {
    let Some(mut a) = debug("past", "main.c", SHORT, &[4]) else { return };
    stopped_in(&mut a, "main");
    // `}`, then into libc, which has no lines to step through, and out of it to the end.
    for _ in 0..8 {
        until(&mut a, "stop or end", |a| {
            !a.debug_active() || a.debug.phase == Phase::Stopped && !a.debug.frames.is_empty()
        });
        if a.debug_active() {
            key(&mut a, KeyCode::F(8), M::NONE);
        }
    }
    let text = ended(&mut a);
    assert!(text.contains("Programm beendet (Code 2)"), "{text}");
}

#[test]
fn a_step_gdb_cannot_do_does_not_leave_the_session_running_forever() {
    let Some(mut a) = debug("stuck", "main.c", SHORT, &[4]) else { return };
    stopped_in(&mut a, "main");
    for _ in 0..4 {
        until(&mut a, "stop or end", |a| {
            !a.debug_active() || a.debug.phase == Phase::Stopped && !a.debug.frames.is_empty()
        });
        if !a.debug_active() {
            // gdb 15 (Ubuntu 24.04) steps out of main straight to the end, never stopping in libc:
            // there is no step it cannot do, and the session must simply be over.
            let text = a.debug.console.text();
            assert!(text.contains("Programm beendet (Code 2)"), "{text}");
            return;
        }
        if a.debug.frames[0].path.is_none() {
            break;
        }
        key(&mut a, KeyCode::F(8), M::NONE);
    }
    assert!(a.debug.frames[0].path.is_none(), "in libc");
    // F8 so fast that the call stack has not arrived yet: gdb answers `next` and does nothing.
    a.debug.frames.clear();
    key(&mut a, KeyCode::F(8), M::NONE);
    assert_eq!(a.debug.phase, Phase::Running);
    until(&mut a, "stopped again", |a| a.debug.phase == Phase::Stopped && !a.debug.frames.is_empty());
    assert_eq!(a.debug.view, View::Frames);
    key(&mut a, KeyCode::F(9), M::NONE);
    ended(&mut a);
}

#[test]
fn a_program_that_dies_from_a_signal_did_not_end_with_code_0() {
    let prog = "#include <stdlib.h>\nint main(void) {\n    abort();\n}\n";
    let Some(mut a) = debug("abort", "main.c", prog, &[]) else { return };
    stopped_in(&mut a, "main");
    until(&mut a, "the signal's name", |a| a.status().is_some_and(|s| s.contains("Signal 6 (Aborted)")));
    key(&mut a, KeyCode::F(9), M::NONE);
    let text = ended(&mut a);
    assert!(text.contains("beendet durch Signal 6 (Aborted)") && !text.contains("Code 0"), "{text}");
}

#[test]
fn a_program_stopped_by_the_user_did_not_end_with_code_0() {
    // Waiting for input, printing without end, and halted at a breakpoint: gdb reports the kill as
    // `exited` with code 0, before or after its answer.
    let wait = "#include <stdio.h>\nint main(void) {\n    puts(\"da\");\n    getchar();\n    return 0;\n}\n";
    let flood = "#include <stdio.h>\nint main(void) {\n    for (;;) puts(\"da\");\n}\n";
    for (name, prog, lines) in [("wait", wait, &[][..]), ("flood", flood, &[]), ("halt", wait, &[4])] {
        let Some(mut a) = debug(name, "main.c", prog, lines) else { return };
        until(&mut a, "output", |a| a.debug.console.text().contains("da"));
        if !lines.is_empty() {
            stopped_in(&mut a, "main");
        }
        key(&mut a, KeyCode::F(2), M::CONTROL);
        // The app may be busy for a moment: answer and events are then read together.
        std::thread::sleep(Duration::from_millis(200));
        let text = ended(&mut a);
        assert!(text.contains("Debugger beendet") && !text.contains("Code"), "{name}: {}", &text[text.len() - 60..]);
    }
}

#[test]
fn a_program_that_cannot_start_is_reported() {
    let d = tmp("nostart");
    fs::write(d.join("Makefile"), "p: main.c\n\tcc -g -o p main.c -Wl,--dynamic-linker=/gibts/nicht\n").unwrap();
    fs::remove_file(d.join("compile_flags.txt")).unwrap();
    if myde::debug::gdb_check().is_err() {
        return;
    }
    let mut a = app(&d, "main.c", SHORT);
    key(&mut a, KeyCode::F(9), M::SHIFT);
    until(&mut a, "gdb", |a| a.debug_active());
    let text = ended(&mut a);
    assert!(text.contains("Programm startet nicht") && !text.contains("Code 0"), "{text}");
}

fn evaluate(a: &mut App, expr: &str) -> String {
    key(a, KeyCode::F(8), M::ALT);
    key(a, KeyCode::Char('a'), M::CONTROL);
    for _ in 0..40 {
        key(a, KeyCode::Backspace, M::NONE);
    }
    for c in expr.chars() {
        key(a, KeyCode::Char(c), M::NONE);
    }
    key(a, KeyCode::Enter, M::NONE);
    until(a, expr, |a| matches!(&a.overlay, Overlay::Message(_)) || a.status().is_some());
    let shown = match &a.overlay {
        Overlay::Message(m) => m.clone(),
        _ => a.status().unwrap_or_default().to_string(),
    };
    key(a, KeyCode::Esc, M::NONE);
    shown
}

#[test]
fn evaluate_shows_structs_and_arrays() {
    let prog = "struct p { int x; char t[4]; struct { int i; } in; struct p *n; };\nint main(void) {\n    \
                struct p q = {1, \"ab\", {5}, 0};\n    int f[3] = {7, 8, 9};\n    int big[500] = {0};\n    \
                return q.x + f[0] + big[0];\n}\n";
    let Some(mut a) = debug("eval", "main.c", prog, &[6]) else { return };
    stopped_in(&mut a, "main");
    assert_eq!(evaluate(&mut a, "q.x + 1"), "q.x + 1 = 2");
    assert_eq!(evaluate(&mut a, "f"), "f = {7, 8, 9}");
    assert_eq!(evaluate(&mut a, "q"), "q = {x = 1, t = \"ab\\000\", in = {…}, n = 0x0}");
    let big = evaluate(&mut a, "big");
    assert!(big.starts_with("big = {0, 0, ") && big.ends_with(", … weitere 400}"), "{big}");
    assert_eq!(a.debug.phase, Phase::Stopped);
}

#[test]
fn cpp_references_show_their_value() {
    if std::process::Command::new("g++").arg("--version").output().is_err() {
        return;
    }
    let prog = "#include <vector>\nstruct P { int x; };\nint main() {\n    int n = 3;\n    int &r = n;\n    P p{4};\n    \
                P &q = p;\n    std::vector<int> v{1, 2};\n    return r + q.x + (int)v.size();\n}\n";
    let Some(mut a) = debug("ref", "main.cpp", prog, &[9]) else { return };
    stopped_in(&mut a, "main");
    let value = |a: &App, n: &str| a.debug.vars.iter().find(|v| v.name == n).map(|v| v.value.clone());
    until(&mut a, "r", |a| value(a, "r").as_deref() == Some("3") && value(a, "q").as_deref() == Some("{…}"));
    // Opening a reference to a struct shows its members at once.
    a.debug.view = View::Vars;
    a.debug.focused = true;
    a.debug.var = a.debug.vars.iter().position(|v| v.name == "q").unwrap();
    key(&mut a, KeyCode::Right, M::NONE);
    until(&mut a, "q.x", |a| value(a, "x").as_deref() == Some("4"));
    assert_eq!(evaluate(&mut a, "r"), "r = 3");
    assert_eq!(evaluate(&mut a, "q"), "q = {x = 4}");
    let v = evaluate(&mut a, "v");
    assert!(v.starts_with("v = std::vector") && v.ends_with(" {1, 2}"), "{v}");
}

#[test]
fn copying_in_the_debug_window() {
    let prog = "#include <stdio.h>\nint main(void) {\n    int zahl = 4;\n    puts(\"ausgabe\");\n    getchar();\n    \
                return zahl;\n}\n";
    let Some(mut a) = debug("copy", "main.c", prog, &[4]) else { return };
    stopped_in(&mut a, "main");
    until(&mut a, "zahl", |a| a.debug.vars.iter().any(|v| v.name == "zahl"));
    a.debug.focused = true;
    a.debug.view = View::Frames;
    key(&mut a, KeyCode::Char('c'), M::CONTROL);
    assert_eq!(a.clipboard.get().0, "main  main.c:4");
    a.debug.view = View::Vars;
    a.debug.var = a.debug.vars.iter().position(|v| v.name == "zahl").unwrap();
    key(&mut a, KeyCode::Char('c'), M::CONTROL);
    assert_eq!(a.clipboard.get().0, "zahl = 4");
    // A running program: Ctrl+Shift+C copies and must not arrive as Ctrl+C (SIGINT).
    key(&mut a, KeyCode::F(9), M::NONE);
    until(&mut a, "waiting", |a| a.debug.view == View::Console && a.debug.console.text().contains("ausgabe"));
    for mods in [M::CONTROL | M::SHIFT, M::ALT | M::SHIFT] {
        a.clipboard.set(String::new(), false);
        key(&mut a, KeyCode::Char('C'), mods);
        assert!(a.clipboard.get().0.ends_with("ausgabe"), "{:?}", a.clipboard.get().0);
    }
    key(&mut a, KeyCode::Enter, M::NONE);
    let text = ended(&mut a);
    assert!(text.contains("Programm beendet (Code 4)"), "{text}");
}

#[test]
fn without_a_session_the_debug_window_does_not_claim_a_running_program() {
    let mut a = app(&tmp("idle"), "main.c", SHORT);
    key(&mut a, KeyCode::Char('5'), M::ALT);
    for _ in 0..3 {
        let shown = screen(&mut a).join("\n");
        assert!(shown.contains("Shift+F9 startet") && !shown.contains("Programm läuft"), "{shown}");
        key(&mut a, KeyCode::Tab, M::NONE);
    }
}

#[test]
fn a_breakpoint_without_code_is_named() {
    let prog = format!("{SHORT}\n// Ende\n");
    let Some(mut a) = debug("nocode", "main.c", &prog, &[3, 7]) else { return };
    stopped_in(&mut a, "main");
    let text = a.debug.console.text();
    assert!(text.contains("main.c:7") && !text.contains("main.c:3"), "{text}");
    // Set during the session: the status bar tells.
    caret_to(&mut a, 6);
    key(&mut a, KeyCode::F(8), M::CONTROL);
    until(&mut a, "hint", |a| a.status().is_some_and(|s| s.contains("main.c:6")));
    key(&mut a, KeyCode::F(9), M::NONE);
    ended(&mut a);
}

#[test]
fn run_to_cursor_leaves_no_breakpoint_behind_and_needs_code() {
    let prog = "int f(int x) {\n    return x + 1;\n}\nint main(void) {\n    int s = 0;\n    \
                for (int i = 0; i < 3; i++) {\n        s += i;\n        s = f(s);\n    }\n    return s;\n}\n\n// Ende\n";
    // A folder name gdb's command line would read as a condition.
    let Some(mut a) = debug("was if thread", "main.c", prog, &[7]) else { return };
    stopped_in(&mut a, "main");
    let at = |a: &App| a.debug.frames.first().map(|f| f.line);
    caret_to(&mut a, 13);
    key(&mut a, KeyCode::F(9), M::ALT);
    until(&mut a, "hint", |a| a.status().is_some_and(|s| s.contains("kein Programmcode")));
    assert_eq!((a.debug.phase, at(&a)), (Phase::Stopped, Some(7)), "nothing ran");
    // Reached once; the next turns of the loop must not stop there again.
    caret_to(&mut a, 2);
    key(&mut a, KeyCode::F(9), M::ALT);
    until(&mut a, "line 2", |a| a.debug.phase == Phase::Stopped && at(a) == Some(2));
    key(&mut a, KeyCode::F(9), M::NONE);
    until(&mut a, "line 7", |a| a.debug.phase == Phase::Stopped && at(a) == Some(7));
    key(&mut a, KeyCode::F(9), M::NONE);
    until(&mut a, "line 7 again, not 2", |a| {
        assert_ne!(at(a), Some(2));
        a.debug.phase == Phase::Stopped && a.debug.vars.iter().any(|v| v.name == "i" && v.value == "2")
    });
    caret_to(&mut a, 7);
    key(&mut a, KeyCode::F(8), M::CONTROL);
    key(&mut a, KeyCode::F(9), M::NONE);
    ended(&mut a);
}

#[test]
fn the_mouse_works_in_the_debug_window() {
    let prog = "struct p { int x; };\nint f(struct p q) {\n    return q.x;\n}\nint main(void) {\n    \
                struct p r = {3};\n    return f(r);\n}\n";
    let Some(mut a) = debug("mouse", "main.c", prog, &[3]) else { return };
    stopped_in(&mut a, "f");
    until(&mut a, "q", |a| a.debug.vars.iter().any(|v| v.name == "q"));
    // `▸ q` is the second row of the variables: the marker opens it.
    let shown = screen(&mut a);
    let row = shown.iter().position(|l| l.contains("▸ q")).unwrap();
    let col = shown[row].chars().position(|c| c == '▸').unwrap();
    mouse(&mut a, Mouse::Down(MouseButton::Left), (col as u16, row as u16));
    until(&mut a, "x", |a| a.debug.vars.iter().any(|v| v.name == "x" && v.value == "3"));
    assert_eq!((a.debug.view, a.debug.var), (View::Vars, 1));
    mouse(&mut a, Mouse::ScrollDown, (col as u16, row as u16));
    assert_eq!(a.debug.var, 2);
    // The caller in the call stack.
    let at = cell(&mut a, 2, 1);
    mouse(&mut a, Mouse::Down(MouseButton::Left), at);
    assert_eq!((a.debug.view, a.debug.frame), (View::Frames, 1));
    until(&mut a, "r", |a| a.debug.vars.iter().any(|v| v.name == "r"));
    // The console scrolls.
    a.debug.console.print(&"zeile\n".repeat(60));
    a.debug.view = View::Console;
    let at = cell(&mut a, 2, 1);
    let top = a.debug.console.top_row();
    mouse(&mut a, Mouse::ScrollUp, at);
    assert_eq!(a.debug.console.top_row(), top - 3);
    key(&mut a, KeyCode::F(9), M::NONE);
    ended(&mut a);
}

#[test]
fn shift_page_up_scrolls_the_console_of_a_running_program() {
    let prog = "#include <stdio.h>\nint main(void) {\n    for (int i = 0; i < 80; i++) printf(\"z%d\\n\", i);\n    \
                return getchar() == '\\n' ? 0 : 9;\n}\n";
    let Some(mut a) = debug("dbgpage", "main.c", prog, &[]) else { return };
    until(&mut a, "output", |a| a.debug.console.text().contains("z79"));
    screen(&mut a);
    let end = a.debug.console.top_row();
    key(&mut a, KeyCode::PageUp, M::SHIFT);
    assert!(a.debug.console.top_row() < end);
    key(&mut a, KeyCode::PageDown, M::SHIFT);
    assert_eq!(a.debug.console.top_row(), end);
    key(&mut a, KeyCode::Enter, M::NONE);
    let text = ended(&mut a);
    assert!(text.contains("Programm beendet (Code 0)"), "the program got nothing but Enter: {text}");
}

#[test]
fn a_program_that_ends_on_the_alternate_screen_leaves_its_output_readable() {
    let prog = "#include <stdio.h>\nint main(void) {\n    printf(\"vorher\\n\\033[?1049h\\033(0voll\");\n    \
                return 0;\n}\n";
    let Some(mut a) = debug("dbgalt", "main.c", prog, &[]) else { return };
    until(&mut a, "gdb", |a| a.debug_active());
    let text = ended(&mut a);
    assert!(text.contains("vorher") && text.contains("Programm beendet (Code 0)"), "{text}");
}

#[test]
fn the_output_of_an_ended_session_keeps_its_line_ends_in_a_narrower_window() {
    let prog = "#include <stdio.h>\nint main(void) {\n    printf(\"%090d ende\\n\", 1);\n    return 0;\n}\n";
    let Some(mut a) = debug("dbgnarrow", "main.c", prog, &[]) else { return };
    until(&mut a, "gdb", |a| a.debug_active());
    assert!(ended(&mut a).contains("1 ende"));
    for width in [110, 50, 110] {
        let mut t = Terminal::new(TestBackend::new(width, 32)).unwrap();
        t.draw(|f| a.render(f)).unwrap();
        a.tick(Instant::now());
    }
    assert!(a.debug.console.text().contains("1 ende"), "{}", a.debug.console.text());
}
