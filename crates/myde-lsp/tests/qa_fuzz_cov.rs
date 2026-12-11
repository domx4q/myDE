//! What a broken or hostile language server or debug adapter sends never panics: any bytes on
//! the wire, any JSON in any result. Ranges that come out are never backwards.

use myde_lsp::dap;
use myde_lsp::protocol::*;
use myde_lsp::rpc::{encode, read_message};
use myde_lsp::serde_json::{Map, Number, Value, json};
use proptest::prelude::*;
use std::io::Cursor;

/// Keys the parsers look for, so random objects often hit the real code paths.
const KEYS: &[&str] = &[
    "items",
    "isIncomplete",
    "label",
    "kind",
    "detail",
    "textEdit",
    "newText",
    "insertText",
    "range",
    "start",
    "end",
    "line",
    "character",
    "uri",
    "targetUri",
    "targetRange",
    "targetSelectionRange",
    "signatures",
    "activeSignature",
    "activeParameter",
    "parameters",
    "contents",
    "value",
    "diagnostics",
    "severity",
    "message",
    "changes",
    "documentChanges",
    "textDocument",
    "edits",
    "edit",
    "command",
    "arguments",
    "isPreferred",
    "title",
    "placeholder",
    "parent",
    "selectionRange",
    "data",
    "children",
    "name",
    "location",
    "capabilities",
    "semanticTokensProvider",
    "legend",
    "tokenTypes",
    "tokenModifiers",
    "id",
    "method",
    "params",
    "result",
    "error",
    "type",
    "seq",
    "request_seq",
    "success",
    "event",
    "body",
    "insertTextFormat",
    "filterText",
    "sortText",
    "kind",
    "containerName",
];

fn json_value() -> impl Strategy<Value = Value> {
    let leaf = prop_oneof![
        Just(Value::Null),
        any::<bool>().prop_map(Value::Bool),
        any::<u64>().prop_map(|n| json!(n)),
        any::<i64>().prop_map(|n| json!(n)),
        (0u64..20).prop_map(|n| json!(n)),
        any::<f64>().prop_map(|f| Number::from_f64(f).map_or(Value::Null, Value::Number)),
        "[a-z/%:.\\\\ 日👍]{0,12}".prop_map(Value::String),
        Just(json!("file:///tmp/a.c")),
        Just(json!("int f(int a, char *b)")),
    ];
    leaf.prop_recursive(5, 64, 8, |inner| {
        prop_oneof![
            prop::collection::vec(inner.clone(), 0..6).prop_map(Value::Array),
            prop::collection::vec((prop::sample::select(KEYS), inner), 0..8)
                .prop_map(|kv| Value::Object(kv.into_iter().map(|(k, v)| (k.to_string(), v)).collect::<Map<_, _>>())),
        ]
    })
}

fn ordered(r: &LspRange) -> bool {
    r.0 <= r.1
}

/// `n` cases, or PROPTEST_CASES for a longer run.
fn cases(n: u32) -> u32 {
    std::env::var("PROPTEST_CASES").ok().and_then(|v| v.parse().ok()).unwrap_or(n)
}

