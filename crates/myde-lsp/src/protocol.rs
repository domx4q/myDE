//! LSP data conversions: URIs, positions (UTF-32 = char offsets) and result parsing.

use myde_core::text::{last_line, line_end, line_start};
use myde_core::{Change, Rope};
use serde_json::{Value, json};
use std::ffi::OsString;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

pub type LspPos = (u32, u32);
pub type LspRange = (LspPos, LspPos);

pub fn path_to_uri(p: &Path) -> String {
    let mut s = String::from("file://");
    for &b in p.as_os_str().as_bytes() {
        if b.is_ascii_alphanumeric() || b"/-._~".contains(&b) {
            s.push(b as char);
        } else {
            s.push_str(&format!("%{b:02X}"));
        }
    }
    s
}

pub fn uri_to_path(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?.as_bytes();
    let mut out = Vec::with_capacity(rest.len());
    let mut i = 0;
    while i < rest.len() {
        if rest[i] == b'%'
            && let Some(v) = rest
                .get(i + 1..i + 3)
                .and_then(|h| std::str::from_utf8(h).ok())
                .and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(rest[i]);
        i += 1;
    }
    Some(PathBuf::from(OsString::from_vec(out)))
}

pub fn to_lsp(rope: &Rope, pos: usize) -> LspPos {
    let pos = pos.min(rope.len_chars());
    let line = rope.char_to_line(pos);
    (line as u32, (pos - line_start(rope, line)) as u32)
}

pub fn from_lsp(rope: &Rope, (line, ch): LspPos) -> usize {
    let line = (line as usize).min(last_line(rope));
    (line_start(rope, line) + ch as usize).min(line_end(rope, line))
}

pub fn pos_json(p: LspPos) -> Value {
    json!({"line": p.0, "character": p.1})
}

fn parse_pos(v: &Value) -> Option<LspPos> {
    Some((v.get("line")?.as_u64()? as u32, v.get("character")?.as_u64()? as u32))
}

pub fn parse_range(v: &Value) -> Option<LspRange> {
    Some((parse_pos(v.get("start")?)?, parse_pos(v.get("end")?)?))
}

pub fn initialize_params(root: &Path) -> Value {
    json!({
        "processId": std::process::id(),
        "rootUri": path_to_uri(root),
        "capabilities": {
            "general": { "positionEncodings": ["utf-32"] },
            "workspace": { "applyEdit": true, "workspaceEdit": { "documentChanges": true } },
            "textDocument": {
                "synchronization": { "didSave": false },
                "completion": { "completionItem": { "snippetSupport": true } },
                "hover": { "contentFormat": ["plaintext"] },
                "signatureHelp": { "signatureInformation": { "parameterInformation": { "labelOffsetSupport": true } } },
                "publishDiagnostics": { "versionSupport": true },
                "definition": {},
                "references": {},
                "documentSymbol": { "hierarchicalDocumentSymbolSupport": true },
                "formatting": {},
                "rangeFormatting": {},
                "rename": { "prepareSupport": true },
                "codeAction": {
                    "isPreferredSupport": true,
                    "codeActionLiteralSupport": { "codeActionKind": { "valueSet":
                        ["", "quickfix", "refactor", "refactor.extract", "refactor.inline", "refactor.rewrite", "source"] } }
                },
                "selectionRange": {},
                "semanticTokens": {
                    "requests": { "full": true },
                    "tokenTypes": [], "tokenModifiers": [], "formats": ["relative"]
                }
            }
        },
        "clientInfo": { "name": "myDE", "version": env!("CARGO_PKG_VERSION") }
    })
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CompletionItem {
    pub label: String,
    pub detail: String,
    pub kind: u32,
    pub filter: String,
    pub sort: String,
    pub text: String,
    pub snippet: bool,
    pub range: Option<LspRange>,
}

fn str_of<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str)
}

