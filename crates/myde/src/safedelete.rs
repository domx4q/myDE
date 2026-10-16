//! Safe Delete (`Alt+Entf`, Spec 13.1): deletes a function, variable, type or macro with all its
//! declarations, but first lists the places that still use it.

use crate::app::App;
use crate::lsp::Pending;
use crate::overlay::{Overlay, PickKind, PickState};
use myde_core::decl::{DeclError, Extent, decl_extent, word_hits};
use myde_core::lexer::Lang;
use myde_core::text::word_at;
use myde_core::textpos::{from_lsp_in, to_lsp_in};
use myde_core::{Rope, project};
use myde_lsp::protocol::{FileEdits, LspPos, parse_locations, path_to_uri, pos_json};
use myde_lsp::serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Files the project scan reads at most, and their size limit.
const MAX_FILES: usize = 5000;
const MAX_BYTES: u64 = 1 << 20;

/// One Safe Delete in progress: the server is asked three times in a row.
#[derive(Clone, Debug, PartialEq)]
pub struct SafeDelete {
    pub word: String,
    pub from: (PathBuf, usize),
    pub version: u64,
    /// Second press at the same place: delete despite uses.
    pub force: bool,
    pub step: Step,
    pub uses: Vec<(PathBuf, LspPos)>,
    pub decls: Vec<(PathBuf, LspPos)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// References without declarations.
    Uses,
    /// References with declarations.
    All,
    /// `textDocument/declaration` (finds a prototype in a header clangd has not opened).
    Declaration,
}

fn is_c_like(p: &Path) -> bool {
    matches!(p.extension().and_then(|e| e.to_str()), Some("c" | "h" | "cpp" | "hpp" | "cc" | "hh" | "cxx" | "hxx"))
}

impl App {
    /// `SafeDelete` (Alt+Entf) on the name at the caret.
    pub fn safe_delete(&mut self) {
        let Some(dv) = self.active_doc() else { return };
        let rope = dv.doc.rope();
        let head = dv.doc.sels().primary().head;
        let (a, b) = word_at(rope, head);
        if a == b {
            return self.set_status("Kein Name am Caret");
        }
        let place = (dv.doc.path.clone(), head, dv.doc.version());
        let word = rope.slice(a..b).to_string();
        let force = self.safe_delete_armed.take() == Some(place.clone());
        let sd = SafeDelete {
            word,
            from: (place.0, head),
            version: place.2,
            force,
            step: Step::Uses,
            uses: Vec::new(),
            decls: Vec::new(),
        };
        self.safe_delete_ask(sd);
    }

    fn safe_delete_ask(&mut self, sd: SafeDelete) {
        let Some(dv) = self.active_doc() else { return };
        let enc = self.lsp.enc_of(&dv.doc.path);
        let pos = pos_json(to_lsp_in(dv.doc.rope(), sd.from.1, enc));
        let doc = json!({"uri": path_to_uri(&sd.from.0)});
        let (method, params) = match sd.step {
            Step::Uses | Step::All => {
                let all = sd.step == Step::All;
                (
                    "textDocument/references",
                    json!({"textDocument": doc, "position": pos, "context": {"includeDeclaration": all}}),
                )
            }
            Step::Declaration => ("textDocument/declaration", json!({"textDocument": doc, "position": pos})),
        };
        self.lsp.sync(&self.docs);
        if self.lsp.request(method, params, Pending::SafeDelete(Box::new(sd))).is_none() {
            self.set_status("clangd nicht bereit");
        }
    }

    pub(crate) fn on_safe_delete(&mut self, result: Result<Value, String>, mut sd: SafeDelete) {
        let here = self.active_doc().map(|d| (d.doc.path.clone(), d.doc.sels().primary().head, d.doc.version()));
        if here != Some((sd.from.0.clone(), sd.from.1, sd.version)) || !matches!(self.overlay, Overlay::None) {
            return; // the user moved on or typed
        }
        let result = match result {
            Ok(v) => v,
            // A server without declaration lookup: the references are enough.
            Err(_) if sd.step == Step::Declaration => Value::Null,
            Err(e) => return self.set_error(format!("Sicher löschen nicht möglich: {e}")),
        };
        let found: Vec<(PathBuf, LspPos)> = parse_locations(&result).into_iter().map(|(p, r)| (p, r.0)).collect();
        match sd.step {
            Step::Uses => {
                sd.uses = found;
                sd.step = Step::All;
                self.safe_delete_ask(sd);
            }
            Step::All => {
                sd.decls = found.into_iter().filter(|f| !sd.uses.contains(f)).collect();
                sd.step = Step::Declaration;
                self.safe_delete_ask(sd);
            }
            Step::Declaration => {
                for f in found {
                    if !sd.decls.contains(&f) {
                        sd.decls.push(f);
                    }
                }
                self.safe_delete_finish(sd);
            }
        }
    }

    /// The text of `path`: its tab, else the file.
    fn rope_of(&self, path: &Path) -> Option<Rope> {
        match self.docs.iter().find(|d| d.doc.path == path) {
            Some(d) => Some(d.doc.rope().clone()),
            None => {
                let ok = std::fs::metadata(path).is_ok_and(|m| m.len() <= MAX_BYTES);
                ok.then(|| std::fs::read_to_string(path).ok()).flatten().map(|t| Rope::from_str(&t))
            }
        }
    }

