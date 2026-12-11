//! Scripted debug adapter (DAP) standing in for `gdb -i dap` in myDE's tests.
//!
//! Usage: `[debugger] command = ["fake_dap", "<script.json>"]`; myDE appends gdb's own arguments,
//! which are ignored, and asks `--version` first (answered as gdb 16). Every request gets a
//! successful response: its body is the script's value for the command (`{}` without one); for
//! `variables` it is `script.variables["<variablesReference>"]`, and a reference set to `null`
//! is never answered (a slow pretty printer). `then` maps a command to the events sent after its
//! response (`[{"event": "stopped", "body": {…}}]`). `record` names a file that gets one line
//! `command<TAB>arguments` per request.

use myde_lsp::rpc::{encode, read_message};
use myde_lsp::serde_json::{self, Value, json};
use std::io::{self, Write};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--version") {
        println!("GNU gdb (fake_dap) 16.1");
        return;
    }
    let path = args.get(1).cloned().unwrap_or_default();
    let script: Value =
        std::fs::read_to_string(&path).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or(json!({}));
    let stdin = io::stdin();
    let mut input = stdin.lock();
    let mut out = io::stdout();
    let mut seq = 1;
    while let Ok(Some(msg)) = read_message(&mut input) {
        if msg["type"] != "request" {
            continue;
        }
        let command = msg["command"].as_str().unwrap_or("").to_string();
        if let Some(rec) = script.get("record").and_then(Value::as_str) {
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(rec) {
                let _ = f.write_all(format!("{command}\t{}\n", msg["arguments"]).as_bytes());
            }
        }
        let body = if command == "variables" {
            let reference = msg["arguments"]["variablesReference"].to_string();
            match script["variables"].get(&reference) {
                Some(Value::Null) => None,
                Some(b) => Some(b.clone()),
                None => Some(json!({"variables": []})),
            }
        } else {
            Some(script.get(&command).cloned().unwrap_or(json!({})))
        };
        let mut lines = Vec::new();
        if let Some(body) = body {
            lines.extend(encode(&json!({"seq": seq, "type": "response", "request_seq": msg["seq"],
                                        "command": command, "success": true, "body": body})));
            seq += 1;
        }
        for e in script["then"].get(&command).and_then(Value::as_array).map_or(&[][..], Vec::as_slice) {
            lines.extend(encode(&json!({"seq": seq, "type": "event", "event": e["event"], "body": e["body"]})));
            seq += 1;
        }
        let _ = out.write_all(&lines);
        let _ = out.flush();
        if command == "disconnect" {
            return;
        }
    }
}
