//! Language features on top of the language server (impl App).

use crate::app::App;
use crate::lsp::Pending;
use myde_lsp::LspEvent;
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
        let _ = (method, params);
    }

    fn on_response(&mut self, id: u64, p: Pending, r: Result<Value, String>) {
        let _ = (id, p, r);
    }
}
