//! Line diff via LCS (with common prefix/suffix trimming), Myers for big middles.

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

/// The two texts cut into a common head, the differing middle lines and a common tail.
struct Split<'a> {
    /// Byte length of the head in old (whole lines, equal line by line to new's) and its lines.
    head: (usize, usize),
    /// Byte offset of the tail in old (the same bytes end new).
    tail: usize,
    a: Vec<&'a str>,
    b: Vec<&'a str>,
    tags: Vec<Tag>,
}

/// A line without its line break, as `str::lines` yields it.
fn content(l: &str) -> &str {
    l.strip_suffix('\n').map_or(l, |l| l.strip_suffix('\r').unwrap_or(l))
}

const BLOCK: usize = 4096;

/// Length of the common start of `a` and `b`.
fn common_prefix(a: &[u8], b: &[u8]) -> usize {
    let n = a.len().min(b.len());
    let mut i = 0;
    // Whole blocks via memcmp; single bytes only in the block that differs.
    while i + BLOCK <= n && a[i..i + BLOCK] == b[i..i + BLOCK] {
        i += BLOCK;
    }
    while i < n && a[i] == b[i] {
        i += 1;
    }
    i
}

fn common_suffix(a: &[u8], b: &[u8]) -> usize {
    let n = a.len().min(b.len());
    let mut i = 0;
    while i + BLOCK <= n && a[a.len() - i - BLOCK..a.len() - i] == b[b.len() - i - BLOCK..b.len() - i] {
        i += BLOCK;
    }
    while i < n && a[a.len() - 1 - i] == b[b.len() - 1 - i] {
        i += 1;
    }
    i
}

/// Calls `f` with the position of each '\n' in `s`, eight bytes at a time: byte loops and
/// `str::lines` cost milliseconds per megabyte at opt-level "z".
fn each_newline(s: &[u8], mut f: impl FnMut(usize)) {
    const LOW: u64 = u64::from_le_bytes([0x7f; 8]);
    let words = s.chunks_exact(8);
    let rest = s.len() - words.remainder().len();
    for (i, w) in words.enumerate() {
        let x = u64::from_le_bytes(w.try_into().unwrap()) ^ u64::from_le_bytes([b'\n'; 8]);
        // High bit set in each byte that is zero, i.e. was '\n'.
        let mut hits = !(((x & LOW) + LOW) | x) & !LOW;
        while hits != 0 {
            f(i * 8 + hits.trailing_zeros() as usize / 8);
            hits &= hits - 1;
        }
    }
    (rest..s.len()).filter(|&i| s[i] == b'\n').for_each(f);
}

fn newlines(s: &[u8]) -> usize {
    let mut n = 0;
    each_newline(s, |_| n += 1);
    n
}

/// `s.lines()` collected.
fn lines(s: &str) -> Vec<&str> {
    let (mut out, mut from) = (Vec::new(), 0);
    each_newline(s.as_bytes(), |i| {
        let end = if i > from && s.as_bytes()[i - 1] == b'\r' { i - 1 } else { i };
        out.push(&s[from..end]);
        from = i + 1;
    });
    if from < s.len() {
        out.push(&s[from..]);
    }
    out
}