proptest! {
    #![proptest_config(ProptestConfig { cases: cases(512), ..ProptestConfig::default() })]

    #[test]
    fn results_of_any_shape(v in json_value()) {
        let _ = parse_completion(&v);
        // The active range is only compared with cell indexes when painted, never sliced.
        let _ = parse_signature_help(&v);
        let _ = parse_hover(&v);
        if let Some((_, diags)) = parse_diagnostics(&v) {
            prop_assert!(diags.iter().all(|d| ordered(&d.range)));
        }
        prop_assert!(parse_locations(&v).iter().all(|(_, r)| ordered(r)));
        prop_assert!(parse_text_edits(&v).unwrap_or_default().iter().all(|(r, _)| ordered(r)));
        let _ = parse_workspace_edit(&v);
        let _ = parse_code_actions(&v);
        if let Some((Some(r), _)) = parse_prepare_rename(&v) {
            prop_assert!(ordered(&r));
        }
        prop_assert!(parse_selection_ranges(&v).iter().all(ordered));
        let _ = semantic_legend(&v);
        let _ = decode_semantic_tokens(&v);
        let _ = parse_document_symbols(&v);
        let _ = parse_range(&v);
        let _ = lsp_u32(&v);
        let _ = myde_lsp::client::classify(v.clone());
        let _ = dap::classify(&v);
    }

    /// Results wrapped the way the parsers expect them, with random parts inside.
    #[test]
    fn results_of_the_right_shape_with_random_parts(v in json_value(), w in json_value()) {
        let range = json!({"start": {"line": v.clone(), "character": 1}, "end": {"line": 2, "character": w.clone()}});
        let item = json!({"label": "x", "textEdit": {"range": range.clone(), "newText": w.clone()}, "kind": v.clone()});
        let _ = parse_completion(&json!({"items": [item.clone(), v.clone()], "isIncomplete": w.clone()}));
        let _ = parse_completion(&json!([item, w.clone()]));
        let _ = parse_signature_help(&json!({
            "signatures": [{"label": "int f(int a)", "parameters": [{"label": v.clone()}, {"label": w.clone()}]}],
            "activeSignature": v.clone(), "activeParameter": w.clone()
        }));
        let _ = parse_diagnostics(&json!({"uri": "file:///a.c", "diagnostics": [{"range": range.clone(), "message": v.clone(), "severity": w.clone()}]}));
        let _ = parse_workspace_edit(&json!({"changes": {"file:///a.c": [{"range": range.clone(), "newText": "y"}], "x": v.clone()}}));
        let _ = parse_workspace_edit(&json!({"documentChanges": [{"textDocument": {"uri": v.clone()}, "edits": [w.clone()]}]}));
        let _ = parse_document_symbols(&json!([{"name": "f", "kind": 12, "range": range.clone(), "selectionRange": range.clone(), "children": [v.clone(), w.clone()]}]));
        let _ = decode_semantic_tokens(&json!({"data": v.clone()}));
        let _ = decode_semantic_tokens(&json!({"data": [v.clone(), w.clone(), 1, 2, 3, u64::MAX, 0, 0, 0, 0]}));
        let _ = parse_locations(&json!([{"uri": "file:///a.c", "range": range.clone()}, {"targetUri": v, "targetRange": range}]));
    }

    #[test]
    fn uris_of_any_text(s in "(file://)?(localhost)?[/%0-9a-fA-Fg-z .日]{0,20}") {
        if let Some(p) = uri_to_path(&s) {
            prop_assert_eq!(uri_to_path(&path_to_uri(&p)), Some(p));
        }
    }

    /// Any bytes from a server: a message, a clean end or an error, never a panic or a hang.
    #[test]
    fn wire_bytes_of_any_kind(bytes in prop::collection::vec(any::<u8>(), 0..300), body in json_value()) {
        let mut r = Cursor::new(bytes.clone());
        for _ in 0..20 {
            match read_message(&mut r) {
                Ok(Some(_)) => {}
                _ => break,
            }
        }
        // A real message after any garbage header lines.
        let mut framed = b"X-Junk: 1\r\n".to_vec();
        framed.extend(encode(&body));
        framed.extend(encode(&json!({"id": 1})));
        let mut r = Cursor::new(framed);
        // serde_json reads floats back only nearly exactly: compare with its own reading.
        let expected: Value = myde_lsp::serde_json::from_str(&body.to_string()).unwrap();
        prop_assert_eq!(read_message(&mut r).unwrap(), Some(expected));
        prop_assert_eq!(read_message(&mut r).unwrap(), Some(json!({"id": 1})));
        prop_assert_eq!(read_message(&mut r).unwrap(), None);
    }
}

/// Lengths a server could claim: absurd ones fail cleanly instead of allocating or hanging.
#[test]
fn absurd_content_lengths_fail_cleanly() {
    for header in [
        "Content-Length: 18446744073709551615\r\n\r\n{}",
        "Content-Length: 999999999999\r\n\r\n{}",
        "Content-Length: -1\r\n\r\n{}",
        "Content-Length: 10\r\n\r\n{}",
        "Content-Length: 2\r\n",
        "content-length:2\n\n{}",
    ] {
        let _ = read_message(&mut Cursor::new(header.as_bytes().to_vec()));
    }
    let deep = format!("{}{}", "[".repeat(10_000), "]".repeat(10_000));
    let msg = format!("Content-Length: {}\r\n\r\n{deep}", deep.len());
    assert!(read_message(&mut Cursor::new(msg.into_bytes())).is_ok());
}
