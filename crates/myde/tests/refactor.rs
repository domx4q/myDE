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
    // Beside the built myde, not beside the test: with `build.build-dir` the tests run elsewhere.
    let bin = std::path::Path::new(env!("CARGO_BIN_EXE_myde")).with_file_name("examples/fake_lsp");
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

/// Gives a server answer that should not come 200 ms to arrive.
fn settle(a: &mut App) {
    for _ in 0..20 {
        a.poll_lsp();
        a.after_event();
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// App on `d/a.c` with `content` and the fake server.
fn lsp_app(name: &str, content: &str, script: Value) -> (PathBuf, PathBuf, App) {
    lsp_app_cfg(name, content, script, "")
}

/// Like `lsp_app` with more lines for `config.toml`.
fn lsp_app_cfg(name: &str, content: &str, script: Value, cfg: &str) -> (PathBuf, PathBuf, App) {
    let d = tmp(name);
    fs::write(d.join("a.c"), content).unwrap();
    let rec = fake_lsp(&d, &script);
    let toml = fs::read_to_string(d.join("config/config.toml")).unwrap();
    fs::write(d.join("config/config.toml"), toml + cfg).unwrap();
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

// ---- Call hierarchy ----

const CALLS_C: &str = "int sum(int n) {\n    return n;\n}\nint main(void) {\n    return sum(1) + sum(2);\n}\n";

fn item(name: &str, line: u32, a: u32, b: u32) -> Value {
    json!({"name": name, "kind": 12, "uri": "$URI", "range": range(line, 0, 1), "selectionRange": range(line, a, b)})
}

fn calls_script(outgoing: Value) -> Value {
    json!({
        "textDocument/prepareCallHierarchy": [item("sum", 0, 4, 7)],
        "callHierarchy/incomingCalls": [{"from": item("main", 3, 4, 8), "fromRanges": [range(4, 11, 14), range(4, 20, 23)]}],
        "callHierarchy/outgoingCalls": outgoing,
    })
}

fn pick(a: &App) -> (String, Vec<String>, usize) {
    match &a.overlay {
        Overlay::Pick(p) => (p.title.clone(), p.rows.clone(), p.selected),
        _ => (String::new(), Vec::new(), 0),
    }
}

#[test]
fn call_hierarchy_lists_callers_expands_and_jumps() {
    let (_, _, mut a) = lsp_app("calls", CALLS_C, calls_script(json!([])));
    caret(&mut a, 0, 5);
    key(&mut a, KeyCode::Char('h'), M::CONTROL | M::ALT);
    assert!(pump(&mut a, |a| pick(a).1.len() == 2), "{:?} {}", pick(&a), status(&a));
    let (title, rows, _) = pick(&a);
    assert_eq!(title, "Aufrufer von sum");
    assert_eq!(rows, ["sum  a.c:1", "  main  a.c:5 (2×)"]);
    key(&mut a, KeyCode::Down, M::NONE);
    key(&mut a, KeyCode::Right, M::NONE);
    // main calls itself only through this fake answer: the repeat is marked, not expanded.
    assert!(pump(&mut a, |a| pick(a).1.len() == 3), "{:?}", pick(&a));
    assert_eq!(pick(&a).1[2], "    main  a.c:5 (2×) ↻");
    key(&mut a, KeyCode::Right, M::NONE);
    assert_eq!(pick(&a).2, 2, "→ on an expanded entry goes to its first child");
    key(&mut a, KeyCode::Right, M::NONE);
    settle(&mut a);
    assert_eq!(pick(&a).1.len(), 3, "a repeat does not expand");
    key(&mut a, KeyCode::Left, M::NONE);
    assert_eq!(pick(&a).2, 1, "← on a leaf goes to the parent");
    key(&mut a, KeyCode::Left, M::NONE);
    assert_eq!(pick(&a).1.len(), 2, "← on an open entry closes it");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(matches!(a.overlay, Overlay::None));
    let d = &a.docs[a.active].doc;
    assert_eq!(d.sels().primary().head, d.rope().line_to_char(4) + 11, "the first call site");
}

#[test]
fn call_hierarchy_switches_to_callees() {
    let out = json!([{"to": item("sum", 0, 4, 7), "fromRanges": [range(4, 11, 14)]}]);
    let (_, _, mut a) = lsp_app("callees", CALLS_C, calls_script(out));
    caret(&mut a, 0, 5);
    key(&mut a, KeyCode::Char('h'), M::CONTROL | M::ALT);
    assert!(pump(&mut a, |a| pick(a).1.len() == 2));
    key(&mut a, KeyCode::Char('h'), M::CONTROL | M::ALT);
    assert!(pump(&mut a, |a| pick(a).0 == "Von sum aufgerufen" && pick(a).1.len() == 2), "{:?}", pick(&a));
    assert_eq!(pick(&a).1, ["sum  a.c:1", "  sum  a.c:1 ↻"]);
    // Without kitty Ctrl+Alt+H arrives as Alt+Backspace.
    key(&mut a, KeyCode::Backspace, M::ALT);
    assert!(pump(&mut a, |a| pick(a).0 == "Aufrufer von sum" && pick(a).1.len() == 2), "{:?}", pick(&a));
    key(&mut a, KeyCode::Backspace, M::ALT);
    assert!(pump(&mut a, |a| pick(a).0 == "Von sum aufgerufen" && pick(a).1.len() == 2), "{:?}", pick(&a));
    key(&mut a, KeyCode::Down, M::NONE);
    key(&mut a, KeyCode::Enter, M::NONE);
    let d = &a.docs[a.active].doc;
    assert_eq!(d.sels().primary().head, 4, "callees: to the function itself");
}

#[test]
fn call_hierarchy_explains_old_servers_and_empty_places() {
    let (_, _, mut a) = lsp_app("calls-old", CALLS_C, calls_script(json!({"__error": "method not found"})));
    caret(&mut a, 0, 5);
    key(&mut a, KeyCode::Char('h'), M::CONTROL | M::ALT);
    assert!(pump(&mut a, |a| pick(a).1.len() == 2));
    key(&mut a, KeyCode::Char('h'), M::CONTROL | M::ALT);
    assert!(pump(&mut a, |a| status(a).contains("clangd 20")), "{}", status(&a));

    let script = json!({"textDocument/prepareCallHierarchy": []});
    let (_, _, mut b) = lsp_app("calls-none", CALLS_C, script);
    caret(&mut b, 1, 0);
    key(&mut b, KeyCode::Char('h'), M::CONTROL | M::ALT);
    assert!(pump(&mut b, |a| status(a).contains("keine Funktion")), "{}", status(&b));
}

#[test]
fn real_clangd_shows_callers() {
    if !clangd_available() {
        eprintln!("clangd fehlt – Test übersprungen");
        return;
    }
    let mut a = real_app("real-calls", CALLS_C);
    let mut ok = false;
    for _ in 0..6 {
        caret(&mut a, 0, 5);
        key(&mut a, KeyCode::Char('h'), M::CONTROL | M::ALT);
        if pump(&mut a, |a| pick(a).1.len() == 2) {
            ok = true;
            break;
        }
        a.overlay = Overlay::None;
    }
    assert!(ok, "{:?} {}", pick(&a), status(&a));
    assert_eq!(pick(&a).1[1], "  main  main.c:5 (2×)");
}

// ---- Expression type ----

fn type_of(name: &str, hover: Value) -> App {
    let (_, _, mut a) = lsp_app(name, CALLS_C, json!({"textDocument/hover": hover}));
    caret(&mut a, 4, 12);
    key(&mut a, KeyCode::Char('p'), M::CONTROL | M::SHIFT);
    a
}

fn doc_lines(a: &App) -> Option<(String, Vec<String>)> {
    match &a.overlay {
        Overlay::Doc(d) => Some((d.title.clone(), d.lines.clone())),
        _ => None,
    }
}

#[test]
fn expression_type_shows_the_type_line_or_the_signature() {
    let var =
        json!({"contents": {"kind": "plaintext", "value": "variable p\n\nType: int *\n\n// In main\nint *p = 0"}});
    let mut a = type_of("type-var", var);
    assert!(pump(&mut a, |a| doc_lines(a).is_some()), "{}", status(&a));
    assert_eq!(doc_lines(&a).unwrap(), ("Typ".to_string(), vec!["int *".to_string()]));

    let f = json!({"contents": {"kind": "plaintext",
        "value": "function sum\n\n→ int\n\nParameters:\n\n- int n\n\nint sum(int n)"}});
    let mut b = type_of("type-fn", f);
    assert!(pump(&mut b, |a| doc_lines(a).is_some()), "{}", status(&b));
    assert_eq!(doc_lines(&b).unwrap().1, ["int sum(int n)"]);

    let mut c = type_of("type-none", Value::Null);
    assert!(pump(&mut c, |a| status(a).contains("Kein Typ")), "{}", status(&c));
    assert!(doc_lines(&c).is_none());
}

// ---- Optimize imports ----

const INCLUDES_C: &str =
    "#include <stdio.h>\n#include <stdlib.h>\n#include <string.h>\nint main(void) { puts(\"x\"); }\n";

fn unused(line: u32, name: &str) -> Value {
    json!({"range": range(line, 0, 19), "severity": 2, "code": "unused-includes", "source": "clangd",
           "message": format!("Included header {name} is not used directly (fix available)")})
}

fn imports_app(name: &str, diags: Value, actions: Value) -> (PathBuf, App) {
    let (_, rec, mut a) = lsp_app(name, INCLUDES_C, json!({"diagnostics": diags, "textDocument/codeAction": actions}));
    let n = diags.as_array().unwrap().len();
    assert!(pump(&mut a, |a| a.docs[0].diags.len() == n));
    (rec, a)
}

#[test]
fn optimize_imports_removes_all_unused_includes_in_one_step() {
    let remove_all = json!({"title": "remove all unused includes", "kind": "quickfix", "edit": {"changes": {"$URI": [
        {"range": {"start": {"line": 1, "character": 0}, "end": {"line": 2, "character": 0}}, "newText": ""},
        {"range": {"start": {"line": 2, "character": 0}, "end": {"line": 3, "character": 0}}, "newText": ""}]}}});
    let one = json!({"title": "remove #include directive", "kind": "quickfix", "edit": {"changes": {"$URI": [
        {"range": {"start": {"line": 1, "character": 0}, "end": {"line": 2, "character": 0}}, "newText": ""}]}}});
    let (rec, mut a) =
        imports_app("imports", json!([unused(1, "stdlib.h"), unused(2, "string.h")]), json!([one, remove_all]));
    key(&mut a, KeyCode::Char('o'), M::CONTROL | M::ALT);
    assert!(pump(&mut a, |a| !text(a).contains("stdlib")), "{} {}", text(&a), status(&a));
    assert_eq!(text(&a), "#include <stdio.h>\nint main(void) { puts(\"x\"); }\n");
    assert!(recorded(&rec).contains("textDocument/codeAction"));
    key(&mut a, KeyCode::Char('z'), M::CONTROL);
    assert_eq!(text(&a), INCLUDES_C, "one undo step");
}

#[test]
fn optimize_imports_in_a_read_only_file_reports_the_refusal() {
    let remove_all = json!({"title": "remove all unused includes", "kind": "quickfix", "edit": {"changes": {"$URI": [
        {"range": {"start": {"line": 1, "character": 0}, "end": {"line": 2, "character": 0}}, "newText": ""}]}}});
    let (rec, mut a) = imports_app("imports-ro", json!([unused(1, "stdlib.h")]), json!([remove_all]));
    a.docs[0].doc.read_only = Some("gesperrt".into());
    key(&mut a, KeyCode::Char('o'), M::CONTROL | M::ALT);
    assert!(pump(&mut a, |_| recorded(&rec).contains("textDocument/codeAction")));
    pump(&mut a, |a| status(a).contains("entfernt") || status(a).contains("gesperrt"));
    assert_eq!(text(&a), INCLUDES_C);
    assert!(!status(&a).contains("entfernt"), "{}", status(&a));
}

#[test]
fn optimize_imports_without_unused_includes_says_so() {
    let other = json!({"range": range(3, 0, 3), "severity": 2, "code": "-Wunused", "message": "unused"});
    let (rec, mut a) = imports_app("imports-none", json!([other]), json!([]));
    key(&mut a, KeyCode::Char('o'), M::CONTROL | M::ALT);
    assert!(status(&a).contains("Keine unbenutzten Includes"), "{}", status(&a));
    assert!(!recorded(&rec).contains("textDocument/codeAction"));
}

#[test]
fn real_clangd_removes_unused_includes() {
    if !clangd_available() {
        eprintln!("clangd fehlt – Test übersprungen");
        return;
    }
    let mut a = real_app("real-imports", INCLUDES_C);
    let ready = |a: &App| a.docs[0].diags.iter().filter(|d| d.message.contains("not used directly")).count() == 2;
    assert!(pump_long(&mut a, ready), "{:?}", a.docs[0].diags.iter().map(|d| &d.message).collect::<Vec<_>>());
    key(&mut a, KeyCode::Char('o'), M::CONTROL | M::ALT);
    assert!(pump(&mut a, |a| !text(a).contains("stdlib")), "{} {}", text(&a), status(&a));
    assert_eq!(text(&a), "#include <stdio.h>\nint main(void) { puts(\"x\"); }\n");
}

// ---- Usage highlighting ----

const HL_C: &str = "int main(void) {\n    int total = 1;\n    total = total + 2;\n    return total;\n}\n";

fn hl_script() -> Value {
    json!({"textDocument/documentHighlight": [
        {"range": range(1, 8, 13), "kind": 1}, {"range": range(2, 4, 9), "kind": 3},
        {"range": range(2, 12, 17), "kind": 2}, {"range": range(3, 11, 16), "kind": 2}]})
}

/// Highlighted places (from, to, written) and whether they are pinned.
type Places = (Vec<(usize, usize, bool)>, bool);

fn usages(a: &App) -> Option<Places> {
    a.docs[0].usages.as_ref().map(|u| (u.ranges.clone(), u.pinned))
}

/// Background of the text cell at `line`, `col` (tab bar above, 3 columns of gutter).
fn bg_at(a: &mut App, line: u16, col: u16) -> ratatui::style::Color {
    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(60, 12)).unwrap();
    term.draw(|f| a.render(f)).unwrap();
    term.backend().buffer()[(3 + col, 1 + line)].bg
}

#[test]
fn usages_light_up_after_a_pause_and_go_when_the_caret_leaves() {
    let (_, _, mut a) = lsp_app("usages", HL_C, hl_script());
    caret(&mut a, 3, 12);
    assert!(pump(&mut a, |a| usages(a).is_some()));
    let at = |l: usize, c: usize| HL_C.lines().take(l).map(|x| x.len() + 1).sum::<usize>() + c;
    let (ranges, pinned) = usages(&a).unwrap();
    assert!(!pinned);
    assert_eq!(ranges[1], (at(2, 4), at(2, 9), true), "a write");
    assert_eq!(ranges[3], (at(3, 11), at(3, 16), false));
    let theme = myde_tui::theme::Theme::darcula();
    assert_eq!(bg_at(&mut a, 3, 11), theme.usage_read);
    assert_eq!(bg_at(&mut a, 2, 4), theme.usage_write);
    caret(&mut a, 0, 0);
    a.after_event();
    assert!(usages(&a).is_none(), "the caret left the name");
    caret(&mut a, 3, 12);
    assert!(pump(&mut a, |a| usages(a).is_some()));
    key(&mut a, KeyCode::Char('x'), M::NONE);
    assert!(usages(&a).is_none(), "typing ends them");
}

#[test]
fn ctrl_shift_f7_keeps_the_highlights_until_esc() {
    let (_, _, mut a) = lsp_app("usages-pin", HL_C, hl_script());
    caret(&mut a, 3, 12);
    key(&mut a, KeyCode::F(7), M::CONTROL | M::SHIFT);
    assert!(pump(&mut a, |a| usages(a).is_some_and(|u| u.1)));
    caret(&mut a, 0, 0);
    a.after_event();
    typ(&mut a, "x");
    let (ranges, _) = usages(&a).expect("pinned highlights stay");
    assert_eq!(ranges[0].0, HL_C.find("total").unwrap() + 1, "they move with the text");
    key(&mut a, KeyCode::Esc, M::NONE);
    assert!(usages(&a).is_none());
    caret(&mut a, 3, 12);
    key(&mut a, KeyCode::F(7), M::CONTROL | M::SHIFT);
    assert!(pump(&mut a, |a| usages(a).is_some_and(|u| u.1)));
    key(&mut a, KeyCode::F(7), M::CONTROL | M::SHIFT);
    assert!(usages(&a).is_none(), "pressed again: off");
}

#[test]
fn usage_highlighting_can_be_switched_off() {
    let (_, rec, mut a) = lsp_app_cfg("usages-off", HL_C, hl_script(), "[editor]\nhighlight_usages = false\n");
    caret(&mut a, 3, 12);
    for _ in 0..50 {
        a.poll_lsp();
        a.tick(std::time::Instant::now());
        a.after_event();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!recorded(&rec).contains("documentHighlight"));
    key(&mut a, KeyCode::F(7), M::CONTROL | M::SHIFT);
    assert!(pump(&mut a, |a| usages(a).is_some()), "Ctrl+Shift+F7 still works");
}

// ---- Safe delete ----

const TWICE_C: &str =
    "#include \"b.h\"\n\n// Doubles.\nint twice(int n) {\n    return 2 * n;\n}\n\nint main(void) {\n    return 0;\n}\n";

fn loc(file: &str, d: &Path, line: u32, a: u32, b: u32) -> Value {
    json!({"uri": path_to_uri(&d.join(file)), "range": range(line, a, b)})
}

/// App on a.c (`TWICE_C`) and b.h with answers for references (uses, then all) and declaration.
fn delete_app(name: &str, uses: Value, all: impl Fn(&Path) -> Value, decl: impl Fn(&Path) -> Value) -> (PathBuf, App) {
    let d = tmp(name);
    fs::write(d.join("b.h"), "int twice(int n);\n").unwrap();
    let script = json!({"textDocument/references": {"__seq": [uses, all(&d)]}, "textDocument/declaration": decl(&d)});
    fs::write(d.join("a.c"), TWICE_C).unwrap();
    fake_lsp(&d, &script);
    let mut a = App::new(Options {
        files: vec![d.join("a.c")],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    assert!(pump(&mut a, |a| a.lsp.is_ready()));
    caret(&mut a, 3, 5);
    (d, a)
}

fn doc_text(a: &App, d: &Path, file: &str) -> Option<String> {
    a.docs.iter().find(|x| x.doc.path == d.join(file)).map(|x| x.doc.rope().to_string())
}

#[test]
fn safe_delete_removes_definition_comment_and_prototype() {
    let (d, mut a) =
        delete_app("sdel", json!([]), |d| json!([loc("a.c", d, 3, 4, 9)]), |d| json!([loc("b.h", d, 0, 4, 9)]));
    key(&mut a, KeyCode::Delete, M::ALT);
    assert!(pump(&mut a, |a| !text(a).contains("twice")), "{} {}", text(&a), status(&a));
    assert_eq!(doc_text(&a, &d, "a.c").unwrap(), "#include \"b.h\"\n\nint main(void) {\n    return 0;\n}\n");
    assert_eq!(doc_text(&a, &d, "b.h").unwrap(), "");
    assert_eq!(a.docs[a.active].doc.path, d.join("a.c"), "the tab stays");
    assert!(status(&a).contains("twice"), "{}", status(&a));
}

#[test]
fn safe_delete_lists_usages_and_deletes_on_the_second_press() {
    let (d, mut a) = delete_app(
        "sdel-uses",
        Value::Null,
        |d| json!([loc("a.c", d, 3, 4, 9), loc("a.c", d, 8, 11, 16)]),
        |d| json!([loc("b.h", d, 0, 4, 9)]),
    );
    // The use: a call in main (the script's first answer is the list of uses).
    let with_call = TWICE_C.replace("return 0;", "return twice(1);");
    let uses = json!([loc("a.c", &d, 8, 11, 16)]);
    let all = json!([loc("a.c", &d, 3, 4, 9), loc("a.c", &d, 8, 11, 16)]);
    let script = json!({"textDocument/references": {"__seq": [uses, all]},
                        "textDocument/declaration": [loc("b.h", &d, 0, 4, 9)]});
    drop(a);
    fs::write(d.join("a.c"), &with_call).unwrap();
    fake_lsp(&d, &script);
    a = App::new(Options {
        files: vec![d.join("a.c")],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    assert!(pump(&mut a, |a| a.lsp.is_ready()));
    caret(&mut a, 3, 5);
    key(&mut a, KeyCode::Delete, M::ALT);
    assert!(pump(&mut a, |a| matches!(a.overlay, Overlay::Pick(_))), "{}", status(&a));
    assert!(status(&a).contains("noch 1× verwendet"), "{}", status(&a));
    assert_eq!(pick(&a).1.len(), 1);
    assert_eq!(text(&a), with_call, "nothing deleted yet");
    key(&mut a, KeyCode::Esc, M::NONE);
    key(&mut a, KeyCode::Delete, M::ALT);
    assert!(pump(&mut a, |a| !text(a).contains("int twice")), "{} {}", text(&a), status(&a));
    assert!(text(&a).contains("return twice(1);"), "the use stays: the user chose so");
}

#[test]
fn safe_delete_refuses_parameters() {
    let (_, mut a) = delete_app(
        "sdel-param",
        json!([]),
        |d| json!([loc("a.c", d, 3, 14, 15)]),
        |d| json!([loc("a.c", d, 3, 14, 15)]),
    );
    caret(&mut a, 3, 14);
    key(&mut a, KeyCode::Delete, M::ALT);
    assert!(pump(&mut a, |a| status(a).contains("Parameter")), "{}", status(&a));
    assert_eq!(text(&a), TWICE_C);
}

#[test]
fn safe_delete_finds_uses_in_closed_files_clangd_does_not_know() {
    let (d, mut a) =
        delete_app("sdel-closed", json!([]), |d| json!([loc("a.c", d, 3, 4, 9)]), |d| json!([loc("b.h", d, 0, 4, 9)]));
    fs::write(d.join("c.c"), "#include \"b.h\"\n// twice\nint x(void) { return twice(2); }\n").unwrap();
    key(&mut a, KeyCode::Delete, M::ALT);
    assert!(pump(&mut a, |a| matches!(a.overlay, Overlay::Pick(_))), "{}", status(&a));
    let rows = pick(&a).1;
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert!(rows[0].contains("c.c:3"), "{rows:?}");
    assert_eq!(text(&a), TWICE_C);
}

#[test]
fn safe_delete_reads_a_file_in_the_hex_view_from_disk() {
    // The hex view's tab holds a dump: the use in its file is found in the text on disk.
    let (d, mut a) =
        delete_app("sdel-hex", json!([]), |d| json!([loc("a.c", d, 3, 4, 9)]), |d| json!([loc("b.h", d, 0, 4, 9)]));
    fs::write(d.join("c.c"), "#include \"b.h\"\nint x(void) { return twice(2); }\n").unwrap();
    a.open(&d.join("c.c"));
    a.toggle_hex();
    assert!(a.docs[a.active].hex.is_some());
    a.activate(0);
    key(&mut a, KeyCode::Delete, M::ALT);
    assert!(pump(&mut a, |a| matches!(a.overlay, Overlay::Pick(_))), "{}", status(&a));
    let rows = pick(&a).1;
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert!(rows[0].contains("c.c:2") && rows[0].contains("return twice(2);"), "{rows:?}");
    assert_eq!(text(&a), TWICE_C);
}

#[test]
fn real_clangd_safe_deletes_an_unused_function_with_its_prototype() {
    if !clangd_available() {
        eprintln!("clangd fehlt – Test übersprungen");
        return;
    }
    let src = "static int unused(void);\n\nstatic int unused(void) {\n    return 1;\n}\n\nint main(void) {\n    return 0;\n}\n";
    let mut a = real_app("real-sdel", src);
    let mut ok = false;
    for _ in 0..6 {
        caret(&mut a, 2, 12);
        key(&mut a, KeyCode::Delete, M::ALT);
        if pump(&mut a, |a| !text(a).contains("unused")) {
            ok = true;
            break;
        }
    }
    assert!(ok, "{} {}", text(&a), status(&a));
    assert_eq!(text(&a), "int main(void) {\n    return 0;\n}\n");
}

// ---- Refactor menu ----

#[test]
fn refactor_menu_lists_what_fits_and_runs_the_choice() {
    let (_, rec, mut a) = lsp_app("menu", EXPR_C, json!({}));
    caret(&mut a, 1, 12);
    key(&mut a, KeyCode::Char('t'), M::CONTROL | M::ALT | M::SHIFT);
    let (title, rows, _) = pick(&a);
    assert_eq!(title, "Refactoring");
    assert!(rows[0].starts_with("Umbenennen") && rows[0].ends_with("Shift+F6"), "{rows:?}");
    assert!(rows.iter().any(|r| r.starts_with("Sicher löschen")), "{rows:?}");
    key(&mut a, KeyCode::Esc, M::NONE);
    select(&mut a, 1, 11, 16);
    key(&mut a, KeyCode::Char('t'), M::CONTROL | M::ALT | M::SHIFT);
    let rows = pick(&a).1;
    assert!(rows[0].starts_with("Variable extrahieren"), "with a selection its refactorings first: {rows:?}");
    let i = rows.iter().position(|r| r.starts_with("Typ anzeigen")).unwrap();
    for _ in 0..i {
        key(&mut a, KeyCode::Down, M::NONE);
    }
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(pump(&mut a, |_| recorded(&rec).contains("textDocument/hover")));
}

/// The menu shows the keys as the keymap has them, also the user's own `keymap.xml`.
#[test]
fn refactor_menu_shows_the_keys_of_the_own_keymap() {
    let (d, _, _) = lsp_app("menu-keys", EXPR_C, json!({}));
    fs::write(
        d.join("config/keymap.xml"),
        r#"<keymap name="k" parent="$default"><action id="ChangeSignature"><keyboard-shortcut first-keystroke="control alt F6"/></action><action id="SafeDelete"/></keymap>"#,
    )
    .unwrap();
    let mut a = App::new(Options {
        files: vec![d.join("a.c")],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    assert!(pump(&mut a, |a| a.lsp.is_ready()));
    key(&mut a, KeyCode::Char('t'), M::CONTROL | M::ALT | M::SHIFT);
    let rows = pick(&a).1;
    let row = |name: &str| rows.iter().find(|r| r.starts_with(name)).cloned().unwrap_or_default();
    assert!(row("Signatur ändern").ends_with("Ctrl+Alt+F6"), "{rows:?}");
    assert_eq!(row("Sicher löschen").trim_end(), "Sicher löschen", "no key left: {rows:?}");
    assert!(row("Umbenennen").ends_with("Shift+F6"), "{rows:?}");
}

// ---- Review findings ----

#[test]
fn restyle_leaves_untouched_lines_and_carets_alone() {
    if std::process::Command::new("clang-format").arg("--version").output().is_err() {
        eprintln!("clang-format fehlt – Test übersprungen");
        return;
    }
    let src = "int a;\nint b;\nint   keep  =  1;\nint c;\nint d;\n";
    let fix = json!({"title": "Fix", "kind": "quickfix", "edit": {"changes": {"$URI": [
        {"range": range(0, 0, 6), "newText": "int   a2;"},
        {"range": range(4, 0, 6), "newText": "int   d2;"}]}}});
    let (_, _, mut a) = lsp_app("restyle", src, json!({"textDocument/codeAction": [fix]}));
    caret(&mut a, 2, 6);
    key(&mut a, KeyCode::Enter, M::ALT);
    assert!(pump(&mut a, |a| matches!(a.overlay, Overlay::Pick(_))));
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(text(&a), "int a2;\nint b;\nint   keep  =  1;\nint c;\nint d2;\n");
    let d = &a.docs[0].doc;
    assert_eq!(d.sels().primary().head, d.rope().line_to_char(2) + 6, "the caret stays");
}

#[test]
fn safe_delete_refuses_when_the_name_is_not_where_clangd_says() {
    let (d, mut a) =
        delete_app("sdel-stale", json!([]), |d| json!([loc("a.c", d, 3, 4, 9)]), |d| json!([loc("b.h", d, 0, 4, 9)]));
    fs::write(d.join("b.h"), "void other(void);\nint twice(int n);\n").unwrap();
    key(&mut a, KeyCode::Delete, M::ALT);
    assert!(pump(&mut a, |a| status(a).contains("geändert")), "{}", status(&a));
    assert_eq!(text(&a), TWICE_C);
    assert_eq!(fs::read_to_string(d.join("b.h")).unwrap(), "void other(void);\nint twice(int n);\n");
}

#[test]
fn safe_delete_ignores_recursive_calls() {
    let rec_c = TWICE_C.replace("return 2 * n;", "return n ? twice(n - 1) : 0;");
    let (d, mut a) =
        delete_app("sdel-rec", json!([]), |d| json!([loc("a.c", d, 3, 4, 9)]), |d| json!([loc("b.h", d, 0, 4, 9)]));
    drop(a);
    fs::write(d.join("a.c"), &rec_c).unwrap();
    let script = json!({"textDocument/references": {"__seq": [[loc("a.c", &d, 4, 15, 20)], [loc("a.c", &d, 3, 4, 9), loc("a.c", &d, 4, 15, 20)]]},
                        "textDocument/declaration": [loc("b.h", &d, 0, 4, 9)]});
    fake_lsp(&d, &script);
    a = App::new(Options {
        files: vec![d.join("a.c")],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    assert!(pump(&mut a, |a| a.lsp.is_ready()));
    caret(&mut a, 3, 5);
    key(&mut a, KeyCode::Delete, M::ALT);
    assert!(pump(&mut a, |a| !text(a).contains("twice")), "{} {}", text(&a), status(&a));
}

#[test]
fn safe_delete_second_press_counts_only_without_moving_away() {
    let (d, mut a) =
        delete_app("sdel-arm", json!([]), |d| json!([loc("a.c", d, 3, 4, 9)]), |d| json!([loc("b.h", d, 0, 4, 9)]));
    fs::write(d.join("c.c"), "int x(void) { return twice(2); }\n").unwrap();
    key(&mut a, KeyCode::Delete, M::ALT);
    assert!(pump(&mut a, |a| matches!(a.overlay, Overlay::Pick(_))));
    key(&mut a, KeyCode::Esc, M::NONE);
    caret(&mut a, 0, 0);
    a.after_event();
    caret(&mut a, 3, 5);
    a.after_event();
    key(&mut a, KeyCode::Delete, M::ALT);
    assert!(pump(&mut a, |a| matches!(a.overlay, Overlay::Pick(_))), "asks again: {}", status(&a));
    assert_eq!(text(&a), TWICE_C);
}

#[test]
fn call_hierarchy_answers_land_under_the_entry_that_asked() {
    let (_, _, mut a) = lsp_app("calls-twice", CALLS_C, calls_script(json!([])));
    caret(&mut a, 0, 5);
    key(&mut a, KeyCode::Char('h'), M::CONTROL | M::ALT);
    assert!(pump(&mut a, |a| pick(a).1.len() == 2));
    key(&mut a, KeyCode::Down, M::NONE);
    key(&mut a, KeyCode::Right, M::NONE);
    key(&mut a, KeyCode::Right, M::NONE);
    settle(&mut a);
    assert_eq!(pick(&a).1.len(), 3, "{:?}", pick(&a));
    // Collapsing the root while a child is loading: the answer has no place any more.
    key(&mut a, KeyCode::Esc, M::NONE);
    key(&mut a, KeyCode::Char('h'), M::CONTROL | M::ALT);
    assert!(pump(&mut a, |a| pick(a).1.len() == 2));
    key(&mut a, KeyCode::Down, M::NONE);
    key(&mut a, KeyCode::Right, M::NONE);
    key(&mut a, KeyCode::Up, M::NONE);
    key(&mut a, KeyCode::Left, M::NONE);
    settle(&mut a);
    assert_eq!(pick(&a).1, ["sum  a.c:1"], "{:?}", pick(&a));
}

// ---- Inline variable ----

const INLINE_C: &str = "int f(int i) {\n    int d = i * 2;\n    return d + d;\n}\n";

fn hl(spots: &[(u32, u32, u32, u32)]) -> Value {
    Value::Array(spots.iter().map(|&(l, a, b, k)| json!({"range": range(l, a, b), "kind": k})).collect())
}

fn inline_app(name: &str, content: &str, spots: Value) -> App {
    inline_app_ast(name, content, spots, Value::Null)
}

/// Like `inline_app`; `ast` is clangd's syntax tree of the function body.
fn inline_app_ast(name: &str, content: &str, spots: Value, ast: Value) -> App {
    let (_, _, mut a) = lsp_app_cfg(
        name,
        content,
        json!({"textDocument/documentHighlight": spots, "textDocument/ast": ast}),
        "[editor]\nhighlight_usages = false\n",
    );
    caret(&mut a, 2, 11);
    a
}

// A syntax tree like clangd's `textDocument/ast`: `at` is a range, `None` for macro text.

fn node(role: &str, kind: &str, detail: &str, at: Option<Value>, arcana: &str, kids: Vec<Value>) -> Value {
    json!({"role": role, "kind": kind, "detail": detail, "range": at, "arcana": arcana, "children": kids})
}

fn ex(kind: &str, detail: &str, at: Option<Value>, kids: Vec<Value>) -> Value {
    node("expression", kind, detail, at, "", kids)
}

fn span(l: u32, a: u32, l2: u32, b: u32) -> Value {
    json!({"start": {"line": l, "character": a}, "end": {"line": l2, "character": b}})
}

/// Reading the `int` variable `name` (declaration `id`, `kind` `Var` or `ParmVar`).
fn read(name: &str, kind: &str, id: &str, (l, a): (u32, u32)) -> Value {
    let at = Some(range(l, a, a + name.len() as u32));
    let arcana = format!("DeclRefExpr 0x9 <col:1> 'int' lvalue {kind} {id} '{name}' 'int'");
    ex("ImplicitCast", "LValueToRValue", at.clone(), vec![node("expression", "DeclRef", name, at, &arcana, vec![])])
}

/// The statement `int name = init;` on line `l` (the type at column 4).
fn int_decl(name: &str, id: &str, l: u32, end: u32, init: Value) -> Value {
    let arcana = format!("VarDecl {id} <col:5> col:9 used {name} 'int' cinit");
    let ty = node("type", "Builtin", "int", Some(range(l, 4, 7)), "QualType 0x8 'int'", vec![]);
    let var = node("declaration", "Var", name, Some(range(l, 4, end - 1)), &arcana, vec![ty, init]);
    node("statement", "Decl", "", Some(range(l, 4, end)), "", vec![var])
}

/// `int d = i * 2;` on line 1, `i` a parameter.
fn twice_i() -> Value {
    let two = ex("IntegerLiteral", "2", Some(range(1, 16, 17)), vec![]);
    int_decl(
        "d",
        "0xd",
        1,
        18,
        ex("BinaryOperator", "*", Some(range(1, 12, 17)), vec![read("i", "ParmVar", "0x1", (1, 12)), two]),
    )
}

/// The function body of `INLINE_C`.
fn inline_c_ast() -> Value {
    let sum = ex(
        "BinaryOperator",
        "+",
        Some(range(2, 11, 16)),
        vec![read("d", "Var", "0xd", (2, 11)), read("d", "Var", "0xd", (2, 15))],
    );
    let ret = node("statement", "Return", "", Some(range(2, 4, 17)), "", vec![sum]);
    node("statement", "Compound", "", Some(span(0, 13, 3, 1)), "", vec![twice_i(), ret])
}

#[test]
fn inline_variable_puts_the_value_in_and_removes_the_declaration() {
    let mut a = inline_app_ast("inline", INLINE_C, hl(&[(1, 8, 9, 1), (2, 11, 12, 2), (2, 15, 16, 2)]), inline_c_ast());
    key(&mut a, KeyCode::Char('n'), M::CONTROL | M::ALT);
    assert!(pump(&mut a, |a| !text(a).contains("int d")), "{} {}", text(&a), status(&a));
    assert_eq!(text(&a), "int f(int i) {\n    return (i * 2) + (i * 2);\n}\n");
    key(&mut a, KeyCode::Char('z'), M::CONTROL);
    assert_eq!(text(&a), INLINE_C, "one undo step");
}

#[test]
fn inline_variable_with_repeated_server_places_does_not_crash() {
    let spots = hl(&[(1, 8, 9, 1), (2, 11, 12, 2), (2, 11, 12, 2), (2, 15, 16, 2)]);
    let mut a = inline_app_ast("inline-dup", INLINE_C, spots, inline_c_ast());
    key(&mut a, KeyCode::Char('n'), M::CONTROL | M::ALT);
    assert!(pump(&mut a, |a| !text(a).contains("int d")), "{} {}", text(&a), status(&a));
    assert_eq!(text(&a), "int f(int i) {\n    return (i * 2) + (i * 2);\n}\n");
}

#[test]
fn inline_variable_refusals() {
    let mut a = inline_app("inline-write", INLINE_C, hl(&[(1, 8, 9, 1), (2, 11, 12, 3), (2, 15, 16, 2)]));
    key(&mut a, KeyCode::Char('n'), M::CONTROL | M::ALT);
    assert!(pump(&mut a, |a| status(a).contains("geändert")), "{}", status(&a));

    let addr = "int f(int i) {\n    int d = i * 2;\n    return *(&d);\n}\n";
    let mut b = inline_app("inline-addr", addr, hl(&[(1, 8, 9, 1), (2, 14, 15, 2)]));
    caret(&mut b, 2, 14);
    key(&mut b, KeyCode::Char('n'), M::CONTROL | M::ALT);
    assert!(pump(&mut b, |a| status(a).contains("Adresse")), "{}", status(&b));

    let global = "int d = 2;\nint f(void) {\n    return d;\n}\n";
    let mut c = inline_app("inline-global", global, hl(&[(0, 4, 5, 1), (2, 11, 12, 2)]));
    key(&mut c, KeyCode::Char('n'), M::CONTROL | M::ALT);
    assert!(pump(&mut c, |a| status(a).contains("lokale")), "{}", status(&c));

    let none = "int f(void) {\n    int d;\n    return d;\n}\n";
    let mut e = inline_app("inline-none", none, hl(&[(1, 8, 9, 1), (2, 11, 12, 2)]));
    key(&mut e, KeyCode::Char('n'), M::CONTROL | M::ALT);
    assert!(pump(&mut e, |a| status(a).contains("Startwert")), "{}", status(&e));
    assert_eq!(text(&e), none);
}

#[test]
fn real_clangd_inlines_a_variable() {
    if !clangd_available() {
        eprintln!("clangd fehlt – Test übersprungen");
        return;
    }
    let mut a = real_app("real-inline", "int g(int x);\nint f(int i) {\n    int d = g(i);\n    return d;\n}\n");
    let mut ok = false;
    for _ in 0..6 {
        caret(&mut a, 3, 11);
        key(&mut a, KeyCode::Char('n'), M::CONTROL | M::ALT);
        if pump(&mut a, |a| !text(a).contains("int d")) {
            ok = true;
            break;
        }
    }
    assert!(ok, "{} {}", text(&a), status(&a));
    assert_eq!(text(&a), "int g(int x);\nint f(int i) {\n    return g(i);\n}\n");
}

#[test]
fn review_inline_refuses_macros_member_writes_arrays_and_later_changes() {
    // A use inside a macro: clangd reports the macro's name.
    let mac = "#define USE (d + 1)\nint f(int i) {\n    int d = i * 2;\n    return USE;\n}\n";
    let mut a = inline_app("inline-macro", mac, hl(&[(2, 8, 9, 1), (3, 11, 14, 1)]));
    caret(&mut a, 2, 8);
    key(&mut a, KeyCode::Char('n'), M::CONTROL | M::ALT);
    assert!(pump(&mut a, |a| status(a).contains("Makro")), "{}", status(&a));

    let member = "struct P { int x; };\nint f(struct P q) {\n    struct P p = q;\n    p.x = 1;\n    return p.x;\n}\n";
    let mut b = inline_app("inline-member", member, hl(&[(2, 13, 14, 1), (3, 4, 5, 1), (4, 11, 12, 2)]));
    caret(&mut b, 2, 13);
    key(&mut b, KeyCode::Char('n'), M::CONTROL | M::ALT);
    assert!(pump(&mut b, |a| status(a).contains("geändert")), "{}", status(&b));

    let arr = "int f(void) {\n    char s[] = \"abc\";\n    return s[0];\n}\n";
    let mut c = inline_app("inline-array", arr, hl(&[(1, 9, 10, 1), (2, 11, 12, 2)]));
    caret(&mut c, 1, 9);
    key(&mut c, KeyCode::Char('n'), M::CONTROL | M::ALT);
    assert!(pump(&mut c, |a| status(a).contains("Array")), "{}", status(&c));

    let swap = "void f(int a, int b) {\n    int t = a;\n    a = b;\n    b = t;\n}\n";
    let mut e = inline_app("inline-swap", swap, hl(&[(1, 8, 9, 1), (3, 8, 9, 2)]));
    caret(&mut e, 1, 8);
    key(&mut e, KeyCode::Char('n'), M::CONTROL | M::ALT);
    assert!(pump(&mut e, |a| status(a).contains("„a“")), "{}", status(&e));
    assert_eq!(text(&e), swap);
}

#[test]
fn review_inline_allows_a_logical_and() {
    let t = "int f(int i, int k) {\n    int d = i * 2;\n    return k && d;\n}\n";
    let and = ex(
        "BinaryOperator",
        "&&",
        Some(range(2, 11, 17)),
        vec![read("k", "ParmVar", "0x2", (2, 11)), read("d", "Var", "0xd", (2, 16))],
    );
    let ret = node("statement", "Return", "", Some(range(2, 4, 18)), "", vec![and]);
    let ast = node("statement", "Compound", "", Some(span(0, 20, 3, 1)), "", vec![twice_i(), ret]);
    let mut a = inline_app_ast("inline-and", t, hl(&[(1, 8, 9, 1), (2, 16, 17, 2)]), ast);
    caret(&mut a, 2, 16);
    key(&mut a, KeyCode::Char('n'), M::CONTROL | M::ALT);
    assert!(pump(&mut a, |a| !text(a).contains("int d")), "{}", status(&a));
    assert_eq!(text(&a), "int f(int i, int k) {\n    return k && (i * 2);\n}\n");
}

/// `return v * 2;` on line `l`, `v` declared as `0xv`.
fn v_times_2(l: u32) -> Value {
    let two = ex("IntegerLiteral", "2", Some(range(l, 15, 16)), vec![]);
    let times = ex("BinaryOperator", "*", Some(range(l, 11, 16)), vec![read("v", "Var", "0xv", (l, 11)), two]);
    node("statement", "Return", "", Some(range(l, 4, 17)), "", vec![times])
}

#[test]
fn audit_inline_a_macro_start_value_keeps_its_meaning() {
    // `M1 * 2` would be `1 + 2 * 2`; only the syntax tree shows the `+` behind the name.
    let t = "#define M1 1 + 2\nint f(void) {\n    int v = M1;\n    return v * 2;\n}\n";
    let lit = |d: &str| ex("IntegerLiteral", d, None, vec![]);
    let init = ex("BinaryOperator", "+", Some(range(2, 12, 14)), vec![lit("1"), lit("2")]);
    let ast = node(
        "statement",
        "Compound",
        "",
        Some(span(1, 12, 4, 1)),
        "",
        vec![int_decl("v", "0xv", 2, 15, init), v_times_2(3)],
    );
    let mut a = inline_app_ast("inline-macro-value", t, hl(&[(2, 8, 9, 1), (3, 11, 12, 2)]), ast);
    caret(&mut a, 2, 8);
    key(&mut a, KeyCode::Char('n'), M::CONTROL | M::ALT);
    assert!(pump(&mut a, |a| !text(a).contains("int v")), "{}", status(&a));
    assert_eq!(text(&a), "#define M1 1 + 2\nint f(void) {\n    return (M1) * 2;\n}\n");
}

#[test]
fn audit_inline_keeps_the_conversion_of_the_declaration() {
    // `int v = 2.5;` holds 2: the use gets the cast the declaration did silently.
    let t = "int f(void) {\n    int v = 2.5;\n    return v * 2;\n}\n";
    let lit = ex("FloatingLiteral", "2.5", Some(range(1, 12, 15)), vec![]);
    let init = ex("ImplicitCast", "FloatingToIntegral", Some(range(1, 12, 15)), vec![lit]);
    let ast = node(
        "statement",
        "Compound",
        "",
        Some(span(0, 12, 3, 1)),
        "",
        vec![int_decl("v", "0xv", 1, 16, init), v_times_2(2)],
    );
    let mut a = inline_app_ast("inline-convert", t, hl(&[(1, 8, 9, 1), (2, 11, 12, 2)]), ast);
    key(&mut a, KeyCode::Char('n'), M::CONTROL | M::ALT);
    assert!(pump(&mut a, |a| !text(a).contains("int v")), "{}", status(&a));
    assert_eq!(text(&a), "int f(void) {\n    return (int)2.5 * 2;\n}\n");
    assert!(status(&a).contains("Umwandlung (int)"), "{}", status(&a));
}

#[test]
fn audit_inline_refuses_side_effects_twice_and_without_a_tree() {
    let t = "int g(void);\nint f(void) {\n    int v = g();\n    return v + v;\n}\n";
    let callee = node(
        "expression",
        "DeclRef",
        "g",
        Some(range(2, 12, 13)),
        "DeclRefExpr 0x7 <col:13> 'int (void)' Function 0x3 'g' 'int (void)'",
        vec![],
    );
    let call = ex(
        "Call",
        "",
        Some(range(2, 12, 15)),
        vec![ex("ImplicitCast", "FunctionToPointerDecay", Some(range(2, 12, 13)), vec![callee])],
    );
    let sum = ex(
        "BinaryOperator",
        "+",
        Some(range(3, 11, 16)),
        vec![read("v", "Var", "0xv", (3, 11)), read("v", "Var", "0xv", (3, 15))],
    );
    let ret = node("statement", "Return", "", Some(range(3, 4, 17)), "", vec![sum]);
    let ast =
        node("statement", "Compound", "", Some(span(1, 12, 4, 1)), "", vec![int_decl("v", "0xv", 2, 16, call), ret]);
    let mut a = inline_app_ast("inline-effect", t, hl(&[(2, 8, 9, 1), (3, 11, 12, 2), (3, 15, 16, 2)]), ast);
    caret(&mut a, 2, 8);
    key(&mut a, KeyCode::Char('n'), M::CONTROL | M::ALT);
    assert!(pump(&mut a, |a| status(a).contains("Nebenwirkungen")), "{}", status(&a));
    assert_eq!(text(&a), t, "g() would run twice");

    // No syntax tree (an old or busy server): nothing happens.
    // (A real clangd always sends one.)
    let mut b = inline_app("inline-no-tree", INLINE_C, hl(&[(1, 8, 9, 1), (2, 11, 12, 2), (2, 15, 16, 2)]));
    key(&mut b, KeyCode::Char('n'), M::CONTROL | M::ALT);
    assert!(pump(&mut b, |a| status(a).contains("Syntaxbaum")), "{}", status(&b));
    assert_eq!(text(&b), INLINE_C);
}

/// Real clangd: Inline Variable on the name at `line`, `col` (retried while clangd starts);
/// the text and the message. `None` without clangd.
fn real_inline(name: &str, src: &str, line: usize, col: usize) -> Option<(String, String)> {
    if !clangd_available() {
        eprintln!("clangd fehlt – Test übersprungen");
        return None;
    }
    let mut a = real_app(name, src);
    for _ in 0..6 {
        caret(&mut a, line, col);
        key(&mut a, KeyCode::Char('n'), M::CONTROL | M::ALT);
        let done =
            |a: &App| text(a) != src || ["einbettbar", "eingebettet", "Hand"].iter().any(|w| status(a).contains(w));
        if pump(&mut a, done) {
            break;
        }
    }
    Some((text(&a), status(&a)))
}

/// `int f(…) {` + `body` + `}`: the variable is declared at the start of line 2.
fn in_f(head: &str, body: &str) -> String {
    format!("{head}\nint f(int a) {{\n{body}}}\n")
}

#[test]
fn real_clangd_audit_inline_respects_macros() {
    let t = in_f("#define M1 1 + 2", "    int v = M1;\n    return v * 2;\n");
    let Some((out, st)) = real_inline("real-inline-m1", &t, 2, 8) else { return };
    assert_eq!(out, in_f("#define M1 1 + 2", "    return (M1) * 2;\n"), "{st}");
    let t = in_f("#define SQ(x) x*x", "    int v = a + 1;\n    return SQ(v);\n");
    let Some((out, st)) = real_inline("real-inline-sq", &t, 2, 8) else { return };
    assert_eq!(out, in_f("#define SQ(x) x*x", "    return SQ((a + 1));\n"), "{st}");
    let show = "#include <stdio.h>\n#define SHOW(x) printf(#x \" = %d\\n\", x)";
    let t = in_f(show, "    int v = a + 1;\n    SHOW(v);\n    return 0;\n");
    let Some((out, st)) = real_inline("real-inline-show", &t, 3, 8) else { return };
    assert_eq!(out, t, "it would print „a + 1 = …“");
    assert!(st.contains("Makro"), "{st}");
}

#[test]
fn real_clangd_audit_inline_keeps_conversions() {
    for (decl, ret, want) in [
        ("unsigned u = -1;", "u > 0", "(unsigned)-1 > 0"),
        ("char c = 300;", "c", "(char)300"),
        ("float f = 1 / 3.0;", "f * 3 == 1", "(float)(1 / 3.0) * 3 == 1"),
        ("long l = 2000000000;", "l * 2 > 0", "2000000000L * 2 > 0"),
        ("char c = 'a';", "c + 1", "'a' + 1"),
        ("char c = 'a';", "_Generic(c, char: 1, default: 2)", "_Generic(((char)'a'), char: 1, default: 2)"),
    ] {
        let t = in_f("", &format!("    {decl}\n    return {ret};\n"));
        let col = decl.find(" = ").unwrap() + 3;
        let Some((out, st)) = real_inline("real-inline-conv", &t, 2, col) else { return };
        assert_eq!(out, in_f("", &format!("    return {want};\n")), "{decl} {st}");
    }
}

#[test]
fn real_clangd_audit_inline_refuses_what_may_change_in_between() {
    let head = "int counter, glob;\nint g(void) { return ++counter; }\nvoid h(void) { counter += 10; }";
    for (body, line) in [
        // Runs twice; runs after h(); reads a global a call may change.
        ("    int v = g();\n    return v + v;\n", 4),
        ("    int v = g();\n    h();\n    return v;\n", 4),
        ("    int v = glob;\n    h();\n    return v;\n", 4),
        // A loop around the use; an element changed before it; unused but with a side effect.
        (
            "    int x = a;\n    int v = x;\n    for (int k = 0; k < 3; k++) {\n        g();\n        x += v;\n    }\n    return x;\n",
            5,
        ),
        ("    int arr[2] = {a, 2};\n    int v = arr[0];\n    arr[0] = 9;\n    return v;\n", 5),
        ("    int v = g();\n    return counter;\n", 4),
    ] {
        let t = in_f(head, body);
        let Some((out, st)) = real_inline("real-inline-between", &t, line, 8) else { return };
        assert_eq!(out, t, "{body} {st}");
        assert!(st.contains("einbettbar") || st.contains("Hand"), "{body} {st}");
    }
    // A call as the first thing the next statement needs is fine.
    let t = in_f(head, "    int v = g();\n    return v - 1;\n");
    let Some((out, st)) = real_inline("real-inline-once", &t, 4, 8) else { return };
    assert_eq!(out, in_f(head, "    return g() - 1;\n"), "{st}");
}

// ---- Extract Function ----

fn select_lines(a: &mut App, first: usize, last: usize) {
    let d = &mut a.docs[a.active].doc;
    let (from, to) = (d.rope().line_to_char(first), d.rope().line_to_char(last + 1));
    d.set_sels(Selections::single(myde_core::Selection::new(from, to)));
}

/// Real clangd: selects lines and extracts until it worked (clangd may still be starting).
fn real_extract(name: &str, src: &str, first: usize, last: usize) -> App {
    let mut a = real_app(name, src);
    for _ in 0..6 {
        select_lines(&mut a, first, last);
        key(&mut a, KeyCode::Char('m'), M::CONTROL | M::ALT);
        if pump(&mut a, |a| text(a) != src || status(a).contains("nicht") || status(a).contains("vor die")) {
            break;
        }
    }
    a
}

const SUM_C: &str = "#include <stdio.h>\n\n// Sum.\nint sum(int n) {\n    int s = 0;\n    for (int i = 0; i < n; i++) {\n        s += i;\n    }\n    printf(\"%d\\n\", s);\n    return s;\n}\n";

#[test]
fn real_clangd_extracts_a_function_returning_the_changed_variable() {
    if !clangd_available() {
        eprintln!("clangd fehlt – Test übersprungen");
        return;
    }
    let mut a = real_extract("real-extract-fn", SUM_C, 5, 7);
    assert_eq!(
        text(&a),
        "#include <stdio.h>\n\nstatic int neue_funktion(int n, int s) {\n    for (int i = 0; i < n; i++) {\n        s += i;\n    }\n    return s;\n}\n\n// Sum.\nint sum(int n) {\n    int s = 0;\n    s = neue_funktion(n, s);\n    printf(\"%d\\n\", s);\n    return s;\n}\n",
        "{}",
        status(&a)
    );
    typ(&mut a, "summe");
    assert!(
        text(&a).contains("static int summe(int n, int s)") && text(&a).contains("s = summe(n, s);"),
        "{}",
        text(&a)
    );
}

#[test]
fn real_clangd_extracts_with_pointer_outputs() {
    if !clangd_available() {
        eprintln!("clangd fehlt – Test übersprungen");
        return;
    }
    let src =
        "void g(int a, int b);\nvoid f(void) {\n    int a = 0, b = 0;\n    a = 1;\n    b = a + b;\n    g(a, b);\n}\n";
    let a = real_extract("real-extract-ptr", src, 3, 4);
    assert_eq!(
        text(&a),
        "void g(int a, int b);\nstatic void neue_funktion(int *a, int *b) {\n    (*a) = 1;\n    (*b) = (*a) + (*b);\n}\n\nvoid f(void) {\n    int a = 0, b = 0;\n    neue_funktion(&a, &b);\n    g(a, b);\n}\n",
        "{}",
        status(&a)
    );
}

#[test]
fn real_clangd_refuses_a_declaration_used_afterwards() {
    if !clangd_available() {
        eprintln!("clangd fehlt – Test übersprungen");
        return;
    }
    let src = "int f(void) {\n    int k = 2;\n    return k;\n}\n";
    let a = real_extract("real-extract-inner", src, 1, 1);
    assert!(status(&a).contains("„k“"), "{}", status(&a));
    assert_eq!(text(&a), src);
}

#[test]
fn extract_refuses_return_without_asking_the_server() {
    let (_, rec, mut a) = lsp_app("extract-return", SUM_C, json!({}));
    select_lines(&mut a, 8, 9);
    key(&mut a, KeyCode::Char('m'), M::CONTROL | M::ALT);
    assert!(status(&a).contains("return"), "{}", status(&a));
    assert!(!recorded(&rec).contains("textDocument/definition"));
}

#[test]
fn real_clangd_refuses_types_of_the_function() {
    if !clangd_available() {
        eprintln!("clangd fehlt – Test übersprungen");
        return;
    }
    let src = "int f(void) {\n    struct Q { int v; } q;\n    q.v = 1;\n    q.v += 2;\n    return q.v;\n}\n";
    let a = real_extract("real-extract-local-struct", src, 2, 3);
    assert!(status(&a).contains("„q“"), "{}", status(&a));
    assert_eq!(text(&a), src);
}

#[test]
fn real_clangd_extract_keeps_loop_state_and_refuses_sizeof_of_arrays() {
    if !clangd_available() {
        eprintln!("clangd fehlt – Test übersprungen");
        return;
    }
    // `s` carries from one round to the next: it must come back.
    let src = "int g(int x);\nint f(int n) {\n    int s = 0;\n    for (int i = 0; i < n; i++) {\n        s += i;\n        g(s);\n    }\n    return 0;\n}\n";
    let a = real_extract("real-extract-loop", src, 4, 5);
    assert!(
        text(&a).contains("s = neue_funktion(i, s);") || text(&a).contains("s = neue_funktion(s, i);"),
        "{}",
        text(&a)
    );
    let arr = "int f(void) {\n    int a[4] = {1, 2, 3, 4};\n    int sum = 0;\n    for (unsigned i = 0; i < sizeof a / sizeof a[0]; i++)\n        sum += a[i];\n    return sum;\n}\n";
    let b = real_extract("real-extract-sizeof", arr, 3, 4);
    assert!(status(&b).contains("sizeof"), "{}", status(&b));
    let st = "#include <stddef.h>\nsize_t f(size_t n) {\n    size_t k = n;\n    k *= 2;\n    return k;\n}\n";
    let c = real_extract("real-extract-size-t", st, 3, 3);
    assert!(text(&c).contains("static size_t neue_funktion(size_t k)"), "{} {}", text(&c), status(&c));
}

// ---- Change Signature ----

const SIG_C: &str = "int sum(int a, int b);\nint sum(int a, int b) {\n    return a - b;\n}\nint main(void) {\n    return sum(5, 2);\n}\n";

fn sig_app(name: &str) -> App {
    let script = json!({
        "textDocument/definition": [{"uri": "$URI", "range": range(1, 4, 7)}],
        "textDocument/references": [{"uri": "$URI", "range": range(0, 4, 7)}, {"uri": "$URI", "range": range(1, 4, 7)}, {"uri": "$URI", "range": range(5, 11, 14)}],
        "textDocument/declaration": [{"uri": "$URI", "range": range(0, 4, 7)}],
    });
    let (_, _, mut a) = lsp_app_cfg(name, SIG_C, script, "[editor]\nhighlight_usages = false\n");
    caret(&mut a, 5, 12);
    key(&mut a, KeyCode::F(6), M::CONTROL);
    assert!(pump(&mut a, |a| !sig_rows(a).is_empty()), "{}", status(&a));
    a
}

fn sig_rows(a: &App) -> Vec<String> {
    match &a.overlay {
        Overlay::Signature(s) => s.rows.iter().map(|r| r.field.text.clone()).collect(),
        _ => Vec::new(),
    }
}

#[test]
fn change_signature_reorders_adds_and_updates_every_call() {
    let mut a = sig_app("sig");
    assert_eq!(sig_rows(&a), ["int a", "int b"]);
    key(&mut a, KeyCode::Down, M::ALT);
    assert_eq!(sig_rows(&a), ["int b", "int a"]);
    key(&mut a, KeyCode::Insert, M::ALT);
    assert_eq!(sig_rows(&a), ["int b", "int a", "int neu = 0"]);
    typ(&mut a, "int c = 7");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(matches!(a.overlay, Overlay::None), "{}", status(&a));
    assert_eq!(
        text(&a),
        "int sum(int b, int a, int c);\nint sum(int b, int a, int c) {\n    return a - b;\n}\nint main(void) {\n    return sum(2, 5, 7);\n}\n"
    );
}

#[test]
fn change_signature_renames_in_the_body_and_refuses_removing_a_used_parameter() {
    let mut a = sig_app("sig-rename");
    for _ in 0..5 {
        key(&mut a, KeyCode::Backspace, M::NONE);
    }
    typ(&mut a, "int x");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(text(&a), SIG_C.replace("int a", "int x").replace("return a", "return x"), "{}", status(&a));

    let mut b = sig_app("sig-remove");
    key(&mut b, KeyCode::Down, M::NONE);
    key(&mut b, KeyCode::Delete, M::ALT);
    assert_eq!(sig_rows(&b), ["int a"]);
    key(&mut b, KeyCode::Enter, M::NONE);
    assert!(status(&b).contains("„b“"), "{}", status(&b));
    assert!(matches!(b.overlay, Overlay::Signature(_)), "the dialog stays open");
    assert_eq!(text(&b), SIG_C);
}

#[test]
fn change_signature_in_a_closed_crlf_file_keeps_its_line_ends() {
    let script = json!({
        "textDocument/definition": [{"uri": "$URI", "range": range(1, 4, 7)}],
        "textDocument/references": [{"uri": "$URI", "range": range(0, 4, 7)}, {"uri": "$URI", "range": range(1, 4, 7)}, {"uri": "$URI", "range": range(5, 11, 14)}],
        "textDocument/declaration": [{"uri": "$URI", "range": range(0, 4, 7)}],
    });
    let (d, _, mut a) = lsp_app_cfg("sig-crlf", SIG_C, script, "[editor]\nhighlight_usages = false\n");
    // Not open: found by the project scan. The first argument spans two lines.
    fs::write(d.join("b.c"), "int g(void) {\r\n    return sum(1 +\r\n               2, 3);\r\n}\r\n").unwrap();
    caret(&mut a, 5, 12);
    key(&mut a, KeyCode::F(6), M::CONTROL);
    assert!(pump(&mut a, |a| !sig_rows(a).is_empty()), "{}", status(&a));
    key(&mut a, KeyCode::Down, M::ALT);
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(matches!(a.overlay, Overlay::None), "{}", status(&a));
    let b = a.docs.iter().find(|x| x.doc.path == d.join("b.c")).expect("b.c opened");
    assert_eq!(b.doc.rope().to_string(), "int g(void) {\n    return sum(3, 1 +\n               2);\n}\n");
}

#[test]
fn real_clangd_changes_a_signature_across_files() {
    if !clangd_available() {
        eprintln!("clangd fehlt – Test übersprungen");
        return;
    }
    let main = "#include \"sum.h\"\nint main(void) {\n    return sum(5, 2);\n}\n";
    let mut a = real_app("real-sig", main);
    let d = a.docs[0].doc.path.parent().unwrap().to_path_buf();
    fs::write(d.join("sum.h"), "int sum(int a, int b);\n").unwrap();
    fs::write(d.join("sum.c"), "#include \"sum.h\"\nint sum(int a, int b) {\n    return a - b;\n}\n").unwrap();
    let mut ok = false;
    for _ in 0..6 {
        caret(&mut a, 2, 12);
        key(&mut a, KeyCode::F(6), M::CONTROL);
        if pump(&mut a, |a| sig_rows(a).len() == 2) {
            ok = true;
            break;
        }
    }
    assert!(ok, "{}", status(&a));
    key(&mut a, KeyCode::Down, M::ALT);
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(matches!(a.overlay, Overlay::None), "{}", status(&a));
    let doc = |a: &App, f: &str| a.docs.iter().find(|x| x.doc.path == d.join(f)).map(|x| x.doc.rope().to_string());
    assert_eq!(doc(&a, "main.c").unwrap(), main.replace("sum(5, 2)", "sum(2, 5)"));
    assert_eq!(doc(&a, "sum.h").unwrap(), "int sum(int b, int a);\n");
    assert_eq!(doc(&a, "sum.c").unwrap(), "#include \"sum.h\"\nint sum(int b, int a) {\n    return a - b;\n}\n");
}

// ---- Parameter name hints ----

const HINT_C: &str = "int sum(int n);\nint x(void) {\n    return sum(10);\n}\n";

fn hint_script() -> Value {
    json!({"capabilities": {"positionEncoding": "utf-32", "inlayHintProvider": true}, "textDocument/inlayHint": [
        {"position": {"line": 2, "character": 15}, "label": "n:", "kind": 2, "paddingRight": true},
        {"position": {"line": 0, "character": 4}, "label": ": int", "kind": 1}]})
}

fn editor_rows(a: &mut App) -> Vec<String> {
    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(50, 8)).unwrap();
    term.draw(|f| a.render(f)).unwrap();
    myde_tui::buffer_lines(term.backend().buffer()).into_iter().map(|l| l.trim_end().to_string()).collect()
}

#[test]
fn parameter_hints_show_move_with_edits_and_switch_off() {
    let (_, _, mut a) = lsp_app_cfg("hints", HINT_C, hint_script(), "[editor]\nhighlight_usages = false\n");
    assert!(pump(&mut a, |a| !a.docs[0].inlays.is_empty()));
    let rows = editor_rows(&mut a);
    assert!(rows.iter().any(|r| r.ends_with("return sum(n: 10);")), "{rows:?}");
    assert!(!rows.iter().any(|r| r.contains(": int")), "only parameter hints");
    // An edit before the call moves the hint along.
    caret(&mut a, 0, 0);
    typ(&mut a, "x");
    assert!(editor_rows(&mut a).iter().any(|r| r.ends_with("return sum(n: 10);")));
    // Typing right at the argument drops the hint there.
    caret(&mut a, 2, 15);
    typ(&mut a, "1");
    assert!(editor_rows(&mut a).iter().any(|r| r.ends_with("return sum(110);")), "{:?}", editor_rows(&mut a));
    assert!(myde::actions::dispatch(&mut a, "ToggleInlayHints"));
    assert!(!editor_rows(&mut a).iter().any(|r| r.contains("n:")));
}

#[test]
fn parameter_hints_can_be_off_by_setting() {
    let (_, rec, mut a) =
        lsp_app_cfg("hints-off", HINT_C, hint_script(), "[editor]\nhighlight_usages = false\ninlay_hints = false\n");
    settle(&mut a);
    for _ in 0..40 {
        a.tick(std::time::Instant::now());
        a.poll_lsp();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!recorded(&rec).contains("inlayHint"));
}

#[test]
fn real_clangd_shows_parameter_names() {
    if !clangd_available() {
        eprintln!("clangd fehlt – Test übersprungen");
        return;
    }
    let mut a = real_app("real-hints", HINT_C);
    assert!(pump_long(&mut a, |a| !a.docs[0].inlays.is_empty()), "{}", status(&a));
    assert!(editor_rows(&mut a).iter().any(|r| r.ends_with("return sum(n: 10);")), "{:?}", editor_rows(&mut a));
}

#[test]
fn real_clangd_signature_reaches_calls_in_closed_headers() {
    if !clangd_available() {
        eprintln!("clangd fehlt – Test übersprungen");
        return;
    }
    let main = "#include \"sum.h\"\nint main(void) {\n    return sum(5, 2) + twice(1);\n}\n";
    let mut a = real_app("real-sig-header", main);
    let d = a.docs[0].doc.path.parent().unwrap().to_path_buf();
    fs::write(d.join("sum.h"), "int sum(int a, int b);\nstatic inline int twice(int x) { return sum(x, x + 1); }\n")
        .unwrap();
    fs::write(d.join("sum.c"), "#include \"sum.h\"\nint sum(int a, int b) {\n    return a - b;\n}\n").unwrap();
    let mut ok = false;
    for _ in 0..6 {
        caret(&mut a, 2, 12);
        key(&mut a, KeyCode::F(6), M::CONTROL);
        if pump(&mut a, |a| sig_rows(a).len() == 2) {
            ok = true;
            break;
        }
    }
    assert!(ok, "{}", status(&a));
    key(&mut a, KeyCode::Down, M::ALT);
    key(&mut a, KeyCode::Enter, M::NONE);
    let doc = |a: &App, f: &str| a.docs.iter().find(|x| x.doc.path == d.join(f)).map(|x| x.doc.rope().to_string());
    assert!(doc(&a, "sum.h").unwrap().contains("return sum(x + 1, x);"), "{:?} {}", doc(&a, "sum.h"), status(&a));
}

#[test]
fn real_clangd_signature_handles_recursion_and_nested_calls() {
    if !clangd_available() {
        eprintln!("clangd fehlt – Test übersprungen");
        return;
    }
    let src = "int sum(int a, int b) {\n    if (a <= 0) return b;\n    return sum(a - 1, b + 2);\n}\nint main(void) {\n    return sum(sum(1, 2), 3);\n}\n";
    let mut a = real_app("real-sig-nested", src);
    let mut ok = false;
    for _ in 0..6 {
        caret(&mut a, 5, 12);
        key(&mut a, KeyCode::F(6), M::CONTROL);
        if pump(&mut a, |a| sig_rows(a).len() == 2) {
            ok = true;
            break;
        }
    }
    assert!(ok, "{}", status(&a));
    for _ in 0..5 {
        key(&mut a, KeyCode::Backspace, M::NONE);
    }
    typ(&mut a, "int x");
    key(&mut a, KeyCode::Down, M::ALT);
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(
        text(&a),
        "int sum(int b, int x) {\n    if (x <= 0) return b;\n    return sum(b + 2, x - 1);\n}\nint main(void) {\n    return sum(3, sum(2, 1));\n}\n",
        "{}",
        status(&a)
    );
}

const HINT2_C: &str =
    "int sum(int n, int m);\nint x(void) {\n    int something_long = 1;\n    return sum(10, 20);\n}\n";

fn hint2_app(name: &str, cfg: &str) -> (PathBuf, App) {
    let script = json!({"capabilities": {"positionEncoding": "utf-32", "inlayHintProvider": true},
        "textDocument/inlayHint": [
            {"position": {"line": 3, "character": 15}, "label": "n:", "kind": 2, "paddingRight": true},
            {"position": {"line": 3, "character": 19}, "label": "m:", "kind": 2, "paddingRight": true}]});
    let (_, rec, mut a) = lsp_app_cfg(name, HINT2_C, script, &format!("[editor]\nhighlight_usages = false\n{cfg}"));
    assert!(pump(&mut a, |a| a.docs[0].inlays.len() == 2));
    editor_rows(&mut a);
    (rec, a)
}

#[test]
fn review_deleting_text_drops_its_hints() {
    let (_, mut a) = hint2_app("hints-del", "");
    select(&mut a, 3, 15, 19);
    key(&mut a, KeyCode::Backspace, M::NONE);
    let rows = editor_rows(&mut a);
    assert!(rows.iter().any(|r| r.ends_with("return sum(m: 20);")), "{rows:?}");
}

#[test]
fn review_up_keeps_the_screen_column_with_hints_also_before_a_render() {
    let (_, mut a) = hint2_app("hints-up", "");
    caret(&mut a, 3, 21);
    key(&mut a, KeyCode::Up, M::NONE);
    let d = &a.docs[0].doc;
    assert_eq!(d.sels().primary().head, d.rope().line_to_char(2) + 27, "21 + 6 hint columns");
    // An edit before the hints, then Up without drawing in between.
    caret(&mut a, 3, 4);
    typ(&mut a, "  ");
    caret(&mut a, 3, 23);
    key(&mut a, KeyCode::Up, M::NONE);
    let d = &a.docs[0].doc;
    assert_eq!(d.sels().primary().head, d.rope().line_to_char(2) + 27, "the hints moved with the edit");
}

#[test]
fn review_a_failing_server_is_not_asked_again_and_again() {
    let script = json!({"capabilities": {"positionEncoding": "utf-32", "inlayHintProvider": true},
                        "textDocument/inlayHint": {"__error": "boom"}});
    let (_, rec, mut a) = lsp_app_cfg("hints-err", HINT_C, script, "[editor]\nhighlight_usages = false\n");
    for _ in 0..60 {
        a.poll_lsp();
        a.tick(std::time::Instant::now());
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(recorded(&rec).matches("textDocument/inlayHint").count(), 1);
    let (_, rec2, mut b) = lsp_app_cfg("hints-nocap", HINT_C, json!({}), "[editor]\nhighlight_usages = false\n");
    settle(&mut b);
    b.tick(std::time::Instant::now());
    settle(&mut b);
    assert!(!recorded(&rec2).contains("inlayHint"), "the server does not offer hints");
}

#[test]
fn review_fold_placeholder_after_hints_opens_on_click() {
    let src =
        "int sum(int n, int m);\nint x(void) {\n    if (sum(1, 2)) {\n        return 1;\n    }\n    return 0;\n}\n";
    let script = json!({"capabilities": {"positionEncoding": "utf-32", "inlayHintProvider": true},
        "textDocument/inlayHint": [
            {"position": {"line": 2, "character": 12}, "label": "n:", "kind": 2, "paddingRight": true},
            {"position": {"line": 2, "character": 15}, "label": "m:", "kind": 2, "paddingRight": true}]});
    let (_, _, mut a) = lsp_app_cfg("hints-fold", src, script, "[editor]\nhighlight_usages = false\n");
    assert!(pump(&mut a, |a| a.docs[0].inlays.len() == 2));
    caret(&mut a, 3, 8);
    key(&mut a, KeyCode::Char('-'), M::CONTROL);
    let rows = editor_rows(&mut a);
    let row = rows.iter().position(|r| r.contains("if (sum(n: 1, m: 2)) { …}")).expect("folded with hints");
    // Gutter 3 columns, header 20 text + 6 hint columns, placeholder one column after.
    for kind in [
        ratatui::crossterm::event::MouseEventKind::Down(ratatui::crossterm::event::MouseButton::Left),
        ratatui::crossterm::event::MouseEventKind::Up(ratatui::crossterm::event::MouseButton::Left),
    ] {
        a.handle_event(Event::Mouse(ratatui::crossterm::event::MouseEvent {
            kind,
            column: 3 + 27,
            row: row as u16,
            modifiers: M::NONE,
        }));
        a.after_event();
    }
    assert!(
        editor_rows(&mut a).iter().any(|r| r.trim_start().starts_with("4") && r.contains("return 1;")),
        "{:?}",
        editor_rows(&mut a)
    );
}
