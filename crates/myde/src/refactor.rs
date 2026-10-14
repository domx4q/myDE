//! Language-server refactorings across files (impl App): workspace edits, usages, rename, code actions.

use crate::app::App;
use crate::lsp::Pending;
use crate::overlay::RenameState;
use crate::overlay::{Overlay, PickKind, PickState};
use myde_core::text::{last_line, line_string, word_at};
use myde_core::{Assoc, Edit, Selection, Transaction};
use myde_lsp::protocol::{CodeAction, parse_code_actions};
use myde_lsp::protocol::{FileEdits, edits_to_changes};
use myde_lsp::protocol::{LspPos, from_lsp, parse_locations, path_to_uri, pos_json, to_lsp};
use myde_lsp::protocol::{parse_prepare_rename, parse_workspace_edit};
use myde_lsp::serde_json::{Value, json};
use myde_tui::field::TextField;
use myde_tui::input;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use std::collections::HashMap;
use std::path::Path;
use std::path::PathBuf;
use std::time::Instant;

impl App {
    fn doc_index_or_open(&mut self, path: &Path) -> Option<usize> {
        if let Some(i) = self.docs.iter().position(|d| d.doc.path == path) {
            return Some(i);
        }
        self.open(path);
        self.docs.iter().position(|d| d.doc.path == path)
    }

    /// Applies a `WorkspaceEdit`. Files that are not open become tabs first, so autosave, journal
    /// and Local History protect them; each file gets one undo step. If any file cannot be edited,
    /// nothing changes. Returns the number of changed places.
    pub fn apply_workspace_edit(&mut self, edit: &[FileEdits]) -> Result<usize, String> {
        let back = self.active_doc().map(|d| d.doc.path.clone());
        let mut targets = Vec::new();
        let mut error = None;
        for (path, edits) in edit.iter().filter(|(_, e)| !e.is_empty()) {
            match self.doc_index_or_open(path) {
                Some(i) if self.docs[i].doc.read_only.is_some() => {
                    error.get_or_insert(format!("{} ist schreibgeschützt – nichts geändert", self.docs[i].title()));
                }
                Some(i) => targets.push((i, edits)),
                None => {
                    error.get_or_insert(format!("{} konnte nicht geöffnet werden – nichts geändert", path.display()));
                }
            }
        }
        if let Some(p) = back
            && let Some(i) = self.docs.iter().position(|d| d.doc.path == p)
        {
            self.activate(i);
        }
        if let Some(e) = error {
            return Err(e);
        }
        let mut count = 0;
        for (i, edits) in targets {
            let dv = &mut self.docs[i];
            let changes = edits_to_changes(dv.doc.rope(), edits);
            count += changes.len();
            let tx = Transaction::new(dv.doc.rope(), changes);
            let sels = dv
                .doc
                .sels()
                .map(|s| Selection::new(tx.map_pos(s.anchor, Assoc::Before), tx.map_pos(s.head, Assoc::Before)));
            // Text moves around template fields: end a live-template session.
            dv.template = None;
            if dv.doc.apply(Edit::new(tx, sels)).is_ok() {
                dv.last_edit = Some(Instant::now());
                dv.view.follow = true;
            }
        }
        Ok(count)
    }
}

impl App {
    /// `FindUsages` / `ShowUsages`: all references of the symbol at the caret.
    pub fn find_usages(&mut self) {
        let Some(dv) = self.active_doc() else { return };
        let rope = dv.doc.rope();
        let head = dv.doc.sels().primary().head;
        let (a, b) = word_at(rope, head);
        let word = rope.slice(a..b).to_string();
        let params = json!({"textDocument": {"uri": path_to_uri(&dv.doc.path)}, "position": pos_json(to_lsp(rope, head)),
                            "context": {"includeDeclaration": true}});
        let pending = Pending::References { word, from: (dv.doc.path.clone(), head) };
        self.lsp.sync(&self.docs);
        if self.lsp.request("textDocument/references", params, pending).is_none() {
            self.set_status("clangd nicht bereit");
        }
    }

    pub(crate) fn on_references(&mut self, result: Value, word: String, from: (PathBuf, usize)) {
        if self.current_place().as_ref() != Some(&from) || !matches!(self.overlay, Overlay::None) {
            return; // the user moved on or a dialog is open
        }
        let mut locs: Vec<(PathBuf, LspPos)> = parse_locations(&result).into_iter().map(|(p, r)| (p, r.0)).collect();
        if locs.is_empty() {
            self.set_status(format!("Keine Verwendungen von „{word}“ gefunden"));
            return;
        }
        locs.sort();
        let mut files: HashMap<PathBuf, Vec<String>> = HashMap::new();
        let rows = locs.iter().map(|(p, pos)| self.usage_row(&mut files, p, *pos)).collect();
        let title = format!("Verwendungen von „{word}“ ({})", locs.len());
        self.overlay = Overlay::Pick(PickState { title, rows, selected: 0, kind: PickKind::Usages(locs) });
    }

