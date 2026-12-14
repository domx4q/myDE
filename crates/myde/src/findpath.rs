//! Find/Replace in Path: background search (worker) and the popup (impl App, Task 11).

use crate::app::App;
use crate::overlay::{ConfirmKind, ConfirmState, FindPathState, Overlay};
use myde_core::pathsearch::{self, Hit, MAX_BYTES, MAX_HITS};
use myde_core::project::{self, MAX_FILES};
use myde_core::search::Regex;
use myde_keymap::Lookup;
use myde_tui::field::TextField;
use myde_tui::input;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub use crate::app::Waker;

pub struct SearchJob {
    pub root: PathBuf,
    /// Folder (relative to the root) the search is limited to.
    pub scope: Option<PathBuf>,
    /// Open documents: searched instead of the disk version.
    pub buffers: Vec<(PathBuf, String)>,
    /// Search exactly these texts instead of the project (the notes).
    pub texts: Option<Vec<(PathBuf, String)>>,
    pub re: Regex,
}

#[derive(Debug, Default)]
pub struct Progress {
    pub hits: Vec<Hit>,
    pub done: bool,
    pub more: bool,
    /// Text files over `MAX_BYTES`, not searched.
    pub skipped: usize,
    /// The file listing stopped at `MAX_FILES`.
    pub truncated: bool,
}

