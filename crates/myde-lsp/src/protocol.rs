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
            "textDocument": {
                "synchronization": { "didSave": false },
                "completion": { "completionItem": { "snippetSupport": true } },
                "hover": { "contentFormat": ["plaintext"] },
                "signatureHelp": { "signatureInformation": { "parameterInformation": { "labelOffsetSupport": true } } },
                "publishDiagnostics": { "versionSupport": true },
                "definition": {},
                "formatting": {},
                "rangeFormatting": {}
            }
        },
        "clientInfo": { "name": "myDE", "version": env!("CARGO_PKG_VERSION") }
    })
}

#[derive(Clone, Debug, PartialEq)]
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
        assert_eq!(d[0], Diagnostic { range: ((1, 2), (1, 5)), severity: 1, message: "boom".into() });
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
}
