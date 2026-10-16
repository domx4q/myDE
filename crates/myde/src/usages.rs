//! Usage highlighting (Spec 13.1): the places of the name at the caret, lit up after the caret
//! rests on it, or kept with Ctrl+Shift+F7 until Esc.

use crate::app::App;
use crate::docview::Usages;
use crate::lsp::Pending;
use crate::overlay::Overlay;
use myde_core::text::word_at;
use myde_core::textpos::{from_lsp_in, to_lsp_in};
use myde_core::transaction::{Assoc, Change};
use myde_lsp::protocol::{parse_range, path_to_uri, pos_json};
use myde_lsp::serde_json::{Value, json};
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// How long the caret rests on a name before its places light up.
const REST: Duration = Duration::from_millis(300);

impl App {
    /// Asks for the places once the caret rested on a name (setting `highlight_usages`).
    pub(crate) fn tick_usages(&mut self, now: Instant) {
        if !self.config.editor.highlight_usages || !matches!(self.overlay, Overlay::None) {
            return;
        }
        let Some(dv) = self.active_doc() else { return };
        let s = dv.doc.sels();
        let busy = dv.usages.as_ref().is_some_and(|u| u.pinned) || dv.rename.is_some() || dv.template.is_some();
        if busy || !crate::lsp::lsp_doc(dv) || s.ranges().len() > 1 || !s.primary().is_empty() {
            return;
        }
        let place = (dv.doc.path.clone(), s.primary().head, dv.doc.version());
        if dv.usages.as_ref().is_some_and(|u| u.version == place.2 && u.word.0 <= place.1 && place.1 <= u.word.1) {
            return;
        }
        let due = match &mut self.usage_rest {
            Some((p, since, asked)) if *p == place => {
                let due = !*asked && now.saturating_duration_since(*since) >= REST;
                *asked |= due;
                due
            }
            _ => {
                self.usage_rest = Some((place, now, false));
                false
            }
        };
        if due {
            self.request_highlight(false);
        }
    }

    /// `HighlightUsagesInFile` (Ctrl+Shift+F7): keeps the places lit; again: off.
    pub fn highlight_usages_in_file(&mut self) {
        if self.docs.get_mut(self.active).is_some_and(|dv| dv.clear_pinned_usages()) {
            return;
        }
        self.request_highlight(true);
    }

    fn request_highlight(&mut self, pin: bool) {
        let Some(dv) = self.active_doc() else { return };
        let rope = dv.doc.rope();
        let head = dv.doc.sels().primary().head;
        let (a, b) = word_at(rope, head);
        if a == b {
            if pin {
                self.set_status("Kein Name am Caret");
            }
            return;
        }
        let pos = to_lsp_in(rope, head, self.lsp.enc_of(&dv.doc.path));
        let params = json!({"textDocument": {"uri": path_to_uri(&dv.doc.path)}, "position": pos_json(pos)});
        let pending = Pending::Highlight { doc: dv.doc.path.clone(), version: dv.doc.version(), head, pin };
        self.lsp.sync(&self.docs);
        if self.lsp.request("textDocument/documentHighlight", params, pending).is_none() && pin {
            self.set_status("clangd nicht bereit");
        }
    }

    pub(crate) fn on_highlight(&mut self, result: Value, (doc, head, version): (PathBuf, usize, u64), pin: bool) {
        let enc = self.lsp.enc_of(&doc);
        let i = self.active;
        let Some(dv) = self.docs.get_mut(i) else { return };
        if (&dv.doc.path, dv.doc.sels().primary().head, dv.doc.version()) != (&doc, head, version) {
            return; // the caret moved on
        }
        let rope = dv.doc.rope();
        let mut ranges: Vec<(usize, usize, bool)> = result
            .as_array()
            .map_or(&[][..], Vec::as_slice)
            .iter()
            .filter_map(|h| {
                let r = parse_range(&h["range"])?;
                let (a, b) = (from_lsp_in(rope, r.0, enc), from_lsp_in(rope, r.1, enc));
                (a < b).then_some((a, b, h["kind"].as_u64() == Some(3)))
            })
            .collect();
        ranges.sort();
        let mut end = 0;
        ranges.retain(|r| {
            let keep = r.0 >= end;
            end = end.max(r.1);
            keep
        });
        if ranges.is_empty() {
            dv.usages = None;
            if pin {
                self.set_status("Keine Verwendungen gefunden");
            }
            return;
        }
        dv.usages = Some(Usages { version, word: word_at(rope, head), ranges, pinned: pin });
    }

    /// After edits (`log`) and caret moves of tab `i`: pinned places move with the text, others
    /// end with any edit or when the caret leaves the name.
    pub(crate) fn usages_after_event(&mut self, i: usize, log: &[Vec<Change>]) {
        let Some(dv) = self.docs.get_mut(i) else { return };
        let Some(u) = &mut dv.usages else { return };
        let head = dv.doc.sels().primary().head;
        let keep = if u.pinned {
            if !log.is_empty() {
                let map = |(a, b): (usize, usize)| {
                    (myde_core::map_through(log, a, Assoc::After), myde_core::map_through(log, b, Assoc::Before))
                };
                u.ranges = u
                    .ranges
                    .iter()
                    .map(|&(a, b, w)| (map((a, b)), w))
                    .map(|((a, b), w)| (a, b, w))
                    .filter(|r| r.0 < r.1)
                    .collect();
                u.word = map(u.word);
                u.version = dv.doc.version();
            }
            !u.ranges.is_empty()
        } else {
            log.is_empty() && u.word.0 <= head && head <= u.word.1
        };
        if !keep {
            dv.usages = None;
            self.usage_rest = None;
        }
    }
}
