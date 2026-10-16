//! Inline Variable (`Ctrl+Alt+N`, Spec 13.2): the start value of a local variable replaces its
//! uses, the declaration goes. The places come from clangd's `documentHighlight`.

use crate::app::App;
use crate::lsp::Pending;
use crate::overlay::Overlay;
use myde_core::decl::{DeclError, InitError, decl_extent, initializer, needs_parens};
use myde_core::text::word_at;
use myde_core::textpos::{from_lsp_in, to_lsp_in};
use myde_core::{Change, Edit, Selections, Transaction};
use myde_lsp::protocol::{parse_range, path_to_uri, pos_json};
use myde_lsp::serde_json::{Value, json};
use std::path::PathBuf;

impl App {
    /// `Inline` (Ctrl+Alt+N) on the variable at the caret.
    pub fn inline_variable(&mut self) {
        let Some(dv) = self.active_doc() else { return };
        let rope = dv.doc.rope();
        let head = dv.doc.sels().primary().head;
        let (a, b) = word_at(rope, head);
        if a == b {
            return self.set_status("Kein Name am Caret");
        }
        let pos = to_lsp_in(rope, head, self.lsp.enc_of(&dv.doc.path));
        let params = json!({"textDocument": {"uri": path_to_uri(&dv.doc.path)}, "position": pos_json(pos)});
        let pending = Pending::Inline { doc: dv.doc.path.clone(), version: dv.doc.version(), head };
        self.lsp.sync(&self.docs);
        if self.lsp.request("textDocument/documentHighlight", params, pending).is_none() {
            self.set_status("clangd nicht bereit");
        }
    }

    pub(crate) fn on_inline(&mut self, result: Value, (doc, head, version): (PathBuf, usize, u64)) {
        let here = self.active_doc().map(|d| (d.doc.path.clone(), d.doc.sels().primary().head, d.doc.version()));
        if here != Some((doc.clone(), head, version)) || !matches!(self.overlay, Overlay::None) {
            return;
        }
        let enc = self.lsp.enc_of(&doc);
        let Some(dv) = self.active_doc() else { return };
        let (rope, lang) = (dv.doc.rope(), dv.doc.lang);
        // (from, to, kind): 1 text (the declaration), 2 read, 3 write.
        let mut spots: Vec<(usize, usize, u64)> = result
            .as_array()
            .map_or(&[][..], Vec::as_slice)
            .iter()
            .filter_map(|h| {
                let r = parse_range(&h["range"])?;
                Some((from_lsp_in(rope, r.0, enc), from_lsp_in(rope, r.1, enc), h["kind"].as_u64().unwrap_or(1)))
            })
            .collect();
        spots.sort();
        let (a, b) = word_at(rope, head);
        let name = rope.slice(a..b).to_string();
        let Some(&(decl, _, _)) = spots.iter().find(|s| s.2 == 1).or(spots.first()) else {
            return self.set_status(format!("„{name}“ ist hier keine Variable"));
        };
        if spots.iter().any(|s| s.2 == 3) {
            return self.set_status(format!("„{name}“ wird später geändert – nicht einbettbar"));
        }
        let extent = match decl_extent(rope, lang, decl) {
            Ok(e) => e,
            Err(DeclError::Parameter) => return self.set_status("Parameter lassen sich nicht einbetten"),
            Err(DeclError::Several) => {
                return self.set_status(format!(
                    "„{name}“ steht mit anderen Namen in einer Deklaration – bitte von Hand trennen"
                ));
            }
            Err(DeclError::Unknown) => return self.set_status(format!("Deklaration von „{name}“ nicht erkannt")),
        };
        if extent.top_level {
            return self.set_status("Nur lokale Variablen lassen sich einbetten");
        }
        let end = (extent.from..extent.to).rev().find(|&p| rope.char(p) == ';').map_or(extent.to, |p| p + 1);
        let value = match initializer(rope, lang, decl, end) {
            Ok((x, y)) => rope.slice(x..y).to_string(),
            Err(InitError::None) => return self.set_status(format!("„{name}“ hat keinen Startwert")),
            Err(InitError::Braced) => return self.set_status("Ein {…}-Startwert lässt sich nicht einbetten"),
        };
        let reads: Vec<(usize, usize)> =
            spots.iter().filter(|s| s.0 < extent.from || s.0 >= extent.to).map(|s| (s.0, s.1)).collect();
        let address = |p: usize| (0..p).rev().map(|q| rope.char(q)).find(|c| !c.is_whitespace()) == Some('&');
        if reads.iter().any(|r| address(r.0)) {
            return self.set_status(format!("Von „{name}“ wird die Adresse genommen – nicht einbettbar"));
        }
        let text = if needs_parens(&value) { format!("({value})") } else { value.clone() };
        let mut changes: Vec<Change> =
            reads.iter().map(|&(f, t)| Change { from: f, to: t, text: text.clone() }).collect();
        changes.push(Change { from: extent.from, to: extent.to, text: String::new() });
        changes.sort_by_key(|c| c.from);
        let caret = Transaction::new(rope, changes.clone())
            .map_pos(reads.first().map_or(extent.from, |r| r.0), myde_core::Assoc::After);
        crate::actions::edit_op(self, |d, _| {
            let tx = Transaction::new(d.rope(), changes.clone());
            Some(Edit::new(tx, Selections::caret(caret)))
        });
        let n = reads.len();
        let call = value.contains('(') && n > 1;
        self.set_status(match (n, call) {
            (0, _) => format!("„{name}“ war unbenutzt – Deklaration gelöscht"),
            (_, true) => format!("„{name}“ eingebettet – Achtung: der Aufruf läuft jetzt {n}-mal"),
            _ => format!("„{name}“ eingebettet ({n} Stellen)"),
        });
    }
}
