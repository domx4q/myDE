//! Notes (Spec 7.5): tool window Alt+2 on the right, notes open read-only.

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
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Notes larger than this are left out of the notes search.
#[cfg(feature = "find-in-path")]
const MAX_SEARCH_BYTES: u64 = 8 * 1024 * 1024;

pub const NOTE_RO: &str = "Notiz – F4 zum Bearbeiten";
const REFRESH: Duration = Duration::from_secs(2);
const DOUBLE_CLICK: Duration = Duration::from_millis(400);

/// Compressed notes built into the program (feature `embedded-notes`).
#[cfg(feature = "embedded-notes")]
const BLOB: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/notes.zst"));
#[cfg(not(feature = "embedded-notes"))]
const BLOB: &[u8] = &[];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoteLock {
    /// Read-only until F4.
    Locked,
    /// Unlocked with F4: a normal editor tab.
    Editable,
    /// PDF or image: the tab shows text made from the file; F4 opens the original.
    Derived,
}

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
        self.list = self.notes.list();
        self.rows = tree_rows(&self.list, &self.expanded);
        self.selected = self.selected.min(self.rows.len().saturating_sub(1));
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
    f.write_all(data)?;
    f.sync_all()
}

/// The text of a note, or None for bytes that are not text (PDFs, images, …).
fn displayable(bytes: &[u8]) -> Option<String> {
    let text = String::from_utf8(bytes.to_vec()).ok()?;
    (!text.contains('\0')).then_some(text)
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
        let path = self.notes.notes.path(rel);
        if let Some(i) = self.docs.iter().position(|d| d.doc.path == path) {
            self.activate(i);
            return true;
        }
        let name = rel.rsplit('/').next().unwrap_or(rel).to_string();
        let Some(bytes) = self.notes.notes.read(rel) else {
            self.notes.refresh();
            self.set_error(format!("{rel} gibt es nicht mehr"));
            return false;
        };
        let media = self.feature_on(crate::features::Feature::Media);
        if media && crate::media::is_image(rel) {
            let text = crate::media::image_info(&name, &bytes);
            self.push_derived(path, &text, crate::media::IMAGE_RO);
            return true;
        }
        if media && crate::media::is_pdf(rel) {
            let text = self.pdf_text(rel, &bytes);
            self.push_derived(path, &text, crate::media::PDF_RO);
            return true;
        }
        let Some(text) = displayable(&bytes) else {
            self.set_status(format!("{name} ist keine Textdatei und kann nicht angezeigt werden"));
            return false;
        };
        let doc = match myde_core::fileio::load(&path) {
            Ok(l) if path.is_file() && l.read_only.is_none() => Document::from_loaded(path, l),
            _ => Document::new(path, &text),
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
            Some(NoteLock::Derived) => {
                self.open_original(&path);
                true
            }
            _ => false,
        }
    }

    /// F4 on a PDF or image note: the file in the viewer; an embedded one via a private copy.
    fn open_original(&mut self, path: &Path) {
        let name = path.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        let file = if path.is_file() {
            Ok(path.to_path_buf())
        } else {
            let note = self.note_rel(path).and_then(|rel| Some((self.notes.notes.read(&rel)?, rel)));
            note.ok_or_else(|| format!("{name} gibt es nicht mehr"))
                .and_then(|(d, rel)| crate::media::private_copy(&rel, &d).map_err(|e| e.to_string()))
        };
        match file.and_then(|f| crate::media::open_in_viewer(&self.config.notes.viewer, &f)) {
            Ok(()) => self.set_status(format!("Öffne {name} im Betrachter")),
            Err(e) => self.set_error(e),
        }
    }

    /// The screen was cleared (after a drawing error): kitty escapes that remove the picture; the
    /// next `graphics_update` places it again.
    pub fn screen_cleared(&mut self) -> Option<Vec<u8>> {
        self.image_shown.take().map(|_| myde_tui::graphics::kitty_delete())
    }

    /// kitty escapes when the picture to show changed (new, moved, gone); None when nothing changed.
    pub fn graphics_update(&mut self) -> Option<Vec<u8>> {
        if self.image_want == self.image_shown {
            return None;
        }
        let mut out = Vec::new();
        if self.image_shown.take().is_some() {
            out.extend(myde_tui::graphics::kitty_delete());
        }
        if let Some((path, area)) = self.image_want.clone() {
            let data = match self.note_rel(&path) {
                Some(rel) => self.notes.notes.read(&rel),
                None => std::fs::read(&path).ok(),
            };
            if let Some(size) = data.as_deref().and_then(crate::media::png_size) {
                let (cols, rows) = myde_tui::graphics::fit_cells(size, (area.width, area.height));
                let data = data.unwrap_or_default();
                out.extend(myde_tui::graphics::kitty_place(1, &data, area.x, area.y, cols, rows));
            }
            self.image_shown = Some((path, area));
        }
        Some(out)
    }

    /// Where the notes panel's tab wants its picture: a PNG note, kitty, nothing over the editor.
    pub(crate) fn wanted_image(&self, body: Rect) -> Option<(PathBuf, Rect)> {
        let dv = self.docs.get(self.shown_in(true)?)?;
        let path = &dv.doc.path;
        let png = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("png"));
        if !self.graphics
            || !png
            || dv.note != Some(NoteLock::Derived)
            || !matches!(self.overlay, crate::overlay::Overlay::None)
        {
            return None;
        }
        // Below the three info lines and a blank one.
        (body.height > 6)
            .then(|| (path.clone(), Rect::new(body.x + 1, body.y + 4, body.width.saturating_sub(2), body.height - 5)))
    }

    /// Text of a PDF note: prepared by release.sh, else from `[notes] pdf_text`, else an explanation.
    fn pdf_text(&self, rel: &str, bytes: &[u8]) -> String {
        let name = rel.rsplit('/').next().unwrap_or(rel);
        if let Some(t) = self.notes.notes.prepared_text(rel).filter(|t| !t.replace('\u{c}', "").trim().is_empty()) {
            return crate::media::page_breaks(&t);
        }
        let path = self.notes.notes.path(rel);
        let file = if path.is_file() { Ok(path) } else { crate::media::private_copy(rel, bytes) };
        let result = file
            .map_err(|e| e.to_string())
            .and_then(|f| crate::media::pdf_text(&self.config.notes.pdf_text, &f, crate::media::PDF_LIMIT));
        match result {
            Ok(t) => t,
            Err(e) => format!(
                "Kein Text für {name} ({e}).\n\nF4 öffnet das Original im Betrachter.\n\
                 Text aus PDFs braucht pdftotext (apt: poppler-utils) oder ein Archiv von scripts/release.sh.\n"
            ),
        }
    }

    /// A read-only tab whose text is made from the note (PDF, image).
    fn push_derived(&mut self, path: PathBuf, text: &str, reason: &str) {
        let mut dv = DocView::new(Document::new(path, text));
        dv.doc.read_only = Some(reason.to_string());
        dv.note = Some(NoteLock::Derived);
        dv.side = true;
        self.docs.push(dv);
        self.activate(self.docs.len() - 1);
        self.set_status(reason);
    }

    /// Every note that is text, with the open buffer's text where a note is open (Find in Path).
    #[cfg(feature = "find-in-path")]
    pub(crate) fn note_texts(&self) -> Vec<(PathBuf, String)> {
        if !self.feature_on(crate::features::Feature::Notes) {
            return Vec::new();
        }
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
                // An open picture's tab shows an info line, not the note's text.
                let open = (!crate::media::is_image(&n.rel))
                    .then(|| self.docs.iter().find(|d| d.doc.path == path).map(|d| d.doc.contents()))
                    .flatten();
                // PDFs: only prepared text; a search never starts pdftotext for every file.
                let prepared = || self.notes.notes.prepared_text(&n.rel).map(|t| crate::media::page_breaks(&t));
                let text = match open {
                    Some(t) => t,
                    None if media && crate::media::is_pdf(&n.rel) => prepared()?,
                    None => displayable(&self.notes.notes.read(&n.rel)?)?,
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
