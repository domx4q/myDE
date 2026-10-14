//! JetBrains action IDs → editor operations.

use crate::app::App;
use myde_core::{Document, Edit, ReadOnly, Settings};
use std::time::Instant;

/// Applies an edit to the active document. Returns false when no document is open.
pub fn edit_op(app: &mut App, f: impl FnOnce(&Document, &Settings) -> Option<Edit>) -> bool {
    let st = app.settings.clone();
    let i = app.active;
    let Some(dv) = app.docs.get_mut(i) else { return false };
    let Some(e) = f(&dv.doc, &st) else { return true };
    match dv.doc.apply(e) {
        Ok(()) => {
            dv.view.follow = true;
            dv.last_edit = Some(Instant::now());
            dv.expand_stack.clear();
        }
        Err(ReadOnly(r)) => app.set_error(format!("Schreibgeschützt: {r}")),
    }
    true
}
