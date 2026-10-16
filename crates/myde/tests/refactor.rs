//! M8a: refactoring tools on top of the language server (Spec 13.1). Flows run against the fake
//! server (`examples/fake_lsp`); the `real_clangd_*` tests are skipped without clangd.
#![cfg(feature = "lsp")]

use myde::app::{App, Options};
use myde::overlay::Overlay;
use myde_core::Selections;
use myde_lsp::protocol::path_to_uri;
use myde_lsp::serde_json::{self, Value, json};
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers as M};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-refactor-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(d.join("config")).unwrap();
    d
}

/// Uses `examples/fake_lsp` with `script` (`$URI` = the URI of `a.c`); returns the record file.
fn fake_lsp(d: &Path, script: &Value) -> PathBuf {
    let exe = std::env::current_exe().unwrap();
    let bin = exe.parent().unwrap().parent().unwrap().join("examples/fake_lsp");
    let record = d.join("record.txt");
    let uri = path_to_uri(&d.join("a.c"));
    let mut script: Value = serde_json::from_str(&script.to_string().replace("$URI", &uri)).unwrap();
    script["record"] = json!(record.display().to_string());
    fs::write(d.join("script.json"), script.to_string()).unwrap();
    let cmd = format!(
        "[lsp]\ncommand = [{:?}, {:?}]\n",
        bin.display().to_string(),
        d.join("script.json").display().to_string()
    );
    fs::write(d.join("config/config.toml"), cmd).unwrap();
    record
}

fn recorded(record: &Path) -> String {
    fs::read_to_string(record).unwrap_or_default()
}

