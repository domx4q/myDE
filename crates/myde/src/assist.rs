//! Language features on top of the language server (impl App).

use crate::app::App;
use crate::clipboard::wait_with_timeout;
use crate::docview::Diag;
use crate::lsp::Pending;
use crate::overlay::{DocState, Overlay};
use myde_core::Selections;
use myde_core::text::word_at;
use myde_core::{Assoc, Change, Edit, Selection, Transaction};
use myde_lsp::LspEvent;
use myde_lsp::protocol::parse_selection_ranges;
use myde_lsp::protocol::{from_lsp, parse_diagnostics, parse_hover, path_to_uri, pos_json, to_lsp};
use myde_lsp::protocol::{parse_locations, parse_workspace_edit};
use myde_lsp::serde_json::Value;
use myde_lsp::serde_json::json;
use std::io::Read;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Duration;
use std::time::Instant;

/// Removes `x\bx` overstrike pairs and ANSI escapes from man output.
pub fn strip_overstrike(s: &str) -> String {
    let mut out: Vec<char> = Vec::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\u{8}' => {
                out.pop();
            }
            '\u{1b}' => {
                if chars.peek() == Some(&'[') {
                    chars.next();
                    for d in chars.by_ref() {
                        if d.is_ascii_alphabetic() {
                            break;
                        }
                    }
                }
            }
            _ => out.push(c),
        }
    }
    out.into_iter().collect()
}

/// `man 3 <word>` as plain lines (libc reference); None if missing or not an identifier.
pub fn man_page(word: &str) -> Option<Vec<String>> {
    if word.is_empty() || !word.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return None;
    }
    let mut child = Command::new("man")
        .args(["-P", "cat", "3", word])
        .env("MANWIDTH", "80")
        .env("MAN_KEEP_FORMATTING", "")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = stdout.read_to_string(&mut s);
        s
    });
    if !wait_with_timeout(&mut child, Duration::from_secs(2)) {
        return None;
    }
    let text = strip_overstrike(&reader.join().ok()?);
    let lines: Vec<String> = text.lines().take(500).map(str::to_string).collect();
    (!lines.is_empty()).then_some(lines)
}

/// clang-format's byte replacements as char changes; `None` when one does not fit the text.
fn replacement_changes(rope: &myde_core::Rope, repls: Vec<crate::format::Repl>) -> Option<Vec<Change>> {
    let mut changes = Vec::new();
    for r in repls {
        let end = r.offset.checked_add(r.len).filter(|&e| e <= rope.len_bytes())?;
        let (from, to) = (rope.byte_to_char(r.offset), rope.byte_to_char(end));
        if rope.char_to_byte(from) != r.offset || rope.char_to_byte(to) != end {
            return None;
        }
        // Documents keep LF inside; a CRLF style must not put `\r` into the text.
        changes.push(Change { from, to, text: r.text.replace('\r', "") });
    }
    changes.sort_by_key(|c| (c.from, c.to));
    if changes.windows(2).any(|w| w[0].to > w[1].from) {
        return None;
    }
    Some(changes)
}

impl App {
    /// Processes all pending language server messages. Call once per event-loop round.
    pub fn poll_lsp(&mut self) {
        while let Some(ev) = self.lsp.poll() {
            match ev {
                LspEvent::Notification { method, params } => self.on_notification(&method, &params),
                LspEvent::Request { id, method, params } if method == "workspace/applyEdit" => {
                    // clangd sends tweak edits without versions: refuse them once the user typed on.
                    let changed = |v: &Vec<(PathBuf, u64)>| {
                        v.iter().any(|(p, ver)| self.docs.iter().any(|d| d.doc.path == *p && d.doc.version() != *ver))
                    };
                    // The versions belong to this edit, whichever arrives first: edit or command reply.
                    if self.command_versions.take().as_ref().is_some_and(changed) {
                        self.set_error("Datei wurde inzwischen geändert – Aktion verworfen");
                        self.lsp.respond(id, json!({"applied": false, "failureReason": "document changed"}));
                        continue;
                    }
                    let result = self.apply_workspace_edit(&parse_workspace_edit(&params["edit"]));
                    if let Err(e) = &result {
                        self.set_error(e.clone());
                    }
                    self.lsp.respond(id, json!({"applied": result.is_ok()}));
                }
                other => {
                    if let Some((id, p, r)) = self.lsp.handle(other, &self.docs) {
                        self.on_response(id, p, r);
                    }
                }
            }
        }
    }

