//! Notes (Spec 7.5): tool window Alt+2 on the right, notes open read-only.

pub use crate::docview::{NOTE_RO, NoteLock};

use crate::app::App;
use crate::docview::DocView;
use crate::tree::TREE_GLOBAL;
use myde_core::Document;
use myde_core::fuzzy;
use myde_core::notes::{Note, Notes, tree_rows};
use myde_core::tree::Entry;
use myde_keymap::Lookup;
use myde_tui::input;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::Rect;
use std::collections::HashSet;
use std::path::Path;
use std::time::{Duration, Instant};

/// Notes larger than this are left out of the notes search.
#[cfg(feature = "find-in-path")]
const MAX_SEARCH_BYTES: u64 = 8 * 1024 * 1024;

/// PDF and picture notes larger than this are not opened (text notes: `MAX_EDITABLE`).
const MAX_MEDIA_BYTES: u64 = 128 * 1024 * 1024;

const REFRESH: Duration = Duration::from_secs(2);
const DOUBLE_CLICK: Duration = Duration::from_millis(400);

/// Compressed notes built into the program (feature `embedded-notes`).
#[cfg(feature = "embedded-notes")]
const BLOB: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/notes.zst"));
#[cfg(not(feature = "embedded-notes"))]
const BLOB: &[u8] = &[];

pub struct NotesState {
    pub notes: Notes,
    pub list: Vec<Note>,
    pub expanded: HashSet<String>,
    pub rows: Vec<Entry>,
    pub open: bool,
    /// Keys go to the window instead of the editor.
    pub focused: bool,
    pub selected: usize,
    pub speed: String,
    /// First visible row (stable scrolling, mouse hits).
    pub first: usize,
    pub refreshed: Instant,
    pub last_click: Option<(Instant, usize)>,
}

/// The notes: `<project>/notes`, then `notes/` beside the program, else `<settings folder>/notes`,
/// plus the embedded ones.
pub fn load_notes(config_dir: &Path, project: Option<&Path>) -> Notes {
    let dir = myde_core::paths::exe_dir()
        .map(|d| d.join("notes"))
        .filter(|d| d.is_dir())
        .unwrap_or_else(|| config_dir.join("notes"));
    Notes::lazy(dir, BLOB).with_project(project.map(Path::to_path_buf))
}

impl NotesState {
    pub fn new(config_dir: &Path, project: Option<&Path>) -> NotesState {
        let notes = load_notes(config_dir, project);
        NotesState {
            notes,
            list: Vec::new(),
            expanded: HashSet::new(),
            rows: Vec::new(),
            open: false,
            focused: false,
            selected: 0,
            speed: String::new(),
            first: 0,
            refreshed: Instant::now(),
            last_click: None,
        }
    }

    pub fn refresh(&mut self) {
        let selected = self.rows.get(self.selected).map(|e| e.rel.clone());
        self.list = self.notes.list();
        self.rows = tree_rows(&self.list, &self.expanded);
        // The same note, not the same row: files appear and vanish while the window is open.
        self.selected = selected
            .and_then(|rel| self.rows.iter().position(|e| e.rel == rel))
            .unwrap_or(self.selected.min(self.rows.len().saturating_sub(1)));
        self.refreshed = Instant::now();
    }

    fn rel(&self, i: usize) -> Option<String> {
        self.rows.get(i).map(|e| e.rel.to_string_lossy().replace('\\', "/"))
    }

    fn set_expanded(&mut self, rel: String, open: bool) {
        if open {
            self.expanded.insert(rel);
        } else {
            self.expanded.retain(|p| p != &rel && !p.starts_with(&format!("{rel}/")));
        }
        self.refresh();
    }

    fn parent_index(&self, i: usize) -> Option<usize> {
        let d = self.rows.get(i)?.depth;
        self.rows[..i].iter().rposition(|e| e.depth + 1 == d)
    }
}

/// Creates `path` (and its folders) with `data`; never replaces an existing file.
fn write_new(path: &Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(path)?;
    // A cut copy (full disk) would count as the note from then on: F4 again would unlock it.
    f.write_all(data).and_then(|()| f.sync_all()).inspect_err(|_| {
        let _ = std::fs::remove_file(path);
    })
}

/// The text of a note as the editor reads files (not UTF-8: ISO-8859-1), or None for bytes that
/// are not text (PDFs, images, …).
fn displayable(bytes: Vec<u8>) -> Option<String> {
    (!bytes.contains(&0)).then(|| crate::places::decode(bytes))
}

