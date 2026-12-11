//! Navigation (impl App): jumps with Back/Forward, error places, choice lists. Part of the core.

use crate::app::App;
use crate::docview::Diag;
use crate::overlay::{Overlay, PickKind, PickState};
use myde_core::Selections;
use myde_core::textpos::{Enc, LspPos, from_lsp_in};
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use std::path::{Path, PathBuf};

impl App {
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

    /// `ShowErrorDescription` (Ctrl+F1): the full messages at the caret (else on its line, else the
    /// error in the status bar) in a popup that scrolls and copies (Ctrl+C).
    pub fn show_error_description(&mut self) {
        let mut lines: Vec<String> = Vec::new();
        if let Some(dv) = self.active_doc() {
            let rope = dv.doc.rope();
            let len = rope.len_chars();
            let head = dv.doc.sels().primary().head;
            let line = rope.char_to_line(head.min(len));
            let mut here: Vec<&Diag> =
                dv.diags.iter().filter(|d| d.from <= head && head <= d.to.max(d.from + 1)).collect();
            if here.is_empty() {
                here = dv.diags.iter().filter(|d| rope.char_to_line(d.from.min(len)) == line).collect();
            }
            here.sort_by_key(|d| (d.severity, d.from));
            for d in here {
                let from = d.from.min(len);
                let l = rope.char_to_line(from);
                if !lines.is_empty() {
                    lines.push(String::new());
                }
                lines.push(format!(
                    "{} · Zeile {}, Spalte {}",
                    crate::problems::severity_name(d.severity),
                    l + 1,
                    from - rope.line_to_char(l) + 1
                ));
                lines.extend(d.message.lines().map(str::to_string));
            }
        }
        if lines.is_empty() {
            if let Some((msg, true)) = &self.status {
                lines.push(msg.clone());
            }
        }
        if lines.is_empty() {
            self.set_status("Kein Fehler am Caret");
            return;
        }
        self.overlay = Overlay::Doc(crate::overlay::DocState::new("Fehlerbeschreibung", lines));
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

    pub(crate) fn go_to_place(&mut self, (path, pos): (PathBuf, usize)) {
        self.open(&path);
        if let Some(i) = self.docs.iter().position(|d| d.doc.path == path) {
            self.jump(i, pos);
        }
    }

    /// The place can be shown: an open tab, a file or a note (an embedded one is no file).
    fn place_exists(&self, path: &Path) -> bool {
        self.docs.iter().any(|d| d.doc.path == path)
            || path.is_file()
            || self.note_rel(path).is_some_and(|rel| self.note_bytes(&rel).is_some())
    }

    pub fn nav_back(&mut self) {
        // Files deleted since are skipped: opening one would show an empty new file.
        while self.back.last().is_some_and(|(p, _)| !self.place_exists(p)) {
            self.back.pop();
        }
        let Some(target) = self.back.pop() else { return };
        if let Some(here) = self.current_place() {
            self.forward.push(here);
        }
        self.go_to_place(target);
    }

    pub fn nav_forward(&mut self) {
        while self.forward.last().is_some_and(|(p, _)| !self.place_exists(p)) {
            self.forward.pop();
        }
        let Some(target) = self.forward.pop() else { return };
        if let Some(here) = self.current_place() {
            self.back.push(here);
        }
        self.go_to_place(target);
    }

    /// Jumps to an LSP place (opening the file if needed); the old place goes on the Back stack.
    pub(crate) fn go_to_lsp_place(&mut self, path: PathBuf, pos: LspPos) {
        // Places from a server count like that server.
        let enc = self.lsp.enc_of(&path);
        self.go_to_place_in(path, pos, enc);
    }

    /// Jumps to line and column `pos` (0-based) whose column counts in `enc` units.
    pub(crate) fn go_to_place_in(&mut self, path: PathBuf, pos: LspPos, enc: Enc) {
        let here = self.current_place();
        self.open(&path);
        let Some(i) = self.docs.iter().position(|d| d.doc.path == path) else { return };
        if let Some(h) = here {
            self.push_back(h);
            self.forward.clear();
        }
        let p = from_lsp_in(self.docs[i].doc.rope(), pos, enc);
        self.jump(i, p);
    }

    /// Keys of a choice list: arrows, Enter chooses, Esc closes; everything else is swallowed.
    pub(crate) fn pick_key(&mut self, k: &KeyEvent) -> bool {
        #[cfg(feature = "lsp")]
        if self.calls_key(k) {
            return true;
        }
        // Safe Delete listed the uses and asks for Alt+Entf again: that press deletes.
        #[cfg(feature = "lsp")]
        if self.safe_delete_armed.is_some()
            && matches!(&self.overlay, Overlay::Pick(p) if matches!(p.kind, PickKind::Usages(_)))
            && self.key_actions(k).iter().any(|id| id == "SafeDelete")
        {
            self.overlay = Overlay::None;
            self.safe_delete();
            return true;
        }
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
            // Surround With: the digit picks the entry at once.
            KeyCode::Char(c @ '1'..='9')
                if k.modifiers.is_empty()
                    && matches!(p.kind, PickKind::Surround(..))
                    && (c as usize - '1' as usize) < p.rows.len() =>
            {
                p.selected = c as usize - '1' as usize;
                if let Overlay::Pick(p) = std::mem::replace(&mut self.overlay, Overlay::None) {
                    self.choose(p);
                }
            }
            KeyCode::Delete if matches!(p.kind, PickKind::Paste) => self.forget_history_entry(),
            KeyCode::Delete if matches!(p.kind, PickKind::Scratches(_)) => {
                if let Overlay::Pick(PickState { kind: PickKind::Scratches(mut list), selected, .. }) =
                    std::mem::replace(&mut self.overlay, Overlay::None)
                {
                    if selected < list.len() {
                        self.delete_scratch(list.swap_remove(selected));
                    }
                }
            }
            #[cfg(feature = "run")]
            KeyCode::F(4) | KeyCode::Delete
                if matches!(&p.kind, PickKind::RunConfig(l)
                    if matches!(l.get(p.selected), Some(crate::runconfig::Entry::Config(_)))) =>
            {
                let (edit, sel) = (k.code == KeyCode::F(4), p.selected);
                if let Overlay::Pick(PickState { kind: PickKind::RunConfig(list), .. }) =
                    std::mem::replace(&mut self.overlay, Overlay::None)
                {
                    if let Some(e) = list.get(sel) {
                        if edit { self.run_entry_edit(e) } else { self.run_entry_delete(e) }
                    }
                }
            }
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
            PickKind::Paste => self.paste_from_history(p.selected),
            PickKind::Surround(first, last, version) => {
                if self.menu_still_fits(&version) {
                    self.apply_surround(first, last, p.selected);
                }
            }
            PickKind::Constant(mut lists, at, version) => {
                if p.selected < lists.len() && self.menu_still_fits(&version) {
                    self.apply_constant(lists.swap_remove(p.selected), at);
                }
            }
            PickKind::Unwrap(mut list, version) => {
                if p.selected < list.len() && self.menu_still_fits(&version) {
                    self.apply_unwrap(list.swap_remove(p.selected));
                }
            }
            PickKind::NewScratch(exts) => {
                if let Some(e) = exts.get(p.selected) {
                    self.new_scratch(e);
                }
            }
            PickKind::Scratches(list) => {
                if let Some(path) = list.get(p.selected) {
                    self.open(path);
                }
            }
            PickKind::Menu(ids) => {
                if let Some(id) = ids.get(p.selected) {
                    crate::actions::dispatch(self, id);
                }
            }
            #[cfg(feature = "lsp")]
            PickKind::Usages(list) => {
                if let Some((path, pos)) = list.get(p.selected).cloned() {
                    self.go_to_lsp_place(path, pos);
                }
            }
            #[cfg(feature = "lsp")]
            PickKind::Calls(_, tree) => self.call_chosen(&tree, p.selected),
            #[cfg(feature = "lsp")]
            PickKind::Actions(path, versions, list) => {
                if let Some(a) = list.get(p.selected).cloned() {
                    if self.action_still_fits(&path, &a, &versions) {
                        self.run_code_action(&path, a);
                    }
                }
            }
            #[cfg(feature = "run")]
            PickKind::Program(list) => {
                if let Some(p) = list.get(p.selected).cloned() {
                    self.program_chosen(p);
                }
            }
            #[cfg(feature = "run")]
            PickKind::RunConfig(mut list) => {
                if p.selected < list.len() {
                    self.run_entry_chosen(list.swap_remove(p.selected));
                }
            }
            #[cfg(feature = "git")]
            PickKind::Vcs(ids) => match ids.get(p.selected) {
                Some(&crate::git::SHOW_OUTPUT) => self.show_git_output(),
                Some(id) => {
                    crate::actions::dispatch(self, id);
                }
                None => {}
            },
        }
    }
}