    /// `a.c:12  int total = add(1, 2);` – open documents first, else the file on disk.
    fn usage_row(&self, files: &mut HashMap<PathBuf, Vec<String>>, path: &Path, (line, _): LspPos) -> String {
        let name = path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned());
        let text = match self.docs.iter().find(|d| d.doc.path == path) {
            Some(dv) => line_string(dv.doc.rope(), (line as usize).min(last_line(dv.doc.rope()))),
            None => files
                .entry(path.to_path_buf())
                .or_insert_with(|| {
                    std::fs::read_to_string(path).unwrap_or_default().lines().map(str::to_string).collect()
                })
                .get(line as usize)
                .cloned()
                .unwrap_or_default(),
        };
        format!("{name}:{}  {}", line + 1, text.trim())
    }

    /// Jumps to an LSP place (opening the file if needed); the old place goes on the Back stack.
    pub(crate) fn go_to_lsp_place(&mut self, path: PathBuf, pos: LspPos) {
        let here = self.current_place();
        self.open(&path);
        let Some(i) = self.docs.iter().position(|d| d.doc.path == path) else { return };
        if let Some(h) = here {
            self.back.push(h);
            self.forward.clear();
        }
        let p = from_lsp(self.docs[i].doc.rope(), pos);
        self.jump(i, p);
    }

    /// Keys of a choice list: arrows, Enter chooses, Esc closes; everything else is swallowed.
    pub(crate) fn pick_key(&mut self, k: &KeyEvent) -> bool {
        let Overlay::Pick(p) = &mut self.overlay else { return false };
        let last = p.rows.len().saturating_sub(1);
        match k.code {
            KeyCode::Up => p.selected = p.selected.checked_sub(1).unwrap_or(last),
            KeyCode::Down => p.selected = if p.selected >= last { 0 } else { p.selected + 1 },
            KeyCode::PageUp => p.selected = p.selected.saturating_sub(10),
            KeyCode::PageDown => p.selected = (p.selected + 10).min(last),
            KeyCode::Home => p.selected = 0,
            KeyCode::End => p.selected = last,
            KeyCode::Esc => self.overlay = Overlay::None,
            KeyCode::Enter => {
                if let Overlay::Pick(p) = std::mem::replace(&mut self.overlay, Overlay::None) {
                    self.choose(p);
                }
            }
            _ => {}
        }
        true
    }

    fn choose(&mut self, p: PickState) {
        match p.kind {
            PickKind::Usages(list) => {
                if let Some((path, pos)) = list.get(p.selected).cloned() {
                    self.go_to_lsp_place(path, pos);
                }
            }
            PickKind::Actions(list) => {
                if let Some(a) = list.get(p.selected).cloned() {
                    self.run_code_action(a);
                }
            }
        }
    }
}

impl App {
    /// `RenameElement` (Shift+F6): asks the server whether and what can be renamed here.
    pub fn rename(&mut self) {
        let Some(dv) = self.active_doc() else { return };
        let rope = dv.doc.rope();
        let head = dv.doc.sels().primary().head;
        let (a, b) = word_at(rope, head);
        let word = rope.slice(a..b).to_string();
        let params =
            json!({"textDocument": {"uri": path_to_uri(&dv.doc.path)}, "position": pos_json(to_lsp(rope, head))});
        let pending = Pending::PrepareRename { word, from: (dv.doc.path.clone(), head) };
        self.lsp.sync(&self.docs);
        if self.lsp.request("textDocument/prepareRename", params, pending).is_none() {
            self.set_status("clangd nicht bereit");
        }
    }

    pub(crate) fn on_prepare_rename(&mut self, result: Value, word: String, from: (PathBuf, usize)) {
        if self.current_place().as_ref() != Some(&from) || !matches!(self.overlay, Overlay::None) {
            return;
        }
        let Some((range, placeholder)) = parse_prepare_rename(&result) else {
            self.set_status("Hier gibt es nichts umzubenennen");
            return;
        };
        let in_range = range.and_then(|r| {
            let rope = self.active_doc()?.doc.rope();
            let (a, b) = (from_lsp(rope, r.0), from_lsp(rope, r.1));
            Some(rope.slice(a..b.max(a)).to_string())
        });
        let old = placeholder.or(in_range).filter(|s| !s.is_empty()).unwrap_or(word);
        self.overlay = Overlay::Rename(RenameState { field: TextField::new(&old), doc: from.0, pos: from.1, old });
    }