pub struct Running {
    pub progress: Arc<Mutex<Progress>>,
    cancel: Arc<AtomicBool>,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

pub fn start(job: SearchJob, wake: Option<Waker>) -> Running {
    let progress = Arc::new(Mutex::new(Progress::default()));
    let cancel = Arc::new(AtomicBool::new(false));
    let (p, c) = (Arc::clone(&progress), Arc::clone(&cancel));
    std::thread::spawn(move || run(&job, &c, &p, &wake));
    Running { progress, cancel }
}

/// A text file too big to be searched (big binary files are no loss).
fn too_big(path: &Path) -> bool {
    use std::io::Read;
    let mut head = Vec::new();
    std::fs::metadata(path).is_ok_and(|m| m.len() > MAX_BYTES)
        && std::fs::File::open(path).is_ok_and(|f| f.take(8192).read_to_end(&mut head).is_ok())
        && !pathsearch::is_binary(&head)
}

fn read_text(path: &Path) -> Option<String> {
    if std::fs::metadata(path).ok()?.len() > MAX_BYTES {
        return None;
    }
    let data = std::fs::read(path).ok()?;
    if pathsearch::is_binary(&data) {
        return None;
    }
    // Not UTF-8: ISO-8859-1, and CRLF as LF, as the editor opens it: hits, their columns and
    // matched text (`$`, `.*` before a `\r`) are those of the tab a replacement edits.
    Some(crate::places::decode(data).replace("\r\n", "\n"))
}

pub fn run(job: &SearchJob, cancel: &AtomicBool, progress: &Mutex<Progress>, wake: &Option<Waker>) {
    let in_scope = |rel: &Path| job.scope.as_ref().is_none_or(|s| rel.starts_with(s));
    let mut files: Vec<PathBuf> = if cancel.load(Ordering::Relaxed) {
        Vec::new()
    } else if let Some(texts) = &job.texts {
        texts.iter().map(|(p, _)| p.clone()).collect()
    } else {
        let list = project::list_files(&job.root, MAX_FILES);
        progress.lock().unwrap_or_else(|e| e.into_inner()).truncated = list.truncated;
        list.files.into_iter().filter(|r| in_scope(r)).map(|r| job.root.join(r)).collect()
    };
    for (p, _) in job.buffers.iter().filter(|_| job.texts.is_none()) {
        let rel = p.strip_prefix(&job.root).unwrap_or(p);
        if p.starts_with(&job.root) && in_scope(rel) && !files.contains(p) {
            files.push(p.clone());
        }
    }
    files.sort();
    let mut total = 0;
    for f in files {
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        let text = match job.buffers.iter().chain(job.texts.iter().flatten()).find(|(p, _)| *p == f) {
            Some((_, t)) => Some(t.clone()),
            None => read_text(&f),
        };
        let Some(text) = text else {
            if too_big(&f) {
                progress.lock().unwrap_or_else(|e| e.into_inner()).skipped += 1;
            }
            continue;
        };
        let mut hits = pathsearch::search_text(&f, &text, &job.re, MAX_HITS + 1 - total);
        if hits.is_empty() {
            continue;
        }
        total += hits.len();
        let mut p = progress.lock().unwrap_or_else(|e| e.into_inner());
        if total > MAX_HITS {
            hits.truncate(hits.len() - (total - MAX_HITS));
            p.hits.extend(hits);
            p.more = true;
            break;
        }
        p.hits.extend(hits);
        drop(p);
        if let Some(w) = wake {
            w();
        }
    }
    progress.lock().unwrap_or_else(|e| e.into_inner()).done = true;
    if let Some(w) = wake {
        w();
    }
}

impl FindPathState {
    /// What the search left out, for the footer and before replacing everything; else empty.
    pub fn left_out(&self) -> String {
        let big = match self.skipped {
            0 => None,
            1 => Some("1 Datei über 1 MB".to_string()),
            n => Some(format!("{n} Dateien über 1 MB")),
        };
        let cut = self.truncated.then(|| format!("Dateien nach den ersten {MAX_FILES}"));
        big.into_iter().chain(cut).collect::<Vec<_>>().join(", ")
    }
}

const DEBOUNCE: Duration = Duration::from_millis(150);

impl App {
    /// `FindInPath` (Ctrl+Shift+F) / `ReplaceInPath` (Ctrl+Shift+R).
    pub fn open_find_path(&mut self, replace: bool) {
        self.completion = None;
        self.signature = None;
        let mut opts = self.last_path_query.clone();
        if let Some(dv) = self.active_doc().filter(|_| !self.tree_focused()) {
            let p = dv.doc.sels().primary();
            let rope = dv.doc.rope();
            if !p.is_empty() && rope.char_to_line(p.from()) == rope.char_to_line(p.to()) {
                opts.text = rope.slice(p.from()..p.to()).to_string();
            }
        }
        let scope = if self.tree_focused() {
            self.tree_selected_path()
                .map(|p| if p.is_dir() { p } else { p.parent().map(Path::to_path_buf).unwrap_or(p) })
                .and_then(|p| p.strip_prefix(&self.root).ok().map(Path::to_path_buf))
                .filter(|r| !r.as_os_str().is_empty())
        } else {
            None
        };
        let notes = !replace && (self.notes_focused() || self.active_doc().is_some_and(|d| d.note.is_some()));
        self.overlay = Overlay::FindPath(FindPathState {
            query: TextField::selected(&opts.text),
            replace: replace.then(TextField::default),
            focus_replace: false,
            opts,
            scope,
            notes,
            error: None,
            hits: Vec::new(),
            selected: 0,
            more: false,
            skipped: 0,
            truncated: false,
            done: false,
            running: None,
            after: None,
            due: None,
            first: 0,
            preview: Vec::new(),
            preview_for: None,
        });
        self.start_find_path();
    }

