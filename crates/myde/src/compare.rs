//! Compare (Spec 14.4): two files or the clipboard, shown in the diff view (also Git's).

use crate::app::App;
use crate::goto::GotoTab;
use crate::overlay::{DiffState, Overlay};
use myde_core::Selections;
use myde_core::diff::{self, Tag};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::path::{Path, PathBuf};

/// Larger files are not compared (the line diff is quadratic in the changed part).
const MAX_BYTES: u64 = 2 * 1024 * 1024;

impl App {
    /// `CompareTwoFiles` (Ctrl+D in the project tree): the tree's file or the tab, with a chosen one.
    pub fn compare_two_files(&mut self) {
        let left = if self.tree_focused() {
            match self.tree_selected_path() {
                Some(p) if p.is_file() => p,
                Some(_) => return self.set_status("Nur Dateien lassen sich vergleichen"),
                None => return,
            }
        } else {
            match self.active_doc() {
                Some(d) => d.doc.path.clone(),
                None => return self.set_status("Keine Datei offen"),
            }
        };
        self.open_goto(GotoTab::Files);
        if let Overlay::Goto(st) = &mut self.overlay {
            st.compare = Some(left);
        }
    }

    /// Text of `path` as myDE has it: the open tab's (unsaved too), else the file. A hex view
    /// holds a dump, and its editor tab was saved on the way in: the file then.
    fn compare_text(&self, path: &Path) -> Result<String, String> {
        if let Some(d) = self.docs.iter().find(|d| d.doc.path == path && d.hex.is_none()) {
            return Ok(d.doc.rope().to_string());
        }
        let name = self.rel_text(path);
        // A note that is only built into the program.
        if !path.exists() {
            if let Some(b) = self.note_rel(path).and_then(|rel| self.note_bytes(&rel)).filter(|b| !b.contains(&0)) {
                return Ok(crate::places::decode(b).replace("\r\n", "\n"));
            }
        }
        let size = std::fs::metadata(path).map_err(|e| format!("{name}: {e}"))?.len();
        if size > MAX_BYTES {
            return Err(format!("{name} ist zu groß zum Vergleichen (über 2 MB)"));
        }
        // As the editor would read it (ISO-8859-1, LF), so that a tab and a closed file match.
        let text = crate::places::file_text(path, MAX_BYTES).ok_or_else(|| format!("{name}: nicht lesbar"))?;
        if text.contains('\0') {
            return Err(format!("{name} ist eine Binärdatei"));
        }
        Ok(text)
    }

    /// Shows `left` (old) beside `right` (new).
    pub(crate) fn compare_files(&mut self, left: &Path, right: &Path) {
        let texts = self.compare_text(left).and_then(|l| Ok((l, self.compare_text(right)?)));
        let (a, b) = match texts {
            Ok(t) => t,
            Err(e) => return self.set_error(e),
        };
        let d = diff::diff_lines(&a, &b);
        if d.iter().all(|l| l.tag == Tag::Equal) {
            self.set_status("Kein Unterschied");
        }
        let title = format!("Vergleich: {} ↔ {}", self.rel_text(left), self.rel_text(right));
        self.overlay = Overlay::Diff(DiffState::new(title, d, Some(right.to_path_buf())));
    }

    /// `CompareClipboardWithSelection`: the clipboard (left) with the selection, else the file.
    pub fn compare_with_clipboard(&mut self) {
        let Some(dv) = self.active_doc() else { return };
        let s = dv.doc.sels().primary();
        let (text, right, what) = if s.from() < s.to() {
            (dv.doc.rope().slice(s.from()..s.to()).to_string(), None, "Auswahl".to_string())
        } else {
            (dv.doc.rope().to_string(), Some(dv.doc.path.clone()), dv.title())
        };
        let clip = self.clipboard.get().0;
        let d = diff::diff_lines(&clip, &text);
        self.overlay = Overlay::Diff(DiffState::new(format!("Vergleich: Zwischenablage ↔ {what}"), d, right));
    }

