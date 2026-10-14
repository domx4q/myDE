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
}
