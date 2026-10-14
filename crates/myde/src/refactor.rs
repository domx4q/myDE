//! Language-server refactorings across files (impl App): workspace edits, usages, rename, code actions.

use crate::app::App;
use myde_core::{Assoc, Edit, Selection, Transaction};
use myde_lsp::protocol::{FileEdits, edits_to_changes};
use std::path::Path;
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
