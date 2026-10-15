//! Notes panel on the right (Spec 7.7): note tabs beside the code, `Alt+3`, own tab order.
//!
//! All tabs stay in `App::docs`; `DocView::side` marks the panel's. `App::active` is the tab with
//! the focus; each area shows its most recently used tab.

use crate::app::App;

#[derive(Default)]
pub struct SideState {
    /// Hidden with `Shift+Esc`/`Alt+3`; the tabs stay open.
    pub hidden: bool,
    /// Width set by the user (mouse or keys); `None` = the start width.
    pub width: Option<u16>,
}

impl App {
    /// A tool window (tree, notes tree, terminal, Run, Problems) has the keys.
    pub(crate) fn tool_focused(&self) -> bool {
        self.tree.focused
            || self.notes.focused
            || self.term.focused
            || self.run.focused
            || self.problems.as_ref().is_some_and(|p| p.focused)
    }

    /// The notes panel has the keys.
    pub fn side_focused(&self) -> bool {
        !self.tool_focused() && self.active_doc().is_some_and(|d| d.side)
    }

    /// The panel is drawn: it has tabs and is not hidden.
    pub fn side_visible(&self) -> bool {
        !self.side.hidden && self.docs.iter().any(|d| d.side)
    }

    /// The tab an area shows: its most recently used one.
    pub fn shown_in(&self, side: bool) -> Option<usize> {
        self.mru
            .iter()
            .find_map(|p| self.docs.iter().position(|d| d.side == side && d.doc.path == *p))
            .or_else(|| self.docs.iter().rposition(|d| d.side == side))
    }

    fn unfocus_tools(&mut self) {
        self.tree.focused = false;
        self.notes.focused = false;
        self.term.focused = false;
        self.run.focused = false;
        if let Some(p) = &mut self.problems {
            p.focused = false;
        }
    }

    /// `ActivateFindToolWindow` (Alt+3): hidden → show and focus; shown → focus; focused → hide.
    pub fn toggle_side(&mut self) {
        let Some(i) = self.shown_in(true) else {
            self.set_status("Keine Notiz offen – Alt+2 öffnet den Notizbaum");
            return;
        };
        if self.side_focused() {
            self.hide_side();
            return;
        }
        self.unfocus_tools();
        self.activate(i);
    }

    /// The code area gets the focus; false when it has no tab.
    pub fn focus_code(&mut self) -> bool {
        let Some(i) = self.shown_in(false) else { return false };
        self.unfocus_tools();
        self.activate(i);
        true
    }

    /// Hides the panel and focuses the code; refused without a code tab (keys need a visible tab).
    pub fn hide_side(&mut self) -> bool {
        if !self.focus_code() {
            self.set_status("Keine Datei im Code offen");
            return false;
        }
        self.side.hidden = true;
        true
    }

    /// Esc in a read-only note in the panel: back to the code (Spec 7.7).
    pub(crate) fn leave_locked_note(&mut self) -> bool {
        let locked = self.active_doc().is_some_and(|d| d.side && d.doc.read_only.is_some());
        locked && self.focus_code()
    }
}
