//! Scripted language server for myDE's tests.
//!
//! Usage: `fake_lsp <script.json>`. Script keys: a method name maps to the result returned for
//! that request; `diagnostics` is published after every didOpen/didChange; `record` names a file
//! that gets one line `method<TAB>text` per received message; `exit_on` ends the server.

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
    while let Ok(Some(msg)) = read_message(&mut input) {
        let method = msg.get("method").and_then(Value::as_str).unwrap_or("").to_string();
        if let Some(rec) = script.get("record").and_then(Value::as_str) {
            let text = msg["params"]["textDocument"]["text"]
                .as_str()
                .or(msg["params"]["contentChanges"][0]["text"].as_str())
                .unwrap_or("");
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(rec) {
                let _ = writeln!(f, "{method}\t{}", text.escape_default());
            }
        }
        if script.get("exit_on").and_then(Value::as_str) == Some(method.as_str()) {
            std::process::exit(3);
        }
        let reply = if let Some(id) = msg.get("id") {
            let result = if method == "initialize" {
                json!({"capabilities": {"positionEncoding": "utf-32"}})
            } else {
                script.get(&method).cloned().unwrap_or(Value::Null)
            };
            Some(json!({"jsonrpc": "2.0", "id": id, "result": result}))
        } else if method == "textDocument/didOpen" || method == "textDocument/didChange" {
            script.get("diagnostics").map(|d| {
                let td = &msg["params"]["textDocument"];
                json!({"jsonrpc": "2.0", "method": "textDocument/publishDiagnostics",
                       "params": {"uri": td["uri"], "version": td["version"], "diagnostics": d}})
            })
        } else {
            None
        };
        if let Some(r) = reply {
            let _ = out.write_all(&encode(&r));
            let _ = out.flush();
        }
    }
}
