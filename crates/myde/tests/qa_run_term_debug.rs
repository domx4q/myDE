//! QA edge cases of build and run (area run-term-debug): odd paths, shell metacharacters,
//! missing tools.

#![cfg(feature = "run")]

use myde::app::{App, Options};
use myde::run::Phase;
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers as M};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn tmp(name: &str, config: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-qa-run-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(d.join("config")).unwrap();
    fs::write(d.join("config/config.toml"), format!("[lsp]\ncommand = []\n{config}")).unwrap();
    d
}

fn app(root: &Path, file: &Path, text: &str) -> App {
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, text).unwrap();
    App::new(Options {
        files: vec![file.to_path_buf()],
        state_dir: root.join("state"),
        config_dir: root.join("config"),
        system_clipboard: false,
    })
}

fn key(a: &mut App, code: KeyCode, mods: M) {
    a.handle_event(Event::Key(KeyEvent::new(code, mods)));
    a.after_event();
}

fn has(cmd: &str) -> bool {
    std::process::Command::new(cmd).arg("--version").output().is_ok_and(|o| o.status.success())
}

fn wait_for(a: &mut App, secs: u64, what: &str, f: impl Fn(&mut App) -> bool) {
    let end = Instant::now() + Duration::from_secs(secs);
    while !f(a) {
        if Instant::now() >= end {
            let run = a.run.console.text();
            panic!("timeout: {what}\nstatus {:?}\nRun:\n{run}", a.status());
        }
        std::thread::sleep(Duration::from_millis(10));
        a.tick(Instant::now());
        a.after_event();
    }
}

fn run_to_end(a: &mut App) -> String {
    key(a, KeyCode::F(10), M::SHIFT);
    wait_for(a, 60, "end", |a| {
        let t = a.run.console.text();
        a.run.phase == Phase::Idle
            && !a.run.console.running()
            && (t.contains("Prozess beendet") || t.contains("fehlgeschlagen"))
    });
    a.run.console.text()
}

/// A repository (`.git`) opened on its root folder, with `file` open.
fn repo(name: &str, config: &str, file: &str, text: &str) -> (PathBuf, App) {
    let root = tmp(name, config);
    fs::create_dir_all(root.join(".git")).unwrap();
    let mut a = App::new(Options {
        files: vec![root.clone()],
        state_dir: root.join("state"),
        config_dir: root.join("config"),
        system_clipboard: false,
    });
    assert_eq!(a.root, root);
    let p = root.join(file);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(&p, text).unwrap();
    a.open(&p);
    (root, a)
}

const ARGS_PROG: &str = "#include <stdio.h>\nint main(int argc, char **argv) {\n    \
                         for (int i = 1; i < argc; i++)\n        printf(\"arg%d=[%s]\\n\", i, argv[i]);\n    \
                         printf(\"fertig\\n\");\n    return 0;\n}\n";

#[test]
fn a_program_in_a_folder_with_quotes_spaces_and_dollar_builds_and_runs() {
    let root = tmp("odd", "[build]\ncflags = [\"-Wall\"]\n");
    let dir = root.join("Ü b'e\"r $(touch pwned) ;x");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("compile_flags.txt"), "-Wall\n").unwrap();
    let mut a = app(&root, &dir.join("a b'$(x).c"), ARGS_PROG);
    let text = run_to_end(&mut a);
    assert!(text.contains("fertig"), "{text}");
    assert!(text.contains("Prozess beendet mit Code 0"), "{text}");
    assert!(!dir.join("pwned").exists() && !root.join("pwned").exists());
}

#[test]
fn run_configuration_arguments_reach_the_program_literally() {
    let root = tmp("meta", "[build]\ncflags = [\"-Wall\"]\n");
    fs::write(root.join("compile_flags.txt"), "-Wall\n").unwrap();
    fs::create_dir_all(root.join(".myde")).unwrap();
    let toml =
        "[[config]]\nname = \"a\"\nfile = \"main.c\"\nargs = [\"$(touch pwned)\", \"*\", \"a;b\", \"\", \"`id`\"]\n";
    fs::write(root.join(".myde/run.toml"), toml).unwrap();
    let mut a = app(&root, &root.join("main.c"), ARGS_PROG);
    let text = run_to_end(&mut a);
    for want in ["arg1=[$(touch pwned)]", "arg2=[*]", "arg3=[a;b]", "arg4=[]", "arg5=[`id`]"] {
        assert!(text.contains(want), "{want}\n{text}");
    }
    assert!(!root.join("pwned").exists());
}

