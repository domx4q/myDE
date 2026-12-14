//! myDE core: editor logic without UI.
pub mod brackets;
pub mod build;
pub mod carets;
pub mod clock;
pub mod constant;
pub mod crc32;
pub mod decl;
pub mod diff;
pub mod document;
pub mod edit;
pub mod expand;
pub mod extract;
pub mod fileio;
pub mod fileops;
pub mod folds;
pub mod fuzzy;
pub mod git;
pub mod hexdump;
pub mod hippie;
pub mod history;
pub mod image;
pub mod journal;
pub mod lang;
pub mod lexer;
pub mod libc;
pub mod lines;
pub mod local_history;
pub mod locations;
pub mod manpage;
pub mod markdown;
pub mod movement;
pub mod notes;
pub mod notes_pack;
pub mod numinfo;
pub mod paths;
pub mod pathsearch;
pub mod project;
pub mod search;
pub mod selection;
pub mod shellwords;
pub mod signature;
pub mod statement;
pub mod surround;
pub mod symbols;
pub mod template;
pub mod testutil;
pub mod text;
pub mod textpos;
pub mod textsel;
pub mod todo;
pub mod transaction;
pub mod tree;
pub mod unwrap;
pub mod vim;

pub use document::{Document, Edit, ReadOnly};
pub use lexer::Lang;
pub use ropey::Rope;
pub use selection::{Selection, Selections};
pub use transaction::{Assoc, Change, Transaction, map_through};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    pub tab_width: usize,
    /// Four spaces or "\t".
    pub indent_unit: String,
    /// A quote or opening bracket typed over a selection surrounds it (JetBrains Smart Keys).
    pub surround_selection: bool,
    /// Typing `(`, `[` or `{` adds its closer; typing that closer steps over it, Backspace in `(|)`
    /// deletes both (JetBrains "Insert pair bracket").
    pub auto_pair_brackets: bool,
    /// The same for `"` and `'` (JetBrains "Insert pair quote").
    pub auto_pair_quotes: bool,
    /// Control chars drawn as `text::control_picture` (`⎋` for ESC); off: `?`.
    pub control_chars: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            tab_width: 4,
            indent_unit: "    ".into(),
            surround_selection: true,
            auto_pair_brackets: true,
            auto_pair_quotes: true,
            control_chars: true,
        }
    }
}

impl Settings {
    /// These settings for a file of `lang`: tabs where the language needs them (Makefile, Go).
    pub fn for_lang(&self, lang: lang::Lang) -> Settings {
        let mut s = self.clone();
        if lang.needs_tabs() {
            s.indent_unit = "\t".into();
        }
        s
    }

    /// Tabs or spaces as the file itself is indented (both in one block break Python and look
    /// ragged everywhere else), then `for_lang`.
    pub fn for_doc(&self, doc: &Document) -> Settings {
        let mut s = self.clone();
        match doc.indented_with_tabs() {
            Some(true) => s.indent_unit = "\t".into(),
            Some(false) if s.indent_unit == "\t" => s.indent_unit = " ".repeat(s.tab_width),
            _ => {}
        }
        s.for_lang(doc.lang)
    }

    pub fn indent_width(&self) -> usize {
        if self.indent_unit == "\t" { self.tab_width } else { self.indent_unit.chars().count() }
    }
}
