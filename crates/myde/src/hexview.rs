//! Read-only hex view (`hexdump -C`) of a file as saved on disk, shown in its tab in place of the
//! editor: binary files open in it (`[editor] hex_view_binary`), `myDE.HexView` switches any tab.
//!
//! Data safety: the view is a read-only `Document` (never dirty, plain text, so no language
//! server, formatter or journal ever gets it) whose `path` stays the real file's: tab lookups by
//! path and the image preview still find the file. The editor tab it stands in for waits inside,
//! saved and without a journal, so nothing unsaved hides from autosave or quitting.

use crate::app::App;
use crate::docview::DocView;
use crate::health::Part;
use myde_core::lang::Lang;
use myde_core::search::{self, Query};
use myde_core::{Document, Selections, fileio, hexdump};
use std::path::Path;

/// The read-only reason, also shown in the status bar.
pub const RO: &str = "Hex-Ansicht (schreibgeschützt)";

pub struct Hex {
    /// The bytes shown: the file's start up to `[editor] hex_view_max_mib`.
    pub bytes: Vec<u8>,
    /// Size of the file when it was read.
    pub size: u64,
    /// The editor tab this view stands in for, back with the next toggle; `None` for a binary
    /// file opened in the hex view (its text view is made from the file then).
    pub text: Option<DocView>,
}

impl Hex {
    fn label(&self, title: &str) -> String {
        if self.size > self.bytes.len() as u64 {
            format!("{title}: {RO} – nur die ersten {} von {} Bytes", self.bytes.len(), self.size)
        } else {
            format!("{title}: {RO}, {} Bytes", self.size)
        }
    }
}

/// The hex view of the file at `path` as it is on disk, at most `cap` bytes of it.
pub fn view(path: &Path, cap: u64) -> std::io::Result<DocView> {
    let (bytes, size, stamp) = fileio::read_prefix(path, cap)?;
    let mut doc = Document::new(path.to_path_buf(), &hexdump::dump(&bytes));
    doc.lang = Lang::PLAIN;
    doc.read_only = Some(RO.to_string());
    doc.stamp = Some(stamp);
    let mut dv = DocView::new(doc);
    dv.hex = Some(Box::new(Hex { bytes, size, text: None }));
    Ok(dv)
}

/// Find in a hex view: `ff d9` means bytes, found across the gap and line ends; `None` leaves
/// the query to the text search (also every regular expression).
pub fn byte_matches(dv: &DocView, q: &Query) -> Option<Vec<(usize, usize)>> {
    let hex = dv.hex.as_ref().filter(|_| !q.regex)?;
    let needle = hexdump::parse_bytes(&q.text)?;
    Some(hexdump::find(&hex.bytes, &needle, search::MAX_MATCHES))
}

/// "Gehe zu" in a hex view: `0x1f0` is the place of that byte (the last one shown, if beyond).
pub fn offset_pos(dv: &DocView, text: &str) -> Option<usize> {
    let hex = dv.hex.as_ref()?;
    let offset = hexdump::parse_offset(text)?;
    Some(hexdump::pos_of_byte(offset.min(hex.bytes.len().saturating_sub(1))))
}

/// Why action `id` does nothing in the active hex view: it would take the dump for the file's
/// source (a language server or formatter at its places, blame or diff of it, marks on its lines
/// kept for the file). Reading, marking, copying, finding and moving work as in any tab.
pub fn refuses(app: &App, id: &str) -> Option<&'static str> {
    app.active_doc().filter(|d| d.hex.is_some())?;
    let lsp = crate::features::Feature::Lsp.actions().contains(&id)
        && !matches!(id, "ToggleInlayHints" | "ActivateProblemsViewToolWindow" | "myDE.RestartLanguageServer");
    let source = id.starts_with("ToggleBookmark")
        || matches!(
            id,
            "ReformatCode"
                | "Annotate"
                | "Vcs.ShowDiff"
                | "Vcs.RollbackChangedLines"
                | "ToggleLineBreakpoint"
                | "RunToCursor"
        );
    (lsp || source).then_some("Hex-Ansicht: nicht für den Dump – zurück zum Editor mit Ctrl+Shift+A „Hex-Ansicht“")
}

impl App {
    /// A binary file being opened: its hex view, unless switched off or unreadable now (then the
    /// lossy text as before).
    pub(crate) fn binary_view(&mut self, path: &Path) -> Option<DocView> {
        if !self.config.editor.hex_view_binary {
            return None;
        }
        let dv = view(path, self.config.editor.hex_view_cap()).ok()?;
        let msg = dv.hex.as_ref().map(|h| h.label(&dv.title()));
        self.set_status(msg.unwrap_or_default());
        Some(dv)
    }