    fn on_notification(&mut self, method: &str, params: &Value) {
        if method == "textDocument/publishDiagnostics" {
            self.on_diagnostics(params);
        }
    }

    fn on_diagnostics(&mut self, params: &Value) {
        let Some((path, list)) = parse_diagnostics(params) else { return };
        let Some(dv) = self.docs.iter_mut().find(|d| d.doc.path == path) else { return };
        let rope = dv.doc.rope();
        let mut diags: Vec<Diag> = list
            .into_iter()
            .map(|d| {
                let from = from_lsp(rope, d.range.0);
                Diag {
                    from,
                    to: from_lsp(rope, d.range.1).max(from),
                    severity: d.severity,
                    message: d.message,
                    lsp: d.raw,
                }
            })
            .collect();
        diags.sort_by_key(|d| (d.from, d.severity));
        dv.diags = diags;
    }

    /// Error or warning under the primary caret.
    pub fn diag_at_caret(&self) -> Option<&Diag> {
        let dv = self.active_doc()?;
        let head = dv.doc.sels().primary().head;
        dv.diags.iter().find(|d| d.severity <= 2 && d.from <= head && head <= d.to.max(d.from + 1))
    }

    pub fn goto_error(&mut self, forward: bool) {
        let i = self.active;
        let Some(dv) = self.docs.get_mut(i) else { return };
        let head = dv.doc.sels().primary().head;
        let errs: Vec<&Diag> = dv.diags.iter().filter(|d| d.severity <= 2).collect();
        let target = if forward {
            errs.iter().find(|d| d.from > head).or(errs.first())
        } else {
            errs.iter().rev().find(|d| d.from < head).or(errs.last())
        };
        let Some(d) = target.map(|d| (d.from, d.message.clone())) else {
            self.set_status("Keine Fehler gefunden");
            return;
        };
        dv.doc.set_sels(Selections::caret(d.0));
        dv.view.follow = true;
        self.set_status(d.1);
    }

    pub fn quick_doc(&mut self) {
        let Some(dv) = self.active_doc() else { return };
        let rope = dv.doc.rope();
        let head = dv.doc.sels().primary().head;
        let (a, b) = word_at(rope, head);
        let word = rope.slice(a..b).to_string();
        let params =
            json!({"textDocument": {"uri": path_to_uri(&dv.doc.path)}, "position": pos_json(to_lsp(rope, head))});
        let pending = Pending::Hover { word: word.clone(), doc: dv.doc.path.clone(), head, version: dv.doc.version() };
        self.lsp.sync(&self.docs);
        if self.lsp.request("textDocument/hover", params, pending).is_none() {
            self.show_doc(None, &word);
        }
    }

    pub(crate) fn on_hover(&mut self, result: Value, word: String, at: (PathBuf, usize, u64)) {
        let here = self.active_doc().map(|d| (d.doc.path.clone(), d.doc.sels().primary().head, d.doc.version()));
        if here != Some(at) || !matches!(self.overlay, Overlay::None) {
            return; // the user moved on or a dialog is open
        }
        self.show_doc(parse_hover(&result), &word);
    }

    fn show_doc(&mut self, hover: Option<String>, word: &str) {
        let wants_man = hover.as_deref().is_none_or(|h| h.contains("provided by <"));
        let mut lines: Vec<String> =
            hover.as_deref().map(|h| h.lines().map(str::to_string).collect()).unwrap_or_default();
        if wants_man && let Some(man) = man_page(word) {
            if !lines.is_empty() {
                lines.push(String::new());
            }
            lines.push(format!("── man 3 {word} ──"));
            lines.extend(man);
        }
        if lines.is_empty() {
            self.set_status("Keine Dokumentation gefunden");
            return;
        }
        self.overlay = Overlay::Doc(DocState { title: word.to_string(), lines, scroll: 0 });
    }

