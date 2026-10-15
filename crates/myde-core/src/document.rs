//! A text buffer with selections, undo history and a change log for the journal.

use crate::fileio::{LineEnding, Loaded, Stamp};
use crate::history::{EditKind, History};
use crate::lexer::Lang;
use crate::selection::Selections;
use crate::transaction::{Change, Transaction};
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
    pub path: PathBuf,
    pub lang: Lang,
    pub line_ending: LineEnding,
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
            lang: Lang::detect(&path, text.lines().next().unwrap_or("")),
            path,
            line_ending: LineEnding::Lf,
            read_only: None,
            stamp: None,
        }
    }

    pub fn from_loaded(path: PathBuf, l: Loaded) -> Self {
        let mut d = Self::new(path, &l.text);
        d.line_ending = l.line_ending;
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
        self.sels = e.sels.clamp(self.rope.len_chars());
        self.log.push(e.tx.changes().to_vec());
        self.history.record(e.tx, inverse, before, self.sels.clone(), e.kind, e.typed, Instant::now());
        self.version += 1;
        Ok(())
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

    pub fn drain_log(&mut self) -> Vec<Vec<Change>> {
        std::mem::take(&mut self.log)
    }

    pub fn contents(&self) -> String {
        self.line_ending.apply(&self.rope.to_string())
    }

    pub fn replace_all(&mut self, text: &str) -> Result<(), ReadOnly> {
        let tx = Transaction::new(&self.rope, vec![Change { from: 0, to: self.rope.len_chars(), text: text.into() }]);
        let caret = self.sels.primary().head.min(text.chars().count());
        self.apply(Edit::new(tx, Selections::caret(caret)))
    }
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
}
