//! Field sessions (live templates and in-place rename): Tab/Shift+Tab between fields, Esc ends.
//! Part of the core: the rename works without the `templates` feature.

use crate::app::App;
use myde_core::{Rope, Selections};

impl App {
    /// `NextTemplateVariable` / `PreviousTemplateVariable`. False without a session.
    pub fn template_step(&mut self, forward: bool) -> bool {
        let i = self.active;
        let Some(dv) = self.docs.get_mut(i) else { return false };
        let Some(s) = dv.template.as_mut() else { return false };
        if s.step(forward) {
            let sels = s.selections();
            dv.doc.set_sels(sels);
        } else {
            let end = s.end();
            dv.template = None;
            dv.doc.set_sels(Selections::caret(end));
        }
        dv.view.follow = true;
        true
    }

    /// Esc during a session: keep the primary caret, drop the field selections.
    pub fn end_template(&mut self) -> bool {
        let i = self.active;
        let Some(dv) = self.docs.get_mut(i) else { return false };
        if dv.template.take().is_none() {
            return false;
        }
        let head = dv.doc.sels().primary().head;
        dv.doc.set_sels(Selections::caret(head));
        true
    }

    pub fn in_template(&self) -> bool {
        self.active_doc().is_some_and(|dv| dv.template.is_some())
    }

    /// The selection is a whole field value: the next typed key replaces it. A part selected by
    /// hand is an ordinary selection (a typed bracket surrounds it).
    pub fn field_selected(&self) -> bool {
        self.active_doc().is_some_and(|dv| {
            let p = dv.doc.sels().primary();
            dv.template.as_ref().is_some_and(|s| !p.is_empty() && s.places().contains(&(p.from(), p.to())))
        })
    }
}

/// Text of a place, clamped to the document.
pub(crate) fn place_text(rope: &Rope, (a, b): (usize, usize)) -> String {
    let n = rope.len_chars();
    rope.slice(a.min(n)..b.clamp(a.min(n), n)).to_string()
}
