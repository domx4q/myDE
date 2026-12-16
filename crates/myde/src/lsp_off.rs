//! Without the `lsp` feature (Spec 11.1): no language server; the editor works on its own.

use crate::docview::DocView;
use std::path::PathBuf;
use std::time::Instant;

pub use crate::app::Waker;
pub use crate::docview::lsp_doc;

pub struct Lsp;

impl Lsp {
    pub fn new(_cmds: Vec<(&'static str, Vec<String>)>, _gated: Vec<&'static str>, _root: PathBuf) -> Self {
        Lsp
    }

    pub fn set_waker(&self, _w: Waker) {}

    pub fn is_ready(&self) -> bool {
        false
    }

    pub fn is_ready_for(&self, _path: &std::path::Path) -> bool {
        false
    }

    pub fn restart(&mut self) {}

    pub fn compile_db_changed(&mut self) {}

    pub fn reset(&mut self) {}

    pub fn ensure_started(&mut self, _docs: &[DocView]) {}

    pub fn sync(&mut self, _docs: &[DocView]) {}

    pub fn saved(&mut self, _path: &std::path::Path, _docs: &[DocView]) {}

    pub fn tick(&mut self, _now: Instant) {}

    pub fn enc_of(&self, _path: &std::path::Path) -> myde_core::textpos::Enc {
        myde_core::textpos::Enc::Utf32
    }

    /// The language's usual server, for messages.
    pub fn name_for(&self, path: &std::path::Path) -> String {
        myde_core::Lang::from_path(path).server.first().map_or_else(|| "Sprachserver".into(), |s| s.to_string())
    }

    pub fn label_for(&self, _dv: &DocView) -> Option<String> {
        None
    }
}
