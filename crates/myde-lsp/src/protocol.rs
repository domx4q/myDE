//! LSP data conversions: URIs, positions (UTF-32 = char offsets) and result parsing.

pub use myde_core::textpos::{
    CompletionItem, FileEdits, LspPos, LspRange, Signature, edits_to_changes, from_lsp, strip_snippet, to_lsp,
};
use serde_json::{Value, json};
use std::ffi::OsString;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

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

/// The local path of a `file:` URI; another host (`file://server/x`) gives none. The short form
/// without authority (`file:/x`, RFC 8089, Java's `URI.toString`) counts too.
pub fn uri_to_path(uri: &str) -> Option<PathBuf> {
    let rest = match uri.strip_prefix("file://") {
        Some(rest) => rest.strip_prefix("localhost").unwrap_or(rest),
        None => uri.strip_prefix("file:").filter(|r| r.starts_with('/'))?,
    };
    if !rest.starts_with('/') {
        return None;
    }
    let rest = rest.as_bytes();
    let mut out = Vec::with_capacity(rest.len());
    let mut i = 0;
    while i < rest.len() {
        if rest[i] == b'%' {
            if let Some(v) = rest
                .get(i + 1..i + 3)
                .and_then(|h| std::str::from_utf8(h).ok())
                .and_then(|h| u8::from_str_radix(h, 16).ok())
            {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(rest[i]);
        i += 1;
    }
    Some(PathBuf::from(OsString::from_vec(out)))
}

pub fn pos_json(p: LspPos) -> Value {
    json!({"line": p.0, "character": p.1})
}

/// A position number; too big ones saturate (cut to 32 bits they could land in the text).
pub fn lsp_u32(v: &Value) -> Option<u32> {
    v.as_u64().map(|n| u32::try_from(n).unwrap_or(u32::MAX))
}

fn parse_pos(v: &Value) -> Option<LspPos> {
    Some((lsp_u32(v.get("line")?)?, lsp_u32(v.get("character")?)?))
}

/// A range; a backward one (end before start) gives none: callers slice the text with it.
pub fn parse_range(v: &Value) -> Option<LspRange> {
    Some((parse_pos(v.get("start")?)?, parse_pos(v.get("end")?)?)).filter(|(a, b)| a <= b)
}

pub fn initialize_params(root: &Path) -> Value {
    json!({
        "processId": std::process::id(),
        "rootUri": path_to_uri(root),
        "capabilities": {
            "general": { "positionEncodings": ["utf-32", "utf-16"] },
            "workspace": { "applyEdit": true, "workspaceEdit": { "documentChanges": true } },
            "textDocument": {
                "synchronization": { "didSave": true },
                // editsNearCursor (clangd): members after `p.` of a pointer, too, whose edit makes it `p->`.
                "completion": { "completionItem": { "snippetSupport": true }, "editsNearCursor": true },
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
                // An item whose extra edits are malformed would insert half: not offered.
                extra: it.get("additionalTextEdits").map_or(Ok(Vec::new()), parse_text_edits).ok()?,
                label,
                text,
            })
        })
        .collect();
    (parsed, incomplete)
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

/// Hover text. Some servers send Markdown although only plain text was asked for: the lines that
/// open and close a code block and the `**` around bold words are left out.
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
    let text = if str_of(c, "kind") == Some("markdown") {
        let (mut out, mut code) = (Vec::new(), false);
        for l in text.lines() {
            if l.trim_start().starts_with("```") {
                code = !code;
            } else {
                out.push(if code { l.to_string() } else { l.replace("**", "") });
            }
        }
        out.join("\n")
    } else {
        text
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
                // 1 error … 4 hint; anything else counts as an error, like a missing one (cut to
                // 8 bits, 258 would become a warning).
                severity: d
                    .get("severity")
                    .and_then(Value::as_u64)
                    .filter(|s| (1..=4).contains(s))
                    .map_or(1, |s| s as u8),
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

/// Text edits; one malformed edit (no or a backward range, a negative position, no `newText`)
/// fails the whole list: applying the rest would change the text half. `null` is no edit.
pub fn parse_text_edits(v: &Value) -> Result<Vec<(LspRange, String)>, String> {
    let bad = |what: &str| format!("fehlerhafte Änderung vom Server: {what}");
    let Some(a) = v.as_array() else {
        return if v.is_null() { Ok(Vec::new()) } else { Err(bad("keine Liste")) };
    };
    a.iter()
        .map(|e| {
            let range = e.get("range").and_then(parse_range).ok_or_else(|| bad("Bereich fehlt oder ist ungültig"))?;
            let text = str_of(e, "newText").ok_or_else(|| bad("newText fehlt"))?;
            Ok((range, text.replace('\r', "")))
        })
        .collect()
}

/// Text edits of a `WorkspaceEdit` (`documentChanges`, else `changes`: a server may send both,
/// with the same edits). Any malformed part fails the whole edit, file operations (create,
/// rename, delete) too: they are not supported, and the text edits may depend on them.
pub fn parse_workspace_edit(v: &Value) -> Result<Vec<FileEdits>, String> {
    let bad = |what: String| format!("fehlerhafte Änderung vom Server: {what}");
    let path = |uri: &str| uri_to_path(uri).ok_or_else(|| bad(format!("unbekannte Datei „{uri}“")));
    let mut out: Vec<FileEdits> = Vec::new();
    if v.is_null() {
        return Ok(out);
    }
    if let Some(dcs) = v.get("documentChanges").filter(|d| !d.is_null()) {
        for dc in dcs.as_array().ok_or_else(|| bad("documentChanges ist keine Liste".into()))? {
            if let Some(kind) = dc.get("kind") {
                let kind = kind.as_str().unwrap_or("?");
                return Err(format!("Dateioperation „{kind}“ vom Server wird nicht unterstützt"));
            }
            let uri = dc.get("textDocument").and_then(|t| str_of(t, "uri")).ok_or_else(|| bad("Datei fehlt".into()))?;
            let edits = dc.get("edits").filter(|e| e.is_array()).ok_or_else(|| bad("Änderungen fehlen".into()))?;
            out.push((path(uri)?, parse_text_edits(edits)?));
        }
    } else if let Some(changes) = v.get("changes").filter(|c| !c.is_null()) {
        for (uri, edits) in changes.as_object().ok_or_else(|| bad("changes ist keine Zuordnung".into()))? {
            out.push((path(uri)?, parse_text_edits(edits)?));
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(out)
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
                // Applying part of a malformed edit would break the code: not offered.
                edit: a.get("edit").map_or(Ok(Vec::new()), parse_workspace_edit).ok()?,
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
        .map(|a| a.iter().map(|x| lsp_u32(x).unwrap_or(0)).collect())
        .unwrap_or_default();
    let (mut line, mut start) = (0u32, 0u32);
    data.chunks_exact(5)
        .map(|c| {
            // Server numbers: a wrong delta must not overflow.
            if c[0] > 0 {
                line = line.saturating_add(c[0]);
                start = c[1];
            } else {
                start = start.saturating_add(c[1]);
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
    use myde_core::Rope;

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
        assert_eq!(from_lsp(&r, (9, 0)), r.len_chars(), "past the last line: the document end");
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
            {"range": {"start": {"line": 0, "character": 3}, "end": {"line": 0, "character": 5}}, "newText": " "}]))
        .unwrap();
        let changes = edits_to_changes(&rope, &edits).unwrap();
        assert_eq!(changes.len(), 2, "the repeated edit counts once");
        let mut out = rope.clone();
        myde_core::Transaction::new(&rope, changes).apply(&mut out);
        assert_eq!(out.to_string(), "int x = 1;");
        let overlap = parse_text_edits(&serde_json::json!([
            {"range": {"start": {"line": 0, "character": 3}, "end": {"line": 0, "character": 5}}, "newText": " "},
            {"range": {"start": {"line": 0, "character": 4}, "end": {"line": 0, "character": 6}}, "newText": "overlap"}]))
        .unwrap();
        assert_eq!(edits_to_changes(&rope, &overlap), None);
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
            parse_workspace_edit(&v).unwrap(),
            vec![
                (PathBuf::from("/p/a.c"), vec![(((1, 0), (1, 3)), "sum".to_string())]),
                (PathBuf::from("/p/b.c"), vec![(((0, 1), (0, 2)), "x".to_string())]),
            ]
        );
        let mut v = json!({"documentChanges": [
            {"textDocument": {"uri": "file:///p/c.c", "version": 3}, "edits": [{"range": r(0, 0, 0), "newText": "#include <stdio.h>\n"}]},
            {"kind": "create", "uri": "file:///p/new.c"}]});
        // A file operation is not supported: the whole edit is refused, naming it.
        assert!(parse_workspace_edit(&v).unwrap_err().contains("„create“"));
        v["documentChanges"].as_array_mut().unwrap().pop();
        assert_eq!(
            parse_workspace_edit(&v).unwrap(),
            vec![(PathBuf::from("/p/c.c"), vec![(((0, 0), (0, 0)), "#include <stdio.h>\n".to_string())])]
        );
        assert!(parse_workspace_edit(&Value::Null).unwrap().is_empty());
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
    fn huge_semantic_token_deltas_do_not_overflow() {
        let max = u64::from(u32::MAX);
        let t = decode_semantic_tokens(&json!({"data": [max, max, 1, 0, 0, max, 0, 1, 0, 0, 0, max, 1, 0, 0]}));
        assert_eq!(t.len(), 3);
        assert_eq!((t[2].line, t[2].start), (u32::MAX, u32::MAX));
    }

    #[test]
    fn positions_beyond_32_bits_saturate() {
        let big = (1u64 << 32) + 1;
        let r = json!({"start": {"line": 0, "character": big}, "end": {"line": big, "character": 0}});
        assert_eq!(parse_range(&r), Some(((0, u32::MAX), (u32::MAX, 0))), "not column 1 and line 1");
        assert_eq!(
            parse_range(&json!({"start": {"line": -1, "character": 0}, "end": {"line": 0, "character": 0}})),
            None
        );
    }

    #[test]
    fn backward_ranges_are_refused() {
        let r = |a: (u32, u32), b: (u32, u32)| json!({"start": {"line": a.0, "character": a.1}, "end": {"line": b.0, "character": b.1}});
        assert_eq!(parse_range(&r((0, 5), (0, 2))), None, "callers slice the text with it");
        assert_eq!(parse_range(&r((1, 0), (0, 9))), None);
        assert_eq!(parse_range(&r((0, 2), (0, 2))), Some(((0, 2), (0, 2))));
    }

    #[test]
    fn uris_of_other_hosts_are_no_local_paths() {
        assert_eq!(uri_to_path("file://localhost/p/a.c").unwrap(), PathBuf::from("/p/a.c"));
        assert!(uri_to_path("file://server/p/a.c").is_none(), "would be the relative path server/p/a.c");
        assert!(uri_to_path("file://").is_none());
    }

    #[test]
    fn document_changes_win_over_changes() {
        let r = json!({"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 1}});
        let v = json!({"changes": {"file:///p/a.c": [{"range": r, "newText": "x"}]},
                       "documentChanges": [{"textDocument": {"uri": "file:///p/a.c", "version": 1},
                                            "edits": [{"range": r, "newText": "x"}]}]});
        assert_eq!(
            parse_workspace_edit(&v).unwrap(),
            vec![(PathBuf::from("/p/a.c"), vec![(((0, 0), (0, 1)), "x".to_string())])]
        );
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