/// Typing changes a few lines of a big file: the equal head and tail are found by comparing
/// bytes, so only the middle is cut into lines. The result is the plain line diff's.
fn split<'a>(old: &'a str, new: &'a str) -> Split<'a> {
    let (ob, nb) = (old.as_bytes(), new.as_bytes());
    // Byte positions, not char ones: a common prefix may end inside a character.
    let p = common_prefix(ob, nb);
    let start = ob[..p].iter().rposition(|&c| c == b'\n').map_or(0, |i| i + 1);
    let (mut ha, mut hb) = (start, start);
    let mut count = newlines(&ob[..start]);
    // Lines that differ only in their line break ("\r\n", none at the end) are equal too.
    for (x, y) in old[start..].split_inclusive('\n').zip(new[start..].split_inclusive('\n')) {
        if content(x) != content(y) {
            break;
        }
        (ha, hb, count) = (ha + x.len(), hb + y.len(), count + 1);
    }
    let q = common_suffix(&ob[ha..], &nb[hb..]);
    let (mut ta, mut tb) = (old.len() - q, new.len() - q);
    let line_start = |s: &[u8], h: usize, t: usize| t == h || s[t - 1] == b'\n';
    if q > 0 && !(line_start(ob, ha, ta) && line_start(nb, hb, tb)) {
        let k = ob[ta..].iter().position(|&c| c == b'\n').map_or(q, |k| k + 1);
        (ta, tb) = (ta + k, tb + k);
    }
    let (a, b) = (lines(&old[ha..ta]), lines(&new[hb..tb]));
    let tags = script(&a, &b);
    Split { head: (ha, count), tail: ta, a, b, tags }
}

// chisle: O(n*m) LCS, capped; beyond it Myers, fast while few lines differ.
const MAX_CELLS: usize = 4_000_000;
/// Most edits the Myers fallback looks for; its memory grows with the square.
const MAX_EDITS: usize = 1000;

/// Line diff of the middle lines.
fn script(a: &[&str], b: &[&str]) -> Vec<Tag> {
    let mut pre = 0;
    while pre < a.len() && pre < b.len() && a[pre] == b[pre] {
        pre += 1;
    }
    let mut suf = 0;
    while suf < a.len() - pre && suf < b.len() - pre && a[a.len() - 1 - suf] == b[b.len() - 1 - suf] {
        suf += 1;
    }
    let (am, bm) = (&a[pre..a.len() - suf], &b[pre..b.len() - suf]);
    let mut out = vec![Tag::Equal; pre];
    if am.len() * bm.len() > MAX_CELLS {
        match myers(am, bm) {
            Some(t) => out.extend(t),
            None => {
                out.extend(am.iter().map(|_| Tag::Delete));
                out.extend(bm.iter().map(|_| Tag::Insert));
            }
        }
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
                out.push(Tag::Equal);
                i += 1;
                j += 1;
            } else if t[(i + 1) * w + j] >= t[i * w + j + 1] {
                out.push(Tag::Delete);
                i += 1;
            } else {
                out.push(Tag::Insert);
                j += 1;
            }
        }
        out.extend((i..n).map(|_| Tag::Delete));
        out.extend((j..m).map(|_| Tag::Insert));
    }
    out.extend((0..suf).map(|_| Tag::Equal));
    out
}

/// trace[d][k + d]: furthest x on diagonal k = x - y after d edits (-1: none).
type Trace = Vec<Vec<isize>>;

/// One edit more onto diagonal `k` after `d - 1` edits (`v`): x and the diagonal it comes
/// from. Moves never leave the n×m grid.
fn step(v: &[isize], d: isize, k: isize, n: isize, m: isize) -> Option<(isize, isize)> {
    let at = |k: isize| if k.abs() > d - 1 { -1 } else { v[(k + d - 1) as usize] };
    let down = Some(at(k + 1)).filter(|&x| x >= 0 && x - k <= m);
    let right = Some(at(k - 1)).filter(|&x| x >= 0 && x < n).map(|x| x + 1);
    match (down, right) {
        (Some(x), Some(r)) if x >= r => Some((x, k + 1)),
        (_, Some(r)) => Some((r, k - 1)),
        (down, None) => down.map(|x| (x, k + 1)),
    }
}

