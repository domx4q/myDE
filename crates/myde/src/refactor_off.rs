//! Without the `lsp` feature (Spec 11.1): no rename session can start.

use crate::app::App;

impl App {
    pub fn in_inplace_rename(&self) -> bool {
        false
    }

    pub fn cancel_inplace_rename(&mut self) -> bool {
        false
    }

    pub fn finish_inplace_renames(&mut self) {}

    pub fn commit_inplace_rename(&mut self, _i: usize) {}
}
