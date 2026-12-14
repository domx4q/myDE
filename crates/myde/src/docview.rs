//! One open document with its view, highlighter and journal.

use myde_core::brackets;
use myde_core::journal::Journal;
use myde_core::lexer::{Highlighter, Sem};
use myde_core::template::Session;
use myde_core::text::last_line;
use myde_core::{Document, Selections, Settings};
use myde_tui::view::ViewState;
use std::path::PathBuf;
use std::time::Instant;

#[derive(Clone, Debug, PartialEq)]
pub struct InplaceRename {
    pub old: String,
    /// The name as typed so far.
    pub name: String,
    /// The places in this file, the primary one first; kept mapped after the session ended.
    pub places: Vec<(usize, usize)>,
    /// Places in other files; renamed when the rename is committed.
    pub others: Vec<(PathBuf, Vec<myde_core::textpos::LspRange>)>,
}

/// Columns the hints take (`ViewState::inlays`).
pub fn inlay_widths(inlays: &[(usize, String)]) -> Vec<(usize, usize)> {
    inlays.iter().map(|(p, t)| (*p, t.chars().count())).collect()
}

/// Highlighted places of the name at the caret (Spec 13.1).
pub struct Usages {
    pub version: u64,
    /// The name at the caret when asked; leaving it ends unpinned highlights.
    pub word: (usize, usize),
    /// (from, to, written there), sorted.
    pub ranges: Vec<(usize, usize, bool)>,
    /// Ctrl+Shift+F7: they stay (moving with edits) until Esc.
    pub pinned: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Diag {
    pub from: usize,
    pub to: usize,
    pub severity: u8,
    pub message: String,
    /// The diagnostic as the server published it (sent back with code action requests).
    #[cfg(feature = "lsp")]
    pub lsp: myde_lsp::serde_json::Value,
}

/// Ctrl+W ranges from the language server: document version, caret position, ranges (innermost first).
pub type SelectionRanges = (u64, usize, Vec<(usize, usize)>);

/// Documents a language server sees: files of a language with a server that are not notes.
pub fn lsp_doc(dv: &DocView) -> bool {
    dv.note.is_none() && !dv.doc.lang.server.is_empty()
}

pub const NOTE_RO: &str = "Notiz – F4 zum Bearbeiten";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoteLock {
    /// Read-only until F4.
    Locked,
    /// Unlocked with F4: a normal editor tab.
    Editable,
    /// PDF or image: the tab shows text made from the file; F4 opens the original.
    Derived,
}

pub struct DocView {
    pub doc: Document,
    pub view: ViewState,
    /// Folded regions (Spec 12.2); `view.hidden` holds their lines.
    pub folds: Vec<myde_core::folds::Fold>,
    pub usages: Option<Usages>,
    pub hl: Highlighter,
    pub journal: Option<Journal>,
    pub expand_stack: Vec<Selections>,
    pub last_edit: Option<Instant>,
    /// Disk changed while the buffer had edits; no autosave until the user decides.
    pub conflict: bool,
    /// State of the file on disk the user was already told about: deleted (`Some(None)`) or
    /// changed to something unreadable.
    pub lost: Option<Option<myde_core::fileio::Stamp>>,
    /// Journals of this session whose writing failed; removed once a new journal works.
    pub orphans: Vec<PathBuf>,
    /// The file's text on disk is in Local History (saved by this tab since it was loaded): the
    /// first save after opening or reloading snapshots the version it overwrites.
    pub disk_kept: bool,
    /// Diagnostics from the language server (or gcc without one), sorted by `from`.
    pub diags: Vec<Diag>,
    /// Document version gcc checked last (or is checking) when no server serves this file.
    pub syntax_version: Option<u64>,
    /// Active live-template field session.
    pub template: Option<Session>,
    /// In-place rename (Shift+F6); `template` links its places in this file while it runs.
    pub rename: Option<InplaceRename>,
    /// Semantic token colors (sorted, non-overlapping), mapped through edits.
    pub sem: Vec<(usize, usize, Sem)>,
    /// Document version the tokens were computed for.
    pub sem_version: Option<u64>,
    /// Version and time of the outstanding request.
    pub sem_asked: Option<(u64, Instant)>,
    /// Parameter name hints (Spec 13.5): position and text, sorted; the version they were asked
    /// for and when the last question went out.
    pub inlays: Vec<(usize, String)>,
    pub inlay_version: Option<u64>,
    pub inlay_asked: Option<(u64, Instant)>,
    /// Selection ranges from the language server for Ctrl+W: document version, caret position, ranges.
    pub lsp_ranges: Option<SelectionRanges>,
    brackets: Option<(u64, Vec<(usize, char)>)>,
    /// A note (Spec 7.5): locked until F4, or unlocked.
    pub note: Option<NoteLock>,
    /// Markdown note shown rendered instead of the text (Spec 7.5).
    pub reading: Option<crate::reading::Reading>,
    /// Shown in the notes panel on the right instead of the code area (Spec 7.7).
    pub side: bool,
    /// Git: `HEAD` text, change blocks, annotations (Spec 11.5).
    pub git: crate::git::DocGit,
    /// What the project's `.editorconfig` sets: read on open, reload, rename and when one is saved.
    pub editorconfig: crate::editorconfig::Indent,
    /// The tab shows the read-only hex view of its file (crate::hexview).
    pub hex: Option<Box<crate::hexview::Hex>>,
}

impl DocView {
    /// Esc: removes pinned usage highlights; `false` when there were none.
    pub fn clear_pinned_usages(&mut self) -> bool {
        let pinned = self.usages.as_ref().is_some_and(|u| u.pinned);
        if pinned {
            self.usages = None;
        }
        pinned
    }

