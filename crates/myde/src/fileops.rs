//! File operations of the project tree and Ctrl+N (impl App): dialogs, open tabs follow, undo.

use crate::app::App;
use crate::overlay::{ConfirmKind, ConfirmState, FileOpKind, FileOpState, Overlay};
use myde_core::fileops::{self, Trashed};
use myde_tui::field::TextField;
use myde_tui::input;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use std::path::{Path, PathBuf};

const MAX_UNDO: usize = 20;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileUndo {
    Created(PathBuf),
    Copied(PathBuf),
    Moved { from: PathBuf, to: PathBuf },
    Trashed(Trashed),
}

/// A tab's file moved to `to`: the tab follows (a hex view stays plain text).
fn retarget_doc(dv: &mut crate::docview::DocView, to: PathBuf) {
    dv.doc.path = to;
    dv.doc.stamp = myde_core::fileio::stamp(&dv.doc.path).ok();
    dv.editorconfig = crate::editorconfig::Indent::of(&dv.doc.path);
    let lang = myde_core::Lang::from_path(&dv.doc.path);
    if lang != dv.doc.lang && dv.hex.is_none() {
        dv.doc.lang = lang;
        dv.hl = myde_core::lexer::Highlighter::new(lang);
    }
}

impl App {
    /// `src/util.c`; folders end with `/`; the root is empty.
    pub(crate) fn rel_text(&self, p: &Path) -> String {
        let rel = p.strip_prefix(&self.root).unwrap_or(p);
        let mut s = rel.to_string_lossy().into_owned();
        if !s.is_empty() && p.is_dir() {
            s.push('/');
        }
        s
    }

    pub(crate) fn target_dir(&self) -> PathBuf {
        let base =
            if self.tree_focused() { self.tree_selected_path() } else { self.active_doc().map(|d| d.doc.path.clone()) };
        match base {
            Some(p) if p.is_dir() => p,
            Some(p) => p.parent().filter(|d| d.starts_with(&self.root)).map_or(self.root.clone(), Path::to_path_buf),
            None => self.root.clone(),
        }
    }

    /// `NewFile` (Ctrl+N) and `NewElement` (Alt+Insert in the tree).
    pub fn open_new_file(&mut self) {
        let dir = self.target_dir();
        let text = self.rel_text(&dir);
        self.overlay = Overlay::FileOp(FileOpState { kind: FileOpKind::New, field: TextField::new(&text) });
    }