    /// Starts a new search for the current field text; the old one is cancelled.
    fn start_find_path(&mut self) {
        // Notes are searched in the notes scope only (an embedded one is not even on disk).
        let buffers: Vec<(PathBuf, String)> = self
            .docs
            .iter()
            // A hex view shows a dump: its file is searched on disk.
            .filter(|d| d.note.is_none() && d.hex.is_none())
            .map(|d| (d.doc.path.clone(), d.doc.rope().to_string()))
            .collect();
        let root = self.root.clone();
        let wake = self.waker.clone();
        let texts = matches!(&self.overlay, Overlay::FindPath(st) if st.notes).then(|| self.note_texts());
        let Overlay::FindPath(st) = &mut self.overlay else { return };
        st.due = None;
        st.opts.text = st.query.text.clone();
        st.running = None;
        st.hits.clear();
        st.more = false;
        st.skipped = 0;
        st.truncated = false;
        st.after = None;
        st.error = None;
        st.selected = 0;
        st.first = 0;
        st.preview_for = None;
        self.last_path_query = st.opts.clone();
        match st.opts.compile() {
            Ok(Some(re)) => {
                st.done = false;
                st.running = Some(start(SearchJob { root, scope: st.scope.clone(), buffers, texts, re }, wake));
            }
            Ok(None) => st.done = true,
            Err(e) => {
                st.error = Some(e);
                st.done = true;
            }
        }
    }

    /// Debounce and progress: called from `tick`.
    pub(crate) fn poll_find_path(&mut self, now: Instant) {
        let Overlay::FindPath(st) = &mut self.overlay else { return };
        if st.due.is_some_and(|d| now >= d) {
            return self.start_find_path();
        }
        if let Some(r) = &st.running {
            let p = r.progress.lock().unwrap_or_else(|e| e.into_inner());
            if p.hits.len() != st.hits.len() || p.done != st.done {
                st.hits = p.hits.clone();
                st.more = p.more;
                st.skipped = p.skipped;
                st.truncated = p.truncated;
                st.done = p.done;
                if let Some((path, line, col)) = &st.after {
                    let at = (path, *line, *col);
                    st.selected = st.hits.partition_point(|h| (&h.path, h.line, h.col) < at);
                    if st.done && st.selected == st.hits.len() && st.selected > 0 {
                        // The replaced places may match again: say that it starts over.
                        st.selected = 0;
                        drop(p);
                        self.set_status("Letzter Treffer ersetzt – weiter beim ersten");
                    }
                } else if st.done {
                    // Fewer hits than before (one was just replaced): Enter and the preview need a hit.
                    st.selected = st.selected.min(st.hits.len().saturating_sub(1));
                }
            }
        }
    }

    fn find_path_changed(&mut self) {
        if let Overlay::FindPath(st) = &mut self.overlay {
            st.due = Some(Instant::now() + DEBOUNCE);
        }
    }

    pub(crate) fn find_path_key(&mut self, k: &KeyEvent) -> bool {
        let alt = k.modifiers.contains(KeyModifiers::ALT);
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        let Overlay::FindPath(st) = &mut self.overlay else { return false };
        let n = st.hits.len();
        let last = n.saturating_sub(1);
        match k.code {
            KeyCode::Esc => self.overlay = Overlay::None,
            KeyCode::Up => st.selected = st.selected.saturating_sub(1),
            KeyCode::Down => st.selected = (st.selected + 1).min(last),
            KeyCode::PageUp => st.selected = st.selected.saturating_sub(10),
            KeyCode::PageDown => st.selected = (st.selected + 10).min(last),
            KeyCode::Tab | KeyCode::BackTab if st.replace.is_some() => st.focus_replace = !st.focus_replace,
            KeyCode::Enter if ctrl && alt => self.ask_replace_all(),
            KeyCode::Enter if st.focus_replace => self.replace_selected_hit(),
            KeyCode::Enter => {
                if let Some(h) = st.hits.get(st.selected).cloned() {
                    self.overlay = Overlay::None;
                    self.open_hit(&h);
                }
            }
            // AltGr arrives as Ctrl+Alt and types `[ ] { } \\ @ ~ |`.
            KeyCode::Char(c) if alt && !ctrl => {
                match c.to_ascii_lowercase() {
                    'c' => st.opts.case_sensitive = !st.opts.case_sensitive,
                    'o' | 'w' => st.opts.whole_words = !st.opts.whole_words,
                    'x' => st.opts.regex = !st.opts.regex,
                    'n' if st.replace.is_none() => st.notes = !st.notes,
                    _ => return true,
                }
                st.due = Some(Instant::now());
            }
            _ => {
                let Some(fk) = input::field_key(k) else {
                    let paste = input::candidates(k).into_iter().any(|ks| {
                        matches!(self.keymap.lookup(None, ks), Lookup::Actions(v) if v.iter().any(|id| id == "$Paste" || id == "EditorPasteSimple"))
                    });
                    if paste {
                        let (text, _) = self.clipboard.get();
                        self.paste_into_find_path(&text);
                    }
                    return true;
                };
                let in_replace = st.focus_replace;
                let field = if in_replace { st.replace.get_or_insert_with(TextField::default) } else { &mut st.query };
                if field.apply(fk) && !in_replace {
                    self.find_path_changed();
                }
            }
        }
        true
    }

