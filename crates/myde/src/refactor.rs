//! Language-server refactorings across files (impl App): workspace edits, usages, rename, code actions.

use crate::app::App;
use crate::docview::{DocView, InplaceRename};
use crate::fields::place_text;
use crate::lsp::{Pending, Stamp};
use crate::overlay::RenameState;
use crate::overlay::{Overlay, PickKind, PickState};
use myde_core::template::Session;
use myde_core::text::{last_line, line_string, word_at};
use myde_core::textpos::{edits_to_changes_in, from_lsp_in, to_lsp_in};
use myde_core::{Assoc, Change, Edit, Rope, Selection, Selections, Transaction};
use myde_lsp::protocol::FileEdits;
use myde_lsp::protocol::{CodeAction, parse_code_actions};
use myde_lsp::protocol::{LspPos, LspRange, parse_locations, path_to_uri, pos_json};
use myde_lsp::protocol::{parse_prepare_rename, parse_workspace_edit};
use myde_lsp::serde_json::{Value, json};
use myde_tui::field::TextField;
use myde_tui::input;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use std::collections::HashMap;
use std::path::Path;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

/// Longest wait for the server's answers to Shift+F6 before the keys typed meanwhile are dropped.
const RENAME_WAIT: Duration = Duration::from_secs(15);
/// Keys kept while waiting (a name, Enter; more is a stuck key).
const RENAME_KEYS: usize = 200;
const RENAME_WAIT_TEXT: &str = "Umbenennen: warte auf den Sprachserver … (Esc bricht ab)";

/// Shift+F6 asked the server (`prepareRename`, then `references`); typing must not edit the name
/// before the rename starts, or the late answer no longer fits and only the caret's word changes.
pub struct RenameWait {
    /// The request waited for.
    pub(crate) id: u64,
    keys: Vec<KeyEvent>,
    since: Instant,
}

/// The name the server renames to before the user has typed one (nothing of it is applied).
const PROBE: &str = "mydeProbe";

/// Languages where one word can name a field and a variable (`P { x }`, `{ x }`): replacing it as
/// a reference would rename both. The server's rename writes `x: new` there.
fn has_shorthand(path: &Path) -> bool {
    matches!(myde_core::Lang::from_path(path).id, "rust" | "javascript" | "typescript")
}

/// The places of the name from `references` or from a rename to `PROBE`; `None` when that rename
/// writes more than the name somewhere: then only the server can do it.
fn rename_places(result: &Value) -> Option<Vec<(PathBuf, LspRange)>> {
    if result.get("changes").or(result.get("documentChanges")).is_none() {
        return Some(parse_locations(result));
    }
    // A malformed answer: the dialog asks the server again and reports it there.
    let edits = parse_workspace_edit(result).ok()?;
    let edits = edits.into_iter().flat_map(|(p, e)| e.into_iter().map(move |e| (p.clone(), e)));
    edits.map(|(p, (range, text))| (text == PROBE).then_some((p, range))).collect()
}

/// "3 Stellen in 2 Dateien umbenannt", singular where it is one.
fn renamed_text(places: usize, files: usize) -> String {
    let p = if places == 1 { "1 Stelle".to_string() } else { format!("{places} Stellen") };
    let f = if files == 1 { "1 Datei".to_string() } else { format!("{files} Dateien") };
    format!("{p} in {f} umbenannt")
}

impl App {
    fn doc_index_or_open(&mut self, path: &Path) -> Option<usize> {
        // Tabs hold cleaned paths (`open` cleans them too).
        let path = myde_core::paths::clean(path);
        if let Some(i) = self.docs.iter().position(|d| d.doc.path == path) {
            return Some(i);
        }
        // The edit is meant for text the server saw: a missing file is not created.
        if !path.is_file() {
            return None;
        }
        self.open(&path);
        self.docs.iter().position(|d| d.doc.path == path)
    }

    /// Applies a `WorkspaceEdit`. Files that are not open become tabs first, so autosave, journal
    /// and Local History protect them; each file gets one undo step. If any file cannot be edited,
    /// nothing changes. Returns the number of changed places.
    pub fn apply_workspace_edit(&mut self, edit: &[FileEdits]) -> Result<usize, String> {
        self.apply_edits(edit, false)
    }

    /// Like `apply_workspace_edit` for a code action's edit: clangd formats the lines it touches
    /// in its own fallback style (LLVM, 2 spaces), so those lines get the project style again.
    pub(crate) fn apply_server_edit(&mut self, edit: &[FileEdits]) -> Result<usize, String> {
        self.apply_edits(edit, true)
    }

