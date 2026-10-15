//! Without the `templates` feature (Spec 11.1): no templates, nothing to expand.

use crate::app::App;
use myde_lsp::protocol::CompletionItem;
use std::path::Path;

#[derive(Default)]
pub struct Templates {
    _none: (),
}

impl Templates {
    pub fn load(_config_dir: &Path) -> (Templates, Option<String>) {
        (Templates::default(), None)
    }
}

impl App {
    pub fn expand_template_at_caret(&mut self) -> bool {
        false
    }

    pub fn expand_template(&mut self, _abbr: &str, _start: usize) -> bool {
        false
    }

    pub(crate) fn template_items(&mut self) -> Vec<CompletionItem> {
        Vec::new()
    }
}
