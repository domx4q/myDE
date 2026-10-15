//! Line diff via LCS (with common prefix/suffix trimming).

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tag {
    Equal,
    Delete,
    Insert,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffLine {
    pub tag: Tag,
    pub text: String,
}

fn line(tag: Tag, text: &str) -> DiffLine {
    DiffLine { tag, text: text.to_string() }
}

// chisle: O(n*m) LCS, capped; Myers if huge files ever matter.
const MAX_CELLS: usize = 4_000_000;

pub fn diff_lines(old: &str, new: &str) -> Vec<DiffLine> {
    let a: Vec<&str> = old.lines().collect();
    let b: Vec<&str> = new.lines().collect();
    let mut pre = 0;
    while pre < a.len() && pre < b.len() && a[pre] == b[pre] {
        pre += 1;
    }
    let mut suf = 0;
    while suf < a.len() - pre && suf < b.len() - pre && a[a.len() - 1 - suf] == b[b.len() - 1 - suf] {
        suf += 1;
    }
    let (am, bm) = (&a[pre..a.len() - suf], &b[pre..b.len() - suf]);
    let mut out: Vec<DiffLine> = a[..pre].iter().map(|l| line(Tag::Equal, l)).collect();
    if am.len() * bm.len() > MAX_CELLS {
        out.extend(am.iter().map(|l| line(Tag::Delete, l)));
        out.extend(bm.iter().map(|l| line(Tag::Insert, l)));
    } else {
        let (n, m) = (am.len(), bm.len());
        let w = m + 1;
        let mut t = vec![0u32; (n + 1) * w];
        for i in (0..n).rev() {
            for j in (0..m).rev() {
                t[i * w + j] =
                    if am[i] == bm[j] { t[(i + 1) * w + j + 1] + 1 } else { t[(i + 1) * w + j].max(t[i * w + j + 1]) };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < n && j < m {
            if am[i] == bm[j] {
                out.push(line(Tag::Equal, am[i]));
                i += 1;
                j += 1;
            } else if t[(i + 1) * w + j] >= t[i * w + j + 1] {
                out.push(line(Tag::Delete, am[i]));
                i += 1;
            } else {
                out.push(line(Tag::Insert, bm[j]));
                j += 1;
            }
        }
        out.extend(am[i..].iter().map(|l| line(Tag::Delete, l)));
        out.extend(bm[j..].iter().map(|l| line(Tag::Insert, l)));
    }
    out.extend(a[a.len() - suf..].iter().map(|l| line(Tag::Equal, l)));
    out
}

/// What a block of changed lines did to the old text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Added,
    Modified,
    Deleted,
}

/// Lines `new` of the new text took the place of lines `old` of the old text (0-based, end exclusive).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hunk {
    pub old: std::ops::Range<usize>,
    pub new: std::ops::Range<usize>,
}

impl Hunk {
    pub fn kind(&self) -> Change {
        match (self.old.is_empty(), self.new.is_empty()) {
            (true, _) => Change::Added,
            (_, true) => Change::Deleted,
            _ => Change::Modified,
        }
    }
}

/// The changed blocks between two texts, in order.
pub fn hunks(old: &str, new: &str) -> Vec<Hunk> {
    let mut out: Vec<Hunk> = Vec::new();
    let (mut i, mut j) = (0, 0);
    let mut open = false;
    for d in diff_lines(old, new) {
        match d.tag {
            Tag::Equal => {
                open = false;
                i += 1;
                j += 1;
                continue;
            }
            _ if !open => out.push(Hunk { old: i..i, new: j..j }),
            _ => {}
        }
        open = true;
        let h = out.last_mut().expect("pushed above");
        if d.tag == Tag::Delete {
            i += 1;
            h.old.end = i;
        } else {
            j += 1;
            h.new.end = j;
        }
    }
    out
}

/// One line's sign in the gutter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    Added,
    Modified,
    /// Lines were removed below this line.
    DeletedBelow,
    /// Lines were removed above this line (at the start of the text).
    DeletedAbove,
}

/// Gutter signs of `hunks` as (line, mark), sorted by line.
pub fn gutter_marks(hunks: &[Hunk]) -> Vec<(usize, Mark)> {
    let mut out = Vec::new();
    for h in hunks {
        match h.kind() {
            Change::Deleted if h.new.start == 0 => out.push((0, Mark::DeletedAbove)),
            Change::Deleted => out.push((h.new.start - 1, Mark::DeletedBelow)),
            k => {
                let m = if k == Change::Added { Mark::Added } else { Mark::Modified };
                out.extend(h.new.clone().map(|l| (l, m)));
            }
        }
    }
    out
}

