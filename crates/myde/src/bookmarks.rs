//! Bookmarks (Spec 12.1): `F11`, `Ctrl+F11` with a mnemonic, `Ctrl+Shift+0`…`9`, `Ctrl+0`…`9`,
//! the list `Shift+F11`. They live in the documents (they move with edits) and, for files without a
//! tab, here; the project's list is kept in the state folder across restarts.

use crate::app::App;
use crate::docview::DocView;
use crate::goto::{GotoItem, GotoTab, Target};
use crate::overlay::Overlay;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub type Marks = Vec<(usize, Option<char>)>;

#[derive(Default)]
pub struct BookmarkState {
    file: PathBuf,
    /// Files without a tab: their bookmarks (0-based line, mnemonic).
    closed: HashMap<PathBuf, Marks>,
    /// What the list file holds, to write it only on a change.
    written: String,
}

impl BookmarkState {
    /// Reads the project's list; a missing or damaged file gives no bookmarks.
    pub fn load(file: PathBuf) -> Self {
        let written = std::fs::read_to_string(&file).unwrap_or_default();
        let mut closed: HashMap<PathBuf, Marks> = HashMap::new();
        for l in written.lines() {
            let mut f = l.split('\t');
            let (Some(path), Some(line), m) = (f.next(), f.next().and_then(|n| n.parse::<usize>().ok()), f.next())
            else {
                continue;
            };
            let m = m.and_then(|m| m.chars().next()).filter(|&c| valid(c));
            // A file gone since then takes its bookmarks along (Spec 12.1: dropped silently).
            if !path.is_empty() && line > 0 && Path::new(path).is_file() {
                closed.entry(PathBuf::from(path)).or_default().push((line - 1, m));
            }
        }
        BookmarkState { file, closed, written }
    }
}

impl BookmarkState {
    /// Files without a tab that were renamed or moved (`map` gives the new path).
    pub(crate) fn retarget(&mut self, map: &dyn Fn(&Path) -> Option<PathBuf>) {
        let moved: Vec<PathBuf> = self.closed.keys().filter(|p| map(p).is_some()).cloned().collect();
        for old in moved {
            if let (Some(marks), Some(new)) = (self.closed.remove(&old), map(&old)) {
                self.closed.insert(new, marks);
            }
        }
    }
}

/// `0`–`9` and `A`–`Z`.
fn valid(c: char) -> bool {
    c.is_ascii_digit() || c.is_ascii_uppercase()
}

/// The digit of `ToggleBookmark3`/`GotoBookmark3`.
fn digit(id: &str, prefix: &str) -> Option<char> {
    let d = id.strip_prefix(prefix)?;
    let mut c = d.chars();
    match (c.next(), c.next()) {
        (Some(d), None) if d.is_ascii_digit() => Some(d),
        _ => None,
    }
}

/// The bookmark actions; `None` for other ids.
pub fn dispatch(app: &mut App, id: &str) -> Option<bool> {
    let done = match id {
        "ToggleBookmark" => app.toggle_bookmark(None),
        "ToggleBookmarkWithMnemonic" => {
            if app.active_doc().is_none() {
                return Some(false);
            }
            app.overlay = Overlay::Mnemonic;
            true
        }
        "ShowBookmarks" => {
            app.open_goto(GotoTab::Bookmarks);
            true
        }
        _ => match digit(id, "ToggleBookmark") {
            Some(d) => app.toggle_bookmark(Some(d)),
            None => {
                app.goto_bookmark(digit(id, "GotoBookmark")?);
                true
            }
        },
    };
    Some(done)
}

impl App {
    /// Sets or removes the bookmark on the caret line; with a mnemonic that line gets it (and no
    /// other place keeps it), unless it has that mnemonic already, which removes the bookmark.
    pub(crate) fn toggle_bookmark(&mut self, m: Option<char>) -> bool {
        let Some(dv) = self.docs.get(self.active) else { return false };
        let line = dv.doc.rope().char_to_line(dv.doc.sels().primary().head);
        let had = dv.doc.bookmark_at(line);
        let remove = match m {
            None => had.is_some(),
            Some(_) => had == Some(m),
        };
        if remove {
            self.docs[self.active].doc.remove_bookmark(line);
            self.set_status("Lesezeichen entfernt");
        } else {
            if let Some(c) = m {
                self.drop_mnemonic(c);
            }
            self.docs[self.active].doc.set_bookmark(line, m);
            self.set_status(match m {
                Some(c) => format!("Lesezeichen {c} gesetzt"),
                None => "Lesezeichen gesetzt".into(),
            });
        }
        self.save_bookmarks();
        true
    }

    /// The bookmark that has mnemonic `c` keeps its place without it.
    fn drop_mnemonic(&mut self, c: char) {
        for dv in &mut self.docs {
            let marks = dv.doc.bookmarks();
            if let Some(&(line, _)) = marks.iter().find(|b| b.1 == Some(c)) {
                dv.doc.set_bookmark(line, None);
            }
        }
        for marks in self.bookmarks.closed.values_mut() {
            for b in marks.iter_mut().filter(|b| b.1 == Some(c)) {
                b.1 = None;
            }
        }
    }

    pub(crate) fn goto_bookmark(&mut self, c: char) {
        match self.all_bookmarks().into_iter().find(|b| b.2 == Some(c)) {
            Some((path, line, _)) => self.jump_to_line(&path, line),
            None => self.set_status(format!("Kein Lesezeichen {c}")),
        }
    }

