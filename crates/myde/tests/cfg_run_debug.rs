//! Late overrides of running and debugging in config.toml: `[run] env`, `[run.<id>] command`,
//! `[debugger] command`.

#![cfg(feature = "run")]

use myde::app::{App, Options};
use myde::config::Config;
use myde::run::Phase;
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers as M};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn tmp(name: &str, config: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-cfg-run-{name}-{}-{nanos}", std::process::id()));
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

fn ended(a: &mut App) -> bool {
    let t = a.run.console.text();
    a.run.phase == Phase::Idle
        && !a.run.console.running()
        && ["Prozess beendet", "fehlgeschlagen", "nicht gefunden", "Kein Programm gefunden"]
            .iter()
            .any(|w| t.contains(w))
}

fn run_key(a: &mut App, code: KeyCode, mods: M) -> String {
    key(a, code, mods);
    wait_for(a, 60, "end", ended);
    a.run.console.text()
}

fn run_to_end(a: &mut App) -> String {
    run_key(a, KeyCode::F(10), M::SHIFT)
}

/// Prints its arguments and two variables; `$0` is the script.
const SCRIPT: &str = "#!/bin/sh\necho \"skript $# [$MYDE_A] [$MYDE_B]\"\n";

#[test]
fn without_overrides_a_script_runs_as_before() {
    let root = tmp("plain", "");
    let mut a = app(&root, &root.join("s.sh"), SCRIPT);
    let text = run_to_end(&mut a);
    assert!(text.contains("$ sh s.sh"), "{text}");
    assert!(text.contains("skript 0 [] []"), "{text}");
    assert!(text.contains("Prozess beendet mit Code 0"), "{text}");
}

#[test]
fn an_own_command_with_placeholders_and_the_environment_runs_and_reruns() {
    let config = "[run]\nenv = { MYDE_A = \"eins zwei\", MYDE_B = \"$(touch pwned)\" }\n\
                  [run.shellscript]\ncommand = [\"sh\", \"{file}\", \"{stem}\", \"{dir}\", \"{foo}\"]\n";
    let root = tmp("own", config);
    let dir = root.join("a b");
    let mut a = app(&root, &dir.join("s.sh"), SCRIPT);
    let text = run_to_end(&mut a);
    assert!(text.contains("skript 3 [eins zwei] [$(touch pwned)]"), "{text}");
    assert!(text.contains("Prozess beendet mit Code 0"), "{text}");
    assert_eq!(a.run.target.as_ref().unwrap().cwd, dir, "the file's folder");
    assert!(!root.join("pwned").exists() && !dir.join("pwned").exists(), "no shell");
    // Ctrl+F5 starts the own command again.
    let text = run_key(&mut a, KeyCode::F(5), M::CONTROL);
    assert!(text.contains("skript 3 [eins zwei]"), "{text}");
    // Ctrl+F9 builds as always: a script has nothing to build.
    key(&mut a, KeyCode::F(9), M::CONTROL);
    assert!(a.status().is_some_and(|s| s.contains("nichts zu bauen")), "{:?}", a.status());
}

#[test]
fn a_run_configuration_wins_over_the_own_command_and_its_variables_over_the_global_ones() {
    let config = "[run]\nenv = { MYDE_A = \"global\", MYDE_B = \"global\" }\n\
                  [run.shellscript]\ncommand = [\"sh\", \"-c\", \"echo eigener Befehl\"]\n";
    let root = tmp("cfgwins", config);
    fs::create_dir_all(root.join(".myde")).unwrap();
    let toml = "[[config]]\nname = \"k\"\nfile = \"s.sh\"\nargs = [\"x\"]\nenv = [\"MYDE_B=konfig\"]\n";
    fs::write(root.join(".myde/run.toml"), toml).unwrap();
    let mut a = app(&root, &root.join("s.sh"), SCRIPT);
    let text = run_to_end(&mut a);
    assert!(text.contains("skript 1 [global] [konfig]"), "{text}");
    assert!(!text.contains("eigener Befehl"), "{text}");
}

#[test]
fn a_missing_own_program_is_named_and_stop_works() {
    let root = tmp("missing", "[run.shellscript]\ncommand = [\"myde-kein-programm\", \"{file}\"]\n");
    let mut a = app(&root, &root.join("s.sh"), SCRIPT);
    let text = run_to_end(&mut a);
    assert!(text.contains("myde-kein-programm nicht gefunden"), "{text}");
    assert!(a.status().is_some_and(|s| s.contains("myde-kein-programm")), "{:?}", a.status());

    let root = tmp("stop", "[run.shellscript]\ncommand = [\"sh\", \"-c\", \"echo los; exec sleep 30\"]\n");
    let mut a = app(&root, &root.join("s.sh"), SCRIPT);
    key(&mut a, KeyCode::F(10), M::SHIFT);
    wait_for(&mut a, 20, "start", |a| a.run.console.text().contains("los"));
    assert!(a.stop_run());
    wait_for(&mut a, 20, "stop", ended);
    assert!(a.run.console.text().contains("Prozess beendet durch Signal"), "{}", a.run.console.text());
}

#[test]
fn broken_entries_are_reported_and_not_applied() {
    let config = "[run]\nenv = { MYDE_A = \"gut\", \"1X\" = \"a\", MYDE_B = \"a\\nb\" }\n\
                  [run.shellscript]\ncommand = [\"\", \"x\"]\n[debugger]\ncommand = [\"\"]\n";
    let root = tmp("broken", config);
    let (cfg, problems) = Config::read(&root.join("config")).unwrap();
    let problems = problems.unwrap_or_default();
    for want in
        ["„1X“ ist kein Variablenname", "env.MYDE_B: Zeilenumbruch", "[run.shellscript] command", "[debugger] command"]
    {
        assert!(problems.contains(want), "{want}: {problems}");
    }
    assert_eq!(cfg.run.env_pairs(), vec![("MYDE_A".to_string(), "gut".to_string())]);
    assert_eq!(cfg.run.command_of("shellscript"), None);
    let mut a = app(&root, &root.join("s.sh"), SCRIPT);
    let text = run_to_end(&mut a);
    assert!(text.contains("$ sh s.sh") && text.contains("skript 0 [gut] []"), "{text}");
}

#[test]
fn empty_lists_mean_the_defaults_without_a_problem() {
    let root = tmp("empty", "[run]\nenv = {}\n[run.shellscript]\ncommand = []\n[debugger]\ncommand = []\n");
    let (cfg, problems) = Config::read(&root.join("config")).unwrap();
    assert_eq!(problems, None);
    assert_eq!(cfg.run.command_of("shellscript"), None);
    let mut a = app(&root, &root.join("s.sh"), SCRIPT);
    assert!(run_to_end(&mut a).contains("skript 0 [] []"));
}

#[test]
fn weird_values_do_not_panic() {
    let long = "x".repeat(100_000);
    let config = format!(
        "[run]\nenv = {{ MYDE_A = \"{long}\", \"\" = \"\" }}\n[run.shellscript]\ncommand = [\"sh\", \"-c\", \"echo ${{#MYDE_A}}\", \"{{{{file}}}}\", \"\"]\n"
    );
    let root = tmp("weird", &config);
    let mut a = app(&root, &root.join("s.sh"), SCRIPT);
    let text = run_to_end(&mut a);
    assert!(text.contains("100000"), "{text}");
}

#[test]
fn make_wins_over_the_own_c_command_and_a_plain_c_file_takes_it() {
    let config = "[run.c]\ncommand = [\"sh\", \"-c\", \"echo eigenes C $0\", \"{stem}\"]\n";
    let prog = "int main(void) { return 0; }\n";
    let root = tmp("cown", config);
    fs::write(root.join("compile_flags.txt"), "-Wall\n").unwrap();
    let mut a = app(&root, &root.join("main.c"), prog);
    let text = run_to_end(&mut a);
    assert!(text.contains("eigenes C main"), "{text}");
    // A helper file without main(): the last program, as always.
    let helper = root.join("hilfe.c");
    fs::write(&helper, "int f(void) { return 1; }\n").unwrap();
    a.open(&helper);
    assert!(run_to_end(&mut a).contains("eigenes C main"));
    if has("make") {
        let root = tmp("cmake", config);
        fs::write(root.join("Makefile"), "all:\n\t@echo vom-makefile\n").unwrap();
        let mut a = app(&root, &root.join("main.c"), prog);
        let text = run_to_end(&mut a);
        assert!(text.contains("vom-makefile") && !text.contains("eigenes C"), "{text}");
    }
}

#[cfg(feature = "debugger")]
mod debugger {
    use super::*;

    const ENV_PROG: &str = "#include <stdio.h>\n#include <stdlib.h>\nint main(void) {\n    \
                            const char *v = getenv(\"MYDE_A\");\n    printf(\"wert=[%s]\\n\", v ? v : \"-\");\n    \
                            return 0;\n}\n";

    #[test]
    fn a_missing_configured_gdb_is_named() {
        let root = tmp("nogdb", "[debugger]\ncommand = [\"myde-kein-gdb\", \"-nx\"]\n");
        fs::write(root.join("compile_flags.txt"), "-Wall\n").unwrap();
        let mut a = app(&root, &root.join("main.c"), ENV_PROG);
        key(&mut a, KeyCode::F(9), M::SHIFT);
        let s = a.status().unwrap_or_default();
        assert!(s.contains("myde-kein-gdb fehlt") && s.contains("[debugger] command"), "{s}");
        assert!(!a.debug_active());
    }

    #[test]
    fn the_configured_gdb_debugs_with_the_environment_and_without_the_own_command() {
        if myde::debug::gdb_check().is_err() || !has("gcc") {
            return;
        }
        let config = "[build]\ncflags = [\"-Wall\"]\n[run]\nenv = { MYDE_A = \"aus der config\" }\n\
                      [run.c]\ncommand = [\"sh\", \"-c\", \"echo eigenes C\"]\n[debugger]\ncommand = [\"gdb\", \"-nx\"]\n";
        let root = tmp("gdbnx", config);
        fs::write(root.join("compile_flags.txt"), "-Wall\n").unwrap();
        let mut a = app(&root, &root.join("main.c"), ENV_PROG);
        key(&mut a, KeyCode::F(9), M::SHIFT);
        wait_for(&mut a, 60, "end", |a| a.debug.console.text().contains("Programm beendet"));
        let text = a.debug.console.text();
        assert!(text.contains("$ gdb main") || text.contains("$ gdb build/main"), "{text}");
        assert!(text.contains("wert=[aus der config]"), "{text}");
        assert!(!a.run.console.text().contains("eigenes C"), "{}", a.run.console.text());
        // Shift+F10 afterwards takes the own command again.
        let text = run_to_end(&mut a);
        assert!(text.contains("eigenes C"), "{text}");
    }
}