#[test]
fn a_missing_compiler_is_named_with_its_package() {
    let root = tmp("nocc", "[build]\ncc = \"myde-kein-compiler\"\n");
    fs::write(root.join("compile_flags.txt"), "-Wall\n").unwrap();
    let mut a = app(&root, &root.join("main.c"), ARGS_PROG);
    let text = run_to_end(&mut a);
    assert!(text.contains("myde-kein-compiler nicht gefunden"), "{text}");
    assert!(a.status().is_some_and(|s| s.contains("Bauen fehlgeschlagen")), "{:?}", a.status());
}

#[test]
fn a_compile_error_is_counted_and_selected() {
    let root = tmp("cerr", "[build]\ncflags = [\"-Wall\"]\n");
    fs::write(root.join("compile_flags.txt"), "-Wall\n").unwrap();
    let mut a = app(&root, &root.join("main.c"), "int main(void) {\n    return x;\n}\n");
    let text = run_to_end(&mut a);
    assert!(a.status().is_some_and(|s| s.contains("Bauen fehlgeschlagen: 1 Fehler")), "{:?}\n{text}", a.status());
    assert!(a.run.selected.is_some(), "{text}");
}

#[test]
fn an_sql_file_with_a_quote_in_its_name_runs() {
    if !has("sqlite3") {
        return;
    }
    let root = tmp("sqlq", "");
    for name in ["it's \"x\".sql", "b\\s 'q'.sql"] {
        let mut a = app(&root, &root.join(name), "select 'ergebnis-' || (40 + 2) as antwort;\n");
        let text = run_to_end(&mut a);
        assert!(text.contains("ergebnis-42"), "{text}");
    }
}

#[test]
fn a_shell_script_with_odd_name_runs() {
    let root = tmp("shq", "");
    let mut a = app(&root, &root.join("-x $(y).sh"), "#!/bin/sh\necho \"ok $#\"\n");
    let text = run_to_end(&mut a);
    assert!(text.contains("ok 0"), "{text}");
}

#[test]
fn compile_errors_in_a_subfolder_of_a_subproject_are_places() {
    // gcc runs in the subproject `aufgabe/` and names `src/main.c` relative to it.
    let text = "int main(void) {\n    return x;\n}\n";
    let (root, mut a) = repo("subplaces", "[build]\ncflags = [\"-Wall\"]\n", "aufgabe/src/main.c", text);
    fs::write(root.join("aufgabe/compile_flags.txt"), "-Wall\n").unwrap();
    let text = run_to_end(&mut a);
    assert!(text.contains("src/main.c:2"), "{text}");
    let places = a.places();
    assert!(!places.is_empty() && places.iter().all(|p| p.2 == root.join("aufgabe/src/main.c")), "{text}");
    assert_eq!(a.run.selected, Some(places[0].0), "the error is selected");
}

#[test]
fn sanitizer_reports_from_a_subfolder_of_a_subproject_are_places() {
    let prog = "#include <stdlib.h>\nint main(void) {\n    int *p = malloc(4);\n    p[1] = 3;\n    \
                free(p);\n    return 0;\n}\n";
    let config = "[build]\ncflags = [\"-g\", \"-fsanitize=address\"]\n";
    let (root, mut a) = repo("subasan", config, "aufgabe/src/main.c", prog);
    fs::write(root.join("aufgabe/compile_flags.txt"), "-Wall\n").unwrap();
    let text = run_to_end(&mut a);
    if !text.contains("AddressSanitizer") {
        return eprintln!("übersprungen: kein ASan\n{text}");
    }
    let sel = a.run.selected;
    let places = a.places();
    assert!(sel.is_some_and(|r| places.iter().any(|p| p.0 == r && p.2 == root.join("aufgabe/src/main.c"))), "{text}");
}

#[cfg(feature = "debugger")]
mod debugger {
    use super::*;

    fn pids_of(exe: &Path) -> Vec<String> {
        let Ok(exe) = fs::canonicalize(exe) else { return Vec::new() };
        fs::read_dir("/proc")
            .unwrap()
            .flatten()
            .filter(|e| fs::read_link(e.path().join("exe")).ok().as_ref() == Some(&exe))
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn a_program_in_an_odd_folder_runs_under_gdb() {
        if myde::debug::gdb_check().is_err() {
            return;
        }
        let root = tmp("dbgodd", "[build]\ncflags = [\"-Wall\"]\n");
        let dir = root.join("Ü b'e\"r $(touch pwned) ;x");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("compile_flags.txt"), "-Wall\n").unwrap();
        let mut a = app(&root, &dir.join("a b'$(x).c"), ARGS_PROG);
        key(&mut a, KeyCode::F(9), M::SHIFT);
        wait_for(&mut a, 60, "end", |a| a.debug.console.text().contains("Programm beendet"));
        let text = a.debug.console.text();
        assert!(text.contains("fertig") && text.contains("Code 0"), "{text}");
        assert!(!dir.join("pwned").exists() && !root.join("pwned").exists());
    }

