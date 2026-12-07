//! Talks to a real clangd. Skipped when clangd is not installed.

use myde_lsp::protocol::{initialize_params, parse_completion, path_to_uri};
use myde_lsp::serde_json::json;
use myde_lsp::{LspClient, LspEvent};
use std::process::Command;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

fn clangd_available() -> bool {
    Command::new("clangd").arg("--version").output().is_ok_and(|o| o.status.success())
}

fn wait(rx: &Receiver<LspEvent>, pred: impl Fn(&LspEvent) -> bool) -> LspEvent {
    let end = Instant::now() + Duration::from_secs(60);
    while Instant::now() < end {
        if let Ok(e) = rx.recv_timeout(Duration::from_millis(200)) {
            if pred(&e) {
                return e;
            }
        }
    }
    panic!("clangd antwortet nicht");
}

#[test]
fn member_completion_from_clangd() {
    if !clangd_available() {
        eprintln!("clangd fehlt – Test übersprungen");
        return;
    }
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-clangd-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let src = "struct point { int x; int y; };\nint main(void) {\n    struct point p;\n    p.\n    return 0;\n}\n";
    let file = d.join("main.c");
    std::fs::write(&file, src).unwrap();
    let (tx, rx) = mpsc::channel();
    let mut c = LspClient::spawn(&["clangd".into(), "--log=error".into()], &d, move |e| {
        let _ = tx.send(e);
    })
    .unwrap();
    let init = c.request("initialize", initialize_params(&d));
    wait(&rx, |e| matches!(e, LspEvent::Response { id, .. } if *id == init));
    c.notify("initialized", json!({}));
    let uri = path_to_uri(&file);
    c.notify(
        "textDocument/didOpen",
        json!({"textDocument": {"uri": uri, "languageId": "c", "version": 1, "text": src}}),
    );
    wait(&rx, |e| matches!(e, LspEvent::Notification { method, .. } if method == "textDocument/publishDiagnostics"));
    let id = c.request(
        "textDocument/completion",
        json!({"textDocument": {"uri": uri}, "position": {"line": 3, "character": 6}, "context": {"triggerKind": 2, "triggerCharacter": "."}}),
    );
    let LspEvent::Response { result: Ok(v), .. } =
        wait(&rx, |e| matches!(e, LspEvent::Response { id: i, .. } if *i == id))
    else {
        panic!("Fehlerantwort")
    };
    let labels: Vec<String> = parse_completion(&v).0.into_iter().map(|i| i.label).collect();
    assert!(labels.contains(&"x".to_string()), "{labels:?}");
    assert!(labels.contains(&"y".to_string()), "{labels:?}");
}