    fn apply_edits(&mut self, edit: &[FileEdits], restyle: bool) -> Result<usize, String> {
        let back = self.active_doc().map(|d| d.doc.path.clone());
        let mut targets: Vec<(usize, &Vec<(LspRange, String)>)> = Vec::new();
        let mut error = None;
        for (path, edits) in edit.iter().filter(|(_, e)| !e.is_empty()) {
            match self.doc_index_or_open(path) {
                Some(i) if self.docs[i].doc.read_only.is_some() => {
                    error.get_or_insert(format!("{} ist schreibgeschützt – nichts geändert", self.docs[i].title()));
                }
                // Each list is relative to the same text: one after the other would miss.
                Some(i) if targets.iter().any(|t| t.0 == i) => {
                    error.get_or_insert(format!("{} wird mehrfach geändert – nichts geändert", self.docs[i].title()));
                }
                Some(i) => targets.push((i, edits)),
                None => {
                    error.get_or_insert(format!("{} konnte nicht geöffnet werden – nichts geändert", path.display()));
                }
            }
        }
        if let Some(p) = back {
            if let Some(i) = self.docs.iter().position(|d| d.doc.path == p) {
                self.activate(i);
            }
        }
        if let Some(e) = error {
            return Err(e);
        }
        let mut planned = Vec::new();
        for (i, edits) in targets {
            let enc = self.lsp.enc_of(&self.docs[i].doc.path);
            let Some(changes) = edits_to_changes_in(self.docs[i].doc.rope(), edits, enc) else {
                return Err(format!("Änderungen an {} passen nicht zum Text – nichts geändert", self.docs[i].title()));
            };
            planned.push((i, changes));
        }
        let mut count = 0;
        for (i, changes) in planned {
            count += changes.len();
            let changes = if restyle { self.restyled(i, changes) } else { changes };
            let dv = &mut self.docs[i];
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
    /// `changes` to C/C++ tab `i` plus clang-format (project style) on the lines they touch, as
    /// one change. Without a formatter or on its error: `changes` unchanged.
    #[cfg(feature = "format")]
    fn restyled(&self, i: usize, changes: Vec<Change>) -> Vec<Change> {
        let dv = &self.docs[i];
        if !matches!(dv.doc.lang.id, "c" | "cpp") || changes.is_empty() {
            return changes;
        }
        let old = dv.doc.rope();
        let tx = Transaction::new(old, changes.clone());
        let mut new = old.clone();
        tx.apply(&mut new);
        // Lines with new text; removing whole lines touches none.
        let whole_lines = |c: &Change| {
            c.text.is_empty() && [c.from, c.to].iter().all(|&p| old.line_to_char(old.char_to_line(p)) == p)
        };
        let touched: Vec<(usize, usize)> = changes
            .iter()
            .filter(|c| !whole_lines(c))
            .map(|c| {
                let a = tx.map_pos(c.from, Assoc::Before);
                let b = a + c.text.chars().count();
                // New text ending in a line break leaves the next line alone.
                let b = if b > a && new.line_to_char(new.char_to_line(b)) == b { b - 1 } else { b };
                (new.char_to_line(a), new.char_to_line(b))
            })
            .collect();
        if touched.is_empty() {
            return changes;
        }
        let lines: Vec<(usize, usize)> = touched.iter().map(|&(a, b)| (a + 1, b + 1)).collect();
        let style = crate::format::style_arg(&dv.doc.path, &self.config.format.style, &dv.settings(&self.settings));
        let Ok(repls) =
            crate::format::run_lines(&self.config.format.command, &style, &dv.doc.path, &new.to_string(), &lines)
        else {
            return changes;
        };
        let Some(fixes) = crate::format::replacement_changes(&new, repls).filter(|f| !f.is_empty()) else {
            return changes;
        };
        Transaction::new(&new, fixes).apply(&mut new);
        // Line blocks from the old to the new text: carets on other lines keep their place.
        let (old, new) = (old.to_string(), new.to_string());
        myde_core::diff::hunks(&new, &old)
            .iter()
            .map(|h| {
                let (from, to, text) = myde_core::diff::rollback(&new, &old, h);
                Change { from, to, text }
            })
            .collect()
    }

    #[cfg(not(feature = "format"))]
    fn restyled(&self, _i: usize, changes: Vec<Change>) -> Vec<Change> {
        changes
    }

    pub fn find_usages(&mut self) {
        let Some(dv) = self.active_doc() else { return };
        let rope = dv.doc.rope();
        let head = dv.doc.sels().primary().head;
        let (a, b) = word_at(rope, head);
        let word = rope.slice(a..b).to_string();
        let pos = to_lsp_in(rope, head, self.lsp.enc_of(&dv.doc.path));
        let params = json!({"textDocument": {"uri": path_to_uri(&dv.doc.path)}, "position": pos_json(pos),
                            "context": {"includeDeclaration": true}});
        let path = dv.doc.path.clone();
        let files = self.unread_files(&path, &word);
        let pending = Pending::References { word, from: (path.clone(), head) };
        self.lsp.sync(&self.docs);
        if self.lsp.request_reading(&path, files, "textDocument/references", params, pending).is_none() {
            self.set_status(self.not_ready());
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
        let rows = self.usage_rows(&locs);
        let title = format!("Verwendungen von „{word}“ ({})", locs.len());
        self.overlay = Overlay::Pick(PickState { title, rows, selected: 0, kind: PickKind::Usages(locs) });
    }

    /// Rows of a usage list.
    pub(crate) fn usage_rows(&self, locs: &[(PathBuf, LspPos)]) -> Vec<String> {
        let mut files: HashMap<PathBuf, Vec<String>> = HashMap::new();
        locs.iter().map(|(p, pos)| self.usage_row(&mut files, p, *pos)).collect()
    }

    /// `a.c:12  int total = add(1, 2);` – open documents first, else the file on disk.
    fn usage_row(&self, files: &mut HashMap<PathBuf, Vec<String>>, path: &Path, (line, _): LspPos) -> String {
        let name = path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned());
        // A hex view shows a dump: its file on disk then.
        let text = match self.docs.iter().find(|d| d.doc.path == path && d.hex.is_none()) {
            Some(dv) => line_string(dv.doc.rope(), (line as usize).min(last_line(dv.doc.rope()))),
            None => files
                .entry(path.to_path_buf())
                .or_insert_with(|| {
                    // Latin-1 files too, as the editor opens them; never more than an editor would load.
                    let text = crate::places::file_text(path, myde_core::fileio::MAX_EDITABLE).unwrap_or_default();
                    text.lines().map(str::to_string).collect()
                })
                .get(line as usize)
                .cloned()
                .unwrap_or_default(),
        };
        format!("{name}:{}  {}", u64::from(line) + 1, text.trim())
    }
}

impl App {
    /// `RenameElement` (Shift+F6): asks the server whether and what can be renamed here, then
    /// renames in place. Pressed again during an in-place rename it opens the dialog.
    pub fn rename(&mut self) {
        if self.in_inplace_rename() {
            self.rename_dialog_from_inplace();
            return;
        }
        let Some(dv) = self.active_doc() else { return };
        let rope = dv.doc.rope();
        let head = dv.doc.sels().primary().head;
        let (a, b) = word_at(rope, head);
        let word = rope.slice(a..b).to_string();
        let pos = to_lsp_in(rope, head, self.lsp.enc_of(&dv.doc.path));
        let params = json!({"textDocument": {"uri": path_to_uri(&dv.doc.path)}, "position": pos_json(pos)});
        let from = (dv.doc.path.clone(), head);
        self.lsp.sync(&self.docs);
        // pylsp knows no prepareRename: the word at the caret is the name.
        if !self.lsp.has_prepare_rename(&from.0) {
            if word.is_empty() {
                return self.set_status("Hier gibt es nichts umzubenennen");
            }
            self.rename_wait = Some(RenameWait { id: u64::MAX, keys: Vec::new(), since: Instant::now() });
            self.set_status(RENAME_WAIT_TEXT);
            return self.ask_rename_places(word, from);
        }
        let pending = Pending::PrepareRename { word, from };
        match self.lsp.request("textDocument/prepareRename", params, pending) {
            Some(id) => {
                self.rename_wait = Some(RenameWait { id, keys: Vec::new(), since: Instant::now() });
                self.set_status(RENAME_WAIT_TEXT);
            }
            None => self.set_status(self.not_ready()),
        }
    }

    /// A key while Shift+F6 waits for the server: kept for the rename (Esc gives up).
    pub(crate) fn rename_wait_key(&mut self, k: KeyEvent) -> bool {
        let Some(w) = &mut self.rename_wait else { return false };
        if k.code == KeyCode::Esc {
            self.rename_wait = None;
            self.set_status("Umbenennen abgebrochen");
            return true;
        }
        if w.keys.len() < RENAME_KEYS {
            w.keys.push(k);
        }
        self.set_status(RENAME_WAIT_TEXT);
        true
    }

    /// The answer was lost (server crashed, restarted) or takes too long: the kept keys go.
    pub(crate) fn tick_rename_wait(&mut self, now: Instant) {
        let Some(w) = &self.rename_wait else { return };
        let lost = !self.lsp.is_pending(w.id);
        if lost || now.saturating_duration_since(w.since) >= RENAME_WAIT {
            let typed = !w.keys.is_empty();
            self.rename_wait = None;
            let why = if lost { "keine Antwort vom Sprachserver" } else { "der Sprachserver antwortet nicht" };
            self.set_error(if typed {
                format!("Umbenennen abgebrochen: {why} – Getipptes verworfen, Name unverändert")
            } else {
                format!("Umbenennen abgebrochen: {why}")
            });
        }
    }

    /// The rename started (in place or as the dialog): the keys typed while waiting go there.
    fn replay_rename_keys(&mut self) {
        if let Some(w) = self.rename_wait.take() {
            // The waiting note gives way to the rename's own hint.
            self.status = None;
            for k in w.keys {
                self.handle_key(k);
            }
        }
    }

    /// The rename will not start: the kept keys go (the caller says why).
    pub(crate) fn drop_rename_wait(&mut self) {
        self.rename_wait = None;
    }

    pub(crate) fn on_prepare_rename(&mut self, result: Value, word: String, from: (PathBuf, usize)) {
        // Esc while waiting, or given up: the late answer starts nothing.
        if self.rename_wait.is_none() {
            return;
        }
        if self.current_place().as_ref() != Some(&from) || !matches!(self.overlay, Overlay::None) {
            return self.drop_rename_wait();
        }
        let Some((range, placeholder)) = parse_prepare_rename(&result) else {
            self.drop_rename_wait();
            self.set_status("Hier gibt es nichts umzubenennen");
            return;
        };
        let enc = self.lsp.enc_of(&from.0);
        let in_range = range.and_then(|r| {
            let rope = self.active_doc()?.doc.rope();
            let (a, b) = (from_lsp_in(rope, r.0, enc), from_lsp_in(rope, r.1, enc));
            Some(rope.slice(a..b.max(a)).to_string())
        });
        let old = placeholder.or(in_range).filter(|s| !s.is_empty()).unwrap_or(word);
        self.ask_rename_places(old, from);
    }

    /// The server did not know `prepareRename` after all ("Method not found"): the word at the
    /// caret is the name.
    pub(crate) fn prepare_rename_unknown(&mut self, word: String, from: (PathBuf, usize)) {
        if self.rename_wait.is_none() || self.current_place().as_ref() != Some(&from) || word.is_empty() {
            self.drop_rename_wait();
            return self.set_status("Hier gibt es nichts umzubenennen");
        }
        self.ask_rename_places(word, from);
    }

    /// Asks for the places of `old` (at `from`); the in-place rename starts with the answer.
    fn ask_rename_places(&mut self, old: String, from: (PathBuf, usize)) {
        let enc = self.lsp.enc_of(&from.0);
        let Some(dv) = self.active_doc() else { return };
        let mut params = json!({"textDocument": {"uri": path_to_uri(&from.0)}, "position": pos_json(to_lsp_in(dv.doc.rope(), from.1, enc))});
        let method = if has_shorthand(&from.0) {
            params["newName"] = json!(PROBE);
            "textDocument/rename"
        } else {
            params["context"] = json!({"includeDeclaration": true});
            "textDocument/references"
        };
        let pending =
            Pending::InplaceRename { old: old.clone(), from: from.clone(), version: dv.doc.version(), refs: None };
        let files = self.unread_files(&from.0, &old);
        match self.lsp.request_reading(&from.0, files, method, params, pending) {
            Some(id) => {
                if let Some(w) = &mut self.rename_wait {
                    w.id = id;
                }
            }
            None => {
                self.open_rename_dialog(old.clone(), &old, from);
                self.replay_rename_keys();
            }
        }
    }

    fn open_rename_dialog(&mut self, old: String, name: &str, (doc, pos): (PathBuf, usize)) {
        self.overlay = Overlay::Rename(RenameState { field: TextField::selected(name), doc, pos, old });
    }

    /// The server gave an error instead of the places: the dialog asks its rename directly. Where
    /// that was asked already it would only be refused again.
    pub(crate) fn on_places_refused(
        &mut self,
        e: &str,
        old: String,
        from: (PathBuf, usize),
        version: u64,
        refs: Option<Value>,
    ) {
        if !has_shorthand(&from.0) {
            return self.on_inplace_references(Value::Null, old, from, version, refs);
        }
        if let Some(w) = self.rename_wait.take() {
            // rust-analyzer about a module: its file would have to be renamed too.
            let why =
                if e.contains("rename capability") { "die Datei des Moduls müsste mit umbenannt werden" } else { e };
            let typed = if w.keys.is_empty() { "" } else { " – Getipptes verworfen" };
            self.set_error(format!("Umbenennen nicht möglich: {why}{typed}"));
        }
    }

    /// The places of the name: those in this file become linked fields, the others wait for the
    /// commit. Without a place at the caret the dialog takes over.
    pub(crate) fn on_inplace_references(
        &mut self,
        result: Value,
        old: String,
        from: (PathBuf, usize),
        version: u64,
        refs: Option<Value>,
    ) {
        if self.rename_wait.is_none() {
            return;
        }
        if self.current_place().as_ref() != Some(&from) || !matches!(self.overlay, Overlay::None) {
            return self.drop_rename_wait();
        }
        let i = self.active;
        if self.docs[i].doc.version() != version {
            return self.drop_rename_wait();
        }
        if self.docs[i].doc.read_only.is_some() {
            self.drop_rename_wait();
            return self.set_error(format!("{} ist schreibgeschützt", self.docs[i].title()));
        }
        let enc = self.lsp.enc_of(&from.0);
        // The references of a virtual method lack the calls of its overrides, clangd's rename has
        // them (but not the uses in macros).
        if refs.is_none() && self.docs[i].doc.lang.id == "cpp" && self.lsp.read_by(&from.0).is_some() {
            let pos = pos_json(to_lsp_in(self.docs[i].doc.rope(), from.1, enc));
            let params = json!({"textDocument": {"uri": path_to_uri(&from.0)}, "position": pos,
                                "newName": format!("{old}_myde")});
            let pending =
                Pending::InplaceRename { old: old.clone(), from: from.clone(), version, refs: Some(result.clone()) };
            if let (Some(id), Some(w)) =
                (self.lsp.request("textDocument/rename", params, pending), self.rename_wait.as_mut())
            {
                w.id = id;
                return;
            }
        }
        let Some(mut found) = rename_places(refs.as_ref().unwrap_or(&result)) else {
            self.open_rename_dialog(old.clone(), &old, from);
            return self.replay_rename_keys();
        };
        if refs.is_some() {
            let edit = match parse_workspace_edit(&result) {
                Ok(edit) => edit,
                Err(e) => {
                    self.drop_rename_wait();
                    return self.set_error(format!("Umbenennen nicht möglich: {e}"));
                }
            };
            for (path, edits) in edit {
                found.extend(edits.into_iter().map(|(r, _)| (path.clone(), r)));
            }
        }
        let rope = self.docs[i].doc.rope();
        let mut places = Vec::new();
        let mut others: Vec<(PathBuf, Vec<LspRange>)> = Vec::new();
        let (locations, bodies) = self.split_macro_uses(found, &old);
        for (path, r) in locations.into_iter().chain(bodies) {
            if path == from.0 {
                let (a, b) = (from_lsp_in(rope, r.0, enc), from_lsp_in(rope, r.1, enc));
                // Only whole names: places inside a longer word could overlap.
                if a < b && rope.slice(a..b) == old.as_str() && word_at(rope, a) == (a, b) {
                    places.push((a, b));
                }
            } else {
                match others.iter_mut().find(|(p, _)| *p == path) {
                    Some((_, v)) if v.contains(&r) => {}
                    Some((_, v)) => v.push(r),
                    None => others.push((path, vec![r])),
                }
            }
        }
        places.sort();
        places.dedup();
        let Some(primary) = places.iter().position(|&(a, b)| a <= from.1 && from.1 <= b) else {
            self.open_rename_dialog(old.clone(), &old, from);
            return self.replay_rename_keys();
        };
        let session = Session::linked(&places, primary);
        let dv = &mut self.docs[i];
        dv.doc.set_sels(session.selections());
        dv.rename = Some(InplaceRename { name: old.clone(), old, places: session.places().to_vec(), others });
        dv.template = Some(session);
        dv.view.follow = true;
        self.completion = None;
        self.signature = None;
        self.replay_rename_keys();
    }

    /// clangd reports a name used in a macro's body at the macro's name: those places go, and the
    /// ones in the `#define`s come back as the second list.
    #[allow(clippy::type_complexity)]
    fn split_macro_uses(
        &self,
        locations: Vec<(PathBuf, LspRange)>,
        old: &str,
    ) -> (Vec<(PathBuf, LspRange)>, Vec<(PathBuf, LspRange)>) {
        if locations.iter().any(|(p, _)| !matches!(myde_core::Lang::from_path(p).id, "c" | "cpp")) {
            return (locations, Vec::new());
        }
        let mut texts: HashMap<PathBuf, Rope> = HashMap::new();
        let mut text = |p: &Path| {
            // A hex view shows a dump: its file on disk then.
            let load = || match self.docs.iter().find(|d| d.doc.path == p && d.hex.is_none()) {
                Some(d) => d.doc.rope().clone(),
                None => Rope::from_str(&disk_text(p, myde_core::fileio::MAX_EDITABLE).unwrap_or_default()),
            };
            texts.entry(p.to_path_buf()).or_insert_with(load).clone()
        };
        let word = |rope: &Rope, p: &Path, r: &LspRange| {
            let (a, b) = word_at(rope, from_lsp_in(rope, r.0, self.lsp.enc_of(p)));
            rope.slice(a..b).to_string()
        };
        let named: Vec<String> = locations.iter().map(|(p, r)| word(&text(p), p, r)).collect();
        let used: Vec<String> = named.iter().filter(|w| *w != old && !w.is_empty()).cloned().collect();
        if used.is_empty() {
            return (locations, Vec::new());
        }
        let bodies = self.macro_body_places(used, old);
        if bodies.is_empty() {
            return (locations, Vec::new());
        }
        let keep = locations.into_iter().zip(named).filter(|(_, w)| w == old).map(|(l, _)| l).collect();
        let len = old.chars().count();
        let range = |(p, l, c): (PathBuf, usize, usize)| {
            let rope = text(&p);
            let at = rope.line_to_char(l) + c;
            let enc = self.lsp.enc_of(&p);
            let r = (to_lsp_in(&rope, at, enc), to_lsp_in(&rope, at + len, enc));
            (p, r)
        };
        (keep, bodies.into_iter().map(range).collect())
    }

    pub fn in_inplace_rename(&self) -> bool {
        self.active_doc().is_some_and(|dv| dv.rename.is_some())
    }

    /// Esc / Ctrl+Z during an in-place rename: the old name returns everywhere in this file.
    pub fn cancel_inplace_rename(&mut self) -> bool {
        let Some(dv) = self.docs.get_mut(self.active) else { return false };
        let Some(mut r) = dv.rename.take() else { return false };
        if let Some(s) = dv.template.take() {
            r.places = s.places().to_vec();
        }
        restore_old_name(dv, &r);
        true
    }

    /// Before a tab closes or the editor quits: renames still being typed are committed.
    pub fn finish_inplace_renames(&mut self) {
        for i in 0..self.docs.len() {
            if self.docs[i].rename.is_some() {
                self.commit_inplace_rename(i);
            }
        }
    }

    /// Shift+F6 during an in-place rename: back to the old name, then the dialog with the typed one.
    fn rename_dialog_from_inplace(&mut self) {
        let Some(dv) = self.active_doc() else { return };
        let Some(r) = &dv.rename else { return };
        let (old, path) = (r.old.clone(), dv.doc.path.clone());
        let name = dv.template.as_ref().map_or(r.name.clone(), |s| place_text(dv.doc.rope(), s.places()[0]));
        self.cancel_inplace_rename();
        let Some(dv) = self.active_doc() else { return };
        let pos = dv.doc.sels().primary().head;
        self.open_rename_dialog(old, &name, (path, pos));
    }

    /// Enter, Tab or leaving the name: the other files follow. If the name is invalid or another
    /// file no longer has the old name at a place, the old name returns and nothing else changes.
    pub fn commit_inplace_rename(&mut self, i: usize) {
        let Some(dv) = self.docs.get_mut(i) else { return };
        let Some(mut r) = dv.rename.take() else { return };
        // Only a live session knows where the places are now; after it ended (an edit elsewhere,
        // a click) the old name is not put back, the typed one stays in this file.
        let live = dv.template.take().map(|s| {
            r.places = s.places().to_vec();
            r.name = place_text(dv.doc.rope(), r.places[0]);
            dv.doc.set_sels(Selections::caret(s.end()));
        });
        let path = dv.doc.path.clone();
        let name = r.name.clone();
        if name == r.old {
            return;
        }
        let abort = |app: &mut App, r: &InplaceRename, msg: String| {
            match app.docs.iter_mut().find(|d| d.doc.path == path) {
                Some(dv) if live.is_some() => restore_old_name(dv, r),
                _ => {
                    return app.set_error(format!("{msg} – nur in dieser Datei geändert (Ctrl+Z macht es rückgängig)"));
                }
            }
            app.set_error(msg);
        };
        if !is_identifier(&name, &path) {
            return abort(self, &r, format!("{} – Umbenennen abgebrochen", invalid_name(&name, &path)));
        }
        let mut edits: Vec<FileEdits> = Vec::new();
        for (file, ranges) in &r.others {
            // A hex view shows a dump: its file on disk then.
            let open = self.docs.iter().find(|d| d.doc.path == *file && d.hex.is_none()).map(|d| d.doc.rope().clone());
            let rope = open.or_else(|| disk_text(file, myde_core::fileio::MAX_EDITABLE).map(|s| Rope::from_str(&s)));
            let enc = self.lsp.enc_of(file);
            let fits = rope.is_some_and(|rope| {
                ranges
                    .iter()
                    .all(|&(a, b)| place_text(&rope, (from_lsp_in(&rope, a, enc), from_lsp_in(&rope, b, enc))) == r.old)
            });
            if !fits {
                let shown =
                    file.file_name().map_or_else(|| file.display().to_string(), |n| n.to_string_lossy().into_owned());
                return abort(self, &r, format!("{shown} wurde inzwischen geändert – Umbenennen abgebrochen"));
            }
            edits.push((file.clone(), ranges.iter().map(|&range| (range, name.clone())).collect()));
        }
        match self.apply_workspace_edit(&edits) {
            Ok(n) => {
                let (count, files) = (n + r.places.len(), edits.len() + 1);
                self.set_status(renamed_text(count, files));
            }
            Err(e) => abort(self, &r, e),
        }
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
        if !is_identifier(&name, &st.doc) {
            self.set_error(invalid_name(&name, &st.doc));
            return;
        }
        let Some(dv) = self.docs.iter().find(|d| d.doc.path == st.doc) else { return };
        let pos = to_lsp_in(dv.doc.rope(), st.pos, self.lsp.enc_of(&st.doc));
        let params = json!({"textDocument": {"uri": path_to_uri(&st.doc)}, "position": pos_json(pos),
                            "newName": name});
        let versions = self.docs.iter().map(|d| (d.doc.path.clone(), d.doc.version())).collect();
        let files = self.unread_files(&st.doc, &st.old);
        let stamps = files.iter().map(|(p, _, s)| (p.clone(), *s)).collect();
        self.lsp.sync(&self.docs);
        let pending = Pending::Rename { versions, stamps, sent: std::time::SystemTime::now() };
        if self.lsp.request_reading(&st.doc, files, "textDocument/rename", params, pending).is_none() {
            self.set_status(self.not_ready());
        }
    }

    pub(crate) fn on_rename(
        &mut self,
        result: Value,
        versions: Vec<(PathBuf, u64)>,
        stamps: &[(PathBuf, Stamp)],
        sent: SystemTime,
    ) {
        let stale = versions.iter().any(|(p, v)| self.docs.iter().any(|d| d.doc.path == *p && d.doc.version() != *v));
        if stale {
            self.set_error("Dateien wurden inzwischen geändert – bitte erneut umbenennen");
            return;
        }
        let edit = match parse_workspace_edit(&result) {
            Ok(edit) => edit,
            Err(e) => return self.set_error(format!("Umbenennen abgebrochen: {e}")),
        };
        // Files that were closed when the request went out (or are closed now): the server's
        // positions fit the text on disk then. Opened and changed since, or changed on disk:
        // refuse the whole rename. Without a stamp from then, a change shows in the time it was
        // written; file times come from a coarse clock (FAT: 2 s steps) and may lag the send time.
        let since = sent.checked_sub(Duration::from_secs(2)).unwrap_or(sent);
        let changed = edit.iter().map(|(p, _)| myde_core::paths::clean(p)).find(|p| {
            let open = self.docs.iter().find(|d| d.doc.path == *p);
            if open.is_some() && versions.iter().any(|(v, _)| v == p) {
                return false; // checked by version above
            }
            let meta = std::fs::metadata(p).ok();
            let now: Stamp = meta.as_ref().map_or((None, 0), |m| (m.modified().ok(), m.len()));
            open.is_some_and(|d| d.doc.is_dirty())
                || match stamps.iter().find(|(s, _)| s == p) {
                    Some((_, then)) => *then != now,
                    None => now.0.is_some_and(|t| t >= since),
                }
        });
        if let Some(p) = changed {
            let shown = p.file_name().map_or_else(|| p.display().to_string(), |n| n.to_string_lossy().into_owned());
            self.set_error(format!("Umbenennen abgebrochen: {shown} wurde inzwischen geändert – bitte erneut"));
            return;
        }
        if edit.iter().all(|(_, e)| e.is_empty()) {
            self.set_status("Nichts umbenannt");
            return;
        }
        let files = edit.iter().filter(|(_, e)| !e.is_empty()).count();
        match self.apply_workspace_edit(&edit) {
            Ok(n) => self.set_status(renamed_text(n, files)),
            Err(e) => self.set_error(e),
        }
    }
}

/// The text of a file that is not open, as its tab would hold it (LF inside, Latin-1 decoded):
/// places found in it fit the tab that applying an edit opens. `None` when missing or over `max`.
pub(crate) fn disk_text(path: &Path, max: u64) -> Option<String> {
    let ok = std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() <= max);
    ok.then(|| myde_core::fileio::load(path).ok().map(|l| l.text)).flatten()
}

fn is_c_identifier(name: &str) -> bool {
    name.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// `name` can name something in the language of `path`: C and C++ ASCII only; Rust, Python, Go,
/// Java and JS also take letters beyond ASCII (`größe`), JS and Java `$` too. The server checks
/// the rest (keywords).
fn is_identifier(name: &str, path: &Path) -> bool {
    let lang = myde_core::Lang::from_path(path).id;
    if matches!(lang, "c" | "cpp") {
        return is_c_identifier(name);
    }
    let dollar = matches!(lang, "javascript" | "typescript" | "java");
    let word = |c: char| c.is_alphanumeric() || c == '_' || (dollar && c == '$');
    name.chars().next().is_some_and(|c| !c.is_numeric() && word(c)) && name.chars().all(word)
}

/// "kein gültiger C-Bezeichner" for C and C++, else "kein gültiger Name".
fn invalid_name(name: &str, path: &Path) -> String {
    match myde_core::Lang::from_path(path).id {
        "c" | "cpp" => format!("„{name}“ ist kein gültiger C-Bezeichner"),
        _ => format!("„{name}“ ist kein gültiger Name"),
    }
}

/// Puts the old name back at every place that still holds the typed one; the caret goes to the
/// start of the primary place.
fn restore_old_name(dv: &mut DocView, r: &InplaceRename) {
    let Some(&primary) = r.places.first() else { return };
    let rope = dv.doc.rope();
    let typed = place_text(rope, primary);
    let mut changes: Vec<Change> = r
        .places
        .iter()
        .filter(|&&p| typed != r.old && place_text(rope, p) == typed)
        .map(|&(from, to)| Change { from, to, text: r.old.clone() })
        .collect();
    changes.sort_by_key(|c| c.from);
    if changes.is_empty() {
        dv.doc.set_sels(Selections::caret(primary.0.min(rope.len_chars())));
        return;
    }
    let tx = Transaction::new(rope, changes);
    let caret = tx.map_pos(primary.0, Assoc::Before);
    if dv.doc.apply(Edit::new(tx, Selections::caret(caret))).is_ok() {
        dv.last_edit = Some(Instant::now());
        dv.view.follow = true;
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
            .filter(|d| !d.lsp.is_null()) // gcc's (without clangd) mean nothing to a server
            .map(|d| d.lsp.clone())
            .collect();
        let enc = self.lsp.enc_of(&dv.doc.path);
        let range =
            json!({"start": pos_json(to_lsp_in(rope, p.from(), enc)), "end": pos_json(to_lsp_in(rope, p.to(), enc))});
        let params = json!({"textDocument": {"uri": path_to_uri(&dv.doc.path)}, "range": range, "context": {"diagnostics": diags}});
        let pending = Pending::CodeActions { from: (dv.doc.path.clone(), p.head), version: dv.doc.version() };
        self.lsp.sync(&self.docs);
        if self.lsp.request("textDocument/codeAction", params, pending).is_none() {
            self.set_status(self.not_ready());
        }
    }

    pub(crate) fn on_code_actions(&mut self, result: Value, from: (PathBuf, usize), version: u64) {
        let here = self.active_doc().map(|d| (d.doc.path.clone(), d.doc.sels().primary().head, d.doc.version()));
        if here != Some((from.0.clone(), from.1, version)) || !matches!(self.overlay, Overlay::None) {
            return; // the user moved on or typed
        }
        let actions = parse_code_actions(&result);
        if actions.is_empty() {
            self.set_status("Keine Aktionen verfügbar");
            return;
        }
        let rows = actions.iter().map(|a| a.title.clone()).collect();
        let versions = self.docs.iter().map(|d| (d.doc.path.clone(), d.doc.version())).collect();
        self.overlay = Overlay::Pick(PickState {
            title: "Aktionen".into(),
            rows,
            selected: 0,
            kind: PickKind::Actions(from.0, versions, actions),
        });
    }

    /// The action's document (`path`) and the files its edit touches still have the `versions` the
    /// listed actions were made for (a reload may change them while the list is open).
    pub(crate) fn action_still_fits(&mut self, path: &Path, a: &CodeAction, versions: &[(PathBuf, u64)]) -> bool {
        let touched = |p: &Path| p == path || a.edit.iter().any(|(f, _)| myde_core::paths::clean(f) == p);
        let fits = versions
            .iter()
            .filter(|(p, _)| touched(p))
            .all(|(p, v)| self.docs.iter().all(|d| d.doc.path != *p || d.doc.version() == *v));
        if !fits {
            self.set_status("Datei wurde inzwischen geändert – bitte nochmals");
        }
        fits
    }

    /// Applies the action's edit, then runs its command on the server (whose edits come back as applyEdit).
    /// Returns false when the edit was refused (the error is shown).
    pub fn run_code_action(&mut self, path: &Path, a: CodeAction) -> bool {
        self.rename_after_edit = false;
        if !a.edit.is_empty() {
            if let Err(e) = self.apply_server_edit(&a.edit) {
                self.set_error(e);
                return false;
            }
            self.set_status(a.title.clone());
        }
        if let Some(cmd) = a.command {
            self.command_versions = Some(self.docs.iter().map(|d| (d.doc.path.clone(), d.doc.version())).collect());
            self.lsp.sync(&self.docs);
            if self.lsp.request_for(path, "workspace/executeCommand", cmd, Pending::Command).is_none() {
                self.set_status(self.not_ready());
                return false;
            }
        }
        true
    }
}

impl App {
    /// `IntroduceVariable` (Ctrl+Alt+V): clangd's "Extract subexpression to variable" on the
    /// selection, then an in-place rename of the new name.
    pub fn introduce_variable(&mut self) {
        let Some(dv) = self.active_doc() else { return };
        let s = dv.doc.sels().primary();
        if s.is_empty() {
            return self.set_status("Erst den Ausdruck markieren (Ctrl+W erweitert die Auswahl)");
        }
        let rope = dv.doc.rope();
        let enc = self.lsp.enc_of(&dv.doc.path);
        let range =
            json!({"start": pos_json(to_lsp_in(rope, s.from(), enc)), "end": pos_json(to_lsp_in(rope, s.to(), enc))});
        let params = json!({"textDocument": {"uri": path_to_uri(&dv.doc.path)}, "range": range,
                            "context": {"diagnostics": [], "only": ["refactor"]}});
        let pending = Pending::Extract { from: (dv.doc.path.clone(), s.from()), version: dv.doc.version() };
        self.lsp.sync(&self.docs);
        if self.lsp.request("textDocument/codeAction", params, pending).is_none() {
            self.set_status(self.not_ready());
        }
    }

    pub(crate) fn on_extract(&mut self, result: Value, from: (PathBuf, usize), version: u64) {
        let here = self.active_doc().map(|d| (d.doc.path.clone(), d.doc.sels().primary().from(), d.doc.version()));
        if here != Some((from.0.clone(), from.1, version)) || !matches!(self.overlay, Overlay::None) {
            return; // the user moved on or typed
        }
        let tweak =
            |a: &CodeAction| a.command.as_ref().and_then(|c| c["arguments"][0]["tweakID"].as_str().map(String::from));
        let Some(a) = parse_code_actions(&result).into_iter().find(|a| tweak(a).as_deref() == Some("ExtractVariable"))
        else {
            return self.set_status("Hier lässt sich keine Variable extrahieren");
        };
        self.run_code_action(&from.0, a);
        self.rename_after_edit = true;
    }

    /// After Introduce Variable: in-place rename of the `placeholder` nearest the caret.
    pub(crate) fn rename_placeholder(&mut self) {
        let Some(dv) = self.docs.get_mut(self.active) else { return };
        let rope = dv.doc.rope();
        let head = dv.doc.sels().primary().head;
        let text = rope.to_string();
        let byte_to_char = |b: usize| rope.byte_to_char(b);
        let near = text
            .match_indices("placeholder")
            .map(|(b, _)| byte_to_char(b))
            .filter(|&c| word_at(rope, c) == (c, c + "placeholder".len()))
            .min_by_key(|&c| c.abs_diff(head));
        let Some(at) = near else { return };
        dv.doc.set_sels(Selections::caret(at));
        self.rename();
    }
}

/// The type in a hover text. clangd: its `Type:` line, for a function its signature (last code
/// line). Other servers (`c` false) start with the declaration, rust-analyzer after the module path.
fn hover_type(hover: &str, c: bool) -> Option<String> {
    if !c {
        return hover.lines().map(str::trim).find(|l| l.contains([' ', '('])).map(String::from);
    }
    if let Some(t) = hover.lines().find_map(|l| l.strip_prefix("Type: ")) {
        return Some(t.trim().to_string());
    }
    if hover.starts_with("function ") {
        return hover.lines().rev().map(str::trim).find(|l| !l.is_empty()).map(String::from);
    }
    None
}

impl App {
    /// `ExpressionTypeInfo` (Ctrl+Shift+P): the type of the symbol or literal at the caret.
    pub fn expression_type(&mut self) {
        let Some(dv) = self.active_doc() else { return };
        let head = dv.doc.sels().primary().head;
        let pos = to_lsp_in(dv.doc.rope(), head, self.lsp.enc_of(&dv.doc.path));
        let params = json!({"textDocument": {"uri": path_to_uri(&dv.doc.path)}, "position": pos_json(pos)});
        let pending = Pending::TypeInfo { from: (dv.doc.path.clone(), head), version: dv.doc.version() };
        self.lsp.sync(&self.docs);
        if self.lsp.request("textDocument/hover", params, pending).is_none() {
            self.set_status(self.not_ready());
        }
    }

    pub(crate) fn on_type_info(&mut self, result: Value, from: (PathBuf, usize), version: u64) {
        let here = self.active_doc().map(|d| (d.doc.path.clone(), d.doc.sels().primary().head, d.doc.version()));
        if here != Some((from.0, from.1, version)) || !matches!(self.overlay, Overlay::None) {
            return;
        }
        let c = self.active_doc().is_some_and(|d| matches!(d.doc.lang.id, "c" | "cpp"));
        match myde_lsp::protocol::parse_hover(&result).and_then(|h| hover_type(&h, c)) {
            Some(t) => self.overlay = Overlay::Doc(crate::overlay::DocState::new("Typ", vec![t])),
            None => self.set_status("Kein Typ an dieser Stelle"),
        }
    }
}

impl App {
    /// `OptimizeImports` (Ctrl+Alt+O): clangd's fix for all includes it reports as unused.
    pub fn optimize_imports(&mut self) {
        let Some(dv) = self.active_doc() else { return };
        let unused: Vec<Value> =
            dv.diags.iter().filter(|d| d.lsp["code"] == "unused-includes").map(|d| d.lsp.clone()).collect();
        let Some(first) = unused.first() else {
            return self.set_status("Keine unbenutzten Includes");
        };
        let params = json!({"textDocument": {"uri": path_to_uri(&dv.doc.path)}, "range": first["range"],
                            "context": {"diagnostics": unused}});
        let pending = Pending::Imports { doc: dv.doc.path.clone(), version: dv.doc.version(), count: unused.len() };
        self.lsp.sync(&self.docs);
        if self.lsp.request("textDocument/codeAction", params, pending).is_none() {
            self.set_status(self.not_ready());
        }
    }

    pub(crate) fn on_imports(&mut self, result: Value, doc: PathBuf, version: u64, count: usize) {
        if self.active_doc().map(|d| (d.doc.path.clone(), d.doc.version())) != Some((doc.clone(), version)) {
            return;
        }
        let actions = parse_code_actions(&result);
        let all = actions.iter().position(|a| a.title == "remove all unused includes");
        // With a single unused include clangd may offer only the fix for that one.
        let one = || actions.iter().position(|a| a.title.starts_with("remove #include")).filter(|_| count == 1);
        let Some(i) = all.or_else(one) else {
            return self.set_status("clangd bietet hier keine Korrektur an");
        };
        let a = actions.into_iter().nth(i).expect("index from position");
        if !self.run_code_action(&doc, a) {
            return;
        }
        let what = if count == 1 {
            "1 unbenutztes Include entfernt".into()
        } else {
            format!("{count} unbenutzte Includes entfernt")
        };
        self.set_status(what);
    }
}

#[cfg(test)]
mod qa7_tests {
    use crate::app::{App, Options};

    /// A usage on any u32 line (past the end of the file) gets a row without overflowing.
    #[test]
    fn usage_row_of_the_last_u32_line() {
        let d = std::env::temp_dir().join(format!("myde-qa7-usage-row-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("config")).unwrap();
        std::fs::write(d.join("config/config.toml"), "[lsp]\ncommand = []\n").unwrap();
        std::fs::write(d.join("a.c"), "int x;\n").unwrap();
        std::fs::write(d.join("b.c"), "int y;\n").unwrap();
        let a = App::new(Options {
            files: vec![d.join("a.c")],
            state_dir: d.join("state"),
            config_dir: d.join("config"),
            system_clipboard: false,
        });
        let rows =
            a.usage_rows(&[(d.join("a.c"), (u32::MAX, 0)), (d.join("b.c"), (u32::MAX, 0)), (d.join("b.c"), (0, 0))]);
        assert_eq!(rows, ["a.c:4294967296  ", "b.c:4294967296  ", "b.c:1  int y;"]);
        let _ = std::fs::remove_dir_all(&d);
    }
}
