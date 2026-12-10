//! Recent locations (Spec 12.1): places of jumps and edits, `Ctrl+Shift+E` lists them,
//! `Ctrl+Shift+Backspace` steps back through the edits; `F10` switches header and source.

use crate::app::App;
use crate::goto::{GotoItem, GotoTab, Target};
use crate::overlay::Overlay;
use myde_core::transaction::{Assoc, Change};
use std::path::{Path, PathBuf};

const MAX_PLACES: usize = 100;
/// Edits at most this many lines from the last one count as the same place.
const SAME_PLACE: usize = 2;

#[derive(Clone, Debug)]
pub struct Place {
    pub path: PathBuf,
    pub pos: usize,
    pub edit: bool,
    /// Order of recording: higher is newer.
    pub seq: u64,
}

#[derive(Default)]
pub struct PlacesState {
    /// Jump origins and edit places, oldest first; each line at most once per kind.
    list: Vec<Place>,
    seq: u64,
    /// How far `Ctrl+Shift+Backspace` went back (index into the edits, newest first).
    step: Option<usize>,
    /// Where the places are kept between starts (Spec 14.6), and what was written last.
    file: PathBuf,
    written: String,
    /// The snippet of `Ctrl+Shift+E` for a closed file: path, line, file stamp, rows.
    preview: std::cell::RefCell<Option<Preview>>,
}

type Preview = (PathBuf, usize, Option<myde_core::fileio::Stamp>, Vec<String>);

/// Text of a file without a tab as a buffer would hold it (LF only, ISO-8859-1 decoded like the
/// editor does); `None` if missing, no regular file (a FIFO would block) or over `max` bytes.
pub(crate) fn file_text(path: &Path, max: u64) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > max {
        return None;
    }
    myde_core::fileio::load(path).ok().map(|l| l.text)
}

/// Bytes of a file as text the way `fileio::load` decodes them: UTF-8 (without its byte order
/// mark), else ISO-8859-1.
pub(crate) fn decode(bytes: Vec<u8>) -> String {
    match String::from_utf8(bytes) {
        Ok(s) => s.strip_prefix(myde_core::fileio::BOM).map(str::to_string).unwrap_or(s),
        Err(e) => e.as_bytes().iter().map(|&b| char::from(b)).collect(),
    }
}

/// `file_text` for places: at most 2 MB.
fn disk_text(path: &Path) -> Option<String> {
    file_text(path, 2 * 1024 * 1024)
}

/// Line and column of char `pos` in `text` (beyond the end: the end).
fn line_col(text: &str, pos: usize) -> (usize, usize) {
    text.chars().take(pos).fold((0, 0), |(line, col), c| if c == '\n' { (line + 1, 0) } else { (line, col + 1) })
}

/// Char position of `line`, `col` in `text`; beyond the end: the end.
fn pos_of(text: &str, line: usize, col: usize) -> usize {
    let lines: Vec<&str> = text.split('\n').collect();
    if line >= lines.len() {
        return text.chars().count();
    }
    lines[..line].iter().map(|l| l.chars().count() + 1).sum::<usize>() + col.min(lines[line].chars().count())
}

impl PlacesState {
    /// The places kept in `file`: `e|j  line  column  path` per line, oldest first.
    pub(crate) fn load(file: PathBuf) -> PlacesState {
        let mut st = PlacesState { file, ..Default::default() };
        let text = std::fs::read_to_string(&st.file).unwrap_or_default();
        // From the newest: a damaged file gives at most MAX_PLACES, each line once per kind.
        let mut kept: Vec<(bool, PathBuf, usize, usize)> = Vec::new();
        for l in text.lines().rev() {
            if kept.len() >= MAX_PLACES {
                break;
            }
            let mut f = l.splitn(4, '\t');
            let (Some(kind), Some(line), Some(col), Some(path)) = (f.next(), f.next(), f.next(), f.next()) else {
                continue;
            };
            let (Ok(line), Ok(col)) = (line.parse(), col.parse()) else { continue };
            let (edit, path) = (kind == "e", PathBuf::from(path));
            if !kept.iter().any(|k| k.0 == edit && k.1 == path && k.2 == line) {
                kept.push((edit, path, line, col));
            }
        }
        // Each file is read once.
        let mut texts: std::collections::HashMap<PathBuf, Option<String>> = Default::default();
        for (edit, path, line, col) in kept.into_iter().rev() {
            let Some(t) = texts.entry(path.clone()).or_insert_with(|| disk_text(&path)) else { continue };
            st.seq += 1;
            st.list.push(Place { pos: pos_of(t, line, col), path, edit, seq: st.seq });
        }
        st.written = text;
        st
    }

    /// The files of all places (a renamed file takes its places along).
    pub(crate) fn paths_mut(&mut self) -> impl Iterator<Item = &mut PathBuf> {
        self.list.iter_mut().map(|p| &mut p.path)
    }
}

