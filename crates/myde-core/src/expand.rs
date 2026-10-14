//! Extend Selection (Ctrl+W): word → line → bracket content → brackets → … → document.

use crate::brackets::enclosing;
use crate::document::Document;
use crate::selection::Selection;
use crate::text::{first_non_ws, last_line, line_end, line_start, word_at};

/// `extra`: syntax ranges from the language server, used as additional candidates.
pub fn expand(doc: &Document, brackets: &[(usize, char)], extra: &[(usize, usize)], sel: Selection) -> Selection {
    let rope = doc.rope();
    let (from, to) = (sel.from(), sel.to());
    let mut cands = Vec::new();
    let (ws, we) = word_at(rope, from);
    if ws < we {
        cands.push((ws, we));
    }
    let l0 = rope.char_to_line(from);
    let mut l1 = rope.char_to_line(to);
    if l1 > l0 && to == line_start(rope, l1) {
        l1 -= 1;
    }
    cands.push((first_non_ws(rope, l0), line_end(rope, l1)));
    let next = if l1 < last_line(rope) { line_start(rope, l1 + 1) } else { rope.len_chars() };
    cands.push((line_start(rope, l0), next));
    let (mut f, mut t) = (from, to);
    while let Some((o, c)) = enclosing(brackets, f, t, None) {
        cands.push((o + 1, c));
        cands.push((o, c + 1));
        f = o;
        t = c + 1;
    }
    cands.extend_from_slice(extra);
    cands.push((0, rope.len_chars()));
    cands
        .into_iter()
        .filter(|&(a, b)| a <= from && b >= to && b - a > to - from)
        .min_by_key(|&(a, b)| b - a)
        .map_or(sel, |(a, b)| Selection::new(a, b))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Selections;
    use crate::brackets::scan;
    use crate::testutil::doc;
    use crate::testutil::show;

    fn steps(s: &str, n: usize) -> Vec<String> {
        let mut d = doc(s);
        let mut out = Vec::new();
        for _ in 0..n {
            let l = scan(d.rope(), d.lang);
            let sel = expand(&d, &l, &[], d.sels().primary());
            d.set_sels(Selections::single(sel));
            out.push(show(&d));
        }
        out
    }

    #[test]
    fn word_then_line() {
        assert_eq!(steps("int fo|o = (a + b);", 2), vec!["int «foo» = (a + b);", "«int foo = (a + b);»"]);
    }

    #[test]
    fn brackets_inner_then_outer() {
        assert_eq!(
            steps("x = (a + b|c);", 4),
            vec!["x = (a + «bc»);", "x = («a + bc»);", "x = «(a + bc)»;", "«x = (a + bc);»"]
        );
    }

    #[test]
    fn stops_at_document() {
        assert_eq!(steps("«ab»", 1), vec!["«ab»"]);
    }

    #[test]
    fn extra_ranges_from_the_language_server_fill_gaps() {
        let d = doc("x = add(1, 2) * 3;|");
        let br = scan(d.rope(), d.lang);
        let s = Selection::new(4, 7);
        assert_eq!(expand(&d, &br, &[], s), Selection::new(0, 18), "own logic jumps to the line");
        let extra = [(4, 13), (4, 17), (0, 18)];
        let s = expand(&d, &br, &extra, s);
        assert_eq!(s, Selection::new(4, 13));
        assert_eq!(expand(&d, &br, &extra, s), Selection::new(4, 17));
    }
}