    /// `myDE.HexView`: the active tab between its editor and the hex view of the file on disk.
    pub fn toggle_hex(&mut self) {
        let i = self.active;
        let Some(dv) = self.docs.get_mut(i) else { return };
        match dv.hex.take() {
            Some(hex) => self.leave_hex(i, hex),
            None => self.enter_hex(i),
        }
    }

    fn enter_hex(&mut self, i: usize) {
        // A running in-place rename is committed first, as when the tab is closed: it renames in
        // other files too, which the hidden editor tab could no longer finish.
        self.finish_inplace_renames();
        if self.docs.get(i).is_none_or(|d| d.note.is_some()) {
            return self.set_error("Hex-Ansicht gibt es für Dateien, nicht für Notizen");
        }
        // The view shows the file on disk, and the editor tab waiting inside must hold nothing
        // that is not saved: so the text is saved first (autosave would do it in a moment).
        if !self.save_doc(i) {
            if self.status().is_none() {
                let msg = format!("{}: nicht gespeichert – erst Ctrl+S, dann Hex-Ansicht", self.docs[i].title());
                self.set_error(msg);
            }
            return;
        }
        let path = self.docs[i].doc.path.clone();
        let mut text = match view(&path, self.config.editor.hex_view_cap()) {
            Ok(v) => v,
            Err(e) => return self.set_error(format!("Hex-Ansicht: {}: {e}", path.display())),
        };
        text.side = self.docs[i].side;
        std::mem::swap(&mut self.docs[i], &mut text);
        // As for a closed tab: the debugger and the bookmark list still see these.
        self.remember_breakpoints(&text);
        self.remember_bookmarks(&text);
        // Saved above: a journal left (edits undone to the saved text) holds nothing to recover.
        if let Some(j) = text.journal.take() {
            let _ = j.discard();
        }
        let dv = &mut self.docs[i];
        let msg = dv.hex.as_ref().map(|h| h.label(&dv.title())).unwrap_or_default();
        if let Some(h) = dv.hex.as_mut() {
            h.text = Some(text);
        }
        self.set_status(msg);
    }

    fn leave_hex(&mut self, i: usize, mut hex: Box<Hex>) {
        let path = self.docs[i].doc.path.clone();
        let mut text = match hex.text.take() {
            Some(t) => t,
            // A binary file opened in the hex view: the text view as before (lossy, read-only).
            // Read-only also without a NUL byte (a raw P4): a save would rewrite CR/LF in its data.
            None => match fileio::load(&path) {
                Ok(l) => {
                    let mut doc = Document::from_loaded(path.clone(), l);
                    doc.read_only.get_or_insert_with(|| "Binärdatei".to_string());
                    DocView::new(doc)
                }
                Err(e) => {
                    self.docs[i].hex = Some(hex);
                    return self.set_error(format!("{}: {e}", path.display()));
                }
            },
        };
        text.side = self.docs[i].side;
        self.docs[i] = text;
        self.restore_breakpoints(i);
        self.restore_bookmarks(i);
        self.isolate(Part::Lsp, |a| a.lsp.ensure_started(&a.docs));
        let dv = &self.docs[i];
        let msg = match &dv.doc.read_only {
            Some(r) => format!("{}: {r}", dv.title()),
            None => format!("{}: Editor", dv.title()),
        };
        self.set_status(msg);
        // Changed on disk meanwhile: the saved editor text follows, as any unchanged tab does.
        if fileio::stamp(&path).ok() != self.docs[i].doc.stamp {
            self.reload(i);
        }
    }

    /// The file of hex view `i` changed on disk: read again (it is read-only, nothing to ask),
    /// keeping the place and the editor tab waiting inside.
    pub(crate) fn reload_hex(&mut self, i: usize) -> bool {
        let Some(dv) = self.docs.get_mut(i) else { return false };
        let mut new = match view(&dv.doc.path, self.config.editor.hex_view_cap()) {
            Ok(v) => v,
            Err(e) => {
                self.set_error(format!("Neu laden fehlgeschlagen: {e}"));
                return false;
            }
        };
        new.doc.set_sels(Selections::caret(dv.doc.sels().primary().head));
        new.view = std::mem::take(&mut dv.view);
        new.side = dv.side;
        if let (Some(n), Some(o)) = (new.hex.as_mut(), dv.hex.as_mut()) {
            n.text = o.text.take();
        }
        *dv = new;
        let msg = format!("{} wurde extern geändert und neu geladen", dv.title());
        self.set_status(msg);
        true
    }
}