pub fn parse_completion(v: &Value) -> (Vec<CompletionItem>, bool) {
    let (items, incomplete) = match v {
        Value::Array(a) => (a.as_slice(), false),
        Value::Object(_) => (
            v.get("items").and_then(Value::as_array).map_or(&[][..], Vec::as_slice),
            v.get("isIncomplete").and_then(Value::as_bool).unwrap_or(false),
        ),
        _ => (&[][..], false),
    };
    let parsed = items
        .iter()
        .filter_map(|it| {
            let label = str_of(it, "label")?.trim().to_string();
            let edit = it.get("textEdit");
            let text =
                edit.and_then(|e| str_of(e, "newText")).or(str_of(it, "insertText")).unwrap_or(&label).to_string();
            Some(CompletionItem {
                detail: str_of(it, "detail").unwrap_or("").trim().to_string(),
                kind: it.get("kind").and_then(Value::as_u64).unwrap_or(1) as u32,
                filter: str_of(it, "filterText").map_or_else(|| label.clone(), str::to_string),
                sort: str_of(it, "sortText").map_or_else(|| label.clone(), str::to_string),
                snippet: it.get("insertTextFormat").and_then(Value::as_u64) == Some(2),
                range: edit.and_then(|e| e.get("range").or(e.get("insert"))).and_then(parse_range),
                label,
                text,
            })
        })
        .collect();
    (parsed, incomplete)
}

/// Plain text of an LSP snippet plus the caret offset (first tab stop, else the end).
/// Calls collapse to `name()` with the caret inside, like CLion: arguments are typed, not templated.
pub fn strip_snippet(s: &str) -> (String, usize) {
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::new();
    let mut n = 0usize;
    let mut caret: Option<usize> = None;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '\\' && i + 1 < chars.len() {
            out.push(chars[i + 1]);
            n += 1;
            i += 2;
            continue;
        }
        if c == '$' && chars.get(i + 1) == Some(&'{') {
            let mut depth = 0;
            let mut j = i + 1;
            while j < chars.len() {
                if chars[j] == '{' {
                    depth += 1;
                } else if chars[j] == '}' {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                j += 1;
            }
            caret.get_or_insert(n);
            i = j + 1;
            continue;
        }
        if c == '$' && chars.get(i + 1).is_some_and(char::is_ascii_digit) {
            let mut j = i + 1;
            while j < chars.len() && chars[j].is_ascii_digit() {
                j += 1;
            }
            caret.get_or_insert(n);
            i = j;
            continue;
        }
        out.push(c);
        n += 1;
        i += 1;
    }
    if let (Some(open), Some(close)) = (out.find('('), out.rfind(')'))
        && open < close
        && out[open + 1..close].chars().all(|c| c == ',' || c.is_whitespace())
    {
        let open_chars = out[..open].chars().count();
        let had_args =
            caret.is_some_and(|c| c > open_chars && c <= open_chars + 1 + out[open + 1..close].chars().count());
        out = format!("{}(){}", &out[..open], &out[close + 1..]);
        let caret = if had_args { open_chars + 1 } else { out.chars().count() };
        return (out, caret);
    }
    let len = out.chars().count();
    (out, caret.unwrap_or(len))
}

#[derive(Clone, Debug, PartialEq)]
pub struct Signature {
    pub label: String,
    /// Char range of the active parameter inside `label`.
    pub active: Option<(usize, usize)>,
}

pub fn parse_signature_help(v: &Value) -> Option<Signature> {
    let sigs = v.get("signatures")?.as_array()?;
    let si = v.get("activeSignature").and_then(Value::as_u64).unwrap_or(0) as usize;
    let sig = sigs.get(si).or(sigs.first())?;
    let label = str_of(sig, "label")?.to_string();
    let ap = sig.get("activeParameter").or(v.get("activeParameter")).and_then(Value::as_u64).map(|n| n as usize);
    let active =
        ap.and_then(|i| sig.get("parameters")?.as_array()?.get(i)?.get("label").cloned()).and_then(|l| match l {
            Value::Array(a) => Some((a.first()?.as_u64()? as usize, a.get(1)?.as_u64()? as usize)),
            Value::String(s) => {
                let start = label.find(s.as_str())?;
                let cs = label[..start].chars().count();
                Some((cs, cs + s.chars().count()))
            }
            _ => None,
        });
    Some(Signature { label, active })
}

pub fn parse_hover(v: &Value) -> Option<String> {
    let c = v.get("contents")?;
    let text = match c {
        Value::String(s) => s.clone(),
        Value::Object(_) => str_of(c, "value")?.to_string(),
        Value::Array(a) => a
            .iter()
            .filter_map(|x| x.as_str().map(str::to_string).or_else(|| str_of(x, "value").map(str::to_string)))
            .collect::<Vec<_>>()
            .join("\n\n"),
        _ => return None,
    };
    let t = text.trim();
    (!t.is_empty()).then(|| t.to_string())
}

