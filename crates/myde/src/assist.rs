//! Language features on top of the language server (impl App).

use crate::app::App;
use crate::docview::Diag;
use crate::lsp::Pending;
use crate::overlay::Overlay;
use myde_core::textpos::{Enc, from_lsp_in, to_lsp_in};
use myde_lsp::LspEvent;
use myde_lsp::protocol::parse_selection_ranges;
use myde_lsp::protocol::{parse_diagnostics, parse_hover, path_to_uri, pos_json};
use myde_lsp::protocol::{parse_locations, parse_workspace_edit};
use myde_lsp::serde_json::Value;
use myde_lsp::serde_json::json;
use std::path::PathBuf;

impl App {
    /// Action „Sprachserver neu starten“ for the language of the active file.
    pub(crate) fn restart_language_server(&mut self) {
        let lang = self.active_doc().filter(|d| crate::lsp::lsp_doc(d)).map(|d| d.doc.lang.id);
        match lang.and_then(|l| self.lsp.restart_lang(l)) {
            Some(name) => self.set_status(format!("{name} startet neu")),
            None => self.set_status("Für diese Datei ist kein Sprachserver eingerichtet"),
        }
    }

    /// Processes all pending language server messages. Call once per event-loop round.
    pub fn poll_lsp(&mut self) {
        while let Some(ev) = self.lsp.poll() {
            match ev {
                LspEvent::Notification { method, params } => self.on_notification(&method, &params),
                LspEvent::Request { id, method, mut params } if method == "workspace/applyEdit" => {
                    self.lsp.tab_uris(&mut params);
                    // clangd sends tweak edits without versions: refuse them once the user typed on.
                    let changed = |v: &Vec<(PathBuf, u64)>| {
                        v.iter().any(|(p, ver)| self.docs.iter().any(|d| d.doc.path == *p && d.doc.version() != *ver))
                    };
                    // The versions belong to this edit, whichever arrives first: edit or command reply.
                    let Some(versions) = self.command_versions.take() else {
                        // Unasked (no command of the user runs): no text the edit was made for.
                        self.lsp.respond(id, json!({"applied": false, "failureReason": "no command pending"}));
                        continue;
                    };
                    if changed(&versions) {
                        self.set_error("Datei wurde inzwischen geändert – Aktion verworfen");
                        self.lsp.respond(id, json!({"applied": false, "failureReason": "document changed"}));
                        continue;
                    }
                    let result = parse_workspace_edit(&params["edit"])
                        .map_err(|e| format!("Aktion verworfen: {e}"))
                        .and_then(|edit| self.apply_server_edit(&edit));
                    if let Err(e) = &result {
                        self.set_error(e.clone());
                    }
                    if std::mem::take(&mut self.rename_after_edit) && result.is_ok() {
                        self.rename_placeholder();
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
        self.drop_lost_requests();
    }

    fn on_notification(&mut self, method: &str, params: &Value) {
        if method == "textDocument/publishDiagnostics" {
            self.on_diagnostics(params);
        }
    }

    fn on_diagnostics(&mut self, params: &Value) {
        let Some((path, list)) = parse_diagnostics(params) else { return };
        let enc = self.lsp.enc_of(&path);
        // Not for a hex view of the file: its places are no source places.
        let Some(dv) = self.docs.iter_mut().find(|d| d.doc.path == path && d.hex.is_none()) else { return };
        // Late ones for an older text: their places no longer fit (the current ones follow).
        if params["version"].as_u64().is_some_and(|v| v != dv.doc.version()) {
            return;
        }
        let rope = dv.doc.rope();
        let mut diags: Vec<Diag> = list
            .into_iter()
            .map(|d| {
                // pylsp passes on pyflakes' columns, which count bytes.
                let enc = if d.raw["source"] == "pyflakes" { Enc::Utf8 } else { enc };
                let from = from_lsp_in(rope, d.range.0, enc);
                Diag {
                    from,
                    to: from_lsp_in(rope, d.range.1, enc).max(from),
                    severity: d.severity,
                    message: d.message,
                    lsp: d.raw,
                }
            })
            .collect();
        diags.sort_by_key(|d| (d.from, d.severity));
        dv.diags = diags;
    }

    pub(crate) fn on_hover(
        &mut self,
        result: Value,
        word: String,
        at: (PathBuf, usize, u64),
        inspected: Option<String>,
    ) {
        let here = self.active_doc().map(|d| (d.doc.path.clone(), d.doc.sels().primary().head, d.doc.version()));
        if here != Some(at) {
            return; // the user moved on
        }
        if let Some(title) = inspected {
            return self.hover_below_inspector(parse_hover(&result), &title);
        }
        if !matches!(self.overlay, Overlay::None) {
            return; // a dialog is open
        }
        self.show_doc(parse_hover(&result), &word);
    }

    pub fn goto_declaration(&mut self) {
        let Some(dv) = self.active_doc() else { return };
        let head = dv.doc.sels().primary().head;
        let from = (dv.doc.path.clone(), head);
        let enc = self.lsp.enc_of(&from.0);
        let params = json!({"textDocument": {"uri": path_to_uri(&from.0)},
                            "position": pos_json(to_lsp_in(dv.doc.rope(), head, enc))});
        self.lsp.sync(&self.docs);
        if self.lsp.request("textDocument/definition", params, Pending::Definition { from }).is_none() {
            self.goto_declaration_offline();
        }
    }

    /// Ctrl+Shift+B: to the declaration of the type of the name at the caret.
    pub fn goto_type_declaration(&mut self) {
        let Some(dv) = self.active_doc() else { return };
        let path = dv.doc.path.clone();
        match self.lsp.type_definition_for(&path) {
            None => {
                return self.set_status(format!("{} – Zur Typdeklaration braucht den Sprachserver", self.not_ready()));
            }
            Some(false) => return self.set_status(format!("{} kennt keine Typdeklaration", self.lsp.name_for(&path))),
            Some(true) => {}
        }
        let head = dv.doc.sels().primary().head;
        let enc = self.lsp.enc_of(&path);
        let params = json!({"textDocument": {"uri": path_to_uri(&path)},
                            "position": pos_json(to_lsp_in(dv.doc.rope(), head, enc))});
        self.lsp.sync(&self.docs);
        let _ = self.lsp.request("textDocument/typeDefinition", params, Pending::TypeDefinition { from: (path, head) });
    }

    pub(crate) fn on_type_definition(&mut self, result: Value, from: (PathBuf, usize)) {
        if parse_locations(&result).is_empty() {
            let here = self.active_doc().map(|d| (d.doc.path.clone(), d.doc.sels().primary().head));
            if here.as_ref() == Some(&from) {
                self.set_status("Keine Typdeklaration gefunden");
            }
            return;
        }
        self.on_definition(result, from);
    }

    pub(crate) fn on_definition(&mut self, result: Value, from: (PathBuf, usize)) {
        let here = self.active_doc().map(|d| (d.doc.path.clone(), d.doc.sels().primary().head));
        if here.as_ref() != Some(&from) {
            return; // the user moved on meanwhile
        }
        // clangd knows nothing (e.g. a file outside the build): the own scanner may.
        let Some((path, range)) = parse_locations(&result).into_iter().next() else {
            return self.goto_declaration_offline();
        };
        // clangd knows only the prototype while the defining file was never open.
        if let Some((file, at)) = self.definition_of_prototype(&path, range.0, &from) {
            return self.go_to_place_in(file, at, myde_core::textpos::Enc::Utf32);
        }
        self.open(&path);
        let Some(i) = self.docs.iter().position(|d| d.doc.path == path) else { return };
        let pos = from_lsp_in(self.docs[i].doc.rope(), range.0, self.lsp.enc_of(&path));
        self.push_back(from);
        self.forward.clear();
        self.jump(i, pos);
    }

    /// Asks clangd for the syntax ranges around `pos` (the answer is used by the next Ctrl+W).
    pub fn request_selection_ranges(&mut self, pos: usize) {
        let Some(dv) = self.active_doc() else { return };
        if !crate::lsp::lsp_doc(dv) {
            return;
        }
        let rope = dv.doc.rope();
        let enc = self.lsp.enc_of(&dv.doc.path);
        let params = json!({"textDocument": {"uri": path_to_uri(&dv.doc.path)},
                            "positions": [pos_json(to_lsp_in(rope, pos, enc))]});
        let pending = Pending::SelectionRange { doc: dv.doc.path.clone(), version: dv.doc.version(), pos };
        self.lsp.sync(&self.docs);
        let _ = self.lsp.request("textDocument/selectionRange", params, pending);
    }

    pub(crate) fn on_selection_range(&mut self, result: Value, doc: PathBuf, version: u64, pos: usize) {
        let enc = self.lsp.enc_of(&doc);
        let Some(dv) = self.docs.iter_mut().find(|d| d.doc.path == doc) else { return };
        if dv.doc.version() != version {
            return;
        }
        let rope = dv.doc.rope();
        let ranges = parse_selection_ranges(&result)
            .into_iter()
            .map(|r| (from_lsp_in(rope, r.0, enc), from_lsp_in(rope, r.1, enc)))
            .collect();
        dv.lsp_ranges = Some((version, pos, ranges));
    }

    fn on_response(&mut self, id: u64, p: Pending, r: Result<Value, String>) {
        // The answer to an earlier Shift+F6 (given up with Esc, then pressed again) must not end
        // the rename waiting now, nor drop the keys typed for it.
        if matches!(p, Pending::PrepareRename { .. } | Pending::InplaceRename { .. })
            && self.rename_wait.as_ref().is_some_and(|w| w.id != id)
        {
            return;
        }
        let v = match r {
            Ok(v) => v,
            Err(e) => {
                match p {
                    // Like an empty answer: the popup must not wait for one that came.
                    Pending::Completion => self.on_completion(id, Value::Null),
                    Pending::Signature => self.on_signature(id, Value::Null),
                    // A server that announced renaming but not prepareRename's absence.
                    Pending::PrepareRename { word, from } if e.to_lowercase().contains("method not found") => {
                        self.prepare_rename_unknown(word, from)
                    }
                    // clangd renames no macros, but it knows where they are used.
                    Pending::PrepareRename { word, from }
                        if e.contains("not a supported kind") && self.is_project_macro(&word) =>
                    {
                        self.prepare_rename_unknown(word, from)
                    }
                    Pending::PrepareRename { word, .. } if e.contains("not a supported kind") => {
                        self.drop_rename_wait();
                        self.set_error(format!(
                            "„{word}“ lässt sich nicht umbenennen (Makro außerhalb des Projekts oder Namensraum)"
                        ))
                    }
                    Pending::PrepareRename { .. } | Pending::Rename { .. } => {
                        self.drop_rename_wait();
                        self.set_error(format!("Umbenennen nicht möglich: {e}"))
                    }
                    Pending::InplaceRename { old, from, version, refs } => {
                        self.on_places_refused(&e, old, from, version, refs)
                    }
                    // Like an empty answer ("no identifier found", "content modified"): the key must
                    // not seem dead.
                    Pending::Definition { from } => self.on_definition(Value::Null, from),
                    Pending::TypeDefinition { from } => self.on_type_definition(Value::Null, from),
                    Pending::References { word, from } => self.on_references(Value::Null, word, from),
                    Pending::Hover { word, doc, head, version, inspected } => {
                        self.on_hover(Value::Null, word, (doc, head, version), inspected)
                    }
                    Pending::TypeInfo { from, version } => self.on_type_info(Value::Null, from, version),
                    Pending::CodeActions { .. } => self.set_error(format!("Aktion fehlgeschlagen: {e}")),
                    Pending::Command => {
                        self.rename_after_edit = false;
                        self.set_error(format!("Aktion fehlgeschlagen: {e}"))
                    }
                    Pending::SafeDelete(sd) => self.on_safe_delete(Err(e), *sd),
                    Pending::InlineAst(p) => self.on_inline_ast(Err(e), *p),
                    Pending::ExtractFn(st) => self.on_extract_fn(Err(e), *st),
                    Pending::ChangeSig(f) => self.on_signature_flow(Err(e), *f),
                    // Not again for this version: a failing server would be asked on every tick.
                    Pending::Inlays { doc, version } => {
                        if let Some(dv) = self.docs.iter_mut().find(|d| d.doc.path == doc) {
                            dv.inlay_asked = None;
                            dv.inlay_version = Some(version);
                        }
                    }
                    Pending::PrepareCalls { .. } => self.set_error(format!("Aufrufhierarchie nicht möglich: {e}")),
                    Pending::Calls { incoming, item, generation } => self.on_calls(Err(e), incoming, item, generation),
                    Pending::Extract { .. } => self.set_error(format!("Extrahieren nicht möglich: {e}")),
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
            Pending::Hover { word, doc, head, version, inspected } => {
                self.on_hover(v, word, (doc, head, version), inspected)
            }
            Pending::Definition { from } => self.on_definition(v, from),
            Pending::TypeDefinition { from } => self.on_type_definition(v, from),
            Pending::References { word, from } => self.on_references(v, word, from),
            Pending::PrepareRename { word, from } => self.on_prepare_rename(v, word, from),
            Pending::InplaceRename { old, from, version, refs } => {
                self.on_inplace_references(v, old, from, version, refs)
            }
            Pending::Rename { versions, stamps, sent } => self.on_rename(v, versions, &stamps, sent),
            Pending::CodeActions { from, version } => self.on_code_actions(v, from, version),
            Pending::Extract { from, version } => self.on_extract(v, from, version),
            Pending::PrepareCalls { from } => self.on_prepare_calls(v, from),
            Pending::SafeDelete(sd) => self.on_safe_delete(Ok(v), *sd),
            Pending::ExtractFn(st) => self.on_extract_fn(Ok(v), *st),
            Pending::ChangeSig(f) => self.on_signature_flow(Ok(v), *f),
            Pending::Inlays { doc, version } => self.on_inlays(v, doc, version),
            Pending::Inline { doc, version, head } => self.on_inline(v, (doc, head, version)),
            Pending::InlineAst(p) => self.on_inline_ast(Ok(v), *p),
            Pending::TypeInfo { from, version } => self.on_type_info(v, from, version),
            Pending::Highlight { doc, version, head, pin } => self.on_highlight(v, (doc, head, version), pin),
            Pending::Imports { doc, version, count } => self.on_imports(v, doc, version, count),
            Pending::Calls { incoming, item, generation } => self.on_calls(Ok(v), incoming, item, generation),
            Pending::Semantic { doc, version } => self.on_semantic(v, doc, version),
            Pending::SelectionRange { doc, version, pos } => self.on_selection_range(v, doc, version, pos),
            Pending::Structure { doc, version } => self.on_structure(v, doc, version),
            // `ReadFile` stays inside lsp.rs.
            Pending::Command | Pending::Initialize | Pending::ReadFile(_) => {}
        }
    }
}
