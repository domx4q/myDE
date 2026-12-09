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
    wait_for(a, 60, "end", |a| a.run.phase == Phase::Idle && !a.run.console.running());
    a.run.console.text()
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