    /// The whole text is about to be replaced: field and rename places would point anywhere.
    pub fn end_sessions(&mut self) {
        self.template = None;
        self.rename = None;
    }

    pub fn new(doc: Document) -> Self {
        Self {
            editorconfig: crate::editorconfig::Indent::of(&doc.path),
            hl: Highlighter::new(doc.lang),
            doc,
            view: ViewState::default(),
            folds: Vec::new(),
            usages: None,
            journal: None,
            expand_stack: Vec::new(),
            last_edit: None,
            conflict: false,
            lost: None,
            orphans: Vec::new(),
            disk_kept: false,
            diags: Vec::new(),
            syntax_version: None,
            template: None,
            rename: None,
            sem: Vec::new(),
            sem_version: None,
            sem_asked: None,
            inlays: Vec::new(),
            inlay_version: None,
            inlay_asked: None,
            lsp_ranges: None,
            brackets: None,
            note: None,
            reading: None,
            side: false,
            git: Default::default(),
            hex: None,
        }
    }

    /// The indentation for this file, for typing and for formatters: config.toml's `base`, then
    /// the `.editorconfig`, then the file's own (tabs or spaces), then the language's (Makefile, Go).
    pub fn settings(&self, base: &Settings) -> Settings {
        self.editorconfig.apply(base).for_doc(&self.doc)
    }

    pub fn title(&self) -> String {
        let name = self
            .doc
            .path
            .file_name()
            .map_or_else(|| self.doc.path.display().to_string(), |n| n.to_string_lossy().into_owned());
        match (&self.note, &self.hex) {
            (Some(_), _) => format!("Notiz: {name}"),
            (None, Some(_)) => format!("{name} [hex]"),
            (None, None) => name,
        }
    }

    pub fn bracket_list(&mut self) -> &[(usize, char)] {
        let v = self.doc.version();
        if self.brackets.as_ref().is_none_or(|b| b.0 != v) {
            self.brackets = Some((v, brackets::scan(self.doc.rope(), self.doc.lang)));
        }
        &self.brackets.as_ref().expect("computed above").1
    }

    /// Bracket pair at the caret. Only looks at nearby lines, so typing stays fast in big files.
    pub fn brace_match(&mut self) -> Option<(usize, usize)> {
        const WINDOW: usize = 300;
        let rope = self.doc.rope();
        let head = self.doc.sels().primary().head;
        let is_bracket = |p: usize| rope.get_char(p).is_some_and(|c| "()[]{}".contains(c));
        if !is_bracket(head) && !(head > 0 && is_bracket(head - 1)) {
            return None;
        }
        let line = rope.char_to_line(head);
        let first = line.saturating_sub(WINDOW);
        let last = (line + WINDOW).min(last_line(rope));
        let state = self.hl.state_at(rope, first);
        brackets::matching(&brackets::scan_lines(rope, self.doc.lang, first, last, state), head)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use myde_core::testutil::doc;

    #[test]
    fn brace_match_away_from_brackets_skips_scan() {
        let mut d = DocView::new(doc("int |x = f(1);"));
        assert_eq!(d.brace_match(), None);
        assert!(d.brackets.is_none(), "no whole-document scan per keystroke");
    }

    #[test]
    fn brace_match_uses_local_window() {
        let src = format!("{}f(|1)", "int a;\n".repeat(2000));
        let mut d = DocView::new(doc(&src));
        let open = 2000 * 7 + 1;
        assert_eq!(d.brace_match(), Some((open, open + 2)));
        assert!(d.brackets.is_none());
    }
}