    fn safe_delete_finish(&mut self, mut sd: SafeDelete) {
        let word = sd.word.clone();
        if sd.decls.is_empty() {
            return self.set_status(format!("Keine Deklaration von „{word}“ gefunden"));
        }
        // The text each declaration takes, per file.
        let mut extents: HashMap<PathBuf, (Rope, Vec<Extent>)> = HashMap::new();
        for (path, pos) in &sd.decls {
            if !extents.contains_key(path) {
                let Some(rope) = self.rope_of(path) else {
                    return self.set_error(format!("{} nicht lesbar – nichts gelöscht", path.display()));
                };
                extents.insert(path.clone(), (rope, Vec::new()));
            }
            let (rope, list) = extents.get_mut(path).expect("inserted");
            let at = from_lsp_in(rope, *pos, self.lsp.enc_of(path));
            // clangd's index may be older than the file: the name must stand there.
            if word_at(rope, at) != (at, at + word.chars().count())
                || rope.slice(at..at + word.chars().count()) != word.as_str()
            {
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                return self.set_error(format!("{name} wurde geändert – nichts gelöscht, bitte nochmals"));
            }
            match decl_extent(rope, Lang::from_path(path), at) {
                Ok(e) => list.push(e),
                Err(DeclError::Parameter) => {
                    return self.set_status("Parameter lassen sich nicht sicher löschen – dafür die Signatur ändern");
                }
                Err(DeclError::Several) => {
                    return self.set_status(format!(
                        "„{word}“ steht mit anderen Namen in einer Deklaration – bitte von Hand trennen"
                    ));
                }
                Err(DeclError::Unknown) => return self.set_status(format!("Deklaration von „{word}“ nicht erkannt")),
            }
        }
        // Calls inside the declarations themselves (recursion) go with them.
        sd.uses.retain(|(path, pos)| {
            extents.get(path).is_none_or(|(rope, list)| {
                let at = from_lsp_in(rope, *pos, self.lsp.enc_of(path));
                !list.iter().any(|e| e.from <= at && at < e.to)
            })
        });
        // clangd only knows open files: look for the name in the whole project as well.
        if extents.values().any(|(_, l)| l.iter().any(|e| e.top_level)) {
            self.scan_project_uses(&mut sd, &extents);
        }
        if !sd.uses.is_empty() && !sd.force {
            self.safe_delete_armed = Some((sd.from.0.clone(), sd.from.1, sd.version));
            let n = sd.uses.len();
            self.show_uses(sd.uses, &word);
            return self.set_status(format!("„{word}“ wird noch {n}× verwendet – Alt+Entf nochmals: trotzdem löschen"));
        }
        let mut edit: Vec<FileEdits> = Vec::new();
        let mut count = 0;
        for (path, (rope, mut list)) in extents {
            list.sort_by_key(|e| (e.from, e.to));
            list.dedup();
            let enc = self.lsp.enc_of(&path);
            let mut ranges: Vec<(usize, usize)> = Vec::new();
            for e in list {
                match ranges.last_mut() {
                    Some(r) if e.from <= r.1 => r.1 = r.1.max(e.to),
                    _ => ranges.push((e.from, e.to)),
                }
            }
            count += ranges.len();
            let edits = ranges
                .iter()
                .map(|&(a, b)| ((to_lsp_in(&rope, a, enc), to_lsp_in(&rope, b, enc)), String::new()))
                .collect();
            edit.push((path, edits));
        }
        match self.apply_workspace_edit(&edit) {
            Ok(_) if count > 1 => self.set_status(format!("„{word}“ gelöscht ({count} Stellen)")),
            Ok(_) => self.set_status(format!("„{word}“ gelöscht")),
            Err(e) => self.set_error(e),
        }
    }

    /// Adds places of the word in project files that clangd did not report (outside the
    /// declarations and on lines without a known use).
    fn scan_project_uses(&self, sd: &mut SafeDelete, extents: &HashMap<PathBuf, (Rope, Vec<Extent>)>) {
        let files = project::list_files(&self.root, MAX_FILES).files;
        for rel in files.into_iter().filter(|f| is_c_like(f)) {
            let path = self.root.join(rel);
            let Some(rope) = self.rope_of(&path) else { continue };
            let text = rope.to_string();
            if !text.contains(&sd.word) {
                continue;
            }
            for (line, col) in word_hits(&text, Lang::from_path(&path), &sd.word) {
                let at = rope.line_to_char(line) + col;
                let inside = extents.get(&path).is_some_and(|(_, l)| l.iter().any(|e| e.from <= at && at < e.to));
                let known = sd.uses.iter().any(|(p, pos)| *p == path && pos.0 as usize == line);
                if !inside && !known {
                    sd.uses.push((path.clone(), to_lsp_in(&rope, at, self.lsp.enc_of(&path))));
                }
            }
        }
    }

    /// After a caret move or edit: a pending second press only counts at the same place.
    pub(crate) fn safe_delete_after_event(&mut self) {
        if self.safe_delete_armed.is_some() {
            let here = self.active_doc().map(|d| (d.doc.path.clone(), d.doc.sels().primary().head, d.doc.version()));
            if here != self.safe_delete_armed {
                self.safe_delete_armed = None;
            }
        }
    }

    fn show_uses(&mut self, mut uses: Vec<(PathBuf, LspPos)>, word: &str) {
        uses.sort();
        let rows = self.usage_rows(&uses);
        let title = format!("Verwendungen von „{word}“ ({})", uses.len());
        self.overlay = Overlay::Pick(PickState { title, rows, selected: 0, kind: PickKind::Usages(uses) });
    }
}