/// The place actions; `None` for other ids.
pub fn dispatch(app: &mut App, id: &str) -> Option<bool> {
    let done = match id {
        "RecentLocations" => {
            app.open_goto(GotoTab::Locations);
            true
        }
        "JumpToLastChange" => {
            app.jump_to_last_change();
            true
        }
        "SwitchHeaderSource" => {
            app.switch_header_source();
            true
        }
        _ => return None,
    };
    Some(done)
}

impl App {
    /// The place a jump leaves: on the Back stack and in the recent locations.
    pub(crate) fn push_back(&mut self, here: (PathBuf, usize)) {
        self.record_place(&here.0, here.1, false);
        self.back.push(here);
    }

    fn record_place(&mut self, path: &Path, pos: usize, edit: bool) {
        let line = line_of_in(&self.docs, path, pos);
        let pl = &mut self.places;
        pl.seq += 1;
        if edit {
            pl.step = None;
            // Typing on and on is one place: the newest edit follows the caret.
            if let Some(last) = pl.list.iter_mut().rev().find(|p| p.edit) {
                if last.path == path {
                    if let (Some(a), Some(b)) = (line, line_of_in(&self.docs, path, last.pos)) {
                        if a.abs_diff(b) <= SAME_PLACE {
                            last.pos = pos;
                            last.seq = pl.seq;
                            pl.list.sort_by_key(|p| p.seq);
                            return;
                        }
                    }
                }
            }
        }
        let docs = &self.docs;
        pl.list.retain(|p| p.edit != edit || p.path != path || line_of_in(docs, &p.path, p.pos) != line);
        pl.list.push(Place { path: path.to_path_buf(), pos, edit, seq: pl.seq });
        if pl.list.len() > MAX_PLACES {
            pl.list.remove(0);
        }
    }

    /// After edits in a document: the places in it move, and the active tab's caret is an edit place.
    pub(crate) fn places_after_edit(&mut self, path: &Path, log: &[Vec<Change>], active: bool) {
        for p in self.places.list.iter_mut().filter(|p| p.path == path) {
            p.pos = myde_core::map_through(log, p.pos, Assoc::Before);
        }
        for (p, pos) in self.back.iter_mut().chain(self.forward.iter_mut()) {
            if p == path {
                *pos = myde_core::map_through(log, *pos, Assoc::Before);
            }
        }
        if active {
            if let Some(head) = self.active_doc().map(|d| d.doc.sels().primary().head) {
                self.record_place(path, head, true);
            }
        }
    }

    fn jump_to_last_change(&mut self) {
        let edits: Vec<(PathBuf, usize)> =
            self.places.list.iter().rev().filter(|p| p.edit).map(|p| (p.path.clone(), p.pos)).collect();
        let here = self.current_place();
        let next = match self.places.step {
            Some(s) => s + 1,
            // Standing on the newest change: go to the one before.
            None => match (edits.first(), &here) {
                (Some(e), Some(h))
                    if e.0 == h.0 && line_of_in(&self.docs, &e.0, e.1) == line_of_in(&self.docs, &h.0, h.1) =>
                {
                    1
                }
                _ => 0,
            },
        };
        let Some(target) = edits.get(next).cloned() else {
            return self.set_status("Keine weitere Änderung");
        };
        self.places.step = Some(next);
        if !target.0.is_file() && !self.docs.iter().any(|d| d.doc.path == target.0) {
            return self.set_error(format!("{} gibt es nicht mehr", target.0.display()));
        }
        if let Some(h) = here {
            self.push_back(h);
            self.forward.clear();
        }
        self.go_to_place(target);
    }

    /// The entries of `Ctrl+Shift+E`: newest first, one per line.
    pub(crate) fn location_items(&self, changed_only: bool) -> Vec<GotoItem> {
        let mut seen: Vec<(PathBuf, usize)> = Vec::new();
        let mut items = Vec::new();
        let mut texts: std::collections::HashMap<&Path, Option<String>> = Default::default();
        for p in self.places.list.iter().rev() {
            if changed_only && !p.edit {
                continue;
            }
            let (line, text) = match self.docs.iter().find(|d| d.doc.path == p.path) {
                Some(d) => {
                    let r = d.doc.rope();
                    let l = r.char_to_line(p.pos.min(r.len_chars()));
                    (l, r.line(l).to_string())
                }
                // A closed file (places from an earlier start): as it is on disk, read once.
                None => {
                    let Some(t) = texts.entry(&p.path).or_insert_with(|| disk_text(&p.path)) else { continue };
                    let (l, _) = line_col(t, p.pos);
                    (l, t.split('\n').nth(l).unwrap_or_default().to_string())
                }
            };
            if seen.contains(&(p.path.clone(), line)) {
                continue;
            }
            seen.push((p.path.clone(), line));
            let shown = p.path.strip_prefix(&self.root).unwrap_or(&p.path).display().to_string();
            items.push(GotoItem {
                kind: if p.edit { 'E' } else { 'L' },
                name: format!("{shown}:{}", line + 1),
                detail: text.trim().chars().take(60).collect(),
                key: String::new(),
                target: Target::Place(p.path.clone(), line, 0),
            });
        }
        items
    }

