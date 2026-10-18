//! Notes panel on the right (Spec 7.7): note tabs beside the code, `Alt+3`, own tab order.
//!
//! All tabs stay in `App::docs`; `DocView::side` marks the panel's. `App::active` is the tab with
//! the focus; each area shows its most recently used tab.

use crate::app::{App, Pane};
use ratatui::crossterm::event::{MouseButton, MouseEventKind};
use ratatui::layout::{Position, Rect};

pub const MIN_SIDE: u16 = 30;
pub const MIN_CODE: u16 = 40;

#[derive(Default)]
pub struct SideState {
    /// Hidden with `Shift+Esc`/`Alt+3`; the tabs stay open.
    pub hidden: bool,
    /// Width set by the user (mouse or keys); `None` = the start width.
    pub width: Option<u16>,
}

impl App {
    /// A tool window (tree, notes tree, terminal, Run, Debug, Problems) has the keys.
    pub(crate) fn tool_focused(&self) -> bool {
        self.tree_focused()
            || self.notes_focused()
            || self.terminal_focused()
            || self.run_focused()
            || self.debug_focused()
            || self.problems_focused()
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

    /// No tool window has the keys any more: the editor gets them.
    pub(crate) fn unfocus_tools(&mut self) {
        self.tree.focused = false;
        self.notes.focused = false;
        self.term.focused = false;
        self.run.focused = false;
        self.debug.focused = false;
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

    /// Widths of code and panel in `room` columns: the user's width or 45 %, panel ≥ 30, code ≥ 40;
    /// too little room for both → the one with the active tab alone.
    pub(crate) fn pane_widths(&self, room: u16) -> (u16, u16) {
        if !self.side_visible() {
            return (room, 0);
        }
        if room < MIN_SIDE + MIN_CODE {
            // The area of the active tab: a tool window taking the focus does not switch it.
            return if self.active_doc().is_some_and(|d| d.side) { (0, room) } else { (room, 0) };
        }
        let w = self.side.width.unwrap_or((u32::from(room) * 45 / 100) as u16).clamp(MIN_SIDE, room - MIN_CODE);
        (room - w, w)
    }

    /// Text areas of code and panel from the last frame (width 0 = not shown).
    pub fn pane_bodies(&self) -> (Rect, Rect) {
        (self.layout.code.body, self.layout.side.body)
    }

    /// The bottom window (Problems, Run or Terminal) from the last frame; width 0 = none.
    pub fn layout_bottom(&self) -> Rect {
        if self.layout.problems.width > 0 { self.layout.problems } else { self.layout.console }
    }

    /// Where the kitty image goes (last frame).
    pub fn image_area(&self) -> Option<Rect> {
        self.image_want.as_ref().map(|(_, r)| *r)
    }

    /// `ResizeToolWindowLeft/Right` (Ctrl+Alt+Shift+←/→) while the panel has the focus: ← widens.
    pub(crate) fn resize_side(&mut self, delta: i16) -> bool {
        if !self.side_focused() || self.layout.side.body.width == 0 {
            return false;
        }
        // From the stored width (several presses between two frames), within what the last frame allowed.
        let room = self.layout.code.body.width + self.layout.side.body.width + 1;
        let cur = self.side.width.unwrap_or(self.layout.side.body.width + 1);
        let cur = cur.clamp(MIN_SIDE, room.saturating_sub(MIN_CODE).max(MIN_SIDE));
        self.side.width = Some(cur.saturating_add_signed(delta).max(MIN_SIDE));
        true
    }

    /// Pressing on the panel's border column starts a drag; dragging moves it. True when handled.
    /// Alone (narrow terminal) the panel has no border: the column left of it belongs to the tree.
    pub(crate) fn side_border_mouse(&mut self, kind: MouseEventKind, x: u16, y: u16) -> bool {
        let side = self.layout.side.body;
        match kind {
            MouseEventKind::Down(MouseButton::Left)
                if side.width > 0
                    && matches!(self.overlay, crate::overlay::Overlay::None | crate::overlay::Overlay::Find(_))
                    && self.layout.code.body.width > 0
                    && side.x > 0
                    && x == side.x - 1
                    && (self.layout.side.tabs.y..side.bottom()).contains(&y) =>
            {
                self.mouse.resizing = true;
                true
            }
            MouseEventKind::Drag(MouseButton::Left) if self.mouse.resizing => {
                // Clamped when drawn (panel ≥ 30, code ≥ 40).
                self.side.width = Some(side.right().saturating_sub(x).max(1));
                true
            }
            MouseEventKind::Up(_) if self.mouse.resizing => {
                self.mouse.resizing = false;
                true
            }
            _ => false,
        }
    }

    /// A click into the other pane moves the focus there first; the click then acts in it.
    pub(crate) fn focus_pane_at(&mut self, x: u16, y: u16) {
        let pos = Position::new(x, y);
        let hit = |p: &Pane| p.body.width > 0 && (p.tabs.contains(pos) || p.body.contains(pos));
        let side = if hit(&self.layout.side) {
            true
        } else if hit(&self.layout.code) {
            false
        } else {
            return;
        };
        if side == self.side_focused() && !self.tool_focused() {
            return;
        }
        let Some(i) = self.shown_in(side) else {
            self.unfocus_tools();
            return;
        };
        self.unfocus_tools();
        self.activate(i);
        let p = if side { &self.layout.side } else { &self.layout.code };
        let (tabs, body, gutter, hits) = (p.tabs, p.body, p.gutter, p.tab_hits.clone());
        self.layout.tabs = tabs;
        self.layout.editor = body;
        self.layout.gutter = gutter;
        self.layout.tab_hits = hits;
    }

    /// `EditorToggleUseSoftWraps` (Alt+Z): soft wrap of the active tab on or off (Spec 7.9).
    pub fn toggle_soft_wrap(&mut self) {
        let Some(dv) = self.docs.get_mut(self.active) else { return };
        dv.view.wrap = !dv.view.wrap;
        dv.view.top_sub = 0;
        dv.view.left = 0;
        dv.view.follow = true;
        // The goal column counts screen columns of a row with wrap, of the line without.
        let sels = dv.doc.sels().map(|s| myde_core::selection::Selection { goal: None, ..s });
        dv.doc.set_sels(sels);
        let msg = match (dv.reading.is_some(), dv.view.wrap) {
            (true, _) => "Leseansicht bricht immer um – gilt nach F4",
            (false, true) => "Zeilenumbruch an",
            (false, false) => "Zeilenumbruch aus",
        };
        self.set_status(msg);
    }
}
