//! One open document with its view, highlighter and journal.

use myde_core::brackets;
use myde_core::journal::Journal;
use myde_core::lexer::Highlighter;
use myde_core::{Document, Selections};
use myde_tui::view::ViewState;
use std::time::Instant;

pub struct DocView {
    pub doc: Document,
    pub view: ViewState,
    pub hl: Highlighter,
    pub journal: Option<Journal>,
    pub expand_stack: Vec<Selections>,
    pub last_edit: Option<Instant>,
    brackets: Option<(u64, Vec<(usize, char)>)>,
}

impl DocView {
    pub fn new(doc: Document) -> Self {
        Self {
            hl: Highlighter::new(doc.lang),
            doc,
            view: ViewState::default(),
            journal: None,
            expand_stack: Vec::new(),
            last_edit: None,
            brackets: None,
        }
    }

    pub fn title(&self) -> String {
        self.doc
            .path
            .file_name()
            .map_or_else(|| self.doc.path.display().to_string(), |n| n.to_string_lossy().into_owned())
    }

    pub fn bracket_list(&mut self) -> &[(usize, char)] {
        let v = self.doc.version();
        if self.brackets.as_ref().is_none_or(|b| b.0 != v) {
            self.brackets = Some((v, brackets::scan(self.doc.rope(), self.doc.lang)));
        }
        &self.brackets.as_ref().expect("computed above").1
    }

    pub fn brace_match(&mut self) -> Option<(usize, usize)> {
        let head = self.doc.sels().primary().head;
        brackets::matching(self.bracket_list(), head)
    }
}