    /// Rename/Copy/Move of `kind`'s source; the project root is refused.
    pub fn open_file_op(&mut self, kind: FileOpKind) {
        let (FileOpKind::Rename(src) | FileOpKind::Copy(src) | FileOpKind::Move(src)) = &kind else {
            return self.open_new_file();
        };
        if *src == self.root && !matches!(kind, FileOpKind::Copy(_)) {
            return self.set_error("Die Projektwurzel kann nicht umbenannt oder verschoben werden");
        }
        let field = match &kind {
            FileOpKind::Rename(src) => {
                let name = src.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned());
                let stem = match name.rsplit_once('.') {
                    Some((s, _)) if !s.is_empty() && !src.is_dir() => s.chars().count(),
                    _ => name.chars().count(),
                };
                TextField::with_selection(&name, 0, stem)
            }
            _ => TextField::new(self.rel_text(src).trim_end_matches('/')),
        };
        self.overlay = Overlay::FileOp(FileOpState { kind, field });
    }

    pub(crate) fn fileop_key(&mut self, k: &KeyEvent) -> bool {
        let Overlay::FileOp(st) = &mut self.overlay else { return false };
        match k.code {
            KeyCode::Esc => self.overlay = Overlay::None,
            KeyCode::Tab => {
                let done = fileops::complete_dir(&self.root, &st.field.text);
                st.field = TextField::new(&done);
            }
            KeyCode::Enter => {
                if let Overlay::FileOp(st) = std::mem::replace(&mut self.overlay, Overlay::None) {
                    self.commit_file_op(st);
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

    /// Runs the dialog's operation; on an error the dialog stays open with the message.
    fn commit_file_op(&mut self, st: FileOpState) {
        let text = st.field.text.clone();
        let result = match &st.kind {
            FileOpKind::New => fileops::create(&self.root, &text).map(|p| {
                self.push_undo(FileUndo::Created(p.clone()));
                if p.is_file() {
                    self.open(&p);
                    self.tree.focused = false;
                }
                self.reveal_in_tree(&p);
            }),
            // Joined with the folder below, an empty name would mean the folder itself.
            FileOpKind::Rename(_) if text.trim().is_empty() => Err("Name fehlt".into()),
            FileOpKind::Rename(src) => {
                let parent = src.parent().map_or(String::new(), |p| self.rel_text(p));
                let joined = format!(
                    "{}{}",
                    if parent.is_empty() { String::new() } else { format!("{}/", parent.trim_end_matches('/')) },
                    text.trim()
                );
                self.relocate(src, &joined, false)
            }
            FileOpKind::Copy(src) => self.relocate(src, &text, true),
            FileOpKind::Move(src) => self.relocate(src, &text, false).map(|()| {
                if self.tree_clip.as_ref().is_some_and(|c| c.0 == *src) {
                    self.tree_clip = None;
                }
            }),
        };
        if let Err(e) = result {
            self.overlay = Overlay::FileOp(st);
            self.set_error(e);
        }
    }

    /// Copies or moves `src` to `text` (relative to the root).
    fn relocate(&mut self, src: &Path, text: &str, copy: bool) -> Result<(), String> {
        self.relocate_to(src, fileops::resolve(&self.root, text)?, copy)
    }

    fn relocate_to(&mut self, src: &Path, to: PathBuf, copy: bool) -> Result<(), String> {
        if to == src {
            return Ok(());
        }
        // A copy must carry the unsaved edits too: autosave may not have run yet.
        if !self.save_under(src) {
            return Err(if copy {
                "Offene Dateien konnten nicht gespeichert werden – nichts kopiert"
            } else {
                "Offene Dateien konnten nicht gespeichert werden – nichts verschoben"
            }
            .into());
        }
        let shown = self.rel_text(src);
        if copy {
            fileops::copy(src, &to).map_err(|e| format!("{shown}: {e}"))?;
            self.push_undo(FileUndo::Copied(to.clone()));
        } else {
            fileops::move_to(src, &to).map_err(|e| format!("{shown}: {e}"))?;
            self.retarget(src, &to);
            self.push_undo(FileUndo::Moved { from: src.to_path_buf(), to: to.clone() });
        }
        self.reveal_in_tree(&to);
        Ok(())
    }

    /// Trash entries that undo steps still need: never pruned.
    fn trash_keep(&self) -> Vec<PathBuf> {
        self.file_undo
            .iter()
            .filter_map(|u| match u {
                FileUndo::Trashed(t) => Some(t.stored.clone()),
                _ => None,
            })
            .collect()
    }

    pub(crate) fn push_undo(&mut self, u: FileUndo) {
        self.file_undo.push(u);
        if self.file_undo.len() > MAX_UNDO {
            self.file_undo.remove(0);
        }
    }

    /// Saves the open documents at or below `p`; in-place renames are finished first.
    pub(crate) fn save_under(&mut self, p: &Path) -> bool {
        self.finish_inplace_renames();
        self.after_event();
        let mut ok = true;
        for i in 0..self.docs.len() {
            if self.docs[i].doc.path.starts_with(p) {
                ok &= self.save_doc(i);
            }
        }
        ok
    }

    /// Open tabs, the tab order and the Back/Forward places below `from` move to `to`.
    pub(crate) fn retarget(&mut self, from: &Path, to: &Path) {
        let map = |p: &Path| {
            p.strip_prefix(from)
                .ok()
                .map(|rest| if rest.as_os_str().is_empty() { to.to_path_buf() } else { to.join(rest) })
        };
        for dv in &mut self.docs {
            if let Some(n) = map(&dv.doc.path) {
                // The editor tab waiting inside a hex view moves along.
                if let Some(t) = dv.hex.as_mut().and_then(|h| h.text.as_mut()) {
                    retarget_doc(t, n.clone());
                }
                retarget_doc(dv, n);
            }
        }
        for p in self
            .mru
            .iter_mut()
            .chain(self.back.iter_mut().map(|b| &mut b.0))
            .chain(self.forward.iter_mut().map(|b| &mut b.0))
            .chain(self.places.paths_mut())
        {
            if let Some(n) = map(p) {
                *p = n;
            }
        }
        self.bookmarks.retarget(&map);
        self.save_bookmarks();
    }

    pub(crate) fn reveal_in_tree(&mut self, p: &Path) {
        let Ok(rel) = p.strip_prefix(&self.root).map(Path::to_path_buf) else { return };
        self.tree.tree.reveal(&rel);
        if let Some(i) = self.tree.tree.index_of(&rel) {
            self.tree.selected = i;
        }
    }

    /// Closes the (already saved) tabs at or below `p` without asking.
    fn close_docs_under(&mut self, p: &Path) {
        let active = self.docs.get(self.active).map(|d| (d.doc.path.clone(), d.side));
        let open = self.docs.len();
        self.docs.retain(|d| !d.doc.path.starts_with(p));
        // As closing a tab does: dialogs keyed to a tab index (Ctrl+F's matches) end with it.
        if self.docs.len() < open {
            self.overlay = Overlay::None;
        }
        self.mru.retain(|m| !m.starts_with(p));
        let side = active.as_ref().is_some_and(|a| a.1);
        // Like closing a tab: the same area keeps the focus while it has tabs (Spec 7.7).
        self.active = active
            .and_then(|a| self.docs.iter().position(|d| d.doc.path == a.0))
            .or_else(|| self.shown_in(side))
            .or_else(|| self.shown_in(!side))
            .unwrap_or(0);
        if self.docs.get(self.active).is_some_and(|d| d.side) {
            self.side.hidden = false;
        }
        self.completion = None;
        self.signature = None;
    }

    /// Ctrl+Z in the tree: reverts the last file operation of this session.
    pub fn undo_file_op(&mut self) {
        let Some(u) = self.file_undo.pop() else { return self.set_status("Nichts rückgängig zu machen") };
        let r: Result<String, String> = match u {
            FileUndo::Created(p) | FileUndo::Copied(p) => {
                if !self.save_under(&p) {
                    Err("Offene Dateien konnten nicht gespeichert werden".into())
                } else {
                    let name = self.rel_text(&p);
                    self.trash
                        .put(&p, crate::app::now_ms(), &self.trash_keep())
                        .map(|t| {
                            self.close_docs_under(&p);
                            // Ctrl+Z again brings it back: an undo never loses a file for good.
                            self.push_undo(FileUndo::Trashed(t));
                            format!(
                                "{} in den Papierkorb verschoben (Ctrl+Z holt es zurück)",
                                name.trim_end_matches('/')
                            )
                        })
                        .map_err(|e| e.to_string())
                }
            }
            FileUndo::Moved { from, to } => {
                if !self.save_under(&to) {
                    Err("Offene Dateien konnten nicht gespeichert werden".into())
                } else {
                    fileops::move_to(&to, &from)
                        .map(|()| {
                            self.retarget(&to, &from);
                            self.reveal_in_tree(&from);
                            format!("{} zurückverschoben", self.rel_text(&from).trim_end_matches('/'))
                        })
                        .map_err(|e| e.to_string())
                }
            }
            FileUndo::Trashed(t) => self
                .trash
                .restore(&t)
                .map(|()| {
                    self.reveal_in_tree(&t.original);
                    format!("{} wiederhergestellt", self.rel_text(&t.original).trim_end_matches('/'))
                })
                .map_err(|e| e.to_string()),
        };
        self.refresh_tree();
        match r {
            Ok(m) => self.set_status(m),
            Err(e) => self.set_error(format!("Rückgängig nicht möglich: {e}")),
        }
    }

    /// `$Delete` in the tree: asks first; too big for the trash: asks for a permanent delete.
    pub fn ask_delete(&mut self, p: PathBuf) {
        if p == self.root {
            return self.set_error("Die Projektwurzel kann nicht gelöscht werden");
        }
        let name = self.rel_text(&p);
        let (text, kind) = if self.trash.fits(&p) {
            (
                format!(
                    "{name} löschen?\n\nEs wandert in den myDE-Papierkorb;\nCtrl+Z im Projektbaum holt es zurück.\n\nEnter löschen · Esc abbrechen"
                ),
                ConfirmKind::Trash(p),
            )
        } else {
            (
                format!(
                    "{name} ist größer als 50 MB und passt nicht in den Papierkorb.\n\nENDGÜLTIG löschen?\n\nEnter endgültig löschen · Esc abbrechen"
                ),
                ConfirmKind::Delete(p),
            )
        };
        self.overlay = Overlay::Confirm(ConfirmState { text, kind });
    }

    pub(crate) fn confirm_key(&mut self, k: &KeyEvent) -> bool {
        match k.code {
            KeyCode::Enter => {
                if let Overlay::Confirm(c) = std::mem::replace(&mut self.overlay, Overlay::None) {
                    self.confirmed(c.kind);
                }
            }
            KeyCode::Esc => {
                if let Overlay::Confirm(c) = std::mem::replace(&mut self.overlay, Overlay::None) {
                    match c.kind {
                        #[cfg(feature = "find-in-path")]
                        ConfirmKind::ReplaceAll(st) => self.overlay = Overlay::FindPath(*st),
                        #[cfg(feature = "run")]
                        ConfirmKind::CompileFlags { run } => self.compile_flags_answer(false, run),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
        true
    }

    fn confirmed(&mut self, kind: ConfirmKind) {
        match kind {
            #[cfg(feature = "find-in-path")]
            ConfirmKind::ReplaceAll(st) => self.replace_all_confirmed(*st),
            #[cfg(feature = "run")]
            ConfirmKind::CompileFlags { run } => self.compile_flags_answer(true, run),
            #[cfg(feature = "run")]
            ConfirmKind::DeleteRunConfig(name) => self.delete_run_config(&name),
            ConfirmKind::Trash(p) => {
                if !self.save_under(&p) {
                    return self.set_error("Offene Dateien konnten nicht gespeichert werden – nichts gelöscht");
                }
                match self.trash.put(&p, crate::app::now_ms(), &self.trash_keep()) {
                    Ok(t) => {
                        self.close_docs_under(&p);
                        self.set_status(format!(
                            "{} in den Papierkorb verschoben (Ctrl+Z holt es zurück)",
                            self.rel_text(&p).trim_end_matches('/')
                        ));
                        self.push_undo(FileUndo::Trashed(t));
                    }
                    Err(e) => self.set_error(format!("Löschen fehlgeschlagen: {e}")),
                }
                self.refresh_tree();
            }
            ConfirmKind::Delete(p) => {
                if !self.save_under(&p) {
                    return self.set_error("Offene Dateien konnten nicht gespeichert werden – nichts gelöscht");
                }
                let r = if p.symlink_metadata().is_ok_and(|m| m.is_dir()) {
                    std::fs::remove_dir_all(&p)
                } else {
                    std::fs::remove_file(&p)
                };
                match r {
                    Ok(()) => self.close_docs_under(&p),
                    Err(e) => self.set_error(format!("Löschen fehlgeschlagen: {e}")),
                }
                self.refresh_tree();
            }
        }
    }

    /// `CopyPaths` (Ctrl+Shift+C): tree selection or current file as absolute path.
    pub fn copy_path(&mut self) {
        let p =
            if self.tree_focused() { self.tree_selected_path() } else { self.active_doc().map(|d| d.doc.path.clone()) };
        let Some(p) = p else { return };
        let s = p.display().to_string();
        self.clipboard.set(s.clone(), false);
        self.set_status(format!("Pfad kopiert: {s}"));
    }

    /// Ctrl+V in the tree: copies/moves the remembered entry into the target folder.
    pub(crate) fn tree_paste(&mut self) {
        let Some((src, cut)) = self.tree_clip.clone() else { return self.set_status("Nichts zum Einfügen") };
        if src.symlink_metadata().is_err() {
            self.tree_clip = None;
            return self.set_error(format!("{} gibt es nicht mehr", src.display()));
        }
        let dir = self.target_dir();
        let name = src.file_name().unwrap_or_default();
        let dest = dir.join(name);
        if dest.symlink_metadata().is_ok() {
            let text = format!("{}{}", self.rel_text(&dir), fileops::second_name(&name.to_string_lossy()));
            let kind = if cut { FileOpKind::Move(src) } else { FileOpKind::Copy(src) };
            self.overlay = Overlay::FileOp(FileOpState { kind, field: TextField::new(&text) });
            return;
        }
        // The path itself, not its text: a name that is no UTF-8 or starts with a blank stays.
        match self.relocate_to(&src, dest, !cut) {
            Ok(()) if cut => self.tree_clip = None,
            Ok(()) => {}
            Err(e) => self.set_error(e),
        }
    }
}