#[derive(Clone, Debug, PartialEq)]
pub struct Diagnostic {
    pub range: LspRange,
    pub severity: u8,
    pub message: String,
    /// The diagnostic as published; code action requests send it back unchanged.
    pub raw: Value,
}

pub fn parse_diagnostics(params: &Value) -> Option<(PathBuf, Vec<Diagnostic>)> {
    let path = uri_to_path(str_of(params, "uri")?)?;
    let list = params
        .get("diagnostics")?
        .as_array()?
        .iter()
        .filter_map(|d| {
            Some(Diagnostic {
                range: parse_range(d.get("range")?)?,
                severity: d.get("severity").and_then(Value::as_u64).unwrap_or(1) as u8,
                message: str_of(d, "message")?.to_string(),
                raw: d.clone(),
            })
        })
        .collect();
    Some((path, list))
}

pub fn parse_locations(v: &Value) -> Vec<(PathBuf, LspRange)> {
    let one = |l: &Value| -> Option<(PathBuf, LspRange)> {
        let uri = str_of(l, "uri").or(str_of(l, "targetUri"))?;
        let r = l.get("range").or(l.get("targetSelectionRange"))?;
        Some((uri_to_path(uri)?, parse_range(r)?))
    };
    match v {
        Value::Array(a) => a.iter().filter_map(one).collect(),
        Value::Object(_) => one(v).into_iter().collect(),
        _ => Vec::new(),
    }
}

pub fn parse_text_edits(v: &Value) -> Vec<(LspRange, String)> {
    v.as_array().map_or_else(Vec::new, |a| {
        a.iter()
            .filter_map(|e| Some((parse_range(e.get("range")?)?, str_of(e, "newText")?.replace('\r', ""))))
            .collect()
    })
}

/// LSP text edits (all relative to the same document state) → sorted, non-overlapping changes.
pub fn edits_to_changes(rope: &Rope, edits: &[(LspRange, String)]) -> Vec<Change> {
    let mut v: Vec<Change> = edits
        .iter()
        .map(|(r, t)| {
            let from = from_lsp(rope, r.0);
            Change { from, to: from_lsp(rope, r.1).max(from), text: t.clone() }
        })
        .collect();
    v.sort_by_key(|c| (c.from, c.to));
    let mut out: Vec<Change> = Vec::with_capacity(v.len());
    for c in v {
        if out.last().is_some_and(|l| c.from < l.to) {
            continue;
        }
        out.push(c);
    }
    out
}

/// Edits of one file inside a `WorkspaceEdit`.
pub type FileEdits = (PathBuf, Vec<(LspRange, String)>);

