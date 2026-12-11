//! QA round 7 (mutation testing): client numbering, process ends, framing limits, and parsers
//! that must never loop on odd input.

use myde_lsp::dap::{DapClient, DapMsg};
use myde_lsp::protocol::{parse_completion, parse_hover, pos_json, uri_to_path};
use myde_lsp::rpc::{encode, read_message};
use myde_lsp::serde_json::{Value, json};
use myde_lsp::{LspClient, LspEvent};
use std::io::Cursor;
use std::path::Path;
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

fn next<T>(rx: &Receiver<T>) -> T {
    rx.recv_timeout(Duration::from_secs(5)).expect("no message within 5 s")
}

/// Runs `f` on its own thread; an endless loop fails the test instead of hanging it.
fn within_2s<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(f());
    });
    rx.recv_timeout(Duration::from_secs(2)).expect("hung or panicked")
}

/// `cat` sends everything back: what the client wrote arrives as the server's message.
#[test]
fn requests_notifications_and_replies_go_out_numbered() {
    let (tx, rx) = mpsc::channel();
    let mut c = LspClient::spawn(&["cat".into()], Path::new("/"), move |e| {
        let _ = tx.send(e);
    })
    .unwrap();
    assert_eq!(c.request("a", json!({"n": 1})), 1);
    assert_eq!(c.reserve_id(), 2);
    c.send_request(2, "b", json!(null));
    assert_eq!(c.request("c", json!([])), 3, "a reserved id is not given again");
    c.notify("d", json!({"x": true}));
    c.respond(json!(7), json!({"ok": 1}));
    assert_eq!(next(&rx), LspEvent::Request { id: json!(1), method: "a".into(), params: json!({"n": 1}) });
    assert_eq!(next(&rx), LspEvent::Request { id: json!(2), method: "b".into(), params: Value::Null });
    assert_eq!(next(&rx), LspEvent::Request { id: json!(3), method: "c".into(), params: json!([]) });
    assert_eq!(next(&rx), LspEvent::Notification { method: "d".into(), params: json!({"x": true}) });
    assert_eq!(next(&rx), LspEvent::Response { id: 7, result: Ok(json!({"ok": 1})) });
}

#[test]
fn a_server_that_ended_is_not_alive() {
    let (tx, rx) = mpsc::channel();
    let c = LspClient::spawn(&["true".into()], Path::new("/"), move |e| {
        let _ = tx.send(e);
    })
    .unwrap();
    assert_eq!(next(&rx), LspEvent::Exited);
    assert!(!c.is_alive());
}

/// A server that ignores its closed input still ends when the client goes.
#[test]
fn dropping_the_clients_kills_servers_that_do_not_read() {
    let argv: Vec<String> = ["sh", "-c", "exec sleep 30"].map(String::from).to_vec();
    let (tx, rx) = mpsc::channel();
    let c = LspClient::spawn(&argv, Path::new("/"), move |e| {
        let _ = tx.send(e);
    })
    .unwrap();
    drop(c);
    assert_eq!(next(&rx), LspEvent::Exited);

    let (tx, rx) = mpsc::channel();
    let d = DapClient::spawn(&argv, Path::new("/"), &[], move |m| {
        let _ = tx.send(m);
    })
    .unwrap();
    let pid = d.id();
    // The pid stays the same through exec; `spawn` may return before the exec is done.
    let end = std::time::Instant::now() + Duration::from_secs(5);
    loop {
        let cmdline = std::fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
        if String::from_utf8_lossy(&cmdline).contains("sleep") {
            break;
        }
        assert!(std::time::Instant::now() < end, "id {pid} is not the adapter's: {cmdline:?}");
        std::thread::sleep(Duration::from_millis(5));
    }
    drop(d);
    assert_eq!(next(&rx), DapMsg::Closed);
}