/// Myers' diff: a shortest edit script, `None` past `MAX_EDITS` edits.
fn myers(a: &[&str], b: &[&str]) -> Option<Vec<Tag>> {
    let (n, m) = (a.len() as isize, b.len() as isize);
    let mut trace: Trace = Vec::new();
    for d in 0..=MAX_EDITS as isize {
        let mut v = vec![-1; 2 * d as usize + 1];
        for k in (-d..=d).step_by(2) {
            let x = match d {
                0 => 0,
                _ => match step(&trace[d as usize - 1], d, k, n, m) {
                    Some((x, _)) => x,
                    None => continue,
                },
            };
            let (mut x, mut y) = (x, x - k);
            while x < n && y < m && a[x as usize] == b[y as usize] {
                (x, y) = (x + 1, y + 1);
            }
            v[(k + d) as usize] = x;
            if x == n && y == m {
                trace.push(v);
                return Some(backtrack(&trace, n, m));
            }
        }
        trace.push(v);
    }
    None
}

fn backtrack(trace: &Trace, n: isize, m: isize) -> Vec<Tag> {
    let (mut x, mut y) = (n, m);
    let mut out = Vec::new();
    for d in (1..trace.len() as isize).rev() {
        let k = x - y;
        let (px, from) = step(&trace[d as usize - 1], d, k, n, m).expect("reached going forward");
        while x > px {
            out.push(Tag::Equal);
            (x, y) = (x - 1, y - 1);
        }
        if from == k + 1 {
            out.push(Tag::Insert);
            y -= 1;
        } else {
            out.push(Tag::Delete);
            x -= 1;
        }
    }
    out.extend((0..x).map(|_| Tag::Equal));
    out.reverse();
    // Removed lines before added ones, as the LCS path shows them.
    for run in out.split_mut(|t| *t == Tag::Equal) {
        let deleted = run.iter().filter(|t| **t == Tag::Delete).count();
        let (d, i) = run.split_at_mut(deleted);
        d.fill(Tag::Delete);
        i.fill(Tag::Insert);
    }
    out
}