    pub fn goto_declaration(&mut self) {
        let Some(dv) = self.active_doc() else { return };
        let head = dv.doc.sels().primary().head;
        let from = (dv.doc.path.clone(), head);
        let params =
            json!({"textDocument": {"uri": path_to_uri(&from.0)}, "position": pos_json(to_lsp(dv.doc.rope(), head))});
        self.lsp.sync(&self.docs);
        if self.lsp.request("textDocument/definition", params, Pending::Definition { from }).is_none() {
            self.set_status("clangd nicht bereit");
        }
    }

    pub(crate) fn on_definition(&mut self, result: Value, from: (PathBuf, usize)) {
        let Some((path, range)) = parse_locations(&result).into_iter().next() else {
            self.set_status("Keine Deklaration gefunden");
            return;
        };
        let here = self.active_doc().map(|d| (d.doc.path.clone(), d.doc.sels().primary().head));
        if here.as_ref() != Some(&from) {
            return; // the user moved on meanwhile
        }
        self.open(&path);
        let Some(i) = self.docs.iter().position(|d| d.doc.path == path) else { return };
        let pos = from_lsp(self.docs[i].doc.rope(), range.0);
        self.back.push(from);
        self.forward.clear();
        self.jump(i, pos);
    }

    pub(crate) fn jump(&mut self, i: usize, pos: usize) {
        self.activate(i);
        let dv = &mut self.docs[i];
        let pos = pos.min(dv.doc.rope().len_chars());
        dv.doc.set_sels(Selections::caret(pos));
        dv.view.follow = true;
    }

    pub(crate) fn current_place(&self) -> Option<(PathBuf, usize)> {
        self.active_doc().map(|d| (d.doc.path.clone(), d.doc.sels().primary().head))
    }

    fn go_to_place(&mut self, (path, pos): (PathBuf, usize)) {
        self.open(&path);
        if let Some(i) = self.docs.iter().position(|d| d.doc.path == path) {
            self.jump(i, pos);
        }
    }

    pub fn nav_back(&mut self) {
        let Some(target) = self.back.pop() else { return };
        if let Some(here) = self.current_place() {
            self.forward.push(here);
        }
        self.go_to_place(target);
    }

    pub fn nav_forward(&mut self) {
        let Some(target) = self.forward.pop() else { return };
        if let Some(here) = self.current_place() {
            self.back.push(here);
        }
        self.go_to_place(target);
    }

    /// Ctrl+Alt+L: clang-format on the file or the selected lines, applied as one undo step.
    pub fn reformat(&mut self) {
        let Some(dv) = self.active_doc() else { return };
        if !crate::lsp::lsp_doc(dv) {
            self.set_status("Formatieren gibt es nur für C-Dateien");
            return;
        }
        let rope = dv.doc.rope();
        let p = dv.doc.sels().primary();
        let range = (!p.is_empty()).then(|| (rope.char_to_byte(p.from()), rope.char_to_byte(p.to())));
        let style = crate::format::style_arg(&dv.doc.path, &self.config.format.style, &self.settings);
        let result = crate::format::run(&self.config.format.command, &style, &dv.doc.path, &rope.to_string(), range);
        let repls = match result {
            Ok(r) => r,
            Err(e) => return self.set_error(e),
        };
        let Some(changes) = self.active_doc().and_then(|dv| replacement_changes(dv.doc.rope(), repls)) else {
            return self.set_error("clang-format: Antwort passt nicht zur Datei");
        };
        if changes.is_empty() {
            self.set_status("Bereits formatiert");
            return;
        }
        let Some(dv) = self.docs.get_mut(self.active) else { return };
        let tx = Transaction::new(dv.doc.rope(), changes);
        let sels = dv
            .doc
            .sels()
            .map(|s| Selection::new(tx.map_pos(s.anchor, Assoc::Before), tx.map_pos(s.head, Assoc::Before)));
        // Formatting moves text around fields: end a live-template session.
        dv.template = None;
        match dv.doc.apply(Edit::new(tx, sels)) {
            Ok(()) => {
                dv.last_edit = Some(Instant::now());
                dv.view.follow = true;
            }
            Err(r) => self.set_error(format!("Schreibgeschützt: {}", r.0)),
        }
    }