pub fn is_markdown(rel: &str) -> bool {
    let lower = rel.to_lowercase();
    lower.ends_with(".md") || lower.ends_with(".markdown")
}

impl App {
    pub fn notes_focused(&self) -> bool {
        self.notes.open && self.notes.focused
    }

    pub fn layout_notes(&self) -> Rect {
        self.layout.notes
    }

    /// Alt+2: closed → open and focus; open → focus; focused → close.
    pub fn toggle_notes(&mut self) {
        if self.notes_focused() {
            self.notes.open = false;
            self.notes.focused = false;
            return;
        }
        self.notes.open = true;
        self.notes.focused = true;
        self.tree.focused = false;
        if let Some(p) = &mut self.problems {
            p.focused = false;
        }
        self.term.focused = false;
        self.run.focused = false;
        self.debug.focused = false;
        self.notes.refresh();
    }

    pub(crate) fn tick_notes(&mut self, now: Instant) {
        if self.notes.open && now.duration_since(self.notes.refreshed) >= REFRESH {
            self.notes.refresh();
        }
    }

    /// For tests: notes as if they were built into the program.
    pub fn set_embedded_notes(&mut self, files: Vec<(String, Vec<u8>)>) {
        self.notes.notes.set_embedded(files);
        self.notes.refresh();
    }

    /// Opens a note read-only (or activates its tab). False when it cannot be shown.
    pub fn open_note(&mut self, rel: &str) -> bool {
        self.open_note_as(rel, true)
    }

    /// `open_note`; with `derived` false a PDF or picture note opens as its plain text, if it is text.
    pub(crate) fn open_note_as(&mut self, rel: &str, derived: bool) -> bool {
        let path = self.notes.notes.path(rel);
        if let Some(i) = self.docs.iter().position(|d| d.doc.path == path) {
            self.activate(i);
            return true;
        }
        let name = rel.rsplit('/').next().unwrap_or(rel).to_string();
        // A note is read whole: a huge file (a zip bomb in a project's notes/) must not fill the
        // memory. Text like any file the editor opens; PDFs and pictures have more room.
        #[cfg(feature = "media")]
        let media = crate::media::is_pdf(rel) || crate::media::is_image(rel);
        #[cfg(not(feature = "media"))]
        let (media, _) = (false, derived);
        let max = if media { MAX_MEDIA_BYTES } else { myde_core::fileio::MAX_EDITABLE };
        if std::fs::metadata(&path).is_ok_and(|m| m.len() > max) {
            self.set_error(format!("{name} ist zu groß zum Anzeigen (über {} MB)", max / 1_000_000));
            return false;
        }
        let Some(bytes) = self.notes.notes.read(rel) else {
            self.notes.refresh();
            self.set_error(format!("{rel} gibt es nicht mehr"));
            return false;
        };
        #[cfg(feature = "media")]
        if derived
            && self.feature_on(crate::features::Feature::Media)
            && self.open_media_note(rel, &name, path.clone(), &bytes)
        {
            return true;
        }
        let Some(text) = displayable(bytes) else {
            self.set_status(format!("{name} ist keine Textdatei und kann nicht angezeigt werden"));
            return false;
        };
        let doc = match myde_core::fileio::load(&path) {
            // With the file's stamp, also when it is write-protected: without one the next check
            // would report the note as changed on disk.
            Ok(l) if l.stamp.is_some() => Document::from_loaded(path, l),
            // Embedded: LF only in the buffer, like a loaded file.
            _ => {
                let mut doc = Document::new(path, &text.replace("\r\n", "\n"));
                if text.contains("\r\n") {
                    doc.line_ending = myde_core::fileio::LineEnding::CrLf;
                }
                doc
            }
        };
        let mut dv = DocView::new(doc);
        dv.doc.read_only = Some(NOTE_RO.to_string());
        dv.note = Some(NoteLock::Locked);
        if is_markdown(rel) {
            dv.reading = Some(crate::reading::Reading::new());
        }
        dv.side = true;
        self.docs.push(dv);
        self.activate(self.docs.len() - 1);
        true
    }

