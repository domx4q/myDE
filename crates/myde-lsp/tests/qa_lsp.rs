//! QA: framing and protocol parsing never panic or hang on what a broken server sends.

use myde_lsp::client::classify;
use myde_lsp::protocol::*;
use myde_lsp::rpc::{encode, read_message};
use myde_lsp::serde_json::{Value, json};
use proptest::prelude::*;
use std::io::Cursor;

/// Any JSON value, a few levels deep, with the keys the parsers look for.
fn any_json() -> impl Strategy<Value = Value> {
    let leaf = prop_oneof![
        Just(Value::Null),
        any::<bool>().prop_map(Value::Bool),
        any::<i64>().prop_map(|n| json!(n)),
        any::<u64>().prop_map(|n| json!(n)),
        Just(json!(1.5)),
        Just(json!(-0.0)),
        ".{0,8}".prop_map(Value::String),
        Just(json!("file:///p/a.c")),
        Just(json!("file://host/x")),
        Just(json!("file:///%zz%4")),
    ];
    let keys = prop_oneof![
        Just("label"),
        Just("items"),
        Just("range"),
        Just("start"),
        Just("end"),
        Just("line"),
        Just("character"),
        Just("uri"),
        Just("targetUri"),
        Just("newText"),
        Just("textEdit"),
        Just("signatures"),
        Just("parameters"),
        Just("activeParameter"),
        Just("activeSignature"),
        Just("contents"),
        Just("value"),
        Just("diagnostics"),
        Just("message"),
        Just("severity"),
        Just("changes"),
        Just("documentChanges"),
        Just("textDocument"),
        Just("edits"),
        Just("edit"),
        Just("command"),
        Just("title"),
        Just("parent"),
        Just("data"),
        Just("name"),
        Just("children"),
        Just("selectionRange"),
        Just("location"),
        Just("id"),
        Just("method"),
        Just("result"),
        Just("error"),
    ];
    leaf.prop_recursive(5, 64, 6, move |inner| {
        prop_oneof![
            proptest::collection::vec(inner.clone(), 0..6).prop_map(Value::Array),
            proptest::collection::vec((keys.clone(), inner), 0..6)
                .prop_map(|kv| Value::Object(kv.into_iter().map(|(k, v)| (k.to_string(), v)).collect())),
        ]
    })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    #[test]
    fn parsers_never_panic_on_any_answer(v in any_json()) {
        let _ = parse_completion(&v);
        let _ = parse_signature_help(&v);
        let _ = parse_hover(&v);
        let _ = parse_diagnostics(&v);
        let _ = parse_locations(&v);
        let _ = parse_text_edits(&v);
        let _ = parse_workspace_edit(&v);
        let _ = parse_code_actions(&v);
        let _ = parse_prepare_rename(&v);
        let _ = parse_selection_ranges(&v);
        let _ = semantic_legend(&v);
        let _ = decode_semantic_tokens(&v);
        let _ = parse_document_symbols(&v);
        let _ = classify(v.clone());
        if let Some(r) = parse_range(&v) {
            prop_assert!(r.0 <= r.1, "backward ranges are refused");
        }
        if let Some(s) = parse_signature_help(&v) {
            // The active part is used as char offsets into the label: never sliced, only compared.
            let _ = s.label.chars().count();
        }
    }

    #[test]
    fn any_uri_string_is_safe(s in ".{0,40}") {
        let _ = uri_to_path(&s);
        let _ = uri_to_path(&format!("file://{s}"));
    }

    #[test]
    fn any_path_survives_the_uri_round_trip(bytes in proptest::collection::vec(1u8..=255, 0..30)) {
        use std::os::unix::ffi::OsStringExt;
        let mut b = vec![b'/'];
        b.extend(bytes);
        let p = std::path::PathBuf::from(std::ffi::OsString::from_vec(b));
        prop_assert_eq!(uri_to_path(&path_to_uri(&p)), Some(p));
    }

    #[test]
    fn framing_round_trip(values in proptest::collection::vec(any_json(), 0..5)) {
        let mut data = Vec::new();
        for v in &values {
            data.extend(encode(v));
        }
        let mut r = Cursor::new(data);
        for v in &values {
            let got = read_message(&mut r).unwrap().unwrap();
            prop_assert_eq!(&got, v);
        }
        prop_assert_eq!(read_message(&mut r).unwrap(), None);
    }

    #[test]
    fn arbitrary_bytes_end_in_a_message_an_error_or_the_end(bytes in proptest::collection::vec(any::<u8>(), 0..300)) {
        let mut r = Cursor::new(bytes);
        // Every call consumes input or ends: no endless loop on garbage.
        for _ in 0..400 {
            let before = r.position();
            match read_message(&mut r) {
                Ok(Some(_)) => prop_assert!(r.position() > before),
                Ok(None) | Err(_) => break,
            }
        }
    }

    #[test]
    fn framed_garbage_keeps_the_stream_in_step(body in proptest::collection::vec(any::<u8>(), 0..200)) {
        let mut data = format!("Content-Length: {}\r\n\r\n", body.len()).into_bytes();
        data.extend(&body);
        data.extend(encode(&json!({"id": 8, "result": 1})));
        let mut r = Cursor::new(data);
        let _ = read_message(&mut r).unwrap();
        prop_assert_eq!(read_message(&mut r).unwrap(), Some(json!({"id": 8, "result": 1})));
    }
}

#[test]
fn huge_or_negative_content_lengths_are_refused_without_allocating() {
    for len in ["18446744073709551615", "99999999999", "-1", "1e3", ""] {
        let raw = format!("Content-Length: {len}\r\n\r\n{{}}");
        assert!(read_message(&mut Cursor::new(raw)).is_err(), "{len}");
    }
}

#[test]
fn a_header_line_of_exactly_the_limit_is_still_read() {
    // 8 KiB including its line break is allowed; one byte more is not.
    let pad = |n: usize| format!("X-Pad: {}\r\n", "p".repeat(n - "X-Pad: \r\n".len()));
    let ok = format!("{}Content-Length: 2\r\n\r\n{{}}", pad(8 * 1024));
    assert_eq!(read_message(&mut Cursor::new(ok)).unwrap(), Some(json!({})));
    let long = format!("{}Content-Length: 2\r\n\r\n{{}}", pad(8 * 1024 + 1));
    assert!(read_message(&mut Cursor::new(long)).is_err());
}

#[test]
fn responses_with_odd_ids_never_match_a_request() {
    // Requests are numbered from 1: an answer without a usable id must not count as one.
    for id in [json!(null), json!("1"), json!(-1), json!(1.5)] {
        match classify(json!({"id": id, "result": 1})) {
            myde_lsp::LspEvent::Response { id, .. } => assert_eq!(id, 0),
            other => panic!("{other:?}"),
        }
    }
}

#[test]
fn file_uris_without_authority_are_local_paths() {
    assert_eq!(uri_to_path("file:/p/a%20b.c"), Some(std::path::PathBuf::from("/p/a b.c")));
    assert_eq!(uri_to_path("file:///p/a.c"), Some(std::path::PathBuf::from("/p/a.c")));
    assert_eq!(uri_to_path("file:p/a.c"), None, "relative");
    assert_eq!(uri_to_path("file:"), None);
}