    /// Writes the places for the next start when they changed.
    pub(crate) fn save_places(&mut self) {
        let mut out = String::new();
        // Each file is read (or copied from its tab) once.
        // Runs after every save: open files are asked through their rope, not copied.
        let mut texts: std::collections::HashMap<&Path, Option<String>> = Default::default();
        for p in &self.places.list {
            let path = p.path.to_string_lossy();
            if path.contains('\n') {
                continue;
            }
            let at = match self.docs.iter().find(|d| d.doc.path == p.path) {
                Some(d) => {
                    let r = d.doc.rope();
                    let pos = p.pos.min(r.len_chars());
                    let line = r.char_to_line(pos);
                    Some((line, pos - r.line_to_char(line)))
                }
                None => {
                    texts.entry(&p.path).or_insert_with(|| disk_text(&p.path)).as_deref().map(|t| line_col(t, p.pos))
                }
            };
            let Some((line, col)) = at else { continue };
            out.push_str(&format!("{}\t{line}\t{col}\t{path}\n", if p.edit { 'e' } else { 'j' }));
        }
        if out != self.places.written && crate::goto::save_private_atomic(&self.places.file, &out).is_ok() {
            self.places.written = out;
        }
    }

    /// The selected place of `Ctrl+Shift+E` with a line before and after it.
    /// Drawn on every frame: a tab's lines come from its buffer, a closed file is read once per
    /// place (again only when it changed on disk).
    pub(crate) fn place_preview(&self, path: &Path, line: usize) -> Vec<String> {
        let show = |i: usize, l: &str| format!("{} {:>4}  {l}", if i == line { '›' } else { ' ' }, i + 1);
        let around = line.saturating_sub(1)..=line + 1;
        if let Some(d) = self.docs.iter().find(|d| d.doc.path == path) {
            let r = d.doc.rope();
            return around
                .filter(|&i| i < r.len_lines())
                .map(|i| show(i, r.line(i).to_string().trim_end_matches('\n')))
                .collect();
        }
        let stamp = myde_core::fileio::stamp(path).ok();
        let mut cache = self.places.preview.borrow_mut();
        if let Some((p, l, s, rows)) = cache.as_ref() {
            if p == path && *l == line && *s == stamp {
                return rows.clone();
            }
        }
        let text = disk_text(path).unwrap_or_default();
        let rows: Vec<String> =
            text.split('\n').enumerate().skip(*around.start()).take(3).map(|(i, l)| show(i, l)).collect();
        *cache = Some((path.to_path_buf(), line, stamp, rows.clone()));
        rows
    }

    /// `Ctrl+Shift+E` in the list: only changes / everything.
    pub(crate) fn toggle_changed_only(&mut self) {
        let Overlay::Goto(st) = &self.overlay else { return };
        let text = st.field.text.clone();
        let tab = if st.tab == GotoTab::Changes { GotoTab::Locations } else { GotoTab::Changes };
        self.open_goto(tab);
        if let Overlay::Goto(st) = &mut self.overlay {
            st.field = myde_tui::field::TextField::new(&text);
            st.refilter();
        }
    }

    /// `x.h` ↔ `x.c`: next to the file first, then anywhere in the project (the nearest).
    fn switch_header_source(&mut self) {
        let Some(path) = self.active_doc().map(|d| d.doc.path.clone()) else { return };
        let names = myde_core::build::counterparts(&path);
        let near = names.iter().map(|n| path.with_file_name(n)).find(|p| p.is_file());
        let found = near.or_else(|| {
            let list = myde_core::project::list_files(&self.root, myde_core::project::MAX_FILES);
            list.files
                .iter()
                .filter(|rel| rel.file_name().is_some_and(|f| names.iter().any(|n| f == n.as_str())))
                .map(|rel| self.root.join(rel))
                .min_by_key(|p| distance(&path, p))
        });
        match found {
            Some(p) => {
                if let Some(h) = self.current_place() {
                    self.push_back(h);
                    self.forward.clear();
                }
                self.unfocus_tools();
                self.open(&p);
            }
            None => {
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                self.set_status(format!("Kein Gegenstück zu {name} gefunden"));
            }
        }
    }
}

fn line_of_in(docs: &[crate::docview::DocView], path: &Path, pos: usize) -> Option<usize> {
    docs.iter().find(|d| d.doc.path == path).map(|d| {
        let r = d.doc.rope();
        r.char_to_line(pos.min(r.len_chars()))
    })
}

/// Folder steps between two files (`src/a.c` → `include/a.h`: 2).
fn distance(a: &Path, b: &Path) -> usize {
    let (a, b) = (a.parent().unwrap_or(a), b.parent().unwrap_or(b));
    let common = a.components().zip(b.components()).take_while(|(x, y)| x == y).count();
    a.components().count() + b.components().count() - 2 * common
}
