//! QA: the language-server client against broken, crashing and odd servers.
#![cfg(feature = "lsp")]

use myde::app::{App, Options};
use myde::overlay::Overlay;
use myde_core::Selections;
use myde_lsp::protocol::path_to_uri;
use myde_lsp::rpc::encode;
use myde_lsp::serde_json::{self, Value, json};
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers as M};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-qa-lsp-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(d.join("config")).unwrap();
    d
}

fn app(d: &Path) -> App {
    App::new(Options {
        files: vec![d.join("a.c")],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    })
}

/// `examples/fake_lsp` with `script` (`$URI` = the URI of `a.c`); returns the record file.
fn fake_lsp(d: &Path, script: &Value) -> PathBuf {
    let bin = Path::new(env!("CARGO_BIN_EXE_myde")).with_file_name("examples/fake_lsp");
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

fn lsp_app(name: &str, content: &str, script: Value) -> (PathBuf, PathBuf, App) {
    let d = tmp(name);
    fs::write(d.join("a.c"), content).unwrap();
    let rec = fake_lsp(&d, &script);
    let mut a = app(&d);
    assert!(pump(&mut a, |a| a.lsp.is_ready()));
    let end = a.docs[0].doc.rope().len_chars();
    a.docs[0].doc.set_sels(Selections::caret(end));
    (d, rec, a)
}

/// A "server" that writes the messages `messages(uri of a.c)` (and `raw` bytes after them), then
/// reads its input without ever answering (its output stays open: no `exec` with a redirect).
fn canned_app(name: &str, content: &str, messages: impl Fn(&str) -> Vec<Value>, raw: &[u8]) -> App {
    let d = tmp(name);
    fs::write(d.join("a.c"), content).unwrap();
    let mut out = Vec::new();
    for m in messages(&path_to_uri(&d.join("a.c"))) {
        out.extend(encode(&m));
    }
    out.extend_from_slice(raw);
    fs::write(d.join("frames"), out).unwrap();
    let cmd = format!(
        "[lsp]\ncommand = [\"sh\", \"-c\", \"cat \\\"$0\\\"; cat >/dev/null\", {:?}]\n",
        d.join("frames").display().to_string()
    );
    fs::write(d.join("config/config.toml"), cmd).unwrap();
    app(&d)
}

fn recorded(record: &Path) -> String {
    fs::read_to_string(record).unwrap_or_default()
}

fn pump(a: &mut App, cond: impl Fn(&App) -> bool) -> bool {
    for _ in 0..500 {
        a.poll_lsp();
        a.tick(Instant::now());
        a.after_event();
        if cond(a) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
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

fn range(l: u32, a: u32, b: u32) -> Value {
    json!({"start": {"line": l, "character": a}, "end": {"line": l, "character": b}})
}

// ---- Requests whose answer never comes ----

#[test]
fn a_failed_completion_request_closes_the_popup_and_typing_asks_again() {
    let (_, rec, mut a) = lsp_app("compl-err", "", json!({"textDocument/completion": {"__error": "boom"}}));
    typ(&mut a, "zq");
    assert!(pump(&mut a, |a| a.completion.is_none()), "no dead popup waiting for an answer that came");
    typ(&mut a, "x");
    assert!(pump(&mut a, |_| recorded(&rec).matches("textDocument/completion").count() == 2), "{}", recorded(&rec));
}

#[test]
fn completion_waiting_for_a_crashed_server_is_given_up() {
    let script = json!({"exit_on": "textDocument/completion"});
    let (_, _, mut a) = lsp_app("compl-crash", "", script);
    typ(&mut a, "zq");
    assert!(a.completion.as_ref().is_some_and(|c| c.waiting.is_some()));
    assert!(pump(&mut a, |a| a.completion.is_none()), "the server is gone: nothing will answer");
}

#[test]
fn a_failed_signature_request_leaves_no_invisible_parameter_info() {
    let (_, _, mut a) = lsp_app("sig-err", "", json!({"textDocument/signatureHelp": {"__error": "boom"}}));
    typ(&mut a, "f(");
    assert!(pump(&mut a, |a| a.signature.is_none()));
}

fn calls_script() -> Value {
    let item =
        json!({"name": "sum", "kind": 12, "uri": "$URI", "range": range(0, 0, 1), "selectionRange": range(0, 4, 7)});
    json!({"textDocument/prepareCallHierarchy": [item], "exit_on": "callHierarchy/incomingCalls"})
}

#[test]
fn a_call_tree_entry_whose_answer_was_lost_can_be_expanded_again() {
    let (_, rec, mut a) = lsp_app("calls-lost", "int sum(int n) {\n    return n;\n}\n", calls_script());
    a.docs[0].doc.set_sels(Selections::caret(5));
    key(&mut a, KeyCode::Char('h'), M::CONTROL | M::ALT);
    assert!(pump(&mut a, |a| matches!(a.overlay, Overlay::Pick(_))));
    // The server died on the question; it comes back after the restart pause.
    assert!(pump(&mut a, |_| recorded(&rec).contains("callHierarchy/incomingCalls")));
    assert!(pump(&mut a, |a| !a.lsp.is_ready()));
    a.tick(Instant::now() + Duration::from_secs(3));
    assert!(pump(&mut a, |a| a.lsp.is_ready()));
    key(&mut a, KeyCode::Right, M::NONE);
    assert!(pump(&mut a, |_| recorded(&rec).matches("callHierarchy/incomingCalls").count() == 2), "{}", recorded(&rec));
}

// ---- Odd messages ----

fn init_reply(capabilities: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": 1, "result": {"capabilities": capabilities}})
}

fn diags(uri: &str, list: Value) -> Value {
    json!({"jsonrpc": "2.0", "method": "textDocument/publishDiagnostics", "params": {"uri": uri, "diagnostics": list}})
}

#[test]
fn junk_messages_and_unknown_answers_are_ignored() {
    let msgs = |uri: &str| {
        vec![
            init_reply(json!({"positionEncoding": "utf-32"})),
            json!({"jsonrpc": "2.0", "id": 999, "result": [1, 2]}),
            json!({"jsonrpc": "2.0", "id": "text-id", "result": null}),
            json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": "parse error"}}),
            json!([]),
            json!(5),
            json!({"jsonrpc": "2.0", "method": "window/logMessage"}),
            json!({"jsonrpc": "2.0", "method": "textDocument/publishDiagnostics", "params": {"uri": 7}}),
            json!({"jsonrpc": "2.0", "method": "textDocument/publishDiagnostics", "params": {"uri": "file://host/a.c", "diagnostics": []}}),
            json!({"jsonrpc": "2.0", "id": 3, "method": "workspace/configuration", "params": {"items": "no list"}}),
            json!({"jsonrpc": "2.0", "id": 4, "method": "workspace/applyEdit", "params": {"edit": {"changes": {uri: [{"range": range(0, 0, 3), "newText": "unasked"}]}}}}),
            diags(uri, json!([{"range": range(0, 0, 3), "message": "kept", "severity": 2}])),
        ]
    };
    let mut a = canned_app("junk", "int x;\n", msgs, b"");
    assert!(pump(&mut a, |a| !a.docs[0].diags.is_empty()));
    assert!(a.lsp.is_ready(), "{:?} {:?}", a.lsp.label_for(&a.docs[0]), a.status());
    assert_eq!(a.docs[0].diags[0].message, "kept");
    assert_eq!(a.docs[0].doc.rope().to_string(), "int x;\n", "an edit nobody asked for is refused");
}

/// Diagnostics `list` for `a.c` from a canned server with `capabilities`.
fn diag_app(name: &str, content: &str, capabilities: Value, list: Value) -> App {
    canned_app(name, content, |uri| vec![init_reply(capabilities.clone()), diags(uri, list.clone())], b"")
}

#[test]
fn diagnostics_with_wild_ranges_are_clamped_or_dropped() {
    let big = u64::from(u32::MAX) + 7;
    let list = json!([
        {"range": range(0, 2, 999), "message": "end past the line"},
        {"range": {"start": {"line": 99, "character": 0}, "end": {"line": 120, "character": 4}}, "message": "past the end"},
        {"range": range(0, 5, 1), "message": "backwards"},
        {"range": {"start": {"line": -1, "character": 0}, "end": {"line": 0, "character": 1}}, "message": "negative"},
        {"range": {"start": {"line": 0, "character": big}, "end": {"line": big, "character": 0}}, "message": "huge"},
        {"range": range(0, 0, 1), "message": "odd severity", "severity": 300},
        {"range": range(0, 0, 1)},
    ]);
    let mut a = diag_app("diag-wild", "int x;\nint y;\n", json!({"positionEncoding": "utf-32"}), list);
    assert!(pump(&mut a, |a| !a.docs[0].diags.is_empty()));
    let len = a.docs[0].doc.rope().len_chars();
    let mut got: Vec<(usize, usize, &str, u8)> =
        a.docs[0].diags.iter().map(|d| (d.from, d.to, d.message.as_str(), d.severity)).collect();
    got.sort();
    assert_eq!(
        got,
        vec![
            (0, 1, "odd severity", 1),
            (2, 6, "end past the line", 1),
            (6, len, "huge", 1),
            (len, len, "past the end", 1),
        ]
    );
}

#[test]
fn a_utf16_server_counts_emoji_twice_and_umlauts_once() {
    // No positionEncoding: the LSP default UTF-16. "😀ä x": x is char 3, UTF-16 unit 4.
    let mut a = diag_app("diag-utf16", "😀ä x\n", json!({}), json!([{"range": range(0, 4, 5), "message": "x"}]));
    assert!(pump(&mut a, |a| !a.docs[0].diags.is_empty()));
    assert_eq!((a.docs[0].diags[0].from, a.docs[0].diags[0].to), (3, 4));
}

#[test]
fn a_server_sending_garbage_is_restarted_not_fatal() {
    let mut a = canned_app("garbage", "int x;\n", |_| Vec::new(), b"Content-Length: nope\r\n\r\n{}");
    // The stream is out of step: the connection ends and the server counts as crashed.
    assert!(pump(&mut a, |a| a.lsp.label_for(&a.docs[0]).is_some_and(|l| l.contains("neu"))));
    // Half a message, then silence: the reader waits for the rest, the stall watchdog restarts.
    let mut b = canned_app("truncated", "int x;\n", |_| Vec::new(), b"Content-Length: 100\r\n\r\n{\"id\": 1");
    pump(&mut b, |b| b.lsp.label_for(&b.docs[0]).is_some());
    std::thread::sleep(Duration::from_millis(100));
    b.poll_lsp();
    assert_eq!(b.lsp.label_for(&b.docs[0]).as_deref(), Some("sh startet…"));
    b.tick(Instant::now() + Duration::from_secs(21));
    assert_eq!(b.lsp.label_for(&b.docs[0]).as_deref(), Some("sh startet neu…"));
}