#[test]
fn dap_replies_carry_the_request_seq_and_use_a_seq_of_their_own() {
    let (tx, rx) = mpsc::channel();
    let mut c = DapClient::spawn(&["cat".to_string()], Path::new("/"), &[], move |m| {
        let _ = tx.send(m);
    })
    .unwrap();
    assert_eq!(c.request("initialize", json!({})), 1);
    c.respond(5, "runInTerminal", true, "gut");
    assert_eq!(c.request("threads", json!({})), 3, "the reply took seq 2");
    assert!(matches!(next(&rx), DapMsg::Request { seq: 1, .. }));
    assert_eq!(
        next(&rx),
        DapMsg::Response {
            request_seq: 5,
            command: "runInTerminal".into(),
            success: true,
            message: "gut".into(),
            body: Value::Null
        }
    );
    assert!(matches!(next(&rx), DapMsg::Request { seq: 3, .. }));
}

/// A long stderr line without a break is one line of the tail, cut, not several.
#[test]
fn a_long_stderr_line_counts_once() {
    let (tx, rx) = mpsc::channel();
    let script = "head -c 5000 /dev/zero | tr '\\0' x >&2; echo >&2; echo ende >&2";
    let c = LspClient::spawn(&["sh".into(), "-c".into(), script.into()], Path::new("/"), move |e| {
        let _ = tx.send(e);
    })
    .unwrap();
    assert_eq!(next(&rx), LspEvent::Exited);
    let tail = c.stderr_tail();
    assert_eq!(tail.len(), 2, "{tail:?}");
    assert_eq!(tail[1], "ende");
}

/// Messages of some megabytes (a big workspace edit, semantic tokens of a long file) are read.
#[test]
fn messages_of_some_megabytes_are_read() {
    let big = json!({"id": 1, "result": "x".repeat(3 << 20)});
    let mut r = Cursor::new(encode(&big));
    assert_eq!(read_message(&mut r).unwrap(), Some(big));
}

/// The id of a response that does not parse is found behind nested objects and lists.
#[test]
fn the_id_of_an_unreadable_response_behind_nested_values() {
    let body =
        format!(r#"{{"result": {{"a": [1, {{"b": 2}}]}}, "id": 9, "x": {}{}}}"#, "[".repeat(200), "]".repeat(200));
    let frame = format!("Content-Length: {}\r\n\r\n{body}", body.len());
    let msg = read_message(&mut Cursor::new(frame)).unwrap().unwrap();
    assert_eq!(msg["id"], 9, "{msg}");
    assert!(msg["error"].is_object());
}

/// Strings with escapes and odd bytes in an unreadable message are walked past, never looped on.
#[test]
fn unreadable_messages_with_escapes_end() {
    for body in [
        format!(r#"{{"m\"x": "a\\b\"c", "id": 4, "y": {}}}"#, "[".repeat(200)),
        r#"{"id": 2, "x": "\"#.to_string(),
        "\"\\".to_string(),
        "{\"id\": 1, \u{e4} ".to_string(),
    ] {
        let frame = format!("Content-Length: {}\r\n\r\n{body}", body.len());
        let got = within_2s(move || read_message(&mut Cursor::new(frame)).map(|m| m.is_some()));
        assert!(got.unwrap(), "{body}");
    }
}

/// Percent escapes of a URI, whole or broken, end the decoding.
#[test]
fn uri_escapes_are_decoded_and_broken_ones_kept() {
    let got = within_2s(|| {
        ["file:///a%20b", "file:///a%2", "file:///a%zz/%", "file:///%C3%A4%"].map(|u| uri_to_path(u).unwrap())
    });
    assert_eq!(got.map(|p| p.display().to_string()), ["/a b", "/a%2", "/a%zz/%", "/ä%"]);
}

#[test]
fn positions_as_json() {
    assert_eq!(pos_json((3, 14)), json!({"line": 3, "character": 14}));
}

#[test]
fn completion_as_a_bare_list_and_hover_as_a_bare_string() {
    let (items, incomplete) = parse_completion(&json!([{"label": "printf"}, {"label": "puts", "insertText": "puts"}]));
    assert!(!incomplete);
    assert_eq!(items.iter().map(|i| i.label.as_str()).collect::<Vec<_>>(), ["printf", "puts"]);
    assert_eq!(parse_hover(&json!({"contents": "  int x  "})).as_deref(), Some("int x"));
    assert_eq!(parse_hover(&json!({"contents": "   "})), None, "only blanks: no hover");
}