/// Text edits of a `WorkspaceEdit` (`changes` and `documentChanges`); file operations are skipped.
pub fn parse_workspace_edit(v: &Value) -> Vec<FileEdits> {
    let mut out: Vec<FileEdits> = Vec::new();
    if let Some(map) = v.get("changes").and_then(Value::as_object) {
        for (uri, edits) in map {
            if let Some(p) = uri_to_path(uri) {
                out.push((p, parse_text_edits(edits)));
            }
        }
    }
    for dc in v.get("documentChanges").and_then(Value::as_array).map_or(&[][..], Vec::as_slice) {
        let Some(uri) = dc.get("textDocument").and_then(|t| str_of(t, "uri")) else { continue };
        if let (Some(p), Some(e)) = (uri_to_path(uri), dc.get("edits")) {
            out.push((p, parse_text_edits(e)));
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

#[derive(Clone, Debug, PartialEq)]
pub struct CodeAction {
    pub title: String,
    pub edit: Vec<FileEdits>,
    /// `ExecuteCommandParams` to send after applying `edit`.
    pub command: Option<Value>,
    pub preferred: bool,
}

/// `codeAction` result: `CodeAction` literals and bare `Command`s; preferred fixes first.
pub fn parse_code_actions(v: &Value) -> Vec<CodeAction> {
    let exec =
        |c: &Value| json!({"command": c["command"], "arguments": c.get("arguments").cloned().unwrap_or(json!([]))});
    let mut list: Vec<CodeAction> = v
        .as_array()
        .map_or(&[][..], Vec::as_slice)
        .iter()
        .filter_map(|a| {
            let command = match a.get("command") {
                Some(Value::String(_)) => Some(exec(a)),
                Some(c @ Value::Object(_)) => Some(exec(c)),
                _ => None,
            };
            Some(CodeAction {
                title: str_of(a, "title")?.to_string(),
                edit: a.get("edit").map(parse_workspace_edit).unwrap_or_default(),
                command,
                preferred: a.get("isPreferred").and_then(Value::as_bool).unwrap_or(false),
            })
        })
        .collect();
    list.sort_by_key(|a| !a.preferred);
    list
}

/// `prepareRename` result: optional range and suggested name; `None` when nothing can be renamed.
pub fn parse_prepare_rename(v: &Value) -> Option<(Option<LspRange>, Option<String>)> {
    if v.is_null() {
        return None;
    }
    if let Some(r) = parse_range(v) {
        return Some((Some(r), None));
    }
    Some((v.get("range").and_then(parse_range), str_of(v, "placeholder").map(str::to_string)))
}

/// Ranges of the first position of a `selectionRange` result, innermost first.
pub fn parse_selection_ranges(v: &Value) -> Vec<LspRange> {
    let mut out = Vec::new();
    let mut cur = v.as_array().and_then(|a| a.first());
    while let Some(n) = cur {
        if let Some(r) = n.get("range").and_then(parse_range) {
            out.push(r);
        }
        cur = n.get("parent");
    }
    out
}

/// Token type and modifier names from the `initialize` result.
pub fn semantic_legend(init_result: &Value) -> (Vec<String>, Vec<String>) {
    let names = |key: &str| {
        init_result
            .pointer(&format!("/capabilities/semanticTokensProvider/legend/{key}"))
            .and_then(Value::as_array)
            .map(|a| a.iter().map(|t| t.as_str().unwrap_or("").to_string()).collect())
            .unwrap_or_default()
    };
    (names("tokenTypes"), names("tokenModifiers"))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SemToken {
    pub line: u32,
    pub start: u32,
    pub len: u32,
    pub kind: u32,
    pub mods: u32,
}

/// Decodes the relative `data` array of `semanticTokens/full`.
pub fn decode_semantic_tokens(v: &Value) -> Vec<SemToken> {
    let data: Vec<u32> = v
        .get("data")
        .and_then(Value::as_array)
        .map(|a| a.iter().map(|x| x.as_u64().unwrap_or(0) as u32).collect())
        .unwrap_or_default();
    let (mut line, mut start) = (0u32, 0u32);
    data.as_chunks::<5>()
        .0
        .iter()
        .map(|c| {
            if c[0] > 0 {
                line += c[0];
                start = c[1];
            } else {
                start += c[1];
            }
            SemToken { line, start, len: c[2], kind: c[3], mods: c[4] }
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq)]
pub struct DocSymbol {
    pub name: String,
    pub detail: String,
    /// LSP `SymbolKind`.
    pub kind: u32,
    /// Nesting level (children of a struct: 1).
    pub depth: usize,
    pub pos: LspPos,
}

/// `textDocument/documentSymbol`: `DocumentSymbol[]` (flattened depth-first) or `SymbolInformation[]`.
pub fn parse_document_symbols(v: &Value) -> Vec<DocSymbol> {
    fn walk(list: &[Value], depth: usize, out: &mut Vec<DocSymbol>) {
        for s in list {
            let Some(name) = str_of(s, "name") else { continue };
            let range = s.get("selectionRange").or(s.get("range")).or(s.get("location").and_then(|l| l.get("range")));
            let Some((pos, _)) = range.and_then(parse_range) else { continue };
            out.push(DocSymbol {
                name: name.to_string(),
                detail: str_of(s, "detail").unwrap_or("").to_string(),
                kind: s.get("kind").and_then(Value::as_u64).unwrap_or(0) as u32,
                depth,
                pos,
            });
            if let Some(children) = s.get("children").and_then(Value::as_array) {
                walk(children, depth + 1, out);
            }
        }
    }
    let mut out = Vec::new();
    if let Some(list) = v.as_array() {
        walk(list, 0, &mut out);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uri_roundtrip_with_spaces_and_umlauts() {
        let p = Path::new("/home/ä b/x.c");
        let u = path_to_uri(p);
        assert_eq!(u, "file:///home/%C3%A4%20b/x.c");
        assert_eq!(uri_to_path(&u).unwrap(), p);
        assert!(uri_to_path("http://example.org/x.c").is_none());
    }

    #[test]
    fn positions_are_char_offsets() {
        let r = Rope::from_str("aä\nüx");
        assert_eq!(to_lsp(&r, 4), (1, 1));
        assert_eq!(from_lsp(&r, (1, 1)), 4);
        assert_eq!(from_lsp(&r, (0, 99)), 2);
        assert_eq!(from_lsp(&r, (9, 0)), 3);
    }

    #[test]
    fn completion_items_from_clangd() {
        let v: Value = serde_json::from_str(r#"{"isIncomplete":false,"items":[
            {"detail":"int","filterText":"add","insertText":"add(${1:int a}, ${2:int b})","insertTextFormat":2,"kind":3,
             "label":" add(int a, int b)","sortText":"407edfe4add",
             "textEdit":{"newText":"add(${1:int a}, ${2:int b})","range":{"end":{"character":6,"line":7},"start":{"character":4,"line":7}}}},
            {"label":"x","kind":5,"detail":"int","insertText":"x","insertTextFormat":1}]}"#)
        .unwrap();
        let (items, incomplete) = parse_completion(&v);
        assert!(!incomplete);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].label, "add(int a, int b)");
        assert!(items[0].snippet);
        assert_eq!(items[0].range, Some(((7, 4), (7, 6))));
        assert_eq!(items[0].filter, "add");
        assert_eq!((items[1].text.as_str(), items[1].filter.as_str(), items[1].range), ("x", "x", None));
        assert!(parse_completion(&Value::Null).0.is_empty());
    }

    #[test]
    fn snippets_become_clion_style_calls() {
        assert_eq!(strip_snippet("add(${1:int a}, ${2:int b})"), ("add()".to_string(), 4));
        assert_eq!(strip_snippet("add($0)"), ("add()".to_string(), 4));
        assert_eq!(strip_snippet("sizeof(${1:expr})"), ("sizeof()".to_string(), 7));
        assert_eq!(strip_snippet("main()"), ("main()".to_string(), 6));
        assert_eq!(strip_snippet("struct ${1:name}"), ("struct ".to_string(), 7));
        assert_eq!(strip_snippet("a\\$b"), ("a$b".to_string(), 3));
        assert_eq!(strip_snippet("x"), ("x".to_string(), 1));
    }

    #[test]
    fn signature_help_offsets_and_strings() {
        let v: Value = serde_json::from_str(r#"{"activeParameter":1,"activeSignature":0,"signatures":[{"label":"add(int a, int b) -> int","parameters":[{"label":[4,9]},{"label":[11,16]}]}]}"#).unwrap();
        assert_eq!(
            parse_signature_help(&v),
            Some(Signature { label: "add(int a, int b) -> int".into(), active: Some((11, 16)) })
        );
        let v: Value = serde_json::from_str(
            r#"{"signatures":[{"label":"f(int x)","parameters":[{"label":"int x"}]}],"activeParameter":0}"#,
        )
        .unwrap();
        assert_eq!(parse_signature_help(&v).unwrap().active, Some((2, 7)));
        assert_eq!(parse_signature_help(&serde_json::json!({"signatures": []})), None);
    }

    #[test]
    fn hover_variants() {
        let v =
            serde_json::json!({"contents": {"kind": "plaintext", "value": "function printf\n\nprovided by <stdio.h>"}});
        assert_eq!(parse_hover(&v).unwrap(), "function printf\n\nprovided by <stdio.h>");
        assert_eq!(
            parse_hover(&serde_json::json!({"contents": ["a", {"language": "c", "value": "b"}]})).unwrap(),
            "a\n\nb"
        );
        assert_eq!(parse_hover(&Value::Null), None);
    }

    #[test]
    fn diagnostics_locations_and_edits() {
        let p = serde_json::json!({"uri": "file:///p/a.c", "diagnostics": [
            {"range": {"start": {"line": 1, "character": 2}, "end": {"line": 1, "character": 5}}, "severity": 1, "message": "boom"},
            {"range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 1}}, "message": "no severity"}]});
        let (path, d) = parse_diagnostics(&p).unwrap();
        assert_eq!(path, PathBuf::from("/p/a.c"));
        assert_eq!((d[0].range, d[0].severity, d[0].message.as_str()), (((1, 2), (1, 5)), 1, "boom"));
        assert_eq!(d[0].raw["message"], json!("boom"), "raw JSON is kept for codeAction requests");
        assert_eq!(d[1].severity, 1);

        let r = serde_json::json!({"start": {"line": 3, "character": 4}, "end": {"line": 3, "character": 7}});
        let loc = serde_json::json!([{"uri": "file:///p/b.c", "range": r}]);
        assert_eq!(parse_locations(&loc), vec![(PathBuf::from("/p/b.c"), ((3, 4), (3, 7)))]);
        let link = serde_json::json!([{"targetUri": "file:///p/c.c", "targetRange": r, "targetSelectionRange": r}]);
        assert_eq!(parse_locations(&link).len(), 1);
        assert_eq!(parse_locations(&serde_json::json!({"uri": "file:///p/d.c", "range": r})).len(), 1);
        assert!(parse_locations(&Value::Null).is_empty());

        let rope = Rope::from_str("int  x=1;");
        let edits = parse_text_edits(&serde_json::json!([
            {"range": {"start": {"line": 0, "character": 6}, "end": {"line": 0, "character": 7}}, "newText": " = "},
            {"range": {"start": {"line": 0, "character": 3}, "end": {"line": 0, "character": 5}}, "newText": " "},
            {"range": {"start": {"line": 0, "character": 4}, "end": {"line": 0, "character": 6}}, "newText": "overlap"}]));
        let changes = edits_to_changes(&rope, &edits);
        assert_eq!(changes.len(), 2);
        let mut out = rope.clone();
        myde_core::Transaction::new(&rope, changes).apply(&mut out);
        assert_eq!(out.to_string(), "int x = 1;");
    }

    #[test]
    fn initialize_announces_refactoring_features() {
        let p = initialize_params(Path::new("/p"));
        let td = &p["capabilities"]["textDocument"];
        assert_eq!(td["rename"]["prepareSupport"], json!(true));
        assert!(td["codeAction"]["codeActionLiteralSupport"]["codeActionKind"]["valueSet"].is_array());
        assert_eq!(td["semanticTokens"]["requests"]["full"], json!(true));
        assert!(td["references"].is_object() && td["selectionRange"].is_object());
        assert_eq!(p["capabilities"]["workspace"]["applyEdit"], json!(true));
    }

    #[test]
    fn workspace_edits_from_changes_and_document_changes() {
        let r =
            |l: u32, a: u32, b: u32| json!({"start": {"line": l, "character": a}, "end": {"line": l, "character": b}});
        let v = json!({"changes": {"file:///p/b.c": [{"range": r(0, 1, 2), "newText": "x"}],
                                   "file:///p/a.c": [{"range": r(1, 0, 3), "newText": "sum"}]}});
        assert_eq!(
            parse_workspace_edit(&v),
            vec![
                (PathBuf::from("/p/a.c"), vec![(((1, 0), (1, 3)), "sum".to_string())]),
                (PathBuf::from("/p/b.c"), vec![(((0, 1), (0, 2)), "x".to_string())]),
            ]
        );
        let v = json!({"documentChanges": [
            {"textDocument": {"uri": "file:///p/c.c", "version": 3}, "edits": [{"range": r(0, 0, 0), "newText": "#include <stdio.h>\n"}]},
            {"kind": "create", "uri": "file:///p/new.c"}]});
        assert_eq!(
            parse_workspace_edit(&v),
            vec![(PathBuf::from("/p/c.c"), vec![(((0, 0), (0, 0)), "#include <stdio.h>\n".to_string())])]
        );
        assert!(parse_workspace_edit(&Value::Null).is_empty());
    }

    #[test]
    fn code_actions_and_commands() {
        let v = json!([
            {"title": "Swap operands", "kind": "refactor",
             "command": {"title": "Swap operands", "command": "clangd.applyTweak", "arguments": [{"tweakID": "Swap"}]}},
            {"title": "Include <stdio.h> for symbol printf", "kind": "quickfix", "isPreferred": true,
             "edit": {"changes": {"file:///p/a.c": [{"range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 0}}, "newText": "#include <stdio.h>\n"}]}}},
            {"title": "Bare command", "command": "clangd.applyFix", "arguments": [1]}]);
        let a = parse_code_actions(&v);
        assert_eq!(
            a.iter().map(|x| x.title.as_str()).collect::<Vec<_>>(),
            vec!["Include <stdio.h> for symbol printf", "Swap operands", "Bare command"]
        );
        assert!(a[0].preferred && a[0].command.is_none() && a[0].edit.len() == 1);
        assert_eq!(a[1].command, Some(json!({"command": "clangd.applyTweak", "arguments": [{"tweakID": "Swap"}]})));
        assert_eq!(a[2].command, Some(json!({"command": "clangd.applyFix", "arguments": [1]})));
        assert!(parse_code_actions(&Value::Null).is_empty());
    }

    #[test]
    fn prepare_rename_variants() {
        let r = json!({"start": {"line": 2, "character": 8}, "end": {"line": 2, "character": 13}});
        assert_eq!(parse_prepare_rename(&r), Some((Some(((2, 8), (2, 13))), None)));
        assert_eq!(
            parse_prepare_rename(&json!({"range": r, "placeholder": "total"})),
            Some((Some(((2, 8), (2, 13))), Some("total".to_string())))
        );
        assert_eq!(parse_prepare_rename(&json!({"defaultBehavior": true})), Some((None, None)));
        assert_eq!(parse_prepare_rename(&Value::Null), None);
    }

    #[test]
    fn selection_ranges_innermost_first() {
        let r = |a: u32, b: u32| json!({"start": {"line": 0, "character": a}, "end": {"line": 0, "character": b}});
        let v = json!([{"range": r(4, 13), "parent": {"range": r(4, 17), "parent": {"range": r(0, 18)}}}]);
        assert_eq!(parse_selection_ranges(&v), vec![((0, 4), (0, 13)), ((0, 4), (0, 17)), ((0, 0), (0, 18))]);
        assert!(parse_selection_ranges(&json!([])).is_empty());
    }

    #[test]
    fn semantic_legend_and_relative_tokens() {
        let init = json!({"capabilities": {"semanticTokensProvider": {"legend": {
            "tokenTypes": ["variable", "parameter", "function"], "tokenModifiers": ["declaration", "globalScope"]}}}});
        assert_eq!(
            semantic_legend(&init),
            (
                vec!["variable".into(), "parameter".into(), "function".into()],
                vec!["declaration".into(), "globalScope".into()]
            )
        );
        assert_eq!(semantic_legend(&json!({})), (Vec::new(), Vec::new()));
        let t = decode_semantic_tokens(&json!({"data": [0, 4, 3, 2, 1, 0, 8, 1, 1, 0, 2, 4, 5, 0, 2]}));
        assert_eq!(
            t,
            vec![
                SemToken { line: 0, start: 4, len: 3, kind: 2, mods: 1 },
                SemToken { line: 0, start: 12, len: 1, kind: 1, mods: 0 },
                SemToken { line: 2, start: 4, len: 5, kind: 0, mods: 2 },
            ]
        );
        assert!(decode_semantic_tokens(&json!({"data": [1, 2]})).is_empty());
    }

    #[test]
    fn document_symbols_hierarchical_and_flat() {
        let r =
            |l: u32, a: u32, b: u32| json!({"start": {"line": l, "character": a}, "end": {"line": l, "character": b}});
        let tree = json!([
            {"name": "point", "kind": 23, "range": r(0, 0, 1), "selectionRange": r(0, 7, 12),
             "children": [{"name": "x", "kind": 8, "range": r(1, 4, 10), "selectionRange": r(1, 8, 9)}]},
            {"name": "add", "detail": "int (int, int)", "kind": 12, "range": r(4, 0, 1), "selectionRange": r(4, 4, 7)},
            {"kind": 12, "range": r(9, 0, 1)}]);
        let got = parse_document_symbols(&tree);
        assert_eq!(got.len(), 3, "entries without a name are skipped");
        assert_eq!((got[0].name.as_str(), got[0].depth, got[0].pos), ("point", 0, (0, 7)));
        assert_eq!((got[1].name.as_str(), got[1].depth, got[1].pos), ("x", 1, (1, 8)));
        assert_eq!((got[2].detail.as_str(), got[2].kind), ("int (int, int)", 12));
        let flat = json!([{"name": "main", "kind": 12, "location": {"uri": "file:///a.c", "range": r(7, 4, 8)}}]);
        assert_eq!(parse_document_symbols(&flat)[0].pos, (7, 4));
        assert!(parse_document_symbols(&Value::Null).is_empty());
    }
}
