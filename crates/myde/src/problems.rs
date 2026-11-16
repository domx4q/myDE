//! Problems tool window: diagnostics of the active file, docked below the editor (impl App).

use crate::actions;
use crate::app::App;
use crate::overlay::ProblemsState;
use myde_core::Selections;
use myde_keymap::Lookup;
use myde_tui::input;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

impl App {
    /// (from, severity, message) of the active document's diagnostics, by position.
    pub fn problem_list(&self) -> Vec<(usize, u8, String)> {
        let Some(dv) = self.active_doc() else { return Vec::new() };
        let mut v: Vec<(usize, u8, String)> =
            dv.diags.iter().map(|d| (d.from, d.severity, d.message.clone())).collect();
        v.sort_by_key(|p| (p.0, p.1));
        v
    }

    /// `ActivateProblemsViewToolWindow` (Alt+6): open + focus, focus, or close when focused.
    pub fn toggle_problems(&mut self) {
        self.tree.focused = false;
        self.notes.focused = false;
        self.problems = match self.problems.take() {
            Some(p) if p.focused => None,
            Some(p) => Some(ProblemsState { focused: true, ..p }),
            None => {
                self.term.open = false;
                self.term.focused = false;
                self.run.open = false;
                self.run.focused = false;
                self.debug.open = false;
                self.debug.focused = false;
                Some(ProblemsState { selected: 0, focused: true })
            }
        };
    }

    /// `HideActiveWindow` (Shift+Esc). False when no tool window is open.
    pub fn hide_tool_window(&mut self) -> bool {
        if self.tree_focused() {
            self.tree.open = false;
            self.tree.focused = false;
            return true;
        }
        if self.notes_focused() {
            self.notes.open = false;
            self.notes.focused = false;
            return true;
        }
        if self.side_focused() {
            self.hide_side();
            return true;
        }
        if self.run.open {
            self.run.open = false;
            self.run.focused = false;
            return true;
        }
        if self.debug.open {
            self.debug.open = false;
            self.debug.focused = false;
            return true;
        }
        if self.term.open {
            self.term.open = false;
            self.term.focused = false;
            return true;
        }
        self.problems.take().is_some()
    }

    fn jump_to_problem(&mut self, idx: usize) {
        let Some((from, _, msg)) = self.problem_list().into_iter().nth(idx) else { return };
        let i = self.active;
        if let Some(dv) = self.docs.get_mut(i) {
            dv.doc.set_sels(Selections::caret(from.min(dv.doc.rope().len_chars())));
            dv.view.follow = true;
        }
        self.set_status(msg);
    }

    /// Ctrl+C in the panel: the problem as `file:line:col: Fehler: message`, like a compiler prints it.
    fn copy_problem(&mut self, idx: usize) {
        let Some((from, severity, msg)) = self.problem_list().into_iter().nth(idx) else {
            self.set_status("Nichts zu kopieren");
            return;
        };
        let Some(dv) = self.active_doc() else { return };
        let rope = dv.doc.rope();
        let from = from.min(rope.len_chars());
        let line = rope.char_to_line(from);
        let col = from - rope.line_to_char(line);
        let file = self.rel_text(&dv.doc.path);
        let text = format!("{file}:{}:{}: {}: {msg}", line + 1, col + 1, severity_name(severity));
        self.copy_text(text, "Problem");
    }

    /// Keys while the panel has the focus. Global shortcuts fall through; edits are swallowed.
    pub(crate) fn problems_key(&mut self, k: &KeyEvent) -> bool {
        if !self.problems.as_ref().is_some_and(|p| p.focused) {
            return false;
        }
        let n = self.problem_list().len();
        let last = n.saturating_sub(1);
        let shift = k.modifiers.contains(KeyModifiers::SHIFT);
        let p = self.problems.as_mut().expect("focused");
        match k.code {
            KeyCode::Up => p.selected = p.selected.saturating_sub(1),
            KeyCode::Down => p.selected = (p.selected + 1).min(last),
            KeyCode::PageUp => p.selected = p.selected.saturating_sub(10),
            KeyCode::PageDown => p.selected = (p.selected + 10).min(last),
            KeyCode::Home => p.selected = 0,
            KeyCode::End => p.selected = last,
            KeyCode::Esc if !shift => p.focused = false,
            KeyCode::Enter => {
                let idx = p.selected.min(last);
                p.focused = false;
                self.jump_to_problem(idx);
            }
            _ => {
                let idx = p.selected.min(last);
                let ids: Vec<String> = input::candidates(k)
                    .into_iter()
                    .flat_map(|ks| match self.keymap.lookup(None, ks) {
                        Lookup::Actions(v) => v,
                        _ => Vec::new(),
                    })
                    .collect();
                if ids.iter().any(|id| id == "$Copy") {
                    self.copy_problem(idx);
                    return true;
                }
                return ids.iter().any(|id| actions::at_caret(id))
                    || (ids.is_empty() && input::typed_char(k).is_some());
            }
        }
        true
    }

    pub fn problems_focused(&self) -> bool {
        self.problems.as_ref().is_some_and(|p| p.focused)
    }
}

/// LSP severity (1 error … 4 hint) as a word.
pub(crate) fn severity_name(severity: u8) -> &'static str {
    match severity {
        1 => "Fehler",
        2 => "Warnung",
        3 => "Info",
        _ => "Hinweis",
    }
}