    pub(crate) fn diff_key(&mut self, k: &KeyEvent) -> bool {
        let rows = myde_tui::vcs::diff_rows(self.layout.screen).max(1);
        let Overlay::Diff(d) = &mut self.overlay else { return false };
        let max = d.diff.len().saturating_sub(1);
        let shift = k.modifiers.contains(KeyModifiers::SHIFT);
        let alt_shift = shift && k.modifiers.contains(KeyModifiers::ALT);
        // Side by side, a row can hold two diff lines: steps go row by row.
        let side = myde_tui::vcs::side_by_side(self.layout.screen);
        let step = |top: usize, delta: isize| myde_tui::vcs::side_step(&d.diff, top, delta);
        match k.code {
            KeyCode::Up if side => d.top = step(d.top, -1),
            KeyCode::Down if side => d.top = step(d.top, 1),
            KeyCode::PageUp if side => d.top = step(d.top, -(rows as isize)),
            KeyCode::PageDown if side => d.top = step(d.top, rows as isize),
            KeyCode::Up => d.top = d.top.saturating_sub(1),
            KeyCode::Down => d.top = (d.top + 1).min(max),
            KeyCode::PageUp => d.top = d.top.saturating_sub(rows),
            KeyCode::PageDown => d.top = (d.top + rows).min(max),
            KeyCode::Home => d.top = 0,
            KeyCode::End => d.top = max,
            KeyCode::F(7) | KeyCode::Right | KeyCode::Left if k.code == KeyCode::F(7) || alt_shift => {
                let forward = if k.code == KeyCode::F(7) { !shift } else { k.code == KeyCode::Right };
                // The view shows three lines above a change: look from the change itself.
                let from = (d.top + 3).min(max);
                let from =
                    if d.top == 0 && forward && d.diff.first().is_some_and(|l| l.tag != Tag::Equal) { 0 } else { from };
                match myde_tui::vcs::next_change(&d.diff, from, forward) {
                    Some(i) => d.top = i.saturating_sub(3),
                    None => self.set_status(if forward { "Letzte Änderung" } else { "Erste Änderung" }),
                }
            }
            KeyCode::Esc | KeyCode::Enter => {
                let Overlay::Diff(d) = std::mem::replace(&mut self.overlay, Overlay::None) else { return true };
                #[cfg(feature = "git")]
                if let Some(c) = d.back {
                    self.overlay = Overlay::Commit(c);
                    return true;
                }
                if k.code == KeyCode::Enter {
                    if let Some(path) = d.right.clone() {
                        let end = visible_end(&d.diff, d.top, rows, side);
                        self.open_diff_line(&path, right_line(&d.diff, d.top, end));
                    }
                }
            }
            _ => {}
        }
        true
    }

    /// Opens `path` at `line` (0-based); the old place goes on the Back stack.
    fn open_diff_line(&mut self, path: &PathBuf, line: usize) {
        let here = self.current_place();
        self.open(path);
        let Some(i) = self.docs.iter().position(|d| &d.doc.path == path) else { return };
        if let Some(h) = here {
            self.push_back(h);
        }
        let rope = self.docs[i].doc.rope();
        let pos = rope.line_to_char(line.min(rope.len_lines().saturating_sub(1)));
        self.jump(i, pos);
        self.docs[i].doc.set_sels(Selections::caret(pos));
    }
}

/// Line (0-based) of the right side at the first change shown (diff lines `top..end`), else at `top`.
fn right_line(diff: &[diff::DiffLine], top: usize, end: usize) -> usize {
    let at = (top..end.min(diff.len())).find(|&i| diff[i].tag != Tag::Equal).unwrap_or(top);
    diff[..at.min(diff.len())].iter().filter(|l| l.tag != Tag::Delete).count()
}

/// End (exclusive) of the diff lines on screen: `rows` rows from `top`; side by side a row can
/// hold two lines (as `vcs::render_diff` draws them).
fn visible_end(diff: &[diff::DiffLine], top: usize, rows: usize, side: bool) -> usize {
    if !side {
        return (top + rows).min(diff.len());
    }
    let all = myde_tui::vcs::side_rows(diff);
    let first = all.iter().rposition(|&(a, b)| a.min(b).or(a).or(b).is_some_and(|s| s <= top)).unwrap_or(0);
    all.iter().skip(first).take(rows).filter_map(|&(a, b)| a.max(b)).max().map_or(top, |m| m + 1)
}
