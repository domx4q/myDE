//! C without clangd (Spec 15.2): Ctrl+B from the own scanner.
#![cfg(feature = "lsp")]

use myde::app::{App, Options};
use myde_core::Selections;
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers as M};
use std::fs;
use std::path::{Path, PathBuf};

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-offline-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(d.join("config")).unwrap();
    fs::write(d.join("config/config.toml"), "[lsp]\ncommand = []\n").unwrap();
    d
}

const MAIN: &str = r#"#include <stdio.h>
#include "helfer.h"

#define GRENZE 10

int main(void)
{
    int summe = 0;
    for (int i = 0; i < GRENZE; i++)
        summe += helfer(i); /* summe */
    printf("summe\n");
    return summe;
}
"#;

fn project(name: &str) -> (PathBuf, App) {
    let d = tmp(name);
    fs::write(d.join("main.c"), MAIN).unwrap();
    fs::write(d.join("helfer.h"), "int helfer(int x);\n").unwrap();
    fs::write(d.join("helfer.c"), "#include \"helfer.h\"\n\nint helfer(int x)\n{\n    return 2 * x;\n}\n").unwrap();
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

/// Puts the caret on the `nth` (0-based) occurrence of `needle` in the active document.
fn caret_on(a: &mut App, needle: &str, nth: usize) {
    let text = a.docs[a.active].doc.rope().to_string();
    let byte = text.match_indices(needle).nth(nth).unwrap().0;
    let pos = text[..byte].chars().count() + 1;
    a.docs[a.active].doc.set_sels(Selections::caret(pos));
}

/// (file name, 0-based line, char column) of the caret.
fn place(a: &App) -> (String, usize, usize) {
    let d = &a.docs[a.active].doc;
    let head = d.sels().primary().head;
    let line = d.rope().char_to_line(head);
    let name = d.path.file_name().unwrap().to_string_lossy().into_owned();
    (name, line, head - d.rope().line_to_char(line))
}

fn ctrl_b(a: &mut App) {
    key(a, KeyCode::Char('b'), M::CONTROL);
}

#[test]
fn ctrl_b_finds_functions_macros_and_locals_without_clangd() {
    let (_d, mut a) = project("goto");
    caret_on(&mut a, "helfer(i)", 0);
    ctrl_b(&mut a);
    assert_eq!(place(&a), ("helfer.c".into(), 2, 4), "definition, not the prototype");
    // Back with Ctrl+Alt+← works like after a server jump.
    key(&mut a, KeyCode::Left, M::CONTROL | M::ALT);
    assert_eq!(place(&a).0, "main.c");

    caret_on(&mut a, "GRENZE;", 0);
    ctrl_b(&mut a);
    assert_eq!(place(&a), ("main.c".into(), 3, 8));

    caret_on(&mut a, "summe +=", 0);
    ctrl_b(&mut a);
    assert_eq!(place(&a), ("main.c".into(), 7, 8), "local: its declaration");

    caret_on(&mut a, "i++", 0);
    ctrl_b(&mut a);
    assert_eq!(place(&a), ("main.c".into(), 8, 13));
}

#[test]
fn ctrl_b_on_an_include_opens_the_header() {
    let (_d, mut a) = project("include");
    caret_on(&mut a, "helfer.h", 0);
    ctrl_b(&mut a);
    assert_eq!(place(&a), ("helfer.h".into(), 0, 0));
}

#[test]
fn ctrl_b_skips_strings_and_comments_and_says_when_nothing_is_found() {
    let (d, mut a) = project("nothing");
    // `summe` in the comment and the string are no declarations; the declaration itself stays.
    caret_on(&mut a, "summe */", 0);
    ctrl_b(&mut a);
    assert_eq!(place(&a), ("main.c".into(), 7, 8));
    caret_on(&mut a, "printf", 0);
    ctrl_b(&mut a);
    assert_eq!(place(&a).0, "main.c", "printf is no project symbol");
    assert!(a.status().is_some_and(|s| s.contains("ohne clangd")), "{:?}", a.status());
    let _ = Path::new(&d);
}

fn has_gcc() -> bool {
    std::process::Command::new("gcc").arg("--version").output().is_ok()
}

/// Ticks until `done` or 20 s.
fn wait(a: &mut App, what: &str, done: impl Fn(&App) -> bool) {
    let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while !done(a) {
        assert!(std::time::Instant::now() < end, "timeout: {what}");
        std::thread::sleep(std::time::Duration::from_millis(20));
        a.tick(std::time::Instant::now());
        a.after_event();
    }
}

/// (line, severity, message) of the active document's diagnostics.
fn diags(a: &App) -> Vec<(usize, u8, String)> {
    let dv = &a.docs[a.active];
    dv.diags.iter().map(|d| (dv.doc.rope().char_to_line(d.from), d.severity, d.message.clone())).collect()
}

#[test]
fn gcc_checks_unsaved_text_while_clangd_is_missing() {
    if !has_gcc() {
        return;
    }
    let (_d, mut a) = project("syntax");
    caret_on(&mut a, "summe += helfer(i);", 0);
    key(&mut a, KeyCode::End, M::NONE);
    // `summe += helfer(i); /* summe */` → a call of an unknown function, no `;` at the end.
    for c in "\n        x = fehlt(2)".chars() {
        key(&mut a, if c == '\n' { KeyCode::Enter } else { KeyCode::Char(c) }, M::NONE);
    }
    wait(&mut a, "diagnostics", |a| diags(a).iter().any(|d| d.1 == 1));
    let ds = diags(&a);
    assert!(ds.iter().any(|d| d.0 == 10 && d.1 == 1 && d.2.contains('x')), "{ds:?}");
    assert!(ds.iter().all(|d| !d.2.contains("helfer")), "the quoted include is found: {ds:?}");
    // F2 jumps to the first problem like with clangd.
    key(&mut a, KeyCode::Home, M::CONTROL);
    key(&mut a, KeyCode::F(2), M::NONE);
    assert_eq!(place(&a).1, 10);
    // Fixed: the marks go away.
    for _ in 0..20 {
        if a.docs[a.active].doc.rope() == MAIN {
            break;
        }
        key(&mut a, KeyCode::Char('z'), M::CONTROL);
    }
    assert_eq!(a.docs[a.active].doc.rope().to_string(), MAIN);
    wait(&mut a, "no diagnostics", |a| diags(a).iter().all(|d| d.1 != 1));
}

/// C++ without clangd: g++ checks it the same way (`[build] cxx`, `-x c++`).
#[cfg(feature = "lang-cpp")]
#[test]
fn gpp_checks_cpp_while_clangd_is_missing() {
    if !std::process::Command::new("g++").arg("--version").output().is_ok_and(|o| o.status.success()) {
        return;
    }
    let d = tmp("syntax-cpp");
    fs::write(d.join("main.cpp"), "#include <iostream>\nint main()\n{\n    std::cout << fehlt << std::endl;\n}\n")
        .unwrap();
    let mut a = App::new(Options {
        files: vec![d.join("main.cpp")],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    wait(&mut a, "diagnostics", |a| diags(a).iter().any(|d| d.1 == 1));
    let ds = diags(&a);
    assert!(ds.iter().any(|d| d.0 == 3 && d.2.contains("fehlt")), "{ds:?}");
    assert!(ds.iter().all(|d| !d.2.contains("iostream")), "C++ headers found: {ds:?}");
}

fn type_text(a: &mut App, s: &str) {
    for c in s.chars() {
        key(a, if c == '\n' { KeyCode::Enter } else { KeyCode::Char(c) }, M::NONE);
    }
}

/// Labels the completion popup shows right now.
fn shown(a: &App) -> Vec<String> {
    let Some(c) = &a.completion else { return Vec::new() };
    c.shown.iter().map(|&i| c.items[i].label.clone()).collect()
}

#[test]
fn completion_without_clangd_offers_symbols_library_keywords_and_words() {
    let (_d, mut a) = project("complete");
    caret_on(&mut a, "    return summe;", 0);
    key(&mut a, KeyCode::End, M::NONE);
    type_text(&mut a, "\nhel");
    assert_eq!(shown(&a).first().map(String::as_str), Some("helfer"), "{:?}", shown(&a));
    // Enter inserts the call with the caret between the parentheses.
    key(&mut a, KeyCode::Enter, M::NONE);
    let line = |a: &App| {
        let d = &a.docs[a.active].doc;
        d.rope().line(d.rope().char_to_line(d.sels().primary().head)).to_string()
    };
    assert!(line(&a).starts_with("    helfer()"), "{:?}", line(&a));
    assert_eq!(place(&a).2, 11);
    type_text(&mut a, "1);\n");
    type_text(&mut a, "fge");
    assert!(shown(&a).contains(&"fgets".to_string()), "{:?}", shown(&a));
    key(&mut a, KeyCode::Esc, M::NONE);
    type_text(&mut a, "\nunsi");
    assert!(shown(&a).contains(&"unsigned".to_string()), "{:?}", shown(&a));
    key(&mut a, KeyCode::Esc, M::NONE);
    // Words of open files: `summe` is a local, unknown to the scanner.
    type_text(&mut a, "\nsum");
    assert_eq!(shown(&a), ["summe"]);
}

/// (label, active parameter text) of the parameter info shown.
fn signature(a: &App) -> Option<(String, String)> {
    let sig = a.signature.as_ref()?.sig.as_ref()?;
    let active = sig.active.map(|(s, e)| sig.label.chars().skip(s).take(e - s).collect()).unwrap_or_default();
    Some((sig.label.clone(), active))
}

#[test]
fn parameter_info_without_clangd_for_library_and_own_functions() {
    let (_d, mut a) = project("signature");
    caret_on(&mut a, "    return summe;", 0);
    key(&mut a, KeyCode::End, M::NONE);
    type_text(&mut a, "\nfgets(");
    let want = "char *fgets(char *s, int size, FILE *stream)";
    assert_eq!(signature(&a), Some((want.into(), "char *s".into())));
    type_text(&mut a, "b, 10, ");
    assert_eq!(signature(&a), Some((want.into(), "FILE *stream".into())));
    type_text(&mut a, "stdin);\nhelfer(");
    assert_eq!(signature(&a), Some(("int helfer(int x)".into(), "int x".into())));
    key(&mut a, KeyCode::Char(')'), M::NONE);
    assert!(a.signature.is_none());
    // Ctrl+P inside the parentheses asks again.
    key(&mut a, KeyCode::Left, M::NONE);
    key(&mut a, KeyCode::Char('p'), M::CONTROL);
    assert_eq!(signature(&a).map(|s| s.0), Some("int helfer(int x)".into()));
}

#[test]
fn review_findings_enter_after_a_whole_word_members_and_headers() {
    let (d, mut a) = project("review");
    caret_on(&mut a, "    return summe;", 0);
    key(&mut a, KeyCode::End, M::NONE);
    // A word typed in full: Enter makes a new line, no popup swallows it.
    let lines = a.docs[a.active].doc.rope().len_lines();
    type_text(&mut a, "\nelse");
    assert!(a.completion.is_none(), "{:?}", shown(&a));
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(a.docs[a.active].doc.rope().len_lines(), lines + 2);
    // No library names after `.` or `->`: the scanner knows no struct fields.
    type_text(&mut a, "p->st");
    assert!(!shown(&a).iter().any(|s| s == "strcat"), "{:?}", shown(&a));
    key(&mut a, KeyCode::Esc, M::NONE);
    type_text(&mut a, ";\nq.pri");
    assert!(!shown(&a).iter().any(|s| s == "printf"), "{:?}", shown(&a));
    // A header with `#pragma once` gets no "in main file" warning.
    fs::write(d.join("kopf.h"), "#pragma once\nint kopf(void);\n").unwrap();
    a.open(&d.join("kopf.h"));
    wait(&mut a, "header checked", |a| {
        let dv = &a.docs[a.active];
        dv.syntax_version == Some(dv.doc.version()) && a.syntax_job_idle()
    });
    assert!(diags(&a).is_empty(), "{:?}", diags(&a));
}

/// The exam case: clangd is configured but not installed.
#[test]
fn a_missing_clangd_is_replaced_too() {
    if !has_gcc() {
        return;
    }
    let (d, mut a) = project("missing");
    fs::write(d.join("config/config.toml"), "[lsp]\ncommand = [\"myde-kein-clangd\"]\n").unwrap();
    let mut a2 = App::new(Options {
        files: vec![d.join("main.c")],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    std::mem::swap(&mut a, &mut a2);
    caret_on(&mut a, "helfer(i)", 0);
    ctrl_b(&mut a);
    assert_eq!(place(&a).0, "helfer.c");
    key(&mut a, KeyCode::Left, M::CONTROL | M::ALT);
    caret_on(&mut a, "return summe;", 0);
    type_text(&mut a, "x");
    wait(&mut a, "diagnostics", |a| diags(a).iter().any(|d| d.1 == 1));
}

/// A compiler whose helper hangs (cc1 on `#include "/dev/tty"`) is killed with all its helpers:
/// the next check does not wait for them.
#[test]
fn a_hanging_compiler_helper_does_not_stop_later_checks() {
    let (d, _) = project("hang");
    // `sh` stays the parent of `sleep`, which holds the error pipe open like cc1 would.
    fs::write(
        d.join("config/config.toml"),
        "[lsp]\ncommand = []\n[build]\ncc = \"sh\"\ncflags = [\"-c\", \"sleep 40; true\"]\n",
    )
    .unwrap();
    let mut a = App::new(Options {
        files: vec![d.join("main.c")],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    wait(&mut a, "check started", |a| !a.syntax_job_idle());
    // Killed after 10 s; the old code waited for `sleep` (40 s).
    wait(&mut a, "check given up", |a| a.syntax_job_idle());
}

/// The subproject's compile_flags.txt steers the check like clangd (GTK's include folders);
/// flags that would run programs are dropped.
#[test]
fn gcc_check_uses_the_subprojects_compile_flags() {
    if !has_gcc() {
        return;
    }
    let d = tmp("flags");
    fs::create_dir_all(d.join(".git")).unwrap();
    fs::create_dir_all(d.join("gtk/inc")).unwrap();
    fs::write(d.join("gtk/inc/fenster.h"), "int fenster(void);\n").unwrap();
    fs::write(d.join("gtk/compile_flags.txt"), "-Iinc\n-DMIT_FENSTER\n-wrapper\n/bin/false\n").unwrap();
    let main = "#include <fenster.h>\n#ifndef MIT_FENSTER\n#error ohne -D\n#endif\nint main(void)\n{\n    return fenster() + fehlt;\n}\n";
    fs::write(d.join("gtk/main.c"), main).unwrap();
    let mut a = App::new(Options {
        files: vec![d.clone()],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    a.open(&d.join("gtk/main.c"));
    wait(&mut a, "diagnostics", |a| diags(a).iter().any(|d| d.1 == 1));
    let ds = diags(&a);
    assert!(ds.iter().all(|d| d.0 == 6), "only `fehlt` is unknown: {ds:?}");
}