    pub(crate) fn rename_key(&mut self, k: &KeyEvent) -> bool {
        let Overlay::Rename(st) = &mut self.overlay else { return false };
        match k.code {
            KeyCode::Esc => self.overlay = Overlay::None,
            KeyCode::Enter => {
                if let Overlay::Rename(st) = std::mem::replace(&mut self.overlay, Overlay::None) {
                    self.submit_rename(st);
                }
            }
            _ => {
                if let Some(fk) = input::field_key(k) {
                    st.field.apply(fk);
                }
            }
        }
        true
    }

    fn submit_rename(&mut self, st: RenameState) {
        let name = st.field.text.trim().to_string();
        if name == st.old {
            return;
        }
        let valid = name.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        if !valid {
            self.set_error(format!("„{name}“ ist kein gültiger C-Bezeichner"));
            return;
        }
        let Some(dv) = self.docs.iter().find(|d| d.doc.path == st.doc) else { return };
        let params = json!({"textDocument": {"uri": path_to_uri(&st.doc)}, "position": pos_json(to_lsp(dv.doc.rope(), st.pos)),
                            "newName": name});
        let versions = self.docs.iter().map(|d| (d.doc.path.clone(), d.doc.version())).collect();
        self.lsp.sync(&self.docs);
        if self.lsp.request("textDocument/rename", params, Pending::Rename { versions }).is_none() {
            self.set_status("clangd nicht bereit");
        }
    }

    pub(crate) fn on_rename(&mut self, result: Value, versions: Vec<(PathBuf, u64)>) {
        let stale = versions.iter().any(|(p, v)| self.docs.iter().any(|d| d.doc.path == *p && d.doc.version() != *v));
        if stale {
            self.set_error("Dateien wurden inzwischen geändert – bitte erneut umbenennen");
            return;
        }
        let edit = parse_workspace_edit(&result);
        if edit.iter().all(|(_, e)| e.is_empty()) {
            self.set_status("Nichts umbenannt");
            return;
        }
        let files = edit.iter().filter(|(_, e)| !e.is_empty()).count();
        match self.apply_workspace_edit(&edit) {
            Ok(n) => self.set_status(format!("{n} Stellen in {files} Dateien umbenannt")),
            Err(e) => self.set_error(e),
        }
    }
}

impl App {
    /// `ShowIntentionActions` (Alt+Enter): fixes for diagnostics on the caret line and refactorings.
    pub fn show_intentions(&mut self) {
        let Some(dv) = self.active_doc() else { return };
        let rope = dv.doc.rope();
        let p = dv.doc.sels().primary();
        let len = rope.len_chars();
        let line = rope.char_to_line(p.head);
        let diags: Vec<Value> = dv
            .diags
            .iter()
            .filter(|d| rope.char_to_line(d.from.min(len)) <= line && line <= rope.char_to_line(d.to.min(len)))
            .map(|d| d.lsp.clone())
            .collect();
        let range = json!({"start": pos_json(to_lsp(rope, p.from())), "end": pos_json(to_lsp(rope, p.to()))});
        let params = json!({"textDocument": {"uri": path_to_uri(&dv.doc.path)}, "range": range, "context": {"diagnostics": diags}});
        let pending = Pending::CodeActions { from: (dv.doc.path.clone(), p.head), version: dv.doc.version() };
        self.lsp.sync(&self.docs);
        if self.lsp.request("textDocument/codeAction", params, pending).is_none() {
            self.set_status("clangd nicht bereit");
        }
    }

    pub(crate) fn on_code_actions(&mut self, result: Value, from: (PathBuf, usize), version: u64) {
        let here = self.active_doc().map(|d| (d.doc.path.clone(), d.doc.sels().primary().head, d.doc.version()));
        if here != Some((from.0, from.1, version)) || !matches!(self.overlay, Overlay::None) {
            return; // the user moved on or typed
        }
        let actions = parse_code_actions(&result);
        if actions.is_empty() {
            self.set_status("Keine Aktionen verfügbar");
            return;
        }
        let rows = actions.iter().map(|a| a.title.clone()).collect();
        self.overlay =
            Overlay::Pick(PickState { title: "Aktionen".into(), rows, selected: 0, kind: PickKind::Actions(actions) });
    }

    /// Applies the action's edit, then runs its command on the server (whose edits come back as applyEdit).
    pub fn run_code_action(&mut self, a: CodeAction) {
        if !a.edit.is_empty() {
            if let Err(e) = self.apply_workspace_edit(&a.edit) {
                self.set_error(e);
                return;
            }
            self.set_status(a.title.clone());
        }
        if let Some(cmd) = a.command {
            self.command_versions = Some(self.docs.iter().map(|d| (d.doc.path.clone(), d.doc.version())).collect());
            self.lsp.sync(&self.docs);
            if self.lsp.request("workspace/executeCommand", cmd, Pending::Command).is_none() {
                self.set_status("clangd nicht bereit");
            }
        }
    }
}
