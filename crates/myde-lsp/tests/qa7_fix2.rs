//! QA round 7 (fix2): a malformed part of a server's edit fails the whole edit, so nothing is
//! applied half.

use myde_lsp::protocol::{parse_code_actions, parse_completion, parse_text_edits, parse_workspace_edit};
use myde_lsp::serde_json::{Value, json};
use std::path::PathBuf;

fn r(l: i64, a: i64, b: i64) -> Value {
    json!({"start": {"line": l, "character": a}, "end": {"line": l, "character": b}})
}

fn ok() -> Value {
    json!({"range": r(0, 1, 2), "newText": "x"})
}

#[test]
fn a_malformed_text_edit_fails_the_list() {
    assert_eq!(parse_text_edits(&json!([ok()])).unwrap(), vec![(((0, 1), (0, 2)), "x".to_string())]);
    assert_eq!(parse_text_edits(&Value::Null).unwrap(), vec![]);
    for bad in [
        json!({"range": r(0, 5, 2), "newText": "x"}),  // reversed
        json!({"range": r(-1, 0, 2), "newText": "x"}), // negative
        json!({"range": r(0, 1, 2)}),                  // no newText
        json!({"range": r(0, 1, 2), "newText": 3}),
        json!({"newText": "x"}),
        json!("x"),
    ] {
        assert!(parse_text_edits(&json!([ok(), bad])).is_err(), "{bad}");
    }
    assert!(parse_text_edits(&json!({"range": r(0, 1, 2), "newText": "x"})).is_err(), "not a list");
}

#[test]
fn a_malformed_part_fails_the_workspace_edit() {
    let good = json!({"changes": {"file:///p/a.c": [ok()]}});
    assert_eq!(
        parse_workspace_edit(&good).unwrap(),
        vec![(PathBuf::from("/p/a.c"), parse_text_edits(&json!([ok()])).unwrap())]
    );
    assert_eq!(parse_workspace_edit(&Value::Null).unwrap(), vec![]);
    let bad_edit =
        json!({"changes": {"file:///p/a.c": [ok()], "file:///p/b.c": [ok(), {"range": r(0, 3, 1), "newText": "y"}]}});
    assert!(parse_workspace_edit(&bad_edit).is_err());
    let bad_uri = json!({"changes": {"file:///p/a.c": [ok()], "file://server/b.c": [ok()]}});
    assert!(parse_workspace_edit(&bad_uri).is_err());
    let dc = |extra: Value| json!({"documentChanges": [{"textDocument": {"uri": "file:///p/a.c", "version": 1}, "edits": [ok()]}, extra]});
    assert_eq!(
        parse_workspace_edit(&dc(json!({"textDocument": {"uri": "file:///p/b.c"}, "edits": []}))).unwrap().len(),
        2
    );
    for kind in ["rename", "create", "delete"] {
        let e = parse_workspace_edit(&dc(json!({"kind": kind, "uri": "file:///p/n.c"}))).unwrap_err();
        assert!(e.contains(kind), "names the operation: {e}");
    }
    assert!(parse_workspace_edit(&dc(json!({"textDocument": {"uri": "nix"}, "edits": [ok()]}))).is_err());
    assert!(parse_workspace_edit(&dc(json!({"textDocument": {"uri": "file:///p/b.c"}}))).is_err(), "no edits");
    assert!(
        parse_workspace_edit(&dc(json!({"textDocument": {"uri": "file:///p/b.c"}, "edits": [{"range": r(0, 0, 1)}]})))
            .is_err()
    );
}

/// The callers: a completion item or code action whose edit is malformed is not offered (choosing
/// it would apply part of it), the others stay.
#[test]
fn completion_items_and_code_actions_with_malformed_edits_are_left_out() {
    let items = json!([
        {"label": "printf", "additionalTextEdits": [{"range": r(0, 0, 0), "newText": "#include <stdio.h>\n"}]},
        {"label": "puts", "additionalTextEdits": [{"range": r(0, 4, 0), "newText": "#include <stdio.h>\n"}]},
        {"label": "putchar"},
    ]);
    let labels: Vec<String> = parse_completion(&items).0.into_iter().map(|i| i.label).collect();
    assert_eq!(labels, ["printf", "putchar"]);
    let actions = json!([
        {"title": "gut", "edit": {"changes": {"file:///p/a.c": [ok()]}}},
        {"title": "halb", "edit": {"documentChanges": [{"kind": "create", "uri": "file:///p/n.c"}]}},
        {"title": "befehl", "command": {"command": "x"}},
    ]);
    let titles: Vec<String> = parse_code_actions(&actions).into_iter().map(|a| a.title).collect();
    assert_eq!(titles, ["gut", "befehl"]);
}
