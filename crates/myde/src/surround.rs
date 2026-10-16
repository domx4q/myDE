//! Surround With (`Ctrl+Alt+T`, Spec 13.2): the menu and the template session over the new head.

use crate::app::App;
use crate::overlay::{Overlay, PickKind, PickState};
use myde_core::surround::{KINDS, surround};
use myde_core::template::Session;
use myde_core::{Change, Edit, Selections, Transaction};

/// C and C++ only (the other languages have other blocks).
pub(crate) fn c_like(app: &App) -> bool {
    app.active_doc().is_some_and(|d| matches!(d.doc.lang.id, "c" | "cpp"))
}

impl App {
    /// `SurroundWith`: menu for the selected lines (or the caret line).
    pub fn surround_with(&mut self) -> bool {
        if !c_like(self) {
            self.set_status("Umgeben mit gibt es nur für C/C++");
            return true;
        }
        let Some(dv) = self.active_doc() else { return false };
        let rope = dv.doc.rope();
        let s = dv.doc.sels().primary();
        let first = rope.char_to_line(s.from());
        let mut last = rope.char_to_line(s.to());
        // A selection ending at a line start ends on the line before.
        if last > first && rope.line_to_char(last) == s.to() {
            last -= 1;
        }
        let rows = KINDS.iter().enumerate().map(|(i, k)| format!("{}  {}", i + 1, k.1)).collect();
        self.overlay = Overlay::Pick(PickState {
            title: "Umgeben mit".into(),
            rows,
            selected: 0,
            kind: PickKind::Surround(first, last),
        });
        true
    }

    /// Wraps lines `first..=last` in menu entry `i`; its fields become a template session.
    pub(crate) fn apply_surround(&mut self, first: usize, last: usize, i: usize) {
        let unit = self.settings.indent_unit.clone();
        let Some(dv) = self.docs.get(self.active) else { return };
        if last >= dv.doc.rope().len_lines() {
            return;
        }
        let (from, to, parsed) = surround(dv.doc.rope(), first, last, KINDS[i].0, &unit);
        let version = dv.doc.version();
        let caret = from + parsed.end.unwrap_or(parsed.text.chars().count());
        let text = parsed.text.clone();
        crate::actions::edit_op(self, |d, _| {
            let tx = Transaction::new(d.rope(), vec![Change { from, to, text: text.clone() }]);
            Some(Edit::new(tx, Selections::caret(caret)))
        });
        let i = self.active;
        if self.docs[i].doc.version() == version {
            return; // read-only: edit_op said so
        }
        // The session's positions already include the edit: flush it from the change log first.
        self.after_event();
        if let Some(s) = Session::new(&parsed, from) {
            self.docs[i].doc.set_sels(s.selections());
            self.docs[i].template = Some(s);
        }
    }
}

impl App {
    /// `Unwrap` (Ctrl+Shift+Entf): menu of the blocks around the caret that can be unwrapped.
    pub fn unwrap_menu(&mut self) -> bool {
        if !c_like(self) {
            self.set_status("Auspacken gibt es nur für C/C++");
            return true;
        }
        let Some(dv) = self.active_doc() else { return false };
        let head = dv.doc.sels().primary().head;
        let opts = myde_core::unwrap::options(dv.doc.rope(), dv.doc.lang, head, &self.settings.indent_unit);
        if opts.is_empty() {
            self.set_status("Hier gibt es nichts auszupacken");
            return true;
        }
        let (rows, changes) = opts.into_iter().unzip();
        self.overlay =
            Overlay::Pick(PickState { title: "Auspacken".into(), rows, selected: 0, kind: PickKind::Unwrap(changes) });
        true
    }

    pub(crate) fn apply_unwrap(&mut self, ch: Change) {
        let at = ch.from;
        crate::actions::edit_op(self, |d, _| {
            (ch.to <= d.rope().len_chars())
                .then(|| Edit::new(Transaction::new(d.rope(), vec![ch.clone()]), Selections::caret(at)))
        });
    }
}