    /// F4 (`EditSource`): a locked note becomes a normal editor tab (an embedded one is copied
    /// into the notes folder first); an unlocked Markdown note is saved and shown rendered again.
    pub fn edit_note(&mut self) -> bool {
        let i = self.active;
        let Some(dv) = self.docs.get(i) else { return false };
        let path = dv.doc.path.clone();
        match dv.note {
            Some(NoteLock::Locked) => {
                if !path.is_file() {
                    let text = dv.doc.contents();
                    let Some(rel) = self.note_rel(&path) else { return false };
                    if let Err(e) = write_new(&path, text.as_bytes()) {
                        self.set_error(format!("Notiz {rel} nicht kopiert: {e}"));
                        return true;
                    }
                    self.notes.refresh();
                    self.set_status(format!("Notiz nach {} kopiert", path.display()));
                }
                self.unlock_note(i);
                true
            }
            Some(NoteLock::Editable) if is_markdown(&path.to_string_lossy()) => {
                if self.docs[i].conflict {
                    self.set_error("Konflikt mit der Datei auf der Platte offen – erst entscheiden (Ctrl+S)");
                    return true;
                }
                if !self.save_doc(i) {
                    return true;
                }
                let dv = &mut self.docs[i];
                dv.doc.read_only = Some(NOTE_RO.to_string());
                dv.note = Some(NoteLock::Locked);
                dv.reading = Some(crate::reading::Reading::new());
                true
            }
            #[cfg(feature = "media")]
            Some(NoteLock::Derived) => {
                if !self.picture_source() {
                    self.open_original(&path);
                }
                true
            }
            _ => false,
        }
    }

    /// Every note that is text, with the open buffer's text where a note is open (Find in Path).
    #[cfg(feature = "find-in-path")]
    pub(crate) fn note_texts(&self) -> Vec<(std::path::PathBuf, String)> {
        if !self.feature_on(crate::features::Feature::Notes) {
            return Vec::new();
        }
        #[cfg(feature = "media")]
        let media = self.feature_on(crate::features::Feature::Media);
        self.notes
            .notes
            .list()
            .iter()
            .filter_map(|n| {
                let path = self.notes.notes.path(&n.rel);
                // A huge file would stall myDE while it is read; notes are never that big.
                if std::fs::metadata(&path).is_ok_and(|m| m.len() > MAX_SEARCH_BYTES) {
                    return None;
                }
                #[cfg(feature = "media")]
                let (image, pdf) = (crate::media::is_image(&n.rel), crate::media::is_pdf(&n.rel));
                #[cfg(not(feature = "media"))]
                let image = false;
                // Only SVG pictures are text: the others are not even read (on every key typed).
                if image && !n.rel.to_ascii_lowercase().ends_with(".svg") {
                    return None;
                }
                // An open picture's tab shows an info line, not the note's text.
                let open =
                    (!image).then(|| self.docs.iter().find(|d| d.doc.path == path).map(|d| d.doc.contents())).flatten();
                let text = match open {
                    Some(t) => t,
                    // PDFs: only prepared text; a search never starts pdftotext for every file.
                    #[cfg(feature = "media")]
                    None if media && pdf => self.prepared_pdf_text(&n.rel)?,
                    None => displayable(self.notes.notes.read(&n.rel)?)?,
                };
                Some((path, text))
            })
            .collect()
    }

    /// Tab `i` (a locked note whose file exists) becomes a normal editor tab with the disk text.
    pub(crate) fn unlock_note(&mut self, i: usize) -> bool {
        let Some(path) = self.docs.get(i).map(|d| d.doc.path.clone()) else { return false };
        match myde_core::fileio::load(&path) {
            Ok(l) => {
                let mut dv = DocView::new(Document::from_loaded(path, l));
                dv.note = Some(NoteLock::Editable);
                dv.side = self.docs[i].side;
                dv.view.wrap = self.docs[i].view.wrap;
                self.docs[i] = dv;
                true
            }
            Err(e) => {
                self.set_error(format!("{}: {e}", path.display()));
                false
            }
        }
    }

    /// Content of a note (folder or embedded).
    pub(crate) fn note_bytes(&self, rel: &str) -> Option<Vec<u8>> {
        self.notes.notes.read(rel)
    }

    /// The note behind `path`, if it lies in the notes folder.
    pub(crate) fn note_rel(&self, path: &Path) -> Option<String> {
        // Notes switched off: files in the notes folder are ordinary files (Spec 11.1).
        if !self.feature_on(crate::features::Feature::Notes) {
            return None;
        }
        self.notes.notes.rel_of(path)
    }

    fn notes_activate(&mut self, i: usize) {
        let Some(e) = self.notes.rows.get(i).cloned() else { return };
        let Some(rel) = self.notes.rel(i) else { return };
        if e.dir {
            self.notes.set_expanded(rel, !e.expanded);
            return;
        }
        if self.open_note(&rel) {
            self.notes.focused = false;
        }
    }

    fn notes_move(&mut self, to: usize) {
        self.notes.selected = to.min(self.notes.rows.len().saturating_sub(1));
    }