    pub(crate) fn paste_into_find_path(&mut self, text: &str) {
        let Overlay::FindPath(st) = &mut self.overlay else { return };
        let in_replace = st.focus_replace;
        let field = if in_replace { st.replace.get_or_insert_with(TextField::default) } else { &mut st.query };
        field.paste(text);
        if !in_replace {
            self.find_path_changed();
        }
    }

    /// Opens the hit's file with the match selected; the current place goes on the Back stack.
    fn open_hit(&mut self, h: &Hit) {
        let note = self.note_rel(&h.path);
        if !h.path.is_file() && note.is_none() && !self.docs.iter().any(|d| d.doc.path == h.path) {
            return self.set_error(format!("{} gibt es nicht mehr", h.path.display()));
        }
        let here = self.current_place();
        self.unfocus_tools();
        if let Some(rel) = note {
            if !self.open_note(&rel) {
                return;
            }
        }
        self.open(&h.path);
        let i = self.active;
        if let Some(dv) = self.docs.get_mut(i) {
            if let Some(r) = dv.reading.as_mut() {
                let rope = dv.doc.rope();
                let line = h.line.min(rope.len_lines().saturating_sub(1));
                let at = (rope.line_to_char(line) + h.col).min(rope.len_chars());
                let before = rope.slice(..at).to_string().matches(h.matched.as_str()).count();
                r.set_goto_text(h.matched.clone(), before);
            }
        }
        let Some(dv) = self.docs.get_mut(i).filter(|d| d.doc.path == h.path) else { return };
        let rope = dv.doc.rope();
        let line = h.line.min(rope.len_lines().saturating_sub(1));
        let a = (rope.line_to_char(line) + h.col).min(rope.len_chars());
        let b = (a + h.len).min(rope.len_chars());
        dv.doc.set_sels(myde_core::Selections::single(myde_core::Selection::new(a, b)));
        dv.view.follow = true;
        if let Some(here) = here {
            if here.0 != h.path {
                self.push_back(here);
                self.forward.clear();
            }
        }
    }

    pub(crate) fn find_path_click(&mut self, i: usize, double: bool) {
        let Overlay::FindPath(st) = &mut self.overlay else { return };
        if i >= st.hits.len() {
            return;
        }
        st.selected = i;
        if double {
            let h = st.hits[i].clone();
            self.overlay = Overlay::None;
            self.open_hit(&h);
        }
    }