pub fn diff_lines(old: &str, new: &str) -> Vec<DiffLine> {
    let s = split(old, new);
    let mut out: Vec<DiffLine> = old[..s.head.0].lines().map(|l| line(Tag::Equal, l)).collect();
    let (mut i, mut j) = (0, 0);
    for &t in &s.tags {
        if t == Tag::Insert {
            out.push(line(t, s.b[j]));
            j += 1;
        } else {
            out.push(line(t, s.a[i]));
            i += 1;
            j += usize::from(t == Tag::Equal);
        }
    }
    out.extend(old[s.tail..].lines().map(|l| line(Tag::Equal, l)));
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
    let s = split(old, new);
    let mut out: Vec<Hunk> = Vec::new();
    let (mut i, mut j) = (s.head.1, s.head.1);
    let mut open = false;
    for tag in s.tags {
        match tag {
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
        if tag == Tag::Delete {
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
    fn newlines_counts_each_line_break() {
        let bytes: Vec<u8> = (0..=255u8).chain([b'\n'; 9]).chain(0..=255u8).chain(*b"\n\nx\n").collect();
        for from in 0..9 {
            let s = &bytes[from..];
            assert_eq!(newlines(s), s.iter().filter(|&&c| c == b'\n').count());
        }
        for s in ["", "\n", "a", "a\r", "\r\n", "abc\r\ndefghijkl\n\nmnopqrstuvw\r\n\r", "ä\nöööö\r\nü"] {
            assert_eq!(lines(s), s.lines().collect::<Vec<_>>(), "{s:?}");
        }
    }

    #[test]
    fn changes_far_apart_in_a_big_file_stay_small() {
        let old: String =
            (0..200_000).map(|i| if i % 3 == 0 { "}\n".to_string() } else { format!("x{i}\n") }).collect();
        let new = old.replacen("x5\n", "X5\n", 1).replacen("x199990\n", "y\nx199990\n", 1);
        assert_eq!(hunks(&old, &new), vec![h(5..6, 5..6), h(199_990..199_990, 199_990..199_991)]);
        let d = diff_lines(&old, &new);
        assert_eq!(d.iter().filter(|l| l.tag != Tag::Equal).count(), 3);
        assert_eq!(d.len(), 200_002);
    }

    /// The diff before trimming by bytes: equal first and last lines, LCS between.
    fn reference(old: &str, new: &str) -> Vec<(Tag, String)> {
        let (a, b): (Vec<&str>, Vec<&str>) = (old.lines().collect(), new.lines().collect());
        let mut pre = 0;
        while pre < a.len() && pre < b.len() && a[pre] == b[pre] {
            pre += 1;
        }
        let mut suf = 0;
        while suf < a.len() - pre && suf < b.len() - pre && a[a.len() - 1 - suf] == b[b.len() - 1 - suf] {
            suf += 1;
        }
        let equal = |l: &[&str]| l.iter().map(|l| (Tag::Equal, l.to_string())).collect::<Vec<_>>();
        let mut out = equal(&a[..pre]);
        out.extend(lcs(&a[pre..a.len() - suf], &b[pre..b.len() - suf]));
        out.extend(equal(&a[a.len() - suf..]));
        out
    }

    fn lcs(a: &[&str], b: &[&str]) -> Vec<(Tag, String)> {
        let (n, m) = (a.len(), b.len());
        let w = m + 1;
        let mut t = vec![0u32; (n + 1) * w];
        for i in (0..n).rev() {
            for j in (0..m).rev() {
                t[i * w + j] =
                    if a[i] == b[j] { t[(i + 1) * w + j + 1] + 1 } else { t[(i + 1) * w + j].max(t[i * w + j + 1]) };
            }
        }
        let (mut i, mut j, mut out) = (0, 0, Vec::new());
        while i < n || j < m {
            if i < n && j < m && a[i] == b[j] {
                out.push((Tag::Equal, a[i].to_string()));
                (i, j) = (i + 1, j + 1);
            } else if j == m || (i < n && t[(i + 1) * w + j] >= t[i * w + j + 1]) {
                out.push((Tag::Delete, a[i].to_string()));
                i += 1;
            } else {
                out.push((Tag::Insert, b[j].to_string()));
                j += 1;
            }
        }
        out
    }

    fn text(lines: &[&str], end: bool) -> String {
        lines.join("\n") + if end { "\n" } else { "" }
    }

    fn equal_count(d: &[Tag]) -> usize {
        d.iter().filter(|t| **t == Tag::Equal).count()
    }

    proptest::proptest! {
        #[test]
        fn same_lines_as_before_trimming_by_bytes(
            a in proptest::collection::vec(proptest::sample::select(vec!["a", "b", "ä", "ö", "a\r", ""]), 0..12),
            b in proptest::collection::vec(proptest::sample::select(vec!["a", "b", "ä", "ö", "a\r", ""]), 0..12),
            ea: bool, eb: bool,
        ) {
            let (old, new) = (text(&a, ea), text(&b, eb));
            let reference = reference(&old, &new);
            proptest::prop_assert_eq!(tags(&old, &new), reference.clone());
            // Hunks of the reference: runs of changed lines.
            let (mut want, mut i, mut j, mut open) = (Vec::<Hunk>::new(), 0, 0, false);
            for (t, _) in &reference {
                if *t == Tag::Equal {
                    (i, j, open) = (i + 1, j + 1, false);
                    continue;
                }
                if !open {
                    want.push(h(i..i, j..j));
                    open = true;
                }
                let last = want.last_mut().expect("pushed");
                if *t == Tag::Delete { i += 1; last.old.end = i } else { j += 1; last.new.end = j }
            }
            proptest::prop_assert_eq!(hunks(&old, &new), want);
            // The Myers fallback finds a diff just as short.
            let (a, b): (Vec<&str>, Vec<&str>) = (old.lines().collect(), new.lines().collect());
            let m = myers(&a, &b).expect("small");
            proptest::prop_assert_eq!(equal_count(&m), reference.iter().filter(|d| d.0 == Tag::Equal).count());
            let (mut i, mut j) = (0, 0);
            for t in m {
                match t {
                    Tag::Equal => { proptest::prop_assert_eq!(a[i], b[j]); i += 1; j += 1; }
                    Tag::Delete => i += 1,
                    Tag::Insert => j += 1,
                }
            }
            proptest::prop_assert_eq!((i, j), (a.len(), b.len()));
        }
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

#[cfg(test)]
mod qa_tests {
    use super::*;

    fn join(lines: &[&str], end: bool) -> String {
        let mut t = lines.join("\n");
        if end && !lines.is_empty() {
            t.push('\n');
        }
        t
    }

    /// `new` with the char range `from..to` replaced.
    fn splice(new: &str, (from, to, text): (usize, usize, String)) -> String {
        let chars: Vec<char> = new.chars().collect();
        chars[..from].iter().chain(text.chars().collect::<Vec<_>>().iter()).chain(chars[to..].iter()).collect()
    }

    proptest::proptest! {
        #![proptest_config(proptest::prelude::ProptestConfig { cases: 2000, ..Default::default() })]
        /// Ctrl+Alt+Z on every block, last first: the `HEAD` text comes back exactly.
        #[test]
        fn rolling_back_every_block_restores_the_old_text(
            a in proptest::collection::vec(proptest::sample::select(vec!["a", "b", "ä", "😀", "", "  x"]), 0..10),
            b in proptest::collection::vec(proptest::sample::select(vec!["a", "b", "ä", "😀", "", "  x"]), 0..10),
            end: bool,
        ) {
            // Both with or without a last line break, and no empty last line without one: a
            // difference only in the last line break is no change block.
            proptest::prop_assume!(end || (a.last() != Some(&"") && b.last() != Some(&"")));
            let (old, new) = (join(&a, end), join(&b, end));
            let mut text = new.clone();
            for h in hunks(&old, &new).iter().rev() {
                text = splice(&text, rollback(&old, &new, h));
            }
            proptest::prop_assert_eq!(text, old);
        }
    }
}

#[cfg(test)]
mod qa7_tests {
    use super::*;

    /// Every sequence of up to `n` lines over the words "x" and "y".
    fn all(n: usize) -> Vec<Vec<&'static str>> {
        let mut out = vec![vec![]];
        for len in 1..=n {
            for bits in 0..1u32 << len {
                out.push((0..len).map(|i| if (bits >> i) & 1 == 1 { "x" } else { "y" }).collect());
            }
        }
        out
    }

    fn lcs_len(a: &[&str], b: &[&str]) -> usize {
        let mut t = vec![vec![0; b.len() + 1]; a.len() + 1];
        for i in (0..a.len()).rev() {
            for j in (0..b.len()).rev() {
                t[i][j] = if a[i] == b[j] { t[i + 1][j + 1] + 1 } else { t[i + 1][j].max(t[i][j + 1]) };
            }
        }
        t[0][0]
    }

    #[test]
    fn myers_finds_a_shortest_valid_script_for_every_small_input() {
        let seqs = all(6);
        for a in &seqs {
            for b in &seqs {
                let tags = myers(a, b).expect("few edits");
                let (mut i, mut j) = (0, 0);
                for t in &tags {
                    match t {
                        Tag::Equal => {
                            assert_eq!(a[i], b[j], "{a:?} → {b:?}: {tags:?}");
                            (i, j) = (i + 1, j + 1);
                        }
                        Tag::Delete => i += 1,
                        Tag::Insert => j += 1,
                    }
                }
                assert_eq!((i, j), (a.len(), b.len()), "{a:?} → {b:?}: {tags:?}");
                let equal = tags.iter().filter(|t| **t == Tag::Equal).count();
                assert_eq!(equal, lcs_len(a, b), "{a:?} → {b:?}: {tags:?}");
            }
        }
    }
}
