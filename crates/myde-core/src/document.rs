//! A text buffer with selections, undo history and a change log for the journal.

use crate::fileio::{LineEnding, Loaded, Stamp};
use crate::history::{EditKind, History};
use crate::lexer::Lang;
use crate::selection::Selections;
use crate::transaction::{Assoc, Change, Transaction};
use ropey::Rope;
use std::path::PathBuf;
use std::time::Instant;

pub struct Edit {
    pub tx: Transaction,
    pub sels: Selections,
    pub kind: EditKind,
    pub typed: Option<char>,
}

impl Edit {
    pub fn new(tx: Transaction, sels: Selections) -> Self {
        Self { tx, sels, kind: EditKind::Other, typed: None }
    }
    pub fn typing(tx: Transaction, sels: Selections, typed: Option<char>) -> Self {
        Self { tx, sels, kind: EditKind::Typing, typed }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct ReadOnly(pub String);

pub struct Document {
    rope: Rope,
    sels: Selections,
    history: History,
    version: u64,
    saved_version: u64,
    log: Vec<Vec<Change>>,
    /// Line marks (breakpoints) as the char position of their line start; they move with every edit.
    marks: Vec<usize>,
    /// Bookmarks like `marks` (line start), each with an optional mnemonic `0`–`9`/`A`–`Z`.
    bookmarks: Vec<(usize, Option<char>)>,
    pub path: PathBuf,
    pub lang: Lang,
    pub line_ending: LineEnding,
    pub encoding: crate::fileio::Encoding,
    pub read_only: Option<String>,
    pub stamp: Option<Stamp>,
}

impl Document {
    pub fn new(path: PathBuf, text: &str) -> Self {
        Self {
            rope: Rope::from_str(text),
            sels: Selections::caret(0),
            history: History::default(),
            version: 0,
            saved_version: 0,
            log: Vec::new(),
            marks: Vec::new(),
            bookmarks: Vec::new(),
            lang: Lang::detect(&path, text.lines().next().unwrap_or("")),
            path,
            line_ending: LineEnding::Lf,
            encoding: crate::fileio::Encoding::Utf8,
            read_only: None,
            stamp: None,
        }
    }

    pub fn from_loaded(path: PathBuf, l: Loaded) -> Self {
        let mut d = Self::new(path, &l.text);
        d.line_ending = l.line_ending;
        d.encoding = l.encoding;
        d.read_only = l.read_only;
        d.stamp = l.stamp;
        d
    }

    pub fn rope(&self) -> &Rope {
        &self.rope
    }

    pub fn sels(&self) -> &Selections {
        &self.sels
    }

    pub fn set_sels(&mut self, s: Selections) {
        self.sels = s.clamp(self.rope.len_chars());
        self.history.break_group();
    }

    pub fn apply(&mut self, e: Edit) -> Result<(), ReadOnly> {
        if let Some(r) = &self.read_only {
            return Err(ReadOnly(r.clone()));
        }
        if e.tx.is_empty() {
            self.set_sels(e.sels);
            return Ok(());
        }
        let inverse = e.tx.invert();
        let before = self.sels.clone();
        e.tx.apply(&mut self.rope);
        self.map_marks(&e.tx);
        self.sels = e.sels.clamp(self.rope.len_chars());
        self.log.push(e.tx.changes().to_vec());
        self.history.record(e.tx, inverse, before, self.sels.clone(), e.kind, e.typed, Instant::now());
        self.version += 1;
        Ok(())
    }

    /// Edits until `end_group` undo as one step (a Vim command with its typed text).
    pub fn begin_group(&mut self) {
        self.history.begin_join(self.sels.clone());
    }

    pub fn end_group(&mut self) {
        self.history.end_join();
    }

    pub fn undo(&mut self) -> bool {
        self.replay(true)
    }

    pub fn redo(&mut self) -> bool {
        self.replay(false)
    }

    fn replay(&mut self, undo: bool) -> bool {
        if self.read_only.is_some() {
            return false;
        }
        let step = if undo { self.history.undo() } else { self.history.redo() };
        let Some((txs, sels)) = step else { return false };
        for tx in txs {
            tx.apply(&mut self.rope);
            self.map_marks(&tx);
            self.log.push(tx.changes().to_vec());
        }
        self.sels = sels.clamp(self.rope.len_chars());
        self.version += 1;
        true
    }

    pub fn version(&self) -> u64 {
        self.version
    }

    pub fn is_dirty(&self) -> bool {
        self.version != self.saved_version
    }

    pub fn mark_saved(&mut self, stamp: Stamp) {
        self.saved_version = self.version;
        self.stamp = Some(stamp);
    }

    /// The file does not exist (a new one, or deleted by another program): the next save writes it
    /// although nothing was typed.
    pub fn mark_missing(&mut self) {
        self.saved_version = u64::MAX;
        self.stamp = None;
    }

    /// Creating the missing file failed: as before, nothing was typed that could get lost.
    pub fn unmark_missing(&mut self) {
        self.saved_version = self.version;
    }

    pub fn drain_log(&mut self) -> Vec<Vec<Change>> {
        std::mem::take(&mut self.log)
    }

    /// Whether the first indented line starts with a tab (`Some(false)`: with two blanks); `None`
    /// without one. Looked for near the top only: asked on every edit.
    pub fn indented_with_tabs(&self) -> Option<bool> {
        let start = |l: usize| self.rope.line(l).chars().take(2).collect::<String>();
        let indented = |s: &String| s.starts_with('\t') || s == "  ";
        (0..self.rope.len_lines().min(500)).map(start).find(indented).map(|s| s.starts_with('\t'))
    }

    /// Ends a text that is not empty with a line break (`insert_final_newline`). The carets stay
    /// and undo takes the break together with the last edit; true when it was added.
    pub fn ensure_final_newline(&mut self) -> bool {
        let len = self.rope.len_chars();
        if self.read_only.is_some() || len == 0 || self.rope.char(len - 1) == '\n' {
            return false;
        }
        let tx = Transaction::new(&self.rope, vec![Change { from: len, to: len, text: "\n".into() }]);
        let inverse = tx.invert();
        tx.apply(&mut self.rope);
        self.map_marks(&tx);
        self.log.push(tx.changes().to_vec());
        self.history.append(tx, inverse, self.sels.clone(), Instant::now());
        self.version += 1;
        true
    }

    pub fn contents(&self) -> String {
        self.line_ending.apply(&self.rope.to_string())
    }

    pub fn replace_all(&mut self, text: &str) -> Result<(), ReadOnly> {
        let tx = Transaction::new(&self.rope, vec![Change { from: 0, to: self.rope.len_chars(), text: text.into() }]);
        let caret = self.sels.primary().head.min(text.chars().count());
        self.apply(Edit::new(tx, Selections::caret(caret)))
    }

    /// Marked lines (0-based, sorted, each once).
    pub fn mark_lines(&self) -> Vec<usize> {
        let mut lines: Vec<usize> = self.marks.iter().map(|&p| self.rope.char_to_line(p)).collect();
        lines.dedup();
        lines
    }

    /// Replaces the marks; lines past the end are dropped.
    pub fn set_mark_lines(&mut self, lines: &[usize]) {
        let n = self.rope.len_lines();
        self.marks = lines.iter().filter(|&&l| l < n).map(|&l| self.rope.line_to_char(l)).collect();
        self.marks.sort_unstable();
        self.marks.dedup();
    }

    /// Sets or clears the mark on `line`; true when it is set now.
    pub fn toggle_mark_line(&mut self, line: usize) -> bool {
        if line >= self.rope.len_lines() {
            return false;
        }
        let at = self.rope.line_to_char(line);
        if let Some(i) = self.marks.iter().position(|&p| p == at) {
            self.marks.remove(i);
            false
        } else {
            self.marks.push(at);
            self.marks.sort_unstable();
            true
        }
    }

    /// Bookmarked lines (0-based, sorted) with their mnemonics.
    pub fn bookmarks(&self) -> Vec<(usize, Option<char>)> {
        self.bookmarks.iter().map(|&(p, m)| (self.rope.char_to_line(p), m)).collect()
    }

    /// Replaces the bookmarks; lines past the end are dropped.
    pub fn set_bookmarks(&mut self, marks: &[(usize, Option<char>)]) {
        self.bookmarks.clear();
        for &(line, m) in marks {
            self.set_bookmark(line, m);
        }
    }

    pub fn bookmark_at(&self, line: usize) -> Option<Option<char>> {
        let at = self.line_start(line)?;
        self.bookmarks.iter().find(|b| b.0 == at).map(|b| b.1)
    }

    /// Sets the bookmark on `line`, replacing one that is there.
    pub fn set_bookmark(&mut self, line: usize, mnemonic: Option<char>) {
        let Some(at) = self.line_start(line) else { return };
        self.bookmarks.retain(|b| b.0 != at);
        self.bookmarks.push((at, mnemonic));
        self.bookmarks.sort_unstable();
    }

    /// Removes the bookmark on `line`; returns its mnemonic when there was one.
    pub fn remove_bookmark(&mut self, line: usize) -> Option<Option<char>> {
        let at = self.line_start(line)?;
        let i = self.bookmarks.iter().position(|b| b.0 == at)?;
        Some(self.bookmarks.remove(i).1)
    }

    fn line_start(&self, line: usize) -> Option<usize> {
        (line < self.rope.len_lines()).then(|| self.rope.line_to_char(line))
    }

    fn map_marks(&mut self, tx: &Transaction) {
        for p in &mut self.marks {
            *p = map_mark(&self.rope, tx, *p);
        }
        self.marks.sort_unstable();
        self.marks.dedup();
        for b in &mut self.bookmarks {
            b.0 = map_mark(&self.rope, tx, b.0);
        }
        // Merged bookmarks: the one with a mnemonic stays (`None` sorts first, so keep the last).
        self.bookmarks.sort_unstable();
        let mut kept: Vec<(usize, Option<char>)> = Vec::with_capacity(self.bookmarks.len());
        for b in self.bookmarks.drain(..) {
            match kept.last_mut() {
                Some(last) if last.0 == b.0 => *last = b,
                _ => kept.push(b),
            }
        }
        self.bookmarks = kept;
    }
}

/// Moves a line mark through `tx` (already applied to `rope`) and back to its line start. A mark
/// inside a replaced range follows its line's text when the new text has it (moved lines, undo of
/// a whole replacement), else keeps its line number within the range.
fn map_mark(rope: &Rope, tx: &Transaction, old: usize) -> usize {
    let hit = tx.changes().iter().zip(tx.removed()).find(|(c, _)| c.to > c.from && old >= c.from && old < c.to);
    let moved = match hit {
        Some((c, removed)) => {
            let k = removed.chars().take(old - c.from).filter(|&ch| ch == '\n').count();
            let line = removed.split('\n').nth(k).unwrap_or("");
            let new: Vec<&str> = c.text.split('\n').collect();
            let j = if new.get(k) == Some(&line) {
                k
            } else {
                // An unchanged line follows the line diff: lines added above move it down
                // instead of to the first equal line of the text (`}`, blank lines).
                follow_diff(removed, &c.text, k)
                    .unwrap_or_else(|| new.iter().position(|l| *l == line).unwrap_or(k.min(new.len() - 1)))
            };
            let offset: usize = new[..j].iter().map(|l| l.chars().count() + 1).sum();
            tx.map_pos(c.from, Assoc::Before) + offset
        }
        None => tx.map_pos(old, Assoc::After),
    };
    let moved = moved.min(rope.len_chars());
    rope.line_to_char(rope.char_to_line(moved))
}

/// Line `k` of `old` in `new`; None when the diff changed it.
fn follow_diff(old: &str, new: &str, k: usize) -> Option<usize> {
    let mut shift = 0isize;
    for h in crate::diff::hunks(old, new) {
        if k < h.old.start {
            break;
        }
        if k < h.old.end {
            return None;
        }
        shift = h.new.end as isize - h.old.end as isize;
    }
    Some(k.saturating_add_signed(shift))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{doc, show};
    use crate::transaction::Change;
    use std::time::Duration;

    fn ins(d: &Document, pos: usize, s: &str, typed: Option<char>) -> Edit {
        let tx = Transaction::new(d.rope(), vec![Change { from: pos, to: pos, text: s.into() }]);
        let caret = Selections::caret(pos + s.chars().count());
        match typed {
            Some(c) => Edit::typing(tx, caret, Some(c)),
            None => Edit::new(tx, caret),
        }
    }

    #[test]
    fn a_joined_group_is_one_undo_step() {
        let mut d = doc("|x");
        d.begin_group();
        let e = Edit::new(
            Transaction::new(d.rope(), vec![Change { from: 0, to: 1, text: String::new() }]),
            Selections::caret(0),
        );
        d.apply(e).unwrap();
        d.set_sels(Selections::caret(0));
        for (i, c) in "ab cd".chars().enumerate() {
            let e = ins(&d, i, &c.to_string(), Some(c));
            d.apply(e).unwrap();
        }
        d.end_group();
        let e = ins(&d, 5, "!", None);
        d.apply(e).unwrap();
        assert_eq!(show(&d), "ab cd!|");
        assert!(d.undo());
        assert_eq!(show(&d), "ab cd|");
        assert!(d.undo());
        assert_eq!(show(&d), "|x");
        assert!(d.redo());
        assert_eq!(show(&d), "ab cd|");
    }

    #[test]
    fn undo_inside_a_group_does_not_merge_into_the_older_step() {
        let mut d = doc("|");
        let e = ins(&d, 0, "a", None);
        d.apply(e).unwrap();
        d.begin_group();
        let e = ins(&d, 1, "b", None);
        d.apply(e).unwrap();
        assert!(d.undo());
        let e = ins(&d, 1, "c", None);
        d.apply(e).unwrap();
        d.end_group();
        assert_eq!(show(&d), "ac|");
        assert!(d.undo());
        assert_eq!(show(&d), "a|");
    }

    #[test]
    fn typing_groups_into_one_undo_until_whitespace() {
        let mut d = doc("|");
        for (i, c) in "ab cd".chars().enumerate() {
            let e = ins(&d, i, &c.to_string(), Some(c));
            d.apply(e).unwrap();
        }
        assert_eq!(show(&d), "ab cd|");
        assert!(d.undo());
        assert_eq!(show(&d), "ab |");
        assert!(d.undo());
        assert_eq!(show(&d), "|");
        assert!(!d.undo());
        assert!(d.redo());
        assert_eq!(show(&d), "ab |");
    }

    #[test]
    fn other_edits_do_not_group() {
        let mut d = doc("|");
        let e = ins(&d, 0, "x", None);
        d.apply(e).unwrap();
        let e = ins(&d, 1, "y", None);
        d.apply(e).unwrap();
        d.undo();
        assert_eq!(show(&d), "x|");
    }

    #[test]
    fn caret_move_breaks_group() {
        let mut d = doc("|");
        let e = ins(&d, 0, "a", Some('a'));
        d.apply(e).unwrap();
        d.set_sels(Selections::caret(0));
        let e = ins(&d, 0, "b", Some('b'));
        d.apply(e).unwrap();
        d.undo();
        assert_eq!(d.rope().to_string(), "a");
    }

    #[test]
    fn history_merge_window() {
        let mut h = History::default();
        let r = Rope::from_str("");
        let tx = Transaction::new(&r, vec![Change { from: 0, to: 0, text: "a".into() }]);
        let t0 = Instant::now();
        let s = Selections::caret(0);
        h.record(tx.clone(), tx.invert(), s.clone(), s.clone(), EditKind::Typing, Some('a'), t0);
        h.record(
            tx.clone(),
            tx.invert(),
            s.clone(),
            s.clone(),
            EditKind::Typing,
            Some('a'),
            t0 + Duration::from_secs(2),
        );
        assert!(h.undo().is_some());
        assert!(h.undo().is_some());
    }

    #[test]
    fn dirty_and_log() {
        let mut d = doc("|");
        assert!(!d.is_dirty());
        let e = ins(&d, 0, "x", None);
        d.apply(e).unwrap();
        assert!(d.is_dirty());
        assert_eq!(d.drain_log().len(), 1);
        assert!(d.drain_log().is_empty());
        d.undo();
        assert_eq!(d.drain_log(), vec![vec![Change { from: 0, to: 1, text: String::new() }]]);
    }

    #[test]
    fn read_only_rejects_edits() {
        let mut d = doc("|");
        d.read_only = Some("Binärdatei".into());
        let e = ins(&d, 0, "x", None);
        assert_eq!(d.apply(e), Err(ReadOnly("Binärdatei".into())));
        assert_eq!(d.rope().to_string(), "");
    }

    #[test]
    fn contents_restores_crlf() {
        let mut d = Document::new("a.c".into(), "a\nb");
        d.line_ending = LineEnding::CrLf;
        assert_eq!(d.contents(), "a\r\nb");
    }

    #[test]
    fn replace_all_is_undoable() {
        let mut d = doc("ab|c");
        d.replace_all("xyz").unwrap();
        assert_eq!(show(&d), "xy|z");
        d.undo();
        assert_eq!(show(&d), "ab|c");
    }

    #[test]
    fn line_marks_move_with_the_text() {
        let mut d = doc("a\nb\nc\n|");
        d.set_mark_lines(&[1, 2]);
        assert_eq!(d.mark_lines(), vec![1, 2]);
        // A new line above pushes both down; typing at a marked line's start keeps it there.
        let e = ins(&d, 0, "x\n", None);
        d.apply(e).unwrap();
        assert_eq!(d.mark_lines(), vec![2, 3]);
        let at = d.rope().line_to_char(2);
        let e = ins(&d, at, "zz", None);
        d.apply(e).unwrap();
        assert_eq!(d.mark_lines(), vec![2, 3]);
        // Enter at the start of a marked line keeps the mark with its text.
        let e = ins(&d, at, "\n", None);
        d.apply(e).unwrap();
        assert_eq!(d.mark_lines(), vec![3, 4]);
        d.undo();
        assert_eq!(d.mark_lines(), vec![2, 3]);
    }

    #[test]
    fn deleting_marked_lines_merges_their_marks() {
        let mut d = doc("a\nb\nc\nd\n|");
        d.set_mark_lines(&[1, 2]);
        let (from, to) = (d.rope().line_to_char(1), d.rope().line_to_char(3));
        let tx = Transaction::new(d.rope(), vec![Change { from, to, text: String::new() }]);
        d.apply(Edit::new(tx, Selections::caret(from))).unwrap();
        assert_eq!(d.mark_lines(), vec![1], "both land on the next line, once");
    }

    #[test]
    fn replacing_everything_keeps_mark_lines() {
        let mut d = doc("a\nb\nc\n|");
        d.set_mark_lines(&[0, 2, 7]);
        assert_eq!(d.mark_lines(), vec![0, 2], "beyond the end: dropped");
        d.replace_all("x\ny\nz\nw\n").unwrap();
        assert_eq!(d.mark_lines(), vec![0, 2]);
        d.replace_all("one line").unwrap();
        assert_eq!(d.mark_lines(), vec![0], "clamped to the last line");
    }

    #[test]
    fn toggling_a_mark_line() {
        let mut d = doc("a\nb\n|");
        assert!(d.toggle_mark_line(1));
        assert!(!d.toggle_mark_line(1));
        assert!(d.mark_lines().is_empty());
        assert!(!d.toggle_mark_line(9), "no such line");
    }

    #[test]
    fn undoing_a_whole_replacement_brings_the_marks_back() {
        let mut d = doc("a\nb\nc\nd\n|");
        d.set_mark_lines(&[1, 3]);
        d.replace_all("a\nB\nc\nD\nE\n").unwrap();
        assert_eq!(d.mark_lines(), vec![1, 3]);
        d.undo();
        assert_eq!(d.mark_lines(), vec![1, 3]);
        d.redo();
        assert_eq!(d.mark_lines(), vec![1, 3]);
    }

    #[test]
    fn reloading_with_a_line_added_above_keeps_marks_on_repeated_lines() {
        // A reload is one whole-text replacement: the mark on the second `}` must not jump to
        // the first `}` of the file just because the line now has another number.
        let mut d = doc("a\n}\nb\n}\nc\n|");
        d.set_mark_lines(&[3]);
        d.set_bookmark(3, Some('1'));
        d.replace_all("x\na\n}\nb\n}\nc\n").unwrap();
        assert_eq!(d.mark_lines(), vec![4]);
        assert_eq!(d.bookmarks(), vec![(4, Some('1'))]);
    }

    #[test]
    fn marks_move_with_their_line_when_lines_are_moved() {
        let mut d = doc("a\nb\nc|\nd\n");
        d.set_mark_lines(&[2]);
        let e = crate::lines::move_lines(&d, true).unwrap();
        d.apply(e).unwrap();
        assert_eq!(d.rope().to_string(), "a\nc\nb\nd\n");
        assert_eq!(d.mark_lines(), vec![1], "the mark stays on c");
        let mut d = doc("a\nb|\nc\nd\n");
        d.set_mark_lines(&[1, 2]);
        let e = crate::lines::move_lines(&d, false).unwrap();
        d.apply(e).unwrap();
        assert_eq!(d.rope().to_string(), "a\nc\nb\nd\n");
        assert_eq!(d.mark_lines(), vec![1, 2], "both stay, swapped");
    }

    #[test]
    fn bookmarks_move_like_marks_and_keep_their_mnemonic() {
        let mut d = doc("a\nb\nc\nd\n|");
        d.set_bookmark(1, None);
        d.set_bookmark(2, Some('3'));
        d.set_mark_lines(&[2]);
        assert_eq!(d.bookmarks(), vec![(1, None), (2, Some('3'))]);
        let e = ins(&d, 0, "x\n", None);
        d.apply(e).unwrap();
        assert_eq!(d.bookmarks(), vec![(2, None), (3, Some('3'))]);
        assert_eq!(d.mark_lines(), vec![3], "breakpoints are a separate set");
        d.undo();
        assert_eq!(d.bookmarks(), vec![(1, None), (2, Some('3'))]);
        // Setting on a bookmarked line replaces it; removing returns what was there.
        d.set_bookmark(1, Some('A'));
        assert_eq!(d.bookmark_at(1), Some(Some('A')));
        assert_eq!(d.remove_bookmark(1), Some(Some('A')));
        assert_eq!(d.bookmark_at(1), None);
        assert_eq!(d.remove_bookmark(1), None);
        d.set_bookmark(9, None);
        assert_eq!(d.bookmarks(), vec![(2, Some('3'))], "no such line");
    }

    #[test]
    fn merged_bookmarks_keep_the_one_with_a_mnemonic() {
        let mut d = doc("a\nb\nc\nd\n|");
        d.set_bookmarks(&[(1, None), (2, Some('7'))]);
        let (from, to) = (d.rope().line_to_char(1), d.rope().line_to_char(3));
        let tx = Transaction::new(d.rope(), vec![Change { from, to, text: String::new() }]);
        d.apply(Edit::new(tx, Selections::caret(from))).unwrap();
        assert_eq!(d.bookmarks(), vec![(1, Some('7'))]);
    }
}
