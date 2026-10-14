//! Multi-caret commands.

use crate::document::Document;
use crate::edit::selected_lines;
use crate::selection::{Selection, Selections};
use crate::text::{last_line, line_end, pos_at_col, visual_col, word_at};
use crate::Settings;

pub fn clone_caret(doc: &Document, st: &Settings, above: bool) -> Option<Selections> {
    let rope = doc.rope();
    let ranges = doc.sels().ranges();
    let edge = if above { ranges.iter().min_by_key(|s| s.head)? } else { ranges.iter().max_by_key(|s| s.head)? };
    let line = rope.char_to_line(edge.head);
    let target = if above {
        line.checked_sub(1)?
    } else if line < last_line(rope) {
        line + 1
    } else {
        return None;
    };
    let goal = edge.goal.unwrap_or_else(|| visual_col(rope, edge.head, st.tab_width));
    let mut c = Selection::caret(pos_at_col(rope, target, goal, st.tab_width));
    c.goal = Some(goal);
    Some(doc.sels().with_added(c))
}

pub fn select_next_occurrence(doc: &Document) -> Option<Selections> {
    let rope = doc.rope();
    let p = doc.sels().primary();
    if p.is_empty() {
        if doc.sels().len() > 1 {
            return None;
        }
        let (a, b) = word_at(rope, p.head);
        return (a < b).then(|| Selections::single(Selection::new(a, b)));
    }
    let needle = rope.slice(p.from()..p.to()).to_string();
    let text = rope.to_string();
    let start = rope.char_to_byte(p.to());
    let taken = |a: usize| doc.sels().ranges().iter().any(|s| s.from() == a);
    let hit = text[start..]
        .match_indices(&needle)
        .map(|(i, _)| start + i)
        .chain(text[..start].match_indices(&needle).map(|(i, _)| i))
        .map(|b| rope.byte_to_char(b))
        .find(|&a| !taken(a))?;
    Some(doc.sels().with_added(Selection::new(hit, hit + p.to() - p.from())))
}

pub fn unselect_previous_occurrence(doc: &Document) -> Option<Selections> {
    let s = doc.sels();
    let p = s.primary_index();
    let rest = s.without(p)?;
    Some(Selections::new(rest.ranges().to_vec(), p.saturating_sub(1)))
}

pub fn select_all_occurrences(doc: &Document) -> Option<Selections> {
    let rope = doc.rope();
    let p = doc.sels().primary();
    let (a, b) = if p.is_empty() { word_at(rope, p.head) } else { (p.from(), p.to()) };
    if a == b {
        return None;
    }
    let needle = rope.slice(a..b).to_string();
    let text = rope.to_string();
    let ranges: Vec<Selection> = text
        .match_indices(&needle)
        .map(|(i, _)| {
            let s = rope.byte_to_char(i);
            Selection::new(s, s + b - a)
        })
        .collect();
    let primary = ranges.iter().position(|s| s.from() == a).unwrap_or(0);
    Some(Selections::new(ranges, primary))
}

pub fn caret_per_line(doc: &Document) -> Selections {
    let rope = doc.rope();
    let lines = selected_lines(rope, doc.sels());
    let n = lines.len();
    Selections::new(lines.into_iter().map(|l| Selection::caret(line_end(rope, l))).collect(), n - 1)
}

pub fn escape(doc: &Document) -> Option<Selections> {
    let s = doc.sels();
    if s.len() > 1 {
        return Some(Selections::single(s.primary()));
    }
    let p = s.primary();
    (!p.is_empty()).then(|| Selections::caret(p.head))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{doc, run_sels, show, st};

    fn apply(s: &str, f: impl Fn(&Document) -> Option<Selections>) -> String {
        run_sels(s, |d| f(d).unwrap_or_else(|| d.sels().clone()))
    }

    #[test]
    fn clone_caret_below_and_above() {
        assert_eq!(apply("ab|c\nxyz", |d| clone_caret(d, &st(), false)), "ab|c\nxy|z");
        assert_eq!(apply("abc\nxy|z", |d| clone_caret(d, &st(), true)), "ab|c\nxy|z");
        assert_eq!(apply("ab|c", |d| clone_caret(d, &st(), true)), "ab|c");
    }

    #[test]
    fn select_next_then_wrap() {
        let mut d = doc("|foo bar foo");
        for expected in ["«foo» bar foo", "«foo» bar «foo»", "«foo» bar «foo»"] {
            if let Some(s) = select_next_occurrence(&d) {
                d.set_sels(s);
            }
            assert_eq!(show(&d), expected);
        }
        let s = unselect_previous_occurrence(&d).unwrap();
        d.set_sels(s);
        assert_eq!(show(&d), "«foo» bar foo");
    }

    #[test]
    fn select_all() {
        assert_eq!(apply("f|oo foo x foo", select_all_occurrences), "«foo» «foo» x «foo»");
        assert_eq!(apply("a | b", select_all_occurrences), "a | b");
    }

    #[test]
    fn per_line_and_escape() {
        assert_eq!(run_sels("«ab\ncd»", caret_per_line), "ab|\ncd|");
        assert_eq!(apply("|a\n|b", escape), "a\n|b");
        assert_eq!(apply("«ab»", escape), "ab|");
        assert_eq!(apply("a|b", escape), "a|b");
    }
}