    /// Opens `path` at the start of `line`; the current place goes on the Back stack.
    pub(crate) fn jump_to_line(&mut self, path: &Path, line: usize) {
        if !path.is_file() {
            return self.set_error(format!("{} gibt es nicht mehr", path.display()));
        }
        self.unfocus_tools();
        self.go_to_lsp_place(path.to_path_buf(), (line as u32, 0));
    }

    /// Every bookmark of the project, by file and line.
    pub(crate) fn all_bookmarks(&self) -> Vec<(PathBuf, usize, Option<char>)> {
        let mut all: Vec<(PathBuf, usize, Option<char>)> = Vec::new();
        for (p, marks) in &self.bookmarks.closed {
            all.extend(marks.iter().map(|&(l, m)| (p.clone(), l, m)));
        }
        for dv in &self.docs {
            all.extend(dv.doc.bookmarks().into_iter().map(|(l, m)| (dv.doc.path.clone(), l, m)));
        }
        all.sort();
        all
    }

    /// Writes the project's list when it changed.
    pub(crate) fn save_bookmarks(&mut self) {
        let text: String = self
            .all_bookmarks()
            .into_iter()
            .filter_map(|(p, l, m)| {
                let p = p.to_string_lossy().into_owned();
                (!p.contains(['\n', '\t']))
                    .then(|| format!("{p}\t{}\t{}\n", l + 1, m.map(String::from).unwrap_or_default()))
            })
            .collect();
        if text == self.bookmarks.written {
            return;
        }
        if crate::goto::save_private_atomic(&self.bookmarks.file, &text).is_ok() {
            self.bookmarks.written = text;
        }
    }

    /// A newly opened file gets its bookmarks back.
    pub(crate) fn restore_bookmarks(&mut self, i: usize) {
        let Some(dv) = self.docs.get_mut(i) else { return };
        if let Some(marks) = self.bookmarks.closed.remove(&dv.doc.path) {
            dv.doc.set_bookmarks(&marks);
        }
    }

    pub(crate) fn remember_bookmarks(&mut self, dv: &DocView) {
        let marks = dv.doc.bookmarks();
        if !marks.is_empty() {
            self.bookmarks.closed.insert(dv.doc.path.clone(), marks);
        }
        self.save_bookmarks();
    }

    /// The entries of the list `Shift+F11`.
    pub(crate) fn bookmark_items(&self) -> Vec<GotoItem> {
        // A closed file is read once, decoded like the editor does (ISO-8859-1, no FIFO).
        let mut texts: HashMap<PathBuf, Option<String>> = HashMap::new();
        self.all_bookmarks()
            .into_iter()
            .map(|(path, line, m)| {
                let shown = path.strip_prefix(&self.root).unwrap_or(&path).display().to_string();
                let text = match self.docs.iter().find(|dv| dv.doc.path == path && dv.hex.is_none()) {
                    Some(dv) => {
                        let r = dv.doc.rope();
                        if line < r.len_lines() { r.line(line).to_string() } else { String::new() }
                    }
                    None => texts
                        .entry(path.clone())
                        .or_insert_with(|| crate::places::file_text(&path, myde_core::fileio::MAX_EDITABLE))
                        .as_deref()
                        .and_then(|t| t.lines().nth(line))
                        .unwrap_or_default()
                        .to_string(),
                };
                GotoItem {
                    kind: 'B',
                    name: format!("{} {shown}:{}", m.unwrap_or('✓'), line + 1),
                    detail: text.trim().chars().take(60).collect(),
                    key: String::new(),
                    target: Target::Place(path, line, 0),
                }
            })
            .collect()
    }

    /// `Entf` in the list: removes the selected bookmark and shows the rest.
    pub(crate) fn delete_listed_bookmark(&mut self) {
        let Overlay::Goto(st) = &self.overlay else { return };
        let Some(Target::Place(path, line, _)) = st.current().map(|i| i.target.clone()) else { return };
        let (text, selected) = (st.field.text.clone(), st.selected);
        // The marks of a file shown as hex view wait with the closed files' (crate::hexview).
        if let Some(dv) = self.docs.iter_mut().find(|dv| dv.doc.path == path && dv.hex.is_none()) {
            dv.doc.remove_bookmark(line);
        } else if let Some(marks) = self.bookmarks.closed.get_mut(&path) {
            marks.retain(|b| b.0 != line);
        }
        self.save_bookmarks();
        self.open_goto(GotoTab::Bookmarks);
        if let Overlay::Goto(st) = &mut self.overlay {
            st.field = myde_tui::field::TextField::new(&text);
            st.refilter();
            st.selected = selected.min(st.shown.len().saturating_sub(1));
        }
    }

    /// The key after `Ctrl+F11`: `0`–`9` or a letter sets that bookmark, anything else cancels.
    pub(crate) fn mnemonic_key(&mut self, k: &KeyEvent) -> bool {
        self.overlay = Overlay::None;
        let plain = (k.modifiers & !KeyModifiers::SHIFT).is_empty();
        match k.code {
            KeyCode::Char(c) if plain && c.is_ascii_alphanumeric() => {
                self.toggle_bookmark(Some(c.to_ascii_uppercase()));
            }
            _ => self.set_status("Lesezeichen: abgebrochen"),
        }
        true
    }
}
