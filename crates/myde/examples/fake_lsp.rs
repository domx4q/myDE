//! Scripted language server for myDE's tests.
//!
//! Usage: `fake_lsp <script.json>`. Script keys: a method name maps to the result returned for
//! that request; `diagnostics` is published after every didOpen/didChange; `record` names a file
//! that gets one line `method<TAB>text` per received message (initialization options and watched
//! file changes on a line of their own); `diagnostics_version` replaces the
//! version they are published for; `exit_on` ends the server.
//! `capabilities` replaces the initialize capabilities; a result `{"__error": msg}` becomes an error
//! response; `then` maps a method to a request the server sends after answering it; client responses
//! are recorded as `response<TAB>result`. Each message's lines go out in one write: `writeln!`
//! writes piece by piece, and a test waiting for `response\t` could read the line half written.

use myde_lsp::rpc::{encode, read_message};
use myde_lsp::serde_json::{self, Value, json};
use std::io::{self, Write};

fn main() {
    let path = std::env::args().nth(1).unwrap_or_default();
    let script: Value =
        std::fs::read_to_string(&path).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or(json!({}));
    let stdin = io::stdin();
    let mut input = stdin.lock();
    let mut out = io::stdout();
    let mut calls: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    while let Ok(Some(msg)) = read_message(&mut input) {
        let method = msg.get("method").and_then(Value::as_str).unwrap_or("").to_string();
        let rec = script.get("record").and_then(Value::as_str);
        if method.is_empty() {
            // A response to one of our requests (e.g. workspace/applyEdit): record it, never answer it.
            if let Some(rec) = rec {
                if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(rec) {
                    let _ = f.write_all(format!("response\t{}\n", msg["result"]).as_bytes());
                }
            }
            continue;
        }
        if let Some(rec) = rec {
            let text = msg["params"]["textDocument"]["text"]
                .as_str()
                .or(msg["params"]["contentChanges"][0]["text"].as_str())
                .unwrap_or("");
            let mut lines = format!("{method}\t{}\n", text.escape_default());
            if let Some(id) = msg["params"]["textDocument"]["languageId"].as_str() {
                lines.push_str(&format!("languageId\t{id}\n"));
            }
            if let Some(enc) = msg["params"]["capabilities"]["general"]["positionEncodings"].as_array() {
                lines.push_str(&format!("positionEncodings\t{enc:?}\n"));
            }
            for key in ["initializationOptions", "changes"] {
                if !msg["params"][key].is_null() {
                    lines.push_str(&format!("{key}\t{}\n", msg["params"][key]));
                }
            }
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(rec) {
                let _ = f.write_all(lines.as_bytes());
            }
        }
        if script.get("exit_on").and_then(Value::as_str) == Some(method.as_str()) {
            std::process::exit(3);
        }
        let reply = if let Some(id) = msg.get("id") {
            let result = if method == "initialize" {
                json!({"capabilities": script.get("capabilities").cloned().unwrap_or(json!({"positionEncoding": "utf-32"}))})
            } else {
                let r = script.get(&method).cloned().unwrap_or(Value::Null);
                // `{"__seq": [a, b]}`: answers in turn (a, b, a, …).
                match r.get("__seq").and_then(Value::as_array) {
                    Some(seq) if !seq.is_empty() => {
                        let n = calls.entry(method.clone()).or_insert(0);
                        *n += 1;
                        seq[(*n - 1) % seq.len()].clone()
                    }
                    _ => r,
                }
            };
            Some(match result.get("__error").and_then(Value::as_str) {
                Some(e) => json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32001, "message": e}}),
                None => json!({"jsonrpc": "2.0", "id": id, "result": result}),
            })
        } else if method == "textDocument/didOpen" || method == "textDocument/didChange" {
            script.get("diagnostics").map(|d| {
                let td = &msg["params"]["textDocument"];
                // `diagnostics_version`: published for another (stale) version.
                let version = script.get("diagnostics_version").cloned().unwrap_or(td["version"].clone());
                json!({"jsonrpc": "2.0", "method": "textDocument/publishDiagnostics",
                       "params": {"uri": td["uri"], "version": version, "diagnostics": d}})
            })
        } else {
            None
        };
        if let Some(r) = reply {
            let _ = out.write_all(&encode(&r));
            let _ = out.flush();
        }
        if let Some(then) = script.get("then").and_then(|t| t.get(&method)) {
            let req = json!({"jsonrpc": "2.0", "id": 9000, "method": then["method"], "params": then["params"]});
            let _ = out.write_all(&encode(&req));
            let _ = out.flush();
        }
    }
}