    #[test]
    fn ctrl_f2_ends_an_endless_loop_under_gdb_without_leftovers() {
        if myde::debug::gdb_check().is_err() {
            return;
        }
        let root = tmp("dbgloop", "[build]\ncflags = [\"-Wall\"]\n");
        fs::write(root.join("compile_flags.txt"), "-Wall\n").unwrap();
        let prog = "#include <stdio.h>\nint main(void) {\n    volatile unsigned long i = 0;\n    \
                    printf(\"los\\n\");\n    fflush(stdout);\n    for (;;) i++;\n}\n";
        let mut a = app(&root, &root.join("main.c"), prog);
        key(&mut a, KeyCode::F(9), M::SHIFT);
        wait_for(&mut a, 60, "start", |a| a.debug.console.text().contains("los"));
        assert_eq!(pids_of(&root.join("build/main")).len(), 1);
        key(&mut a, KeyCode::F(2), M::CONTROL);
        wait_for(&mut a, 10, "end", |a| !a.debug_active());
        let end = Instant::now() + Duration::from_secs(5);
        while !pids_of(&root.join("build/main")).is_empty() {
            assert!(Instant::now() < end, "the program runs on after the session");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn a_crash_under_gdb_stops_and_then_ends() {
        if myde::debug::gdb_check().is_err() {
            return;
        }
        let root = tmp("dbgsegv", "[build]\ncflags = [\"-Wall\"]\n");
        fs::write(root.join("compile_flags.txt"), "-Wall\n").unwrap();
        let prog = "#include <stdio.h>\nint main(void) {\n    int *p = 0;\n    printf(\"vorher\\n\");\n    \
                    fflush(stdout);\n    *p = 1;\n    return 0;\n}\n";
        let mut a = app(&root, &root.join("main.c"), prog);
        key(&mut a, KeyCode::F(9), M::SHIFT);
        wait_for(&mut a, 60, "stop at the crash", |a| a.debug.phase == myde::debug::Phase::Stopped);
        wait_for(&mut a, 10, "line", |a| a.exec_line(&a.docs[0].doc.path.clone()) == Some(5));
        key(&mut a, KeyCode::F(9), M::NONE);
        wait_for(&mut a, 20, "end", |a| !a.debug_active());
        assert!(pids_of(&root.join("build/main")).is_empty());
    }

    #[test]
    fn quitting_during_a_session_leaves_no_program_behind() {
        if myde::debug::gdb_check().is_err() {
            return;
        }
        let root = tmp("dbgquit", "[build]\ncflags = [\"-Wall\"]\n");
        fs::write(root.join("compile_flags.txt"), "-Wall\n").unwrap();
        let prog = "#include <stdio.h>\nint main(void) {\n    volatile unsigned long i = 0;\n    \
                    printf(\"los\\n\");\n    fflush(stdout);\n    for (;;) i++;\n}\n";
        let mut a = app(&root, &root.join("main.c"), prog);
        key(&mut a, KeyCode::F(9), M::SHIFT);
        wait_for(&mut a, 60, "start", |a| a.debug.console.text().contains("los"));
        drop(a);
        let end = Instant::now() + Duration::from_secs(5);
        while !pids_of(&root.join("build/main")).is_empty() {
            assert!(Instant::now() < end, "the program runs on after myDE");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn ctrl_f2_ends_the_forked_children_of_the_debugged_program_too() {
        // fork() exercises: gdb follows the parent and lets the child run free.
        if myde::debug::gdb_check().is_err() {
            return;
        }
        let root = tmp("dbgfork", "[build]\ncflags = [\"-Wall\"]\n");
        fs::write(root.join("compile_flags.txt"), "-Wall\n").unwrap();
        let prog = "#include <stdio.h>\n#include <unistd.h>\nint main(void) {\n    volatile unsigned long i = 0;\n    \
                    if (fork() == 0) { printf(\"kind\\n\"); fflush(stdout); for (;;) i++; }\n    \
                    printf(\"eltern\\n\");\n    fflush(stdout);\n    for (;;) i++;\n}\n";
        let mut a = app(&root, &root.join("main.c"), prog);
        key(&mut a, KeyCode::F(9), M::SHIFT);
        wait_for(&mut a, 60, "start", |a| {
            let t = a.debug.console.text();
            t.contains("kind") && t.contains("eltern")
        });
        let exe = root.join("build/main");
        assert_eq!(pids_of(&exe).len(), 2);
        key(&mut a, KeyCode::F(2), M::CONTROL);
        wait_for(&mut a, 10, "end", |a| !a.debug_active());
        let end = Instant::now() + Duration::from_secs(5);
        while !pids_of(&exe).is_empty() {
            if Instant::now() >= end {
                for p in pids_of(&exe) {
                    let _ = std::process::Command::new("kill").args(["-9", &p]).status();
                }
                panic!("a forked child runs on after the session");
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn quitting_during_a_session_ends_forked_children_too() {
        if myde::debug::gdb_check().is_err() {
            return;
        }
        let root = tmp("dbgforkquit", "[build]\ncflags = [\"-Wall\"]\n");
        fs::write(root.join("compile_flags.txt"), "-Wall\n").unwrap();
        let prog = "#include <stdio.h>\n#include <unistd.h>\nint main(void) {\n    volatile unsigned long i = 0;\n    \
                    if (fork() == 0) { printf(\"kind\\n\"); fflush(stdout); for (;;) i++; }\n    \
                    printf(\"eltern\\n\");\n    fflush(stdout);\n    for (;;) i++;\n}\n";
        let mut a = app(&root, &root.join("main.c"), prog);
        key(&mut a, KeyCode::F(9), M::SHIFT);
        wait_for(&mut a, 60, "start", |a| {
            let t = a.debug.console.text();
            t.contains("kind") && t.contains("eltern")
        });
        let exe = root.join("build/main");
        drop(a);
        let end = Instant::now() + Duration::from_secs(5);
        while !pids_of(&exe).is_empty() {
            if Instant::now() >= end {
                for p in pids_of(&exe) {
                    let _ = std::process::Command::new("kill").args(["-9", &p]).status();
                }
                panic!("a forked child runs on after myDE");
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn a_folder_name_that_is_not_utf8_does_not_crash_the_debugger() {
        // make builds there (its folder is no string); gdb's requests name the program and the
        // file with a breakpoint.
        use std::os::unix::ffi::OsStrExt;
        if myde::debug::gdb_check().is_err() || !has("make") {
            return;
        }
        let base = tmp("dbgnonutf8", "");
        let root = base.join(std::ffi::OsStr::from_bytes(b"\xdcbung"));
        fs::create_dir_all(root.join(".git")).unwrap();
        fs::write(root.join("Makefile"), "main: main.c\n\tcc -g -O0 -o main main.c\n").unwrap();
        let mut a = App::new(Options {
            files: vec![root.clone()],
            state_dir: base.join("state"),
            config_dir: base.join("config"),
            system_clipboard: false,
        });
        fs::write(root.join("main.c"), ARGS_PROG).unwrap();
        a.open(&root.join("main.c"));
        key(&mut a, KeyCode::Down, M::NONE);
        key(&mut a, KeyCode::F(8), M::CONTROL);
        key(&mut a, KeyCode::F(9), M::SHIFT);
        // Refused with a message instead of a panic in the `launch` request.
        wait_for(&mut a, 30, "message", |a| a.status().is_some_and(|s| s.contains("kein UTF-8")));
        assert!(!a.debug_active());
    }

    #[test]
    fn a_breakpoint_in_a_file_whose_name_is_not_utf8_does_not_crash_the_debugger() {
        use std::os::unix::ffi::OsStrExt;
        if myde::debug::gdb_check().is_err() {
            return;
        }
        let root = tmp("dbgbpnonutf8", "[build]\ncflags = [\"-Wall\"]\n");
        fs::write(root.join("compile_flags.txt"), "-Wall\n").unwrap();
        let odd = root.join(std::ffi::OsStr::from_bytes(b"\xfcber.c"));
        let mut a = app(&root, &odd, "int helfer(void) {\n    return 1;\n}\n");
        key(&mut a, KeyCode::Down, M::NONE);
        key(&mut a, KeyCode::F(8), M::CONTROL);
        fs::write(root.join("main.c"), ARGS_PROG).unwrap();
        a.open(&root.join("main.c"));
        key(&mut a, KeyCode::F(9), M::SHIFT);
        wait_for(&mut a, 60, "end", |a| a.debug.console.text().contains("Programm beendet"));
        assert!(a.debug.console.text().contains("fertig"), "{}", a.debug.console.text());
    }
}
