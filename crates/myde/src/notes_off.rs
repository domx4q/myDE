//! Without the `notes` feature (Spec 11.1): no notes tree, files in a notes folder are files.

pub use crate::docview::{NOTE_RO, NoteLock};

use crate::app::App;
use std::path::Path;
use std::time::Instant;

#[derive(Default)]
pub struct NotesState {
    pub open: bool,
    pub focused: bool,
}

impl NotesState {
    pub fn new(_config_dir: &Path, _project: Option<&Path>) -> NotesState {
        NotesState::default()
    }
}

impl App {
    pub fn notes_focused(&self) -> bool {
        false
    }

    pub(crate) fn note_rel(&self, _path: &Path) -> Option<String> {
        None
    }

    #[cfg(feature = "find-in-path")]
    pub(crate) fn note_bytes(&self, _rel: &str) -> Option<Vec<u8>> {
        None
    }

    #[cfg(feature = "find-in-path")]
    pub(crate) fn note_texts(&self) -> Vec<(std::path::PathBuf, String)> {
        Vec::new()
    }

    pub fn open_note(&mut self, _rel: &str) -> bool {
        false
    }

    /// Never reached: without notes no tab is a locked note.
    pub(crate) fn unlock_note(&mut self, _i: usize) -> bool {
        true
    }

    pub fn edit_note(&mut self) -> bool {
        false
    }

    pub(crate) fn tick_notes(&mut self, _now: Instant) {}
}