    /// Asks clangd for the syntax ranges around `pos` (the answer is used by the next Ctrl+W).
    pub fn request_selection_ranges(&mut self, pos: usize) {
        let Some(dv) = self.active_doc() else { return };
        if !crate::lsp::lsp_doc(dv) {
            return;
        }
        let rope = dv.doc.rope();
        let params =
            json!({"textDocument": {"uri": path_to_uri(&dv.doc.path)}, "positions": [pos_json(to_lsp(rope, pos))]});
        let pending = Pending::SelectionRange { doc: dv.doc.path.clone(), version: dv.doc.version(), pos };
        self.lsp.sync(&self.docs);
        let _ = self.lsp.request("textDocument/selectionRange", params, pending);
    }

    pub(crate) fn on_selection_range(&mut self, result: Value, doc: PathBuf, version: u64, pos: usize) {
        let Some(dv) = self.docs.iter_mut().find(|d| d.doc.path == doc) else { return };
        if dv.doc.version() != version {
            return;
        }
        let rope = dv.doc.rope();
        let ranges =
            parse_selection_ranges(&result).into_iter().map(|r| (from_lsp(rope, r.0), from_lsp(rope, r.1))).collect();
        dv.lsp_ranges = Some((version, pos, ranges));
    }

    fn on_response(&mut self, id: u64, p: Pending, r: Result<Value, String>) {
        let v = match r {
            Ok(v) => v,
            Err(e) => {
                match p {
                    Pending::PrepareRename { .. } | Pending::Rename { .. } => {
                        self.set_error(format!("Umbenennen nicht möglich: {e}"))
                    }
                    // No places: the dialog asks clangd's rename directly.
                    Pending::InplaceRename { old, from, version } => {
                        self.on_inplace_references(Value::Null, old, from, version)
                    }
                    Pending::CodeActions { .. } => self.set_error(format!("Aktion fehlgeschlagen: {e}")),
                    Pending::Command => self.set_error(format!("Aktion fehlgeschlagen: {e}")),
                    Pending::Structure { doc, version } => self.on_structure(Value::Null, doc, version),
                    Pending::Semantic { doc, .. } => {
                        if let Some(dv) = self.docs.iter_mut().find(|d| d.doc.path == doc) {
                            dv.sem_asked = None;
                        }
                    }
                    _ => {}
                }
                return;
            }
        };
        match p {
            Pending::Completion => self.on_completion(id, v),
            Pending::Signature => self.on_signature(id, v),
            Pending::Hover { word, doc, head, version } => self.on_hover(v, word, (doc, head, version)),
            Pending::Definition { from } => self.on_definition(v, from),
            Pending::References { word, from } => self.on_references(v, word, from),
            Pending::PrepareRename { word, from } => self.on_prepare_rename(v, word, from),
            Pending::InplaceRename { old, from, version } => self.on_inplace_references(v, old, from, version),
            Pending::Rename { versions } => self.on_rename(v, versions),
            Pending::CodeActions { from, version } => self.on_code_actions(v, from, version),
            Pending::Semantic { doc, version } => self.on_semantic(v, doc, version),
            Pending::SelectionRange { doc, version, pos } => self.on_selection_range(v, doc, version, pos),
            Pending::Structure { doc, version } => self.on_structure(v, doc, version),
            Pending::Command | Pending::Initialize => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overstrike_and_ansi_removed() {
        assert_eq!(strip_overstrike("p\u{8}pr\u{8}ri\u{8}i"), "pri");
        assert_eq!(strip_overstrike("_\u{8}a\u{1b}[1mb\u{1b}[0m"), "ab");
    }

    #[test]
    fn man_page_for_printf_when_available() {
        if std::process::Command::new("man")
            .arg("-w")
            .arg("3")
            .arg("printf")
            .output()
            .map_or(true, |o| !o.status.success())
        {
            eprintln!("man 3 printf fehlt – Test übersprungen");
            return;
        }
        let lines = man_page("printf").unwrap();
        assert!(lines.iter().any(|l| l.contains("printf")));
        assert!(man_page("rm -rf").is_none(), "only identifiers are passed to man");
    }
}