/// The edit that puts the old lines of `h` back into `new`: (from, to) in chars of `new`, text.
pub fn rollback(old: &str, new: &str, h: &Hunk) -> (usize, usize, String) {
    let a: Vec<&str> = old.split_inclusive('\n').collect();
    let b: Vec<&str> = new.split_inclusive('\n').collect();
    let chars = |l: &[&str]| l.iter().map(|s| s.chars().count()).sum::<usize>();
    let start = chars(&b[..h.new.start]);
    let (mut from, mut text) = (start, a[h.old.clone()].concat());
    // At the end of both texts the last common line may end with a line break in one only.
    if h.new.end == b.len() && h.old.end == a.len() && h.new.start > 0 && h.old.start > 0 {
        match (b[h.new.start - 1].ends_with('\n'), a[h.old.start - 1].ends_with('\n')) {
            (true, false) => from -= 1,
            (false, true) => text.insert(0, '\n'),
            _ => {}
        }
    }
    (from, start + chars(&b[h.new.clone()]), text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tags(a: &str, b: &str) -> Vec<(Tag, String)> {
        diff_lines(a, b).into_iter().map(|d| (d.tag, d.text)).collect()
    }

    #[test]
    fn simple_change() {
        assert_eq!(
            tags("a\nb\nc", "a\nB\nc\nd"),
            vec![
                (Tag::Equal, "a".into()),
                (Tag::Delete, "b".into()),
                (Tag::Insert, "B".into()),
                (Tag::Equal, "c".into()),
                (Tag::Insert, "d".into()),
            ]
        );
    }

    #[test]
    fn identical_and_empty() {
        assert!(diff_lines("x\ny", "x\ny").iter().all(|d| d.tag == Tag::Equal));
        assert_eq!(tags("", "a"), vec![(Tag::Insert, "a".into())]);
    }
    fn h(old: std::ops::Range<usize>, new: std::ops::Range<usize>) -> Hunk {
        Hunk { old, new }
    }

    #[test]
    fn hunks_name_added_changed_and_removed_lines() {
        let old = "a\nb\nc\nd\ne";
        let new = "a\nB\nc\nx\ny\nd";
        assert_eq!(hunks(old, new), vec![h(1..2, 1..2), h(3..3, 3..5), h(4..5, 6..6)]);
        assert_eq!(
            hunks(old, new).iter().map(Hunk::kind).collect::<Vec<_>>(),
            [Change::Modified, Change::Added, Change::Deleted]
        );
        assert!(hunks(old, old).is_empty());
        assert_eq!(hunks("", "a\nb"), vec![h(0..0, 0..2)]);
    }

    #[test]
    fn gutter_marks_put_a_removal_below_the_line_before_it() {
        let marks = gutter_marks(&hunks("a\nb\nc\nd\ne", "a\nB\nc\nx\ny\nd"));
        assert_eq!(marks, vec![(1, Mark::Modified), (3, Mark::Added), (4, Mark::Added), (5, Mark::DeletedBelow)]);
        assert_eq!(gutter_marks(&hunks("a\nb", "b")), vec![(0, Mark::DeletedAbove)]);
    }

    /// Applies `rollback(old, new, h)` to `new`.
    fn rolled(old: &str, new: &str, k: usize) -> String {
        let h = &hunks(old, new)[k];
        let (from, to, text) = rollback(old, new, h);
        let mut chars: Vec<char> = new.chars().collect();
        chars.splice(from..to, text.chars());
        chars.into_iter().collect()
    }

    #[test]
    fn rollback_restores_one_block_and_keeps_the_others() {
        let old = "a\nb\nc\nd\ne\n";
        let new = "a\nB\nc\nx\ny\nd\n";
        assert_eq!(rolled(old, new, 0), "a\nb\nc\nx\ny\nd\n");
        assert_eq!(rolled(old, new, 1), "a\nB\nc\nd\n");
        assert_eq!(rolled(old, new, 2), "a\nB\nc\nx\ny\nd\ne\n");
    }

    #[test]
    fn rollback_at_the_end_keeps_the_old_last_line_break() {
        assert_eq!(rolled("a\nb", "a\nb\nc", 0), "a\nb");
        assert_eq!(rolled("a\nb\nc", "a\nb\n", 0), "a\nb\nc");
        assert_eq!(rolled("a\nb\n", "a\nX", 0), "a\nb\n");
        assert_eq!(rolled("x\n", "", 0), "x\n");
        assert_eq!(rolled("", "x\ny", 0), "");
    }
}