    /// ±3 lines around the selected hit (open buffer or disk), cached per hit.
    pub(crate) fn update_find_preview(&mut self) {
        let Overlay::FindPath(st) = &self.overlay else { return };
        let Some(h) = st.hits.get(st.selected) else { return };
        let key = (h.path.clone(), h.line);
        if st.preview_for.as_ref() == Some(&key) {
            return;
        }
        let text = self
            .docs
            .iter()
            .find(|d| d.doc.path == h.path)
            .map(|d| d.doc.rope().to_string())
            .or_else(|| crate::places::file_text(&h.path, MAX_BYTES))
            .or_else(|| {
                let rel = self.note_rel(&h.path)?;
                String::from_utf8(self.note_bytes(&rel)?).ok()
            })
            .unwrap_or_default();
        let from = h.line.saturating_sub(3);
        let lines: Vec<(usize, String)> = text
            .lines()
            .enumerate()
            .skip(from)
            .take(7)
            .map(|(i, l)| (i, l.trim_end_matches('\r').to_string()))
            .collect();
        if let Overlay::FindPath(st) = &mut self.overlay {
            st.preview = lines;
            st.preview_for = Some(key);
        }
    }
}

impl App {
    /// Replaces the given hits file by file as normal edits (journal, autosave, Ctrl+Z per file).
    /// Returns (replaced, skipped as changed meanwhile, files, skipped in read-only tabs and why –
    /// a hex view shows a dump, not the text the hits were found in).
    fn replace_hits(&mut self, hits: &[Hit]) -> (usize, usize, usize, Option<(usize, String)>) {
        // A rename still being typed goes on first: ending its session below would drop it.
        self.finish_inplace_renames();
        let Overlay::FindPath(st) = &self.overlay else { return (0, 0, 0, None) };
        let Ok(Some(re)) = st.opts.compile() else { return (0, 0, 0, None) };
        let repl = st.replace.as_ref().map(|f| f.text.clone()).unwrap_or_default();
        let regex = st.opts.regex;
        let mut paths: Vec<PathBuf> = hits.iter().map(|h| h.path.clone()).collect();
        paths.dedup();
        let (mut done, mut skipped, mut files) = (0, 0, 0);
        let mut locked: Option<(usize, String)> = None;
        for p in paths {
            let group: Vec<Hit> = hits.iter().filter(|h| h.path == p).cloned().collect();
            let Some(i) = self.open_background(&p) else {
                skipped += group.len();
                continue;
            };
            let dv = &mut self.docs[i];
            if let Some(why) = &dv.doc.read_only {
                let n = locked.as_ref().map_or(0, |l| l.0) + group.len();
                locked = Some((n, locked.map_or_else(|| why.clone(), |l| l.1)));
                continue;
            }
            dv.end_sessions();
            let (edit, s) = myde_core::pathsearch::replacement_edit(&dv.doc, &group, &re, &repl, regex);
            skipped += s;
            let Some(e) = edit else { continue };
            let n = e.tx.changes().len();
            match dv.doc.apply(e) {
                Ok(()) => {
                    dv.last_edit = Some(Instant::now());
                    done += n;
                    files += 1;
                }
                Err(r) => {
                    skipped += n;
                    self.set_error(format!("Schreibgeschützt: {}", r.0));
                }
            }
        }
        self.after_event();
        (done, skipped, files, locked)
    }

    fn replace_selected_hit(&mut self) {
        let Overlay::FindPath(st) = &self.overlay else { return };
        if st.due.is_some() {
            return self.set_status("Die Suche läuft noch – gleich nochmal versuchen");
        }
        let Some(h) = st.hits.get(st.selected).cloned() else { return };
        // A rename still being typed changes other files when it goes on: before measuring them.
        self.finish_inplace_renames();
        let before = self.open_background(&h.path).map_or(0, |i| self.docs[i].doc.rope().len_chars());
        let (done, skipped, _, locked) = self.replace_hits(std::slice::from_ref(&h));
        if let Some((_, why)) = locked {
            self.set_error(format!("Treffer übersprungen – {why}"));
        } else if skipped > 0 {
            self.set_error("Treffer übersprungen (inzwischen geändert)");
        }
        // `foo` → `foobar` matches again: Enter must go on behind the new text.
        let after = self.docs.iter().find(|d| done > 0 && d.doc.path == h.path).map(|d| {
            let rope = d.doc.rope();
            let old_end = rope.line_to_char(h.line) + h.col + h.matched.chars().count();
            let end = (old_end + rope.len_chars()).saturating_sub(before).min(rope.len_chars());
            let line = rope.char_to_line(end);
            (h.path.clone(), line, end - rope.line_to_char(line))
        });
        let keep = match &self.overlay {
            Overlay::FindPath(st) => st.selected,
            _ => 0,
        };
        self.start_find_path();
        if let Overlay::FindPath(st) = &mut self.overlay {
            st.selected = keep;
            st.after = after;
        }
    }

