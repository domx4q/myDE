//! Run configurations (Spec 14.1): arguments, standard input, environment and working folder.

use myde::app::{App, Options};
use myde::run::Phase;
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers as M};
use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

fn has(cmd: &str) -> bool {
    std::process::Command::new(cmd).arg("--version").output().is_ok()
}

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-rc-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(&d).unwrap();
    d
}

/// Prints its arguments, the lines of standard input, `$GRUSS` and the folder it runs in.
const SHOW: &str = r#"#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

int main(int argc, char **argv)
{
    for (int i = 1; i < argc; i++)
        printf("arg%d=[%s]\n", i, argv[i]);
    char line[100];
    if (!isatty(0))
        while (fgets(line, sizeof line, stdin)) {
            line[strcspn(line, "\n")] = 0;
            printf("stdin=[%s]\n", line);
        }
    const char *g = getenv("GRUSS");
    printf("env=[%s]\n", g ? g : "");
    char cwd[512];
    if (getcwd(cwd, sizeof cwd))
        printf("cwd=[%s]\n", strrchr(cwd, '/') + 1);
    return 0;
}
"#;

/// A C project with `main.c` (SHOW), `helfer.c` without main and the given run.toml; opens main.c.
fn project(name: &str, run_toml: &str) -> (PathBuf, App) {
    let d = tmp(name);
    fs::create_dir_all(d.join("config")).unwrap();
    fs::write(d.join("config/config.toml"), "[lsp]\ncommand = []\n[build]\ncflags = [\"-Wall\"]\n").unwrap();
    fs::write(d.join("compile_flags.txt"), "-Wall\n").unwrap();
    fs::write(d.join("main.c"), SHOW).unwrap();
    fs::write(d.join("helfer.c"), "int helfer(void) { return 1; }\n").unwrap();
    fs::create_dir_all(d.join("daten")).unwrap();
    fs::write(d.join("daten/eingabe.txt"), "hallo\nwelt\n").unwrap();
    fs::create_dir_all(d.join(".myde")).unwrap();
    fs::write(d.join(".myde/run.toml"), run_toml).unwrap();
    let a = App::new(Options {
        files: vec![d.join("main.c")],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    (d, a)
}

fn key(a: &mut App, code: KeyCode, mods: M) {
    a.handle_event(Event::Key(KeyEvent::new(code, mods)));
    a.after_event();
}

fn run_text(a: &mut App) -> String {
    a.run.console.text()
}

fn wait_end(a: &mut App) -> String {
    let end = Instant::now() + Duration::from_secs(30);
    loop {
        a.tick(Instant::now());
        a.after_event();
        let t = run_text(a);
        if a.run.phase == Phase::Idle && (t.contains("Prozess beendet") || t.contains("fehlgeschlagen")) {
            return t;
        }
        assert!(Instant::now() < end, "timeout\n{t}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

const WITH_ALL: &str = r#"
[[config]]
name = "mit Daten"
file = "main.c"
args = ["10", "zwei Wörter"]
input = "eingabe.txt"
env = ["GRUSS=servus"]
cwd = "daten"
"#;

#[test]
fn shift_f10_runs_the_files_configuration() {
    if !has("gcc") {
        return;
    }
    let (_d, mut a) = project("all", WITH_ALL);
    key(&mut a, KeyCode::F(10), M::SHIFT);
    let t = wait_end(&mut a);
    assert!(t.contains("$ build/main 10 'zwei Wörter' < eingabe.txt"), "{t}");
    for want in ["arg1=[10]", "arg2=[zwei Wörter]", "stdin=[hallo]", "stdin=[welt]", "env=[servus]", "cwd=[daten]"] {
        assert!(t.contains(want), "{want}\n{t}");
    }
    assert!(t.contains("Prozess beendet mit Code 0"), "{t}");
}

#[test]
fn missing_input_file_stops_with_a_message() {
    if !has("gcc") {
        return;
    }
    let (_d, mut a) = project("noinput", &WITH_ALL.replace("eingabe.txt", "fehlt.txt"));
    key(&mut a, KeyCode::F(10), M::SHIFT);
    let end = Instant::now() + Duration::from_secs(30);
    while !run_text(&mut a).contains("Eingabedatei") {
        assert!(Instant::now() < end, "{}", run_text(&mut a));
        std::thread::sleep(Duration::from_millis(10));
        a.tick(Instant::now());
        a.after_event();
    }
    let t = run_text(&mut a);
    assert!(t.contains("Eingabedatei fehlt.txt gibt es nicht"), "{t}");
    assert!(!t.contains("Prozess beendet") && !t.contains("arg1"), "{t}");
    assert_eq!(a.run.phase, Phase::Idle);
}

#[test]
fn other_files_configuration_does_not_apply() {
    if !has("gcc") {
        return;
    }
    let (_d, mut a) = project("other", &WITH_ALL.replace("\"main.c\"", "\"helfer.c\""));
    key(&mut a, KeyCode::F(10), M::SHIFT);
    let t = wait_end(&mut a);
    assert!(!t.contains("arg1") && t.contains("env=[]"), "{t}");
}

#[test]
fn ctrl_f5_repeats_with_the_configuration_as_it_is_now() {
    if !has("gcc") {
        return;
    }
    let (d, mut a) = project("rerun", WITH_ALL);
    key(&mut a, KeyCode::F(10), M::SHIFT);
    wait_end(&mut a);
    a.open(&d.join("helfer.c"));
    fs::write(d.join(".myde/run.toml"), WITH_ALL.replace("\"10\"", "\"11\"")).unwrap();
    key(&mut a, KeyCode::F(5), M::CONTROL);
    let t = wait_end(&mut a);
    assert!(t.contains("arg1=[11]") && t.contains("stdin=[hallo]"), "{t}");
    // Configuration gone: the program runs without it.
    fs::write(d.join(".myde/run.toml"), "").unwrap();
    key(&mut a, KeyCode::F(5), M::CONTROL);
    let t = wait_end(&mut a);
    assert!(!t.contains("arg1") && t.contains("cwd=[myde-rc-rerun"), "{t}");
}

#[test]
fn broken_run_toml_is_reported_and_runs_plain() {
    if !has("gcc") {
        return;
    }
    let (_d, mut a) = project("broken", "[[config]\n");
    key(&mut a, KeyCode::F(10), M::SHIFT);
    assert!(a.status().unwrap().starts_with(".myde/run.toml"), "{:?}", a.status());
    let t = wait_end(&mut a);
    assert!(!t.contains("arg1"), "{t}");
}
