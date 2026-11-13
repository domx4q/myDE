//! Carets and selections. Positions are char indices.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Selection {
    pub anchor: usize,
    pub head: usize,
    /// Visual column kept across vertical moves.
    pub goal: Option<usize>,
}

impl Selection {
    pub fn caret(pos: usize) -> Self {
        Self { anchor: pos, head: pos, goal: None }
    }
    pub fn new(anchor: usize, head: usize) -> Self {
        Self { anchor, head, goal: None }
    }
    pub fn from(&self) -> usize {
        self.anchor.min(self.head)
    }
    pub fn to(&self) -> usize {
        self.anchor.max(self.head)
    }
    pub fn is_empty(&self) -> bool {
        self.anchor == self.head
    }
    pub fn is_backward(&self) -> bool {
        self.head < self.anchor
    }
}

/// Non-empty, sorted, non-overlapping list of selections with one primary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Selections {
    ranges: Vec<Selection>,
    primary: usize,
}

impl Selections {
    pub fn single(sel: Selection) -> Self {
        Self { ranges: vec![sel], primary: 0 }
    }
    pub fn caret(pos: usize) -> Self {
        Self::single(Selection::caret(pos))
    }
    pub fn new(ranges: Vec<Selection>, primary: usize) -> Self {
        assert!(!ranges.is_empty(), "selections must not be empty");
        let primary = primary.min(ranges.len() - 1);
        let mut s = Self { ranges, primary };
        s.normalize();
        s
    }
    pub fn ranges(&self) -> &[Selection] {
        &self.ranges
    }
    pub fn primary(&self) -> Selection {
        self.ranges[self.primary]
    }
    pub fn primary_index(&self) -> usize {
        self.primary
    }
    pub fn len(&self) -> usize {
        self.ranges.len()
    }
    pub fn is_empty(&self) -> bool {
        false
    }
    pub fn map(&self, mut f: impl FnMut(Selection) -> Selection) -> Self {
        Self::new(self.ranges.iter().map(|s| f(*s)).collect(), self.primary)
    }
    pub fn with_added(&self, sel: Selection) -> Self {
        let mut r = self.ranges.clone();
        r.push(sel);
        let p = r.len() - 1;
        Self::new(r, p)
    }
    pub fn without(&self, idx: usize) -> Option<Self> {
        if self.ranges.len() < 2 || idx >= self.ranges.len() {
            return None;
        }
        let mut r = self.ranges.clone();
        r.remove(idx);
        let p = if self.primary > idx { self.primary - 1 } else { self.primary.min(r.len() - 1) };
        Some(Self::new(r, p))
    }
    pub fn clamp(&self, len: usize) -> Self {
        self.map(|s| Selection { anchor: s.anchor.min(len), head: s.head.min(len), goal: s.goal })
    }

    fn normalize(&mut self) {
        let mut idx: Vec<usize> = (0..self.ranges.len()).collect();
        idx.sort_by_key(|&i| (self.ranges[i].from(), self.ranges[i].to()));
        let mut out: Vec<Selection> = Vec::with_capacity(self.ranges.len());
        let mut primary = 0;
        for i in idx {
            let s = self.ranges[i];
            if let Some(last) = out.last_mut() {
                let overlap = s.from() < last.to()
                    || (s.from() == last.from() && s.to() == last.to())
                    || (s.from() <= last.to() && (s.is_empty() || last.is_empty()));
                if overlap {
                    let (from, to) = (last.from(), last.to().max(s.to()));
                    // A caret has no direction: it must not turn a backward selection around.
                    let backward = (last.is_backward() || last.is_empty())
                        && (s.is_backward() || s.is_empty())
                        && !(last.is_empty() && s.is_empty());
                    let goal = last.goal;
                    *last = if backward { Selection::new(to, from) } else { Selection::new(from, to) };
                    last.goal = goal;
                    if i == self.primary {
                        primary = out.len() - 1;
                    }
                    continue;
                }
            }
            out.push(s);
            if i == self.primary {
                primary = out.len() - 1;
            }
        }
        self.ranges = out;
        self.primary = primary;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{parse, render};
    use ropey::Rope;

    fn roundtrip(s: &str) -> String {
        let (t, sels) = parse(s);
        render(&Rope::from_str(&t), &sels)
    }

    #[test]
    fn markers_roundtrip() {
        assert_eq!(roundtrip("a|b"), "a|b");
        assert_eq!(roundtrip("a«bc»d"), "a«bc»d");
        assert_eq!(roundtrip("a»bc«d"), "a»bc«d");
        assert_eq!(roundtrip("|a\n|b"), "|a\n|b");
        assert_eq!(roundtrip("«aa»«aa»"), "«aa»«aa»");
    }

    #[test]
    fn parse_backward_selection() {
        let (_, s) = parse("a»bc«d");
        assert_eq!(s.primary(), Selection::new(3, 1));
        assert!(s.primary().is_backward());
    }

    #[test]
    fn normalize_merges_overlaps_and_duplicate_carets() {
        let s = Selections::new(
            vec![Selection::new(0, 3), Selection::new(2, 5), Selection::caret(7), Selection::caret(7)],
            3,
        );
        assert_eq!(s.ranges(), &[Selection::new(0, 5), Selection::caret(7)]);
        assert_eq!(s.primary_index(), 1);
    }

    #[test]
    fn caret_touching_selection_merges() {
        let s = Selections::new(vec![Selection::new(0, 3), Selection::caret(3)], 1);
        assert_eq!(s.ranges(), &[Selection::new(0, 3)]);
        assert_eq!(s.primary_index(), 0);
    }

    #[test]
    fn adjacent_selections_stay_separate() {
        let s = Selections::new(vec![Selection::new(0, 2), Selection::new(2, 4)], 0);
        assert_eq!(s.len(), 2);
    }

    #[test]
    fn sorted_and_primary_tracked() {
        let s = Selections::new(vec![Selection::caret(5), Selection::caret(1)], 0);
        assert_eq!(s.ranges(), &[Selection::caret(1), Selection::caret(5)]);
        assert_eq!(s.primary(), Selection::caret(5));
    }

    #[test]
    fn with_added_and_without() {
        let s = Selections::caret(1).with_added(Selection::caret(4));
        assert_eq!(s.primary(), Selection::caret(4));
        let w = s.without(1).unwrap();
        assert_eq!(w.ranges(), &[Selection::caret(1)]);
        assert!(Selections::caret(1).without(0).is_none());
    }

    #[test]
    fn clamp_keeps_goal() {
        let mut sel = Selection::new(2, 9);
        sel.goal = Some(7);
        let s = Selections::single(sel).clamp(4);
        assert_eq!((s.primary().anchor, s.primary().head, s.primary().goal), (2, 4, Some(7)));
    }
}
