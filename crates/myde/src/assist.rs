//! Language features on top of the language server (impl App).

use crate::app::App;
use crate::docview::Diag;
use crate::lsp::Pending;
use myde_core::Selections;
use myde_lsp::LspEvent;
use myde_lsp::protocol::{from_lsp, parse_diagnostics};
use myde_lsp::serde_json::Value;

impl App {
    /// Processes all pending language server messages. Call once per event-loop round.
    pub fn poll_lsp(&mut self) {
        while let Some(ev) = self.lsp.poll() {
            match ev {
                LspEvent::Notification { method, params } => self.on_notification(&method, &params),
                other => {
                    if let Some((id, p, r)) = self.lsp.handle(other, &self.docs) {
                        self.on_response(id, p, r);
                    }
                }
            }
        }
    }

    fn on_notification(&mut self, method: &str, params: &Value) {
        if method == "textDocument/publishDiagnostics" {
            self.on_diagnostics(params);
        }
    }

    fn on_diagnostics(&mut self, params: &Value) {
        let Some((path, list)) = parse_diagnostics(params) else { return };
        let Some(dv) = self.docs.iter_mut().find(|d| d.doc.path == path) else { return };
        let rope = dv.doc.rope();
        let mut diags: Vec<Diag> = list
            .into_iter()
            .map(|d| {
                let from = from_lsp(rope, d.range.0);
                Diag { from, to: from_lsp(rope, d.range.1).max(from), severity: d.severity, message: d.message }
            })
            .collect();
        diags.sort_by_key(|d| (d.from, d.severity));
        dv.diags = diags;
    }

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

    fn on_response(&mut self, id: u64, p: Pending, r: Result<Value, String>) {
        let Ok(v) = r else { return };
        if p == Pending::Completion {
            self.on_completion(id, v)
        }
    }
}
