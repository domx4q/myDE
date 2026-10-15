//! Without the `lsp` feature (Spec 11.1): no server messages, Ctrl+W without server ranges.

use crate::app::App;

impl App {
    pub fn poll_lsp(&mut self) {}

    pub fn request_selection_ranges(&mut self, _pos: usize) {}
}
