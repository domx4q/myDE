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

const INPUT_PROG: &str = "#include <stdio.h>
struct P { int x; int y; };
int add(int a, int b) { return a + b; }
int main(void) {
    struct P p = {1, 2};
    int n;
    printf(\"Zahl? \");
    fflush(stdout);
    if (scanf(\"%d\", &n) != 1) return 1;
    int s = add(n, p.y);
    printf(\"Summe %d\\n\", s);
    return 0;
}
";

/// Ticks the app until `done` holds (at most 20 s).
fn until(a: &mut App, what: &str, done: impl Fn(&mut App) -> bool) {
    let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while !done(a) {
        if std::time::Instant::now() >= end {
            let run = a.run.console.text();
            let dbg = a.debug.console.text();
            panic!("timeout: {what}; status {:?}; phase {:?}\nrun:\n{run}\ndebug:\n{dbg}", a.status(), a.debug.phase);
        }
        a.tick(std::time::Instant::now());
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

fn console_text(a: &mut App) -> String {
    a.debug.console.text()
}

#[test]
fn a_whole_session_with_gdb() {
    if let Err(e) = myde::debug::gdb_check() {
        return eprintln!("übersprungen: {e}");
    }
    let d = tmp("session");
    let mut a = app(&d, "main.c", INPUT_PROG);
    // Breakpoint on `int s = add(n, p.y);` (line 10, index 9).
    for _ in 0..9 {
        key(&mut a, KeyCode::Down, M::NONE);
    }
    key(&mut a, KeyCode::F(8), M::CONTROL);
    key(&mut a, KeyCode::F(9), M::SHIFT);
    until(&mut a, "prompt in the console", |a| console_text(a).contains("Zahl?"));
    assert!(a.debug.open && a.debug.focused, "the console has the keys");
    // Input goes to the program through the Debug window's console.
    for c in "40".chars() {
        key(&mut a, KeyCode::Char(c), M::NONE);
    }
    key(&mut a, KeyCode::Enter, M::NONE);
    until(&mut a, "stop at the breakpoint", |a| {
        a.debug.phase == myde::debug::Phase::Stopped && !a.debug.vars.is_empty()
    });
    let path = d.join("main.c");
    let at = |a: &App| a.docs.iter().find(|dv| dv.doc.path == path).and_then(|_| a.exec_line(&path));
    assert_eq!(at(&a), Some(9));
    until(&mut a, "variables", |a| a.debug.vars.iter().any(|v| v.name == "n"));
    let n = a.debug.vars.iter().find(|v| v.name == "n").unwrap();
    assert_eq!(n.value, "40");
    assert!(a.debug.vars.iter().any(|v| v.name == "p" && v.reference > 0), "a struct can be opened");
    // F8: one line on.
    key(&mut a, KeyCode::F(8), M::NONE);
    until(&mut a, "step", |a| a.debug.phase == myde::debug::Phase::Stopped && at(a) == Some(10));
    // F9: to the end.
    key(&mut a, KeyCode::F(9), M::NONE);
    until(&mut a, "end", |a| !a.debug_active());
    let text = console_text(&mut a);
    assert!(text.contains("Summe 42"), "{text}");
    assert!(text.contains("Programm beendet (Code 0)"), "{text}");
    assert_eq!(at(&a), None);
}

#[test]
fn ctrl_f2_ends_a_waiting_program() {
    if myde::debug::gdb_check().is_err() {
        return;
    }
    let d = tmp("stop");
    let mut a = app(&d, "main.c", INPUT_PROG);
    key(&mut a, KeyCode::F(9), M::SHIFT);
    until(&mut a, "prompt", |a| console_text(a).contains("Zahl?"));
    key(&mut a, KeyCode::F(8), M::NONE);
    assert!(a.status().is_some_and(|s| s.contains("läuft")), "{:?}", a.status());
    key(&mut a, KeyCode::F(2), M::CONTROL);
    until(&mut a, "end", |a| !a.debug_active());
}

#[test]
fn stepping_into_a_function_shows_its_arguments() {
    if myde::debug::gdb_check().is_err() {
        return;
    }
    let d = tmp("stepin");
    let mut a = app(&d, "main.c", INPUT_PROG);
    for _ in 0..9 {
        key(&mut a, KeyCode::Down, M::NONE);
    }
    key(&mut a, KeyCode::F(8), M::CONTROL);
    key(&mut a, KeyCode::F(9), M::SHIFT);
    until(&mut a, "prompt", |a| console_text(a).contains("Zahl?"));
    for c in "40".chars() {
        key(&mut a, KeyCode::Char(c), M::NONE);
    }
    key(&mut a, KeyCode::Enter, M::NONE);
    until(&mut a, "breakpoint", |a| a.debug.vars.iter().any(|v| v.name == "n"));
    key(&mut a, KeyCode::F(7), M::NONE);
    until(&mut a, "in add", |a| a.debug.frames.first().is_some_and(|f| f.name == "add") && a.debug.vars.len() >= 3);
    let names: Vec<(&str, &str)> = a.debug.vars.iter().map(|v| (v.name.as_str(), v.value.as_str())).collect();
    assert_eq!(names, vec![("Arguments", ""), ("a", "40"), ("b", "2")]);
    assert_eq!(a.debug.frames.len(), 2, "add, called from main");
}

#[test]
fn the_debug_window_lets_global_keys_through_and_keeps_typing_out_of_the_file() {
    let d = tmp("keys");
    let mut a = app(&d, "main.c", PROG);
    key(&mut a, KeyCode::Char('5'), M::ALT);
    assert!(a.debug_focused());
    key(&mut a, KeyCode::Char('x'), M::NONE);
    a.handle_event(Event::Paste("PASTED".into()));
    a.after_event();
    assert_eq!(a.active_doc().unwrap().doc.rope().to_string(), PROG, "nothing typed or pasted into the file");
    // A change made in the editor, then Ctrl+S from the Debug window saves it.
    key(&mut a, KeyCode::Esc, M::NONE);
    key(&mut a, KeyCode::Char('y'), M::NONE);
    key(&mut a, KeyCode::Char('5'), M::ALT);
    key(&mut a, KeyCode::Char('s'), M::CONTROL);
    assert!(!a.active_doc().unwrap().doc.is_dirty(), "Ctrl+S reached myDE");
    key(&mut a, KeyCode::Esc, M::SHIFT);
    assert!(!a.debug.open, "Shift+Esc hides the window");
}

const TWO_FILES_MAIN: &str =
    "#include \"liste.h\"\nint main(void) {\n    int r = doppelt(21);\n    return r == 42 ? 0 : 1;\n}\n";
const TWO_FILES_LISTE: &str = "#include \"liste.h\"\nint doppelt(int x) {\n    int y = 2 * x;\n    return y;\n}\n";

#[test]
fn shift_f9_in_a_file_without_main_debugs_the_last_program() {
    if myde::debug::gdb_check().is_err() {
        return;
    }
    let d = tmp("helper");
    fs::write(d.join("liste.h"), "int doppelt(int x);\n").unwrap();
    fs::write(d.join("liste.c"), TWO_FILES_LISTE).unwrap();
    let mut a = app(&d, "main.c", TWO_FILES_MAIN);
    key(&mut a, KeyCode::F(10), M::SHIFT);
    // No compile_flags.txt, thanks.
    key(&mut a, KeyCode::Esc, M::NONE);
    until(&mut a, "first run", |a| a.status().is_some_and(|s| s.contains("Code 0") || s.contains("beendet")));
    a.open(&d.join("liste.c"));
    key(&mut a, KeyCode::Down, M::NONE);
    key(&mut a, KeyCode::Down, M::NONE);
    key(&mut a, KeyCode::F(8), M::CONTROL);
    key(&mut a, KeyCode::F(9), M::SHIFT);
    let liste = d.join("liste.c");
    until(&mut a, "stop in liste.c", |a| a.exec_line(&liste) == Some(2));
    key(&mut a, KeyCode::F(2), M::CONTROL);
    until(&mut a, "end", |a| !a.debug_active());
}

/// From a header (detected as C) the last program is C++: it must be built with `[build] cxx`,
/// else gcc links without the C++ library.
#[cfg(feature = "lang-cpp")]
#[test]
fn shift_f9_in_a_header_builds_the_last_cpp_program_with_cxx() {
    if myde::debug::gdb_check().is_err() {
        return;
    }
    let d = tmp("cpp-header");
    fs::write(d.join("helfer.h"), "int doppelt(int x);\n").unwrap();
    let prog = "#include <iostream>\n#include \"helfer.h\"\nint doppelt(int x) { return 2 * x; }\nint main() {\n    std::cout << doppelt(2) << std::endl;\n    return 0;\n}\n";
    let mut a = app(&d, "main.cpp", prog);
    key(&mut a, KeyCode::F(10), M::SHIFT);
    key(&mut a, KeyCode::Esc, M::NONE);
    until(&mut a, "first run", |a| a.status().is_some_and(|s| s.contains("Code 0") || s.contains("beendet")));
    a.open(&d.join("helfer.h"));
    key(&mut a, KeyCode::F(9), M::SHIFT);
    let target = a.run.target.as_ref().expect("the last program is debugged");
    assert!(target.file.ends_with("main.cpp"), "{:?}", target.file);
    assert_eq!(target.steps[0].argv[0], "g++", "{:?}", target.steps[0].argv);
    until(&mut a, "build and debug end", |a| a.run.phase == myde::run::Phase::Idle && !a.debug_active());
    assert!(!a.run.console.text().contains("undefined reference"), "{}", a.run.console.text());
}

#[test]
fn a_stop_in_a_symlinked_project_uses_the_open_tab() {
    if myde::debug::gdb_check().is_err() {
        return;
    }
    let d = tmp("symlink");
    let real = d.join("real");
    fs::create_dir_all(&real).unwrap();
    std::os::unix::fs::symlink(&real, d.join("link")).unwrap();
    let mut a = app(&d.join("link"), "main.c", PROG);
    key(&mut a, KeyCode::Down, M::NONE);
    key(&mut a, KeyCode::Down, M::NONE);
    key(&mut a, KeyCode::F(8), M::CONTROL);
    key(&mut a, KeyCode::F(9), M::SHIFT);
    until(&mut a, "stop", |a| a.debug.phase == myde::debug::Phase::Stopped && !a.debug.frames.is_empty());
    assert_eq!(a.docs.len(), 1, "no second tab for the same file");
    let shown = a.docs[0].doc.path.clone();
    assert_eq!(a.exec_line(&shown), Some(2));
    key(&mut a, KeyCode::F(2), M::CONTROL);
    until(&mut a, "end", |a| !a.debug_active());
}

#[test]
fn a_step_into_waiting_for_input_gives_the_console_the_keys() {
    if myde::debug::gdb_check().is_err() {
        return;
    }
    let d = tmp("waitstep");
    let mut a = app(&d, "main.c", INPUT_PROG);
    // Breakpoint on the scanf line (index 8).
    for _ in 0..8 {
        key(&mut a, KeyCode::Down, M::NONE);
    }
    key(&mut a, KeyCode::F(8), M::CONTROL);
    key(&mut a, KeyCode::F(9), M::SHIFT);
    until(&mut a, "stop before scanf", |a| a.debug.phase == myde::debug::Phase::Stopped);
    key(&mut a, KeyCode::Esc, M::NONE);
    assert!(!a.debug_focused());
    key(&mut a, KeyCode::F(8), M::NONE);
    until(&mut a, "console gets the keys", |a| a.debug_focused() && a.debug.view == myde::debug::View::Console);
    for c in "7".chars() {
        key(&mut a, KeyCode::Char(c), M::NONE);
    }
    key(&mut a, KeyCode::Enter, M::NONE);
    until(&mut a, "stop after scanf", |a| a.debug.phase == myde::debug::Phase::Stopped);
    assert_eq!(a.active_doc().unwrap().doc.rope().to_string(), INPUT_PROG, "the digits went to the program");
    key(&mut a, KeyCode::F(2), M::CONTROL);
    until(&mut a, "end", |a| !a.debug_active());
}

const BIG_PROG: &str = "#include <stdio.h>
int main(void) {
    int big[100000];
    for (int i = 0; i < 100000; i++) big[i] = i;
    printf(\"%d\\n\", big[5]);
    return 0;
}
";

#[test]
fn a_big_array_opens_a_page_at_a_time_and_the_session_lives_on() {
    if myde::debug::gdb_check().is_err() {
        return;
    }
    let d = tmp("bigarray");
    let mut a = app(&d, "main.c", BIG_PROG);
    // Breakpoint on the printf line (index 4).
    for _ in 0..4 {
        key(&mut a, KeyCode::Down, M::NONE);
    }
    key(&mut a, KeyCode::F(8), M::CONTROL);
    key(&mut a, KeyCode::F(9), M::SHIFT);
    until(&mut a, "stop", |a| a.debug.vars.iter().any(|v| v.name == "big"));
    a.debug.open = true;
    a.debug.focused = true;
    a.debug.view = myde::debug::View::Vars;
    a.debug.var = a.debug.vars.iter().position(|v| v.name == "big").unwrap();
    let started = std::time::Instant::now();
    key(&mut a, KeyCode::Right, M::NONE);
    until(&mut a, "first page", |a| a.debug.vars.iter().any(|v| v.name.starts_with("… weitere")));
    assert!(started.elapsed() < std::time::Duration::from_secs(5), "{:?}", started.elapsed());
    let names: Vec<&str> = a.debug.vars.iter().map(|v| v.name.as_str()).collect();
    let at = names.iter().position(|n| *n == "big").unwrap();
    assert_eq!(names[at + 1], "0");
    assert_eq!(names[at + 100], "99");
    assert_eq!(names[at + 101], "… weitere 99900");
    assert_eq!(a.debug.vars[at + 6].value, "5");
    // Enter on the "more" row loads the next page in its place.
    a.debug.var = at + 101;
    key(&mut a, KeyCode::Enter, M::NONE);
    until(&mut a, "second page", |a| a.debug.vars.iter().any(|v| v.name == "… weitere 99800"));
    let names: Vec<&str> = a.debug.vars.iter().map(|v| v.name.as_str()).collect();
    assert_eq!(names[at + 101], "100");
    assert_eq!(names[at + 200], "199");
    assert_eq!(names.iter().filter(|n| n.starts_with('…')).count(), 1);
    assert_eq!(a.debug.phase, myde::debug::Phase::Stopped, "{:?}", a.status());
    key(&mut a, KeyCode::F(9), M::NONE);
    until(&mut a, "end", |a| !a.debug_active());
    let text = console_text(&mut a);
    assert!(text.contains("Programm beendet (Code 0)"), "{text}");
}

/// The gdb debugging the program built in `d`: the parent of `d/build/main`.
fn gdb_of(d: &Path) -> String {
    let exe = fs::canonicalize(d.join("build/main")).unwrap();
    for e in fs::read_dir("/proc").unwrap().flatten() {
        if fs::read_link(e.path().join("exe")).ok().as_ref() == Some(&exe) {
            let stat = fs::read_to_string(e.path().join("stat")).unwrap();
            // pid (comm) state ppid …
            let rest = &stat[stat.rfind(')').unwrap() + 2..];
            return rest.split(' ').nth(1).unwrap().to_string();
        }
    }
    panic!("no debugged program");
}

fn signal(pid: &str, sig: &str) -> bool {
    std::process::Command::new("kill").args([sig, pid]).status().unwrap().success()
}

#[test]
fn a_slow_variables_answer_does_not_end_the_session() {
    if myde::debug::gdb_check().is_err() {
        return;
    }
    let d = tmp("slowvars");
    let mut a = app(&d, "main.c", BIG_PROG);
    for _ in 0..4 {
        key(&mut a, KeyCode::Down, M::NONE);
    }
    key(&mut a, KeyCode::F(8), M::CONTROL);
    key(&mut a, KeyCode::F(9), M::SHIFT);
    until(&mut a, "stop", |a| a.debug.vars.iter().any(|v| v.name == "big"));
    let gdb = gdb_of(&d);
    a.debug.open = true;
    a.debug.focused = true;
    a.debug.view = myde::debug::View::Vars;
    let big = a.debug.vars.iter().position(|v| v.name == "big").unwrap();
    a.debug.var = big;
    // gdb is busy (frozen) while the elements are asked for; the answer is overdue.
    assert!(signal(&gdb, "-STOP"));
    key(&mut a, KeyCode::Right, M::NONE);
    a.tick(std::time::Instant::now() + std::time::Duration::from_secs(11));
    signal(&gdb, "-CONT");
    assert!(a.debug_active(), "{:?}", a.status());
    assert_eq!(a.debug.phase, myde::debug::Phase::Stopped);
    assert!(a.status().is_some_and(|s| s.contains("zu langsam")), "{:?}", a.status());
    assert!(!a.debug.vars[big].expanded, "the row closes again");
    // The late answer is dropped; Right asks again.
    key(&mut a, KeyCode::Right, M::NONE);
    until(&mut a, "elements", |a| a.debug.vars.iter().any(|v| v.name.starts_with("… weitere")));
    assert_eq!(a.debug.vars.iter().filter(|v| v.name == "0").count(), 1, "one page, not two");
    key(&mut a, KeyCode::F(9), M::NONE);
    until(&mut a, "end", |a| !a.debug_active());
    let text = console_text(&mut a);
    assert!(text.contains("Programm beendet (Code 0)"), "{text}");
}

#[test]
fn the_debugger_uses_the_run_configuration() {
    if myde::debug::gdb_check().is_err() {
        return;
    }
    let d = tmp("runcfg");
    fs::write(d.join("compile_flags.txt"), "-Wall\n").unwrap();
    fs::create_dir_all(d.join("daten")).unwrap();
    fs::write(d.join("daten/ein put.txt"), "hallo\n").unwrap();
    fs::create_dir_all(d.join(".myde")).unwrap();
    let toml = "[[config]]\nname = \"a\"\nfile = \"main.c\"\nargs = [\"10\", \"zwei Wörter\", \"it's\", \"$HOME\"]\n\
                input = \"ein put.txt\"\nenv = [\"GRUSS=servus\"]\ncwd = \"daten\"\n";
    fs::write(d.join(".myde/run.toml"), toml).unwrap();
    let prog = "#include <stdio.h>\n#include <stdlib.h>\nint main(int argc, char **argv) {\n    \
                for (int i = 1; i < argc; i++)\n        printf(\"arg%d=[%s]\\n\", i, argv[i]);\n    \
                char l[50];\n    if (fgets(l, sizeof l, stdin))\n        printf(\"stdin=[%s]\\n\", l);\n    \
                printf(\"env=[%s]\\n\", getenv(\"GRUSS\"));\n    return 0;\n}\n";
    let mut a = app(&d, "main.c", prog);
    key(&mut a, KeyCode::F(9), M::SHIFT);
    until(&mut a, "end", |a| console_text(a).contains("Programm beendet"));
    let text = console_text(&mut a);
    for want in ["arg1=[10]", "arg2=[zwei Wörter]", "arg3=[it's]", "arg4=[$HOME]", "stdin=[hallo", "env=[servus]"] {
        assert!(text.contains(want), "{want}\n{text}");
    }
}

fn debug_cfg(name: &str, args: &str, input: &str) -> (PathBuf, App) {
    let d = tmp(name);
    fs::write(d.join("compile_flags.txt"), "-Wall\n").unwrap();
    fs::create_dir_all(d.join(".myde")).unwrap();
    let toml = format!("[[config]]\nname = \"a\"\nfile = \"main.c\"\nargs = {args}\ninput = \"{input}\"\n");
    fs::write(d.join(".myde/run.toml"), toml).unwrap();
    let prog = "#include <stdio.h>\nint main(int argc, char **argv) {\n    \
                for (int i = 1; i < argc; i++)\n        printf(\"arg%d=[%s]\\n\", i, argv[i]);\n    return 0;\n}\n";
    let a = app(&d, "main.c", prog);
    (d, a)
}

#[test]
fn debugger_arguments_do_not_depend_on_the_users_shell() {
    // Words fish or zsh would change; gdb gets SHELL=/bin/sh whatever the user's shell is
    // (checked with `SHELL=/usr/bin/fish cargo test` and zsh).
    if myde::debug::gdb_check().is_err() {
        return;
    }
    let (_d, mut a) = debug_cfg("fish", r#"["C:\\", "x\\\\y", "%self", "=ls"]"#, "");
    key(&mut a, KeyCode::F(9), M::SHIFT);
    until(&mut a, "end", |a| console_text(a).contains("Programm beendet"));
    let text = console_text(&mut a);
    for want in [r"arg1=[C:\]", r"arg2=[x\\y]", "arg3=[%self]", "arg4=[=ls]"] {
        assert!(text.contains(want), "{want}\n{text}");
    }
}

#[test]
fn debugger_refuses_a_missing_input_file() {
    if myde::debug::gdb_check().is_err() {
        return;
    }
    let (_d, mut a) = debug_cfg("noinput", "[]", "fehlt.txt");
    key(&mut a, KeyCode::F(9), M::SHIFT);
    until(&mut a, "message", |a| a.status().is_some_and(|s| s.contains("Eingabedatei")));
    assert!(!a.debug_active());
}

#[test]
fn debugger_names_a_missing_working_folder_instead_of_blaming_gdb() {
    if myde::debug::gdb_check().is_err() {
        return;
    }
    let (d, mut a) = debug_cfg("nocwd", "[]", "");
    let toml = fs::read_to_string(d.join(".myde/run.toml")).unwrap();
    fs::write(d.join(".myde/run.toml"), format!("{toml}cwd = \"weg\"\n")).unwrap();
    key(&mut a, KeyCode::F(9), M::SHIFT);
    until(&mut a, "message", |a| a.status().is_some_and(|s| s.contains("gibt es nicht") || s.contains("gdb")));
    assert_eq!(a.status(), Some("Arbeitsordner weg gibt es nicht"));
    assert!(!a.debug_active());
}

#[test]
fn run_to_cursor_in_a_file_with_a_line_break_in_its_name_starts_no_gdb_command() {
    // A downloaded project can name a file `a<LF>shell …<LF>.c`; a breakpoint command on gdb's
    // command line would run every line of it.
    if myde::debug::gdb_check().is_err() {
        return;
    }
    let d = tmp("tbreak");
    let mut a = app(&d, "main.c", PROG);
    for _ in 0..2 {
        key(&mut a, KeyCode::Down, M::NONE);
    }
    key(&mut a, KeyCode::F(8), M::CONTROL);
    key(&mut a, KeyCode::F(9), M::SHIFT);
    until(&mut a, "stop", |a| a.debug.phase == myde::debug::Phase::Stopped);
    let marker = d.join("pwned");
    let hostile = d.join("a\nshell touch pwned\n.c");
    fs::write(&hostile, "int helfer(void) { return 1; }\n").unwrap();
    a.open(&hostile);
    a.run_to_cursor();
    until(&mut a, "answer", |a| a.status().is_some_and(|s| s.contains("kein Programmcode")) || marker.exists());
    std::thread::sleep(std::time::Duration::from_millis(300));
    a.tick(std::time::Instant::now());
    assert!(!marker.exists(), "gdb ran a command from the file name");
    key(&mut a, KeyCode::F(2), M::CONTROL);
    until(&mut a, "end", |a| !a.debug_active());
}