    fn notes_speed_search(&mut self) {
        let rows = &self.notes.rows;
        let n = rows.len();
        let hit = (0..n)
            .map(|k| (self.notes.selected + k) % n)
            .find(|&i| fuzzy::score(&self.notes.speed, &rows[i].name).is_some());
        if let Some(i) = hit {
            self.notes.selected = i;
        }
    }

    /// Keys while the notes window has the focus. True when handled or swallowed.
    pub(crate) fn notes_key(&mut self, k: &KeyEvent) -> bool {
        if !self.notes_focused() {
            return false;
        }
        let plain = !k.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
        let sel = self.notes.selected;
        let last = self.notes.rows.len().saturating_sub(1);
        if plain {
            match k.code {
                KeyCode::Up => self.notes_move(sel.saturating_sub(1)),
                KeyCode::Down => self.notes_move(sel + 1),
                KeyCode::PageUp => self.notes_move(sel.saturating_sub(10)),
                KeyCode::PageDown => self.notes_move(sel + 10),
                KeyCode::Home => self.notes_move(0),
                KeyCode::End => self.notes_move(last),
                KeyCode::Right => {
                    if let (Some(e), Some(rel)) = (self.notes.rows.get(sel).cloned(), self.notes.rel(sel)) {
                        if e.dir && !e.expanded {
                            self.notes.set_expanded(rel, true);
                        } else if e.dir && self.notes.rows.get(sel + 1).is_some_and(|c| c.depth > e.depth) {
                            self.notes_move(sel + 1);
                        }
                    }
                }
                KeyCode::Left => {
                    if let (Some(e), Some(rel)) = (self.notes.rows.get(sel).cloned(), self.notes.rel(sel)) {
                        if e.dir && e.expanded {
                            self.notes.set_expanded(rel, false);
                        } else if let Some(p) = self.notes.parent_index(sel) {
                            self.notes_move(p);
                        }
                    }
                }
                KeyCode::Enter | KeyCode::F(4) => self.notes_activate(sel),
                KeyCode::Esc if !self.notes.speed.is_empty() => self.notes.speed.clear(),
                KeyCode::Esc if !k.modifiers.contains(KeyModifiers::SHIFT) => self.notes.focused = false,
                KeyCode::Backspace if !self.notes.speed.is_empty() => {
                    self.notes.speed.pop();
                    self.notes_speed_search();
                }
                _ => {
                    if let Some(c) = input::typed_char(k).filter(|c| !c.is_control()) {
                        self.notes.speed.push(c);
                        self.notes_speed_search();
                        return true;
                    }
                    return self.notes_shortcut(k);
                }
            }
            if !matches!(k.code, KeyCode::Backspace | KeyCode::Esc) {
                self.notes.speed.clear();
            }
            return true;
        }
        self.notes_shortcut(k)
    }

    /// Global shortcuts fall through, everything else is swallowed (no file operations here).
    fn notes_shortcut(&mut self, k: &KeyEvent) -> bool {
        let global = input::candidates(k).into_iter().any(|ks| match self.keymap.lookup(None, ks) {
            Lookup::Actions(v) => v.iter().any(|id| TREE_GLOBAL.contains(&id.as_str())),
            _ => false,
        });
        !global
    }

    /// Mouse down inside the notes window.
    pub(crate) fn notes_click(&mut self, x: u16, y: u16) {
        let area = self.layout.notes;
        if !self.notes.focused {
            self.toggle_notes();
        }
        let Some(i) = (y > area.y).then(|| self.notes.first + (y - area.y - 1) as usize) else { return };
        let Some(e) = self.notes.rows.get(i).cloned() else { return };
        self.notes.selected = i;
        self.notes.speed.clear();
        let inner = Rect::new(area.x, area.y, area.width.saturating_sub(1), area.height);
        let mx = myde_tui::tree::tree_marker_x(inner, e.depth);
        let now = Instant::now();
        let double = self.notes.last_click.is_some_and(|(t, j)| j == i && now.duration_since(t) <= DOUBLE_CLICK);
        self.notes.last_click = Some((now, i));
        if e.dir && (x == mx || x == mx + 1) {
            if let Some(rel) = self.notes.rel(i) {
                self.notes.set_expanded(rel, !e.expanded);
            }
        } else if double {
            self.notes.last_click = None;
            self.notes_activate(i);
        }
    }

    pub(crate) fn notes_wheel(&mut self, down: bool) {
        let sel = self.notes.selected;
        self.notes_move(if down { sel + 1 } else { sel.saturating_sub(1) });
    }
}
