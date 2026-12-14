//! Parameter name hints (Spec 13.5): clangd's inlay hints of kind "parameter", asked for the
//! whole file once typing pauses; between answers they move with the text.

use crate::app::App;
use crate::lsp::{Pending, lsp_doc};
use myde_core::Assoc;
use myde_core::text::last_line;
use myde_core::textpos::{from_lsp_in, to_lsp_in};
use myde_core::transaction::Change;
use myde_lsp::protocol::{LspPos, lsp_u32, path_to_uri, pos_json};
use myde_lsp::serde_json::{Value, json};
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// Typing pause before hints are asked again, and how long an unanswered question blocks the next.
const IDLE: Duration = Duration::from_millis(300);
const RETRY: Duration = Duration::from_secs(5);

impl App {
    pub(crate) fn request_inlays(&mut self, now: Instant) {
        if !self.inlay_hints {
            return;
        }
        let Some(dv) = self.docs.get(self.active) else { return };
        if !lsp_doc(dv) || !self.lsp.is_ready_for(&dv.doc.path) || !self.lsp.has_inlays(&dv.doc.path) {
            return;
        }
        let v = dv.doc.version();
        let idle = dv.last_edit.is_none_or(|t| now.saturating_duration_since(t) >= IDLE);
        let asked = dv.inlay_asked.is_some_and(|(av, t)| av == v && now.saturating_duration_since(t) < RETRY);
        if dv.inlay_version == Some(v) || asked || !idle {
            return;
        }
        let rope = dv.doc.rope();
        let end = to_lsp_in(rope, rope.len_chars(), self.lsp.enc_of(&dv.doc.path));
        let params = json!({"textDocument": {"uri": path_to_uri(&dv.doc.path)},
                            "range": {"start": pos_json((0, 0)), "end": pos_json(end)}});
        let pending = Pending::Inlays { doc: dv.doc.path.clone(), version: v };
        self.lsp.sync(&self.docs);
        if self.lsp.request("textDocument/inlayHint", params, pending).is_some() {
            self.docs[self.active].inlay_asked = Some((v, now));
        }
    }

    pub(crate) fn on_inlays(&mut self, result: Value, doc: PathBuf, version: u64) {
        let enc = self.lsp.enc_of(&doc);
        // Asked before the tab became a hex view: its dump has other places.
        let Some(dv) = self.docs.iter_mut().find(|d| d.doc.path == doc && d.hex.is_none()) else { return };
        dv.inlay_asked = None;
        if dv.doc.version() != version {
            return; // stale: the next pause asks again
        }
        let rope = dv.doc.rope();
        let mut hints: Vec<(usize, String)> = result
            .as_array()
            .map_or(&[][..], Vec::as_slice)
            .iter()
            .filter(|h| h["kind"].as_u64() == Some(2))
            .filter_map(|h| {
                let pos: LspPos = (lsp_u32(&h["position"]["line"])?, lsp_u32(&h["position"]["character"])?);
                // A line past the end would be clamped onto the last one.
                if pos.0 as usize > last_line(rope) {
                    return None;
                }
                let label = match &h["label"] {
                    Value::String(s) => s.clone(),
                    Value::Array(parts) => parts.iter().filter_map(|p| p["value"].as_str()).collect(),
                    _ => return None,
                };
                let left = if h["paddingLeft"].as_bool() == Some(true) { " " } else { "" };
                let right = if h["paddingRight"].as_bool() == Some(true) { " " } else { "" };
                Some((from_lsp_in(rope, pos, enc), format!("{left}{label}{right}")))
            })
            .collect();
        hints.sort_by_key(|h| h.0);
        dv.inlays = hints;
        dv.inlay_version = Some(version);
    }

    /// After edits (`log`) of tab `i`: hints move with the text; one inside or at a change goes.
    pub(crate) fn inlays_after_event(&mut self, i: usize, log: &[Vec<Change>]) {
        let Some(dv) = self.docs.get_mut(i) else { return };
        if log.is_empty() || dv.inlays.is_empty() {
            return;
        }
        // A hint stays while the char after it stays: nothing inserted at it, nothing deleted.
        dv.inlays.retain_mut(|(p, _)| {
            let map = |q: usize, assoc| myde_core::map_through(log, q, assoc);
            let a = map(*p, Assoc::Before);
            let kept = map(*p, Assoc::After) == a && map(*p + 1, Assoc::Before) == a + 1;
            *p = a;
            kept
        });
        // Moving by rows before the next frame already needs the new places.
        if self.inlay_hints {
            dv.view.inlays = crate::docview::inlay_widths(&dv.inlays);
        }
    }

    /// `ToggleInlayHints`: on or off for this session.
    pub fn toggle_inlays(&mut self) {
        self.inlay_hints = !self.inlay_hints;
        for dv in &mut self.docs {
            dv.inlay_version = None;
            dv.inlay_asked = None;
            if !self.inlay_hints {
                dv.inlays.clear();
                dv.view.inlays.clear();
            }
        }
        self.set_status(if self.inlay_hints { "Parameternamen an" } else { "Parameternamen aus" });
    }
}
