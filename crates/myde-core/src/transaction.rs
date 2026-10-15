//! Atomic sets of non-overlapping text changes.

use ropey::Rope;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub from: usize,
    pub to: usize,
    pub text: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Assoc {
    Before,
    After,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Transaction {
    changes: Vec<Change>,
    removed: Vec<String>,
}

impl Transaction {
    pub fn new(rope: &Rope, mut changes: Vec<Change>) -> Self {
        changes.retain(|c| c.from != c.to || !c.text.is_empty());
        changes.sort_by_key(|c| (c.from, c.to));
        for w in changes.windows(2) {
            assert!(w[0].to <= w[1].from, "overlapping changes: {:?} / {:?}", w[0], w[1]);
        }
        let removed = changes.iter().map(|c| rope.slice(c.from..c.to).to_string()).collect();
        Self { changes, removed }
    }

    pub fn changes(&self) -> &[Change] {
        &self.changes
    }

    /// The text each change removes, in the order of `changes`.
    pub fn removed(&self) -> &[String] {
        &self.removed
    }

    pub fn is_empty(&self) -> bool {
        self.changes.is_empty()
    }

    pub fn apply(&self, rope: &mut Rope) {
        for c in self.changes.iter().rev() {
            if c.to > c.from {
                rope.remove(c.from..c.to);
            }
            if !c.text.is_empty() {
                rope.insert(c.from, &c.text);
            }
        }
    }

    /// Transaction that undoes `self`; valid for the document after `self` was applied.
    pub fn invert(&self) -> Transaction {
        let mut delta: isize = 0;
        let mut changes = Vec::with_capacity(self.changes.len());
        let mut removed = Vec::with_capacity(self.changes.len());
        for (c, r) in self.changes.iter().zip(&self.removed) {
            let from = (c.from as isize + delta) as usize;
            let len = c.text.chars().count();
            changes.push(Change { from, to: from + len, text: r.clone() });
            removed.push(c.text.clone());
            delta += len as isize - (c.to - c.from) as isize;
        }
        Transaction { changes, removed }
    }

    /// Maps a position in the old document to the new document.
    pub fn map_pos(&self, pos: usize, assoc: Assoc) -> usize {
        map_changes(&self.changes, pos, assoc)
    }
}

fn map_changes(changes: &[Change], pos: usize, assoc: Assoc) -> usize {
    let mut delta: isize = 0;
    for c in changes {
        let len = c.text.chars().count() as isize;
        let shift = |p: usize| (p as isize + delta) as usize;
        if pos < c.from {
            break;
        }
        if c.from == c.to && pos == c.from {
            return if assoc == Assoc::After { shift(c.from) + len as usize } else { shift(pos) };
        }
        if pos < c.to {
            return if assoc == Assoc::After { shift(c.from) + len as usize } else { shift(c.from) };
        }
        if pos == c.to {
            return shift(c.from) + len as usize;
        }
        delta += len - (c.to - c.from) as isize;
    }
    (pos as isize + delta) as usize
}

/// Maps a position through change sets applied one after another (see `Document::drain_log`).
pub fn map_through(log: &[Vec<Change>], pos: usize, assoc: Assoc) -> usize {
    log.iter().fold(pos, |p, changes| map_changes(changes, p, assoc))
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn ch(from: usize, to: usize, text: &str) -> Change {
        Change { from, to, text: text.into() }
    }

    #[test]
    fn apply_multiple_changes() {
        let mut r = Rope::from_str("hello world");
        let tx = Transaction::new(&r, vec![ch(6, 11, "rust"), ch(0, 0, ">> ")]);
        tx.apply(&mut r);
        assert_eq!(r.to_string(), ">> hello rust");
    }

    #[test]
    fn invert_restores() {
        let orig = Rope::from_str("abc\ndef");
        let mut r = orig.clone();
        let tx = Transaction::new(&r, vec![ch(1, 2, "XYZ"), ch(4, 7, "")]);
        tx.apply(&mut r);
        assert_eq!(r.to_string(), "aXYZc\n");
        tx.invert().apply(&mut r);
        assert_eq!(r, orig);
    }

    #[test]
    fn noop_changes_dropped() {
        let r = Rope::from_str("abc");
        assert!(Transaction::new(&r, vec![ch(1, 1, "")]).is_empty());
    }

    #[test]
    #[should_panic(expected = "overlapping")]
    fn overlap_panics() {
        let r = Rope::from_str("abcdef");
        Transaction::new(&r, vec![ch(0, 3, ""), ch(2, 4, "")]);
    }

    #[test]
    fn map_pos_cases() {
        let r = Rope::from_str("0123456789");
        let tx = Transaction::new(&r, vec![ch(2, 2, "ab"), ch(5, 7, "X")]);
        assert_eq!(tx.map_pos(1, Assoc::Before), 1);
        assert_eq!(tx.map_pos(2, Assoc::Before), 2);
        assert_eq!(tx.map_pos(2, Assoc::After), 4);
        assert_eq!(tx.map_pos(3, Assoc::Before), 5);
        assert_eq!(tx.map_pos(6, Assoc::Before), 7);
        assert_eq!(tx.map_pos(6, Assoc::After), 8);
        assert_eq!(tx.map_pos(7, Assoc::Before), 8);
        assert_eq!(tx.map_pos(9, Assoc::Before), 10);
    }

    proptest! {
        #[test]
        fn random_edits_invert(text in "[a-c\n]{0,30}", edits in prop::collection::vec((0usize..40, 0usize..5, "[x-z\n]{0,4}"), 0..6)) {
            let orig = Rope::from_str(&text);
            let len = orig.len_chars();
            let mut changes = Vec::new();
            let mut last_end = 0;
            let mut sorted = edits.clone();
            sorted.sort_by_key(|e| e.0);
            for (pos, del, ins) in sorted {
                let from = pos.min(len).max(last_end);
                let to = (from + del).min(len);
                changes.push(ch(from, to, &ins));
                last_end = to;
            }
            let tx = Transaction::new(&orig, changes);
            let mut r = orig.clone();
            tx.apply(&mut r);
            tx.invert().apply(&mut r);
            prop_assert_eq!(r.to_string(), text);
        }
    }

    #[test]
    fn map_through_log() {
        let log = vec![
            vec![ch(0, 0, "ab")],  // insert before
            vec![ch(5, 7, "")],    // delete after
            vec![ch(2, 4, "XYZ")], // replace around position 3
        ];
        assert_eq!(map_through(&log, 1, Assoc::Before), 2);
        assert_eq!(map_through(&log[..2], 3, Assoc::Before), 5);
        assert_eq!(map_through(&log, 0, Assoc::After), 5);
        assert_eq!(map_through(&[], 9, Assoc::After), 9);
    }
}
