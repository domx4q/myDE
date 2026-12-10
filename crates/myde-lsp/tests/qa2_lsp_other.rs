//! QA round 2: answers of servers besides clangd.

use myde_lsp::protocol::parse_hover;
use myde_lsp::serde_json::json;
use myde_lsp::{LspClient, LspEvent};

/// Plain text was asked for, but typescript- and bash-language-server send Markdown.
#[test]
fn markdown_hover_shows_no_code_fences() {
    let v = json!({"contents": {"kind": "markdown", "value": "\n```typescript\nfunction f(a: number): void\n```\nErklärt f."}});
    assert_eq!(parse_hover(&v).as_deref(), Some("function f(a: number): void\nErklärt f."));
    // bash-language-server; `**` inside code is an operator.
    let v = json!({"contents": {"kind": "markdown", "value": "Function: **f**\n```python\na ** b\n```"}});
    assert_eq!(parse_hover(&v).as_deref(), Some("Function: f\na ** b"));
    let v = json!({"contents": {"kind": "plaintext", "value": "```\nx"}});
    assert_eq!(parse_hover(&v).as_deref(), Some("```\nx"));
}

/// Some JSON-RPC libraries write both members.
#[test]
fn a_null_error_beside_a_result_is_no_error() {
    let body = r#"{"jsonrpc":"2.0","id":1,"result":{"ok":true},"error":null}"#;
    let script = format!("printf 'Content-Length: {}\\r\\n\\r\\n%s' '{body}'; sleep 1", body.len());
    let (tx, rx) = std::sync::mpsc::channel();
    let cmd = ["sh".to_string(), "-c".to_string(), script];
    let _c = LspClient::spawn(&cmd, &std::env::temp_dir(), move |ev| drop(tx.send(ev))).unwrap();
    match rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap() {
        LspEvent::Response { result, .. } => assert_eq!(result.unwrap()["ok"], true),
        _ => panic!("no response"),
    }
}
