//! Without the `lsp` feature (Spec 11.1): highlighting from the lexer alone.

use crate::app::App;
use std::time::Instant;

impl App {
    pub fn request_semantic(&mut self, _now: Instant) {}
}