/// Processes language server messages and timers until `cond` holds (max. 5 s).
fn pump(a: &mut App, cond: impl Fn(&App) -> bool) -> bool {
    for _ in 0..500 {
        a.poll_lsp();
        a.tick(std::time::Instant::now());
        a.after_event();
        if cond(a) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}

/// App on `d/a.c` with `content` and the fake server.
fn lsp_app(name: &str, content: &str, script: Value) -> (PathBuf, PathBuf, App) {
    let d = tmp(name);
    fs::write(d.join("a.c"), content).unwrap();
    let rec = fake_lsp(&d, &script);
    let mut a = App::new(Options {
        files: vec![d.join("a.c")],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    assert!(pump(&mut a, |a| a.lsp.is_ready()));
    (d, rec, a)
}

fn key(a: &mut App, code: KeyCode, mods: M) {
    a.handle_event(Event::Key(KeyEvent::new(code, mods)));
    a.after_event();
}

fn typ(a: &mut App, s: &str) {
    for c in s.chars() {
        key(a, KeyCode::Char(c), M::NONE);
    }
}

fn text(a: &App) -> String {
    a.docs[a.active].doc.rope().to_string()
}

fn status(a: &App) -> String {
    a.status().unwrap_or_default().to_string()
}

fn select(a: &mut App, line: usize, from: usize, to: usize) {
    let d = &mut a.docs[a.active].doc;
    let start = d.rope().line_to_char(line);
    d.set_sels(Selections::single(myde_core::Selection::new(start + from, start + to)));
}

fn caret(a: &mut App, line: usize, col: usize) {
    let d = &mut a.docs[a.active].doc;
    let p = d.rope().line_to_char(line) + col;
    d.set_sels(Selections::caret(p));
}

fn range(l: u32, a: u32, b: u32) -> Value {
    json!({"start": {"line": l, "character": a}, "end": {"line": l, "character": b}})
}

fn clangd_available() -> bool {
    std::process::Command::new("clangd").arg("--version").output().is_ok_and(|o| o.status.success())
}

/// Real clangd on `main.c` in a fresh folder; waits until it answered once (diagnostics or 10 s).
fn real_app(name: &str, content: &str) -> App {
    let d = tmp(name);
    fs::remove_file(d.join("config/config.toml")).ok();
    fs::write(d.join("main.c"), content).unwrap();
    fs::write(d.join("compile_flags.txt"), "-Wall\n").unwrap();
    let mut a = App::new(Options {
        files: vec![d.join("main.c")],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    for _ in 0..2 {
        if pump(&mut a, |a| a.lsp.is_ready()) {
            break;
        }
    }
    a
}

#[allow(dead_code)]
/// Pumps up to 30 s (clangd may still be indexing).
fn pump_long(a: &mut App, cond: impl Fn(&App) -> bool) -> bool {
    (0..6).any(|_| pump(a, &cond))
}

// ---- Introduce Variable ----

const EXPR_C: &str = "int f(int i) {\n    return i * 2 + 1;\n}\n";

fn extract_script(actions: Value) -> Value {
    json!({
        "textDocument/codeAction": actions,
        "then": {"workspace/executeCommand": {"method": "workspace/applyEdit", "params": {"edit": {"changes": {"$URI": [
            {"range": range(1, 4, 4), "newText": "int placeholder = i * 2;\n    "},
            {"range": range(1, 11, 16), "newText": "placeholder"}]}}}}},
        "textDocument/prepareRename": {"range": range(2, 11, 22), "placeholder": "placeholder"},
        "textDocument/references": [
            {"uri": "$URI", "range": range(1, 8, 19)},
            {"uri": "$URI", "range": range(2, 11, 22)}]
    })
}

fn swap_action() -> Value {
    json!({"title": "Swap operands to *", "kind": "refactor",
           "edit": {"changes": {"$URI": [{"range": range(0, 0, 0), "newText": "SWAP"}]}}})
}

fn extract_action() -> Value {
    json!({"title": "Extract subexpression to variable", "kind": "refactor",
           "command": {"title": "Extract", "command": "clangd.applyTweak",
                       "arguments": [{"file": "$URI", "selection": range(1, 11, 16), "tweakID": "ExtractVariable"}]}})
}

#[test]
fn introduce_variable_extracts_and_starts_renaming_the_new_name() {
    let (_, rec, mut a) = lsp_app("extract", EXPR_C, extract_script(json!([swap_action(), extract_action()])));
    select(&mut a, 1, 11, 16);
    key(&mut a, KeyCode::Char('v'), M::CONTROL | M::ALT);
    assert!(pump(&mut a, |a| a.docs[0].rename.is_some()), "{:?} {}", text(&a), status(&a));
    assert!(recorded(&rec).contains("workspace/executeCommand"));
    typ(&mut a, "n");
    assert_eq!(text(&a), "int f(int i) {\n    int n = i * 2;\n    return n + 1;\n}\n");
}

#[test]
fn introduce_variable_needs_a_selection_and_an_offer() {
    let (_, rec, mut a) = lsp_app("extract-none", EXPR_C, extract_script(json!([swap_action()])));
    caret(&mut a, 1, 12);
    key(&mut a, KeyCode::Char('v'), M::CONTROL | M::ALT);
    assert!(status(&a).contains("Erst den Ausdruck markieren"), "{}", status(&a));
    assert!(!recorded(&rec).contains("textDocument/codeAction"));
    select(&mut a, 1, 11, 16);
    key(&mut a, KeyCode::Char('v'), M::CONTROL | M::ALT);
    assert!(pump(&mut a, |a| status(a).contains("keine Variable extrahieren")), "{}", status(&a));
    assert_eq!(text(&a), EXPR_C, "nothing else runs");
    assert!(matches!(a.overlay, Overlay::None));
}

#[test]
fn real_clangd_introduces_a_variable() {
    if !clangd_available() {
        eprintln!("clangd fehlt – Test übersprungen");
        return;
    }
    let mut a = real_app("real-extract", "int f(int i) {\n    return i * 2 + 1;\n}\n");
    let mut ok = false;
    for _ in 0..6 {
        select(&mut a, 1, 11, 16);
        key(&mut a, KeyCode::Char('v'), M::CONTROL | M::ALT);
        if pump(&mut a, |a| a.docs[0].rename.is_some()) {
            ok = true;
            break;
        }
    }
    assert!(ok, "{:?} {}", text(&a), status(&a));
    typ(&mut a, "doppelt");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(text(&a).contains("int doppelt = i * 2;\n    return doppelt + 1;"), "{:?}", text(&a));
}
