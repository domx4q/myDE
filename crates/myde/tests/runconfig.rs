//! Run configurations (Spec 14.1): arguments, standard input, environment and working folder.
#![cfg(feature = "run")]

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

/// Ctrl+F5 before anything ran starts the current file: the way to run where the terminal takes
/// Shift+F10 itself (GNOME Terminal opens its context menu).
#[test]
fn ctrl_f5_with_nothing_started_runs_the_current_file() {
    if !has("gcc") {
        return;
    }
    let (_d, mut a) = project("rerun", WITH_ALL);
    key(&mut a, KeyCode::F(5), M::CONTROL);
    let t = wait_end(&mut a);
    assert!(t.contains("$ build/main 10 'zwei Wörter' < eingabe.txt"), "{t}");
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

use myde::overlay::Overlay;

fn rows(a: &App) -> Vec<String> {
    match &a.overlay {
        Overlay::Pick(p) => p.rows.clone(),
        _ => panic!("no list"),
    }
}

fn chooser(a: &mut App) {
    key(a, KeyCode::F(10), M::ALT | M::SHIFT);
}

fn typ(a: &mut App, s: &str) {
    for c in s.chars() {
        key(a, KeyCode::Char(c), M::NONE);
    }
}

const TWO: &str = r#"
[[config]]
name = "eins"
file = "main.c"
args = ["1"]

[[config]]
name = "zwei"
file = "main.c"
args = ["2"]
"#;

#[test]
fn alt_shift_f10_lists_runs_and_keeps_the_choice() {
    if !has("gcc") {
        return;
    }
    let (_d, mut a) = project("choose", TWO);
    chooser(&mut a);
    let r = rows(&a);
    assert_eq!(r.len(), 5, "{r:?}");
    assert!(r[0].starts_with("eins") && r[1].starts_with("zwei"), "{r:?}");
    assert_eq!(r[2], "Aktuelle Datei (ohne Konfiguration)");
    assert_eq!(r[3], "Neue Konfiguration für main.c …");
    assert_eq!(r[4], "Compiler-Optionen …");
    key(&mut a, KeyCode::Down, M::NONE);
    key(&mut a, KeyCode::Enter, M::NONE);
    let t = wait_end(&mut a);
    assert!(t.contains("arg1=[2]"), "{t}");
    // The choice stays for Shift+F10; the list then starts on it.
    key(&mut a, KeyCode::F(10), M::SHIFT);
    assert!(wait_end(&mut a).contains("arg1=[2]"));
    chooser(&mut a);
    match &a.overlay {
        Overlay::Pick(p) => assert_eq!(p.selected, 1),
        _ => panic!(),
    }
    // Without configuration: also kept.
    key(&mut a, KeyCode::Down, M::NONE);
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(!wait_end(&mut a).contains("arg1"));
    key(&mut a, KeyCode::F(10), M::SHIFT);
    assert!(!wait_end(&mut a).contains("arg1"));
}

#[test]
fn new_configuration_from_the_form() {
    if !has("gcc") {
        return;
    }
    let (d, mut a) = project("new", "");
    chooser(&mut a);
    assert_eq!(rows(&a).len(), 3, "current file, new, compiler options");
    key(&mut a, KeyCode::Down, M::NONE);
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(matches!(a.overlay, Overlay::RunConfig(_)), "form");
    // Name is preset (and selected): typing replaces it.
    typ(&mut a, "test");
    key(&mut a, KeyCode::Down, M::NONE);
    key(&mut a, KeyCode::Down, M::NONE);
    typ(&mut a, "5 \"x y");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(a.status().unwrap().contains("Anführungszeichen"), "{:?}", a.status());
    assert!(matches!(a.overlay, Overlay::RunConfig(_)), "stays open");
    typ(&mut a, "\"");
    key(&mut a, KeyCode::Tab, M::NONE);
    typ(&mut a, "eingabe.txt");
    key(&mut a, KeyCode::Down, M::NONE);
    typ(&mut a, "GRUSS=moin");
    key(&mut a, KeyCode::Down, M::NONE);
    typ(&mut a, "daten");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(matches!(a.overlay, Overlay::None));
    let saved = fs::read_to_string(d.join(".myde/run.toml")).unwrap();
    assert!(saved.contains("name = \"test\"") && saved.contains("args = [\"5\", \"x y\"]"), "{saved}");
    key(&mut a, KeyCode::F(10), M::SHIFT);
    let t = wait_end(&mut a);
    for want in ["arg2=[x y]", "stdin=[welt]", "env=[moin]", "cwd=[daten]"] {
        assert!(t.contains(want), "{want}\n{t}");
    }
}

#[test]
fn f4_edits_and_delete_removes_after_asking() {
    let (d, mut a) = project("edit", TWO);
    chooser(&mut a);
    key(&mut a, KeyCode::F(4), M::NONE);
    assert!(matches!(a.overlay, Overlay::RunConfig(_)));
    typ(&mut a, "erste");
    key(&mut a, KeyCode::Enter, M::NONE);
    let saved = fs::read_to_string(d.join(".myde/run.toml")).unwrap();
    assert!(saved.contains("\"erste\"") && !saved.contains("\"eins\"") && saved.contains("\"zwei\""), "{saved}");
    // A name another configuration has is refused.
    chooser(&mut a);
    key(&mut a, KeyCode::F(4), M::NONE);
    typ(&mut a, "zwei");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(a.status().unwrap().contains("gibt es schon"), "{:?}", a.status());
    key(&mut a, KeyCode::Esc, M::NONE);
    chooser(&mut a);
    key(&mut a, KeyCode::Delete, M::NONE);
    assert!(matches!(a.overlay, Overlay::Confirm(_)));
    key(&mut a, KeyCode::Enter, M::NONE);
    let saved = fs::read_to_string(d.join(".myde/run.toml")).unwrap();
    assert!(!saved.contains("\"erste\"") && saved.contains("\"zwei\""), "{saved}");
}

fn screen(a: &mut App) -> String {
    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(90, 24)).unwrap();
    term.draw(|f| a.render(f)).unwrap();
    let buf = term.backend().buffer().clone();
    (0..buf.area.height)
        .map(|y| (0..buf.area.width).map(|x| buf[(x, y)].symbol().to_string()).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn list_and_form_are_drawn() {
    let (_d, mut a) = project("draw", WITH_ALL);
    chooser(&mut a);
    let s = screen(&mut a);
    assert!(s.contains("mit Daten – main.c 10 'zwei Wörter' < eingabe.txt"), "{s}");
    assert!(s.contains("F4 bearbeiten"), "{s}");
    key(&mut a, KeyCode::F(4), M::NONE);
    let s = screen(&mut a);
    for want in ["Run-Konfiguration", "Argumente", "10 'zwei Wörter'", "GRUSS=servus", "daten"] {
        assert!(s.contains(want), "{want}\n{s}");
    }
}

// ---- review fixes ----

fn chosen_form_save(a: &mut App, name: &str) {
    chooser(a);
    // „Neue Konfiguration …“: the row before „Compiler-Optionen …“.
    let new = rows(a).len() - 2;
    for _ in 0..new {
        key(a, KeyCode::Down, M::NONE);
    }
    key(a, KeyCode::Enter, M::NONE);
    typ(a, name);
    key(a, KeyCode::Enter, M::NONE);
}

#[test]
fn a_broken_or_ambiguous_run_toml_is_never_overwritten() {
    let bad =
        "[[config]]\nname = \"a\"\nfile = \"main.c\"\n\n[[config]]\nname = \"b\"\nfile = \"main.c\"\nargs = \"2\"\n";
    let (d, mut a) = project("keepbroken", bad);
    chosen_form_save(&mut a, "neu");
    assert_eq!(fs::read_to_string(d.join(".myde/run.toml")).unwrap(), bad, "unchanged");
    assert!(a.status().unwrap().contains("erst reparieren"), "{:?}", a.status());
    // Two configurations with one name: neither edit nor delete may hit the wrong one.
    let dup = TWO.replace("\"zwei\"", "\"eins\"");
    let (d, mut a) = project("dup", &dup);
    chooser(&mut a);
    key(&mut a, KeyCode::Down, M::NONE);
    key(&mut a, KeyCode::Delete, M::NONE);
    if matches!(a.overlay, Overlay::Confirm(_)) {
        key(&mut a, KeyCode::Enter, M::NONE);
    }
    assert_eq!(fs::read_to_string(d.join(".myde/run.toml")).unwrap(), dup);
    assert!(a.status().unwrap().contains("doppelt"), "{:?}", a.status());
}

#[test]
fn ctrl_f5_after_renaming_keeps_the_configuration() {
    if !has("gcc") {
        return;
    }
    let (_d, mut a) = project("rename", TWO);
    key(&mut a, KeyCode::F(10), M::SHIFT);
    assert!(wait_end(&mut a).contains("arg1=[1]"));
    chooser(&mut a);
    key(&mut a, KeyCode::F(4), M::NONE);
    typ(&mut a, "erste");
    key(&mut a, KeyCode::Enter, M::NONE);
    key(&mut a, KeyCode::F(5), M::CONTROL);
    let t = wait_end(&mut a);
    assert!(t.contains("arg1=[1]"), "{t}");
}

#[test]
fn without_configuration_from_a_helper_file_means_without() {
    if !has("gcc") {
        return;
    }
    let (d, mut a) = project("plainhelper", TWO);
    key(&mut a, KeyCode::F(10), M::SHIFT);
    assert!(wait_end(&mut a).contains("arg1=[1]"));
    a.open(&d.join("helfer.c"));
    chooser(&mut a);
    let plain = rows(&a).iter().position(|r| r.starts_with("Aktuelle Datei")).unwrap();
    for _ in 0..plain {
        key(&mut a, KeyCode::Down, M::NONE);
    }
    key(&mut a, KeyCode::Enter, M::NONE);
    let t = wait_end(&mut a);
    assert!(!t.contains("arg1"), "{t}");
}

#[test]
fn a_file_written_with_dot_or_absolute_path_counts() {
    if !has("gcc") {
        return;
    }
    let (_d, mut a) = project("dotfile", &WITH_ALL.replace("\"main.c\"", "\"./main.c\""));
    key(&mut a, KeyCode::F(10), M::SHIFT);
    assert!(wait_end(&mut a).contains("arg1=[10]"));
    let (d, mut a) = project("absfile", "");
    chooser(&mut a);
    key(&mut a, KeyCode::Down, M::NONE);
    key(&mut a, KeyCode::Enter, M::NONE);
    key(&mut a, KeyCode::Down, M::NONE);
    key(&mut a, KeyCode::End, M::NONE);
    for _ in 0.."main.c".len() {
        key(&mut a, KeyCode::Backspace, M::NONE);
    }
    typ(&mut a, &d.join("main.c").display().to_string());
    key(&mut a, KeyCode::Down, M::NONE);
    typ(&mut a, "7");
    key(&mut a, KeyCode::Enter, M::NONE);
    let saved = fs::read_to_string(d.join(".myde/run.toml")).unwrap();
    assert!(saved.contains("file = \"main.c\""), "{saved}");
    key(&mut a, KeyCode::F(10), M::SHIFT);
    assert!(wait_end(&mut a).contains("arg1=[7]"));
}

#[test]
fn make_projects_keep_the_configuration_from_other_files() {
    if !has("gcc") || !has("make") {
        return;
    }
    let (d, mut a) = project("make", TWO);
    fs::write(d.join("Makefile"), "main: main.c\n\tgcc -o main main.c\n").unwrap();
    key(&mut a, KeyCode::F(10), M::SHIFT);
    assert!(wait_end(&mut a).contains("arg1=[1]"));
    a.open(&d.join("helfer.c"));
    key(&mut a, KeyCode::F(10), M::SHIFT);
    let t = wait_end(&mut a);
    assert!(t.contains("arg1=[1]"), "{t}");
}

#[cfg(feature = "lang-go")]
#[test]
fn go_run_keeps_its_module_folder() {
    if !has("go") {
        return;
    }
    let d = tmp("gomod");
    fs::create_dir_all(d.join("config")).unwrap();
    fs::write(d.join("config/config.toml"), "[lsp]\ncommand = []\n").unwrap();
    fs::write(d.join("go.mod"), "module x\n\ngo 1.20\n").unwrap();
    fs::write(
        d.join("main.go"),
        "package main\n\nimport (\"fmt\"; \"os\")\n\nfunc main() { fmt.Println(\"args\", os.Args[1:]) }\n",
    )
    .unwrap();
    fs::create_dir_all(d.join("daten")).unwrap();
    fs::create_dir_all(d.join(".myde")).unwrap();
    fs::write(
        d.join(".myde/run.toml"),
        "[[config]]\nname = \"g\"\nfile = \"main.go\"\nargs = [\"-x\"]\ncwd = \"daten\"\n",
    )
    .unwrap();
    let mut a = App::new(Options {
        files: vec![d.join("main.go")],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    key(&mut a, KeyCode::F(10), M::SHIFT);
    let t = wait_end(&mut a);
    assert!(t.contains("args [-x]"), "{t}");
}

/// A configured working folder deleted since: said as such, never as a missing interpreter
/// (`spawn` reports a missing folder as `NotFound` too).
#[cfg(feature = "lang-shell")]
#[test]
fn a_missing_working_folder_is_not_reported_as_a_missing_tool() {
    let (d, mut a) = project("nocwd", "[[config]]\nname = \"s\"\nfile = \"s.sh\"\ncwd = \"weg\"\n");
    fs::write(d.join("s.sh"), "#!/bin/sh\necho lief\n").unwrap();
    a.open(&d.join("s.sh"));
    key(&mut a, KeyCode::F(10), M::SHIFT);
    let end = Instant::now() + Duration::from_secs(30);
    while !run_text(&mut a).contains("gibt es nicht") && !run_text(&mut a).contains("nicht gefunden") {
        assert!(Instant::now() < end, "{}", run_text(&mut a));
        std::thread::sleep(Duration::from_millis(10));
        a.tick(Instant::now());
        a.after_event();
    }
    let t = run_text(&mut a);
    assert!(t.contains("Arbeitsordner weg gibt es nicht"), "{t}");
    assert!(!t.contains("apt install") && !t.contains("lief"), "{t}");
    assert_eq!(a.run.phase, Phase::Idle);
}