    fn ask_replace_all(&mut self) {
        let Overlay::FindPath(st) = &self.overlay else { return };
        if !st.done || st.due.is_some() {
            return self.set_status("Die Suche läuft noch – gleich nochmal versuchen");
        }
        if st.more {
            return self.set_error("Mehr als 2000 Treffer – bitte die Suche einschränken");
        }
        if st.hits.is_empty() {
            return;
        }
        let mut files: Vec<&Path> = st.hits.iter().map(|h| h.path.as_path()).collect();
        files.dedup();
        let text = format!(
            "{} Treffer in {} {} ersetzen?{}\n\nJede Datei wird als Tab geöffnet; Ctrl+Z macht es dort rückgängig.\n\nEnter ersetzen · Esc zurück",
            st.hits.len(),
            files.len(),
            if files.len() == 1 { "Datei" } else { "Dateien" },
            match st.left_out() {
                s if s.is_empty() => s,
                s => format!("\n\nNicht durchsucht: {s}"),
            }
        );
        if let Overlay::FindPath(st) = std::mem::replace(&mut self.overlay, Overlay::None) {
            self.overlay = Overlay::Confirm(ConfirmState { text, kind: ConfirmKind::ReplaceAll(Box::new(st)) });
        }
    }

    pub(crate) fn replace_all_confirmed(&mut self, st: FindPathState) {
        let hits = st.hits.clone();
        self.overlay = Overlay::FindPath(st);
        let (done, skipped, files, locked) = self.replace_hits(&hits);
        let mut msg = format!("{done} Treffer in {files} {} ersetzt", if files == 1 { "Datei" } else { "Dateien" });
        if skipped > 0 {
            msg.push_str(&format!(", {skipped} übersprungen (inzwischen geändert)"));
        }
        if let Some((n, why)) = locked {
            msg.push_str(&format!(", {n} übersprungen – {why}"));
        }
        self.set_status(msg);
        self.start_find_path();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use myde_core::search::Query;
    use std::fs;

    fn tmp(name: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let d = std::env::temp_dir().join(format!("myde-findpath-{name}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn job(root: &Path, text: &str) -> SearchJob {
        SearchJob {
            root: root.into(),
            scope: None,
            buffers: Vec::new(),
            texts: None,
            re: Query { text: text.into(), ..Default::default() }.compile().unwrap().unwrap(),
        }
    }

    fn run_sync(j: &SearchJob) -> Progress {
        let p = Mutex::new(Progress::default());
        run(j, &AtomicBool::new(false), &p, &None);
        p.into_inner().unwrap()
    }

    #[test]
    fn searches_project_files_buffers_first_skipping_binary_big_and_ignored() {
        let d = tmp("files");
        fs::create_dir_all(d.join("src")).unwrap();
        fs::create_dir_all(d.join("build")).unwrap();
        fs::write(d.join("src/a.c"), "malloc on disk\n").unwrap();
        fs::write(d.join("b.c"), "x = malloc(1);\n").unwrap();
        fs::write(d.join("build/o.c"), "malloc\n").unwrap();
        fs::write(d.join("bin.dat"), b"malloc\0").unwrap();
        fs::write(d.join("big.c"), format!("malloc\n{}", "x".repeat(1 << 20))).unwrap();
        let mut j = job(&d, "malloc");
        j.buffers.push((d.join("src/a.c"), "no hit here\nmalloc unsaved\n".into()));
        let p = run_sync(&j);
        let v: Vec<(String, usize)> =
            p.hits.iter().map(|h| (h.path.strip_prefix(&d).unwrap().display().to_string(), h.line)).collect();
        assert_eq!(v, vec![("b.c".into(), 0), ("src/a.c".into(), 1)]);
        assert!(p.done && !p.more);
        j.scope = Some(PathBuf::from("src"));
        assert_eq!(run_sync(&j).hits.len(), 1);
    }

    #[test]
    fn latin1_files_are_searched_like_the_editor_reads_them() {
        let d = tmp("latin1");
        fs::write(d.join("a.c"), b"int x; /* Gr\xf6\xdfe */\n").unwrap();
        let p = run_sync(&job(&d, "Größe"));
        let v: Vec<(usize, usize, &str)> = p.hits.iter().map(|h| (h.line, h.col, h.text.as_str())).collect();
        assert_eq!(v, vec![(0, 10, "int x; /* Größe */")]);
    }

    #[test]
    fn stops_at_the_hit_limit() {
        let d = tmp("limit");
        fs::write(d.join("a.c"), "x\n".repeat(MAX_HITS + 5)).unwrap();
        let p = run_sync(&job(&d, "x"));
        assert_eq!((p.hits.len(), p.more), (MAX_HITS, true));
    }

    #[test]
    fn cancelled_search_reports_nothing() {
        let d = tmp("cancel");
        for i in 0..50 {
            fs::write(d.join(format!("f{i}.c")), "hit\n").unwrap();
        }
        let p = Mutex::new(Progress::default());
        run(&job(&d, "hit"), &AtomicBool::new(true), &p, &None);
        assert!(p.lock().unwrap().hits.is_empty());
        let r = start(job(&d, "hit"), None);
        let t0 = std::time::Instant::now();
        while !r.progress.lock().unwrap().done {
            assert!(t0.elapsed().as_secs() < 5);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(r.progress.lock().unwrap().hits.len(), 50);
    }
}

#[cfg(test)]
mod qa_tests {
    use super::*;
    use myde_core::search::Query;
    use std::fs;

    fn regex_job(root: &Path, text: &str) -> SearchJob {
        let re = Query { text: text.into(), regex: true, case_sensitive: true, ..Default::default() };
        SearchJob {
            root: root.into(),
            scope: None,
            buffers: Vec::new(),
            texts: None,
            re: re.compile().unwrap().unwrap(),
        }
    }

    fn hits(j: &SearchJob) -> Vec<Hit> {
        let p = Mutex::new(Progress::default());
        run(j, &AtomicBool::new(false), &p, &None);
        p.into_inner().unwrap().hits
    }

    #[test]
    fn a_crlf_file_on_disk_is_searched_as_the_editor_holds_it() {
        let d = std::env::temp_dir().join(format!("myde-qa-findpath-crlf-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("a.c"), "int a;\r\nint b;\r\n").unwrap();
        // `$` before a CRLF line end, as in the open tab.
        let end: Vec<(usize, usize)> = hits(&regex_job(&d, ";$")).iter().map(|h| (h.line, h.col)).collect();
        assert_eq!(end, [(0, 5), (1, 5)]);
        // `.*` must not take the `\r`: the open tab has none, so replacing would skip the hit.
        let all = hits(&regex_job(&d, "int.*"));
        let m: Vec<&str> = all.iter().map(|h| h.matched.as_str()).collect();
        assert_eq!(m, ["int a;", "int b;"]);
        let doc = myde_core::Document::from_loaded(d.join("a.c"), myde_core::fileio::load(&d.join("a.c")).unwrap());
        let re = Query { text: "int.*".into(), regex: true, ..Default::default() }.compile().unwrap().unwrap();
        let (e, skipped) = pathsearch::replacement_edit(&doc, &all, &re, "x", true);
        assert_eq!(skipped, 0);
        let mut doc = doc;
        doc.apply(e.unwrap()).unwrap();
        assert_eq!(doc.contents(), "x\r\nx\r\n");
    }
}
