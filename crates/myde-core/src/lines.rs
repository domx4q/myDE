//! Line-oriented commands: duplicate, delete, move, join, case, comments.

use crate::Settings;
use crate::document::{Document, Edit};
use crate::edit::{copy_text, per_sel, selected_lines};
use crate::lexer::{Tok, lex_line, line_states};
use crate::selection::{Selection, Selections};
use crate::text::{first_non_ws, last_line, line_end, line_start, line_string, pos_at_col, visual_col, word_at};
use crate::transaction::{Assoc, Change, Transaction};
use ropey::Rope;

pub fn line_blocks(rope: &Rope, sels: &Selections) -> Vec<(usize, usize)> {
    let mut blocks: Vec<(usize, usize)> = Vec::new();
    for s in sels.ranges() {
        let a = rope.char_to_line(s.from());
        let mut b = rope.char_to_line(s.to());
        if b > a && s.to() == line_start(rope, b) {
            b -= 1;
        }
        match blocks.last_mut() {
            Some(last) if a <= last.1 + 1 => last.1 = last.1.max(b),
            _ => blocks.push((a, b)),
        }
    }
    blocks
}

fn len_of(s: &str) -> isize {
    s.chars().count() as isize
}

pub fn duplicate(doc: &Document) -> Edit {
    let rope = doc.rope();
    // Lines a caret duplicates whole: a selection there stays as it is, else its copy would land
    // in one of the two lines only (or behind the copied line).
    let caret_lines: Vec<usize> =
        doc.sels().ranges().iter().filter(|s| s.is_empty()).map(|s| rope.char_to_line(s.head)).collect();
    per_sel(doc, |rope, s| {
        // The lines the selection's text covers: not one it only starts at the end of, nor one
        // it only ends at the start of (whole lines selected); its copy does not touch those.
        let (mut a, mut b) = (rope.char_to_line(s.from()), rope.char_to_line(s.to()));
        if a < b && s.from() == line_end(rope, a) {
            a += 1;
        }
        if a < b && s.to() == line_start(rope, b) {
            b -= 1;
        }
        if !s.is_empty() && caret_lines.iter().any(|l| (a..=b).contains(l)) {
            let o = |p: usize| p as isize - s.from() as isize;
            return (Change { from: s.from(), to: s.from(), text: String::new() }, o(s.anchor), o(s.head));
        }
        if s.is_empty() {
            let line = rope.char_to_line(s.head);
            let (ls, le) = (line_start(rope, line), line_end(rope, line));
            let off = 1 + (s.head - ls) as isize;
            (Change { from: le, to: le, text: format!("\n{}", rope.slice(ls..le)) }, off, off)
        } else {
            let t = rope.slice(s.from()..s.to()).to_string();
            let n = len_of(&t);
            (Change { from: s.to(), to: s.to(), text: t }, 0, n)
        }
    })
}

pub fn delete_line(doc: &Document, st: &Settings) -> Edit {
    let rope = doc.rope();
    let last = last_line(rope);
    let col = visual_col(rope, doc.sels().primary().head, st.tab_width);
    let col_off = |line: usize| (pos_at_col(rope, line, col, st.tab_width) - line_start(rope, line)) as isize;
    let mut changes = Vec::new();
    let mut carets = Vec::new();
    let mut delta = 0isize;
    for (a, b) in line_blocks(rope, doc.sels()) {
        let (from, to, caret) = if b < last {
            let (f, t) = (line_start(rope, a), line_start(rope, b + 1));
            (f, t, f as isize + delta + col_off(b + 1))
        } else if a > 0 {
            (line_end(rope, a - 1), rope.len_chars(), line_start(rope, a - 1) as isize + delta + col_off(a - 1))
        } else {
            (0, rope.len_chars(), 0)
        };
        carets.push(Selection::caret(caret.max(0) as usize));
        delta -= (to - from) as isize;
        changes.push(Change { from, to, text: String::new() });
    }
    let tx = Transaction::new(rope, changes);
    let n = carets.len();
    Edit::new(tx, Selections::new(carets, n - 1))
}

pub fn cut(doc: &Document, st: &Settings) -> (Edit, String, bool) {
    let (text, whole) = copy_text(doc);
    let e = if whole {
        delete_line(doc, st)
    } else {
        per_sel(doc, |_, s| (Change { from: s.from(), to: s.to(), text: String::new() }, 0, 0))
    };
    (e, text, whole)
}

pub fn move_lines(doc: &Document, up: bool) -> Option<Edit> {
    let rope = doc.rope();
    let last = last_line(rope);
    let blocks = line_blocks(rope, doc.sels());
    if (up && blocks[0].0 == 0) || (!up && blocks.last()?.1 >= last) {
        return None;
    }
    let mut changes = Vec::new();
    let mut shifts: Vec<(usize, usize, isize)> = Vec::new();
    for &(a, b) in &blocks {
        let (bs, be) = (line_start(rope, a), line_end(rope, b));
        let block = rope.slice(bs..be).to_string();
        if up {
            let other = line_string(rope, a - 1);
            changes.push(Change { from: line_start(rope, a - 1), to: be, text: format!("{block}\n{other}") });
            shifts.push((bs, be, -(len_of(&other) + 1)));
        } else {
            let other = line_string(rope, b + 1);
            changes.push(Change { from: bs, to: line_end(rope, b + 1), text: format!("{other}\n{block}") });
            shifts.push((bs, be, len_of(&other) + 1));
        }
    }
    let tx = Transaction::new(rope, changes);
    let sels = doc.sels().map(|s| {
        let sh = shifts.iter().find(|(f, t, _)| s.from() >= *f && s.from() <= *t).map_or(0, |x| x.2);
        Selection { anchor: (s.anchor as isize + sh) as usize, head: (s.head as isize + sh) as usize, goal: s.goal }
    });
    Some(Edit::new(tx, sels))
}

pub fn join_lines(doc: &Document) -> Option<Edit> {
    let rope = doc.rope();
    let last = last_line(rope);
    let mut changes = Vec::new();
    let mut carets = Vec::new();
    let mut delta = 0isize;
    for (a, b) in line_blocks(rope, doc.sels()) {
        let b = if a == b { b + 1 } else { b };
        if b > last {
            continue;
        }
        // The text joined so far is empty or ends with a blank: it needs no other one.
        let mut spaced = true;
        for l in a..b {
            let from = line_end(rope, l);
            let to = first_non_ws(rope, l + 1);
            let cur = line_string(rope, l);
            // An empty line in between adds nothing: the words around it still need their blank.
            if l == a || !cur.trim().is_empty() {
                spaced = cur.is_empty() || cur.ends_with(char::is_whitespace);
            }
            let next_empty = to == line_end(rope, l + 1);
            let sep = if spaced || next_empty || rope.get_char(to) == Some(')') { "" } else { " " };
            if l == a {
                carets.push(Selection::caret((from as isize + delta) as usize));
            }
            delta += len_of(sep) - (to - from) as isize;
            changes.push(Change { from, to, text: sep.into() });
        }
    }
    if changes.is_empty() {
        return None;
    }
    let tx = Transaction::new(rope, changes);
    let n = carets.len();
    Some(Edit::new(tx, Selections::new(carets, n - 1)))
}

pub fn toggle_case(doc: &Document) -> Edit {
    per_sel(doc, |rope, s| {
        let (from, to) = if s.is_empty() { word_at(rope, s.head) } else { (s.from(), s.to()) };
        let t = rope.slice(from..to).to_string();
        let new = if t.chars().any(char::is_lowercase) { t.to_uppercase() } else { t.to_lowercase() };
        let n = len_of(&new);
        let (a, h) = if s.is_empty() {
            let o = (s.head - from) as isize;
            (o, o)
        } else if s.is_backward() {
            (n, 0)
        } else {
            (0, n)
        };
        (Change { from, to, text: new }, a, h)
    })
}

pub fn comment_line(doc: &Document, st: &Settings) -> Option<Edit> {
    let rope = doc.rope();
    let prefix = doc.lang.line_comment()?;
    let lines = selected_lines(rope, doc.sels());
    let content: Vec<usize> = lines.iter().copied().filter(|&l| !line_string(rope, l).trim().is_empty()).collect();
    let targets = if content.is_empty() { lines } else { content };
    // Same notion of indentation as `first_non_ws`, which locates the prefix to remove.
    let uncomment = targets.iter().all(|&l| line_string(rope, l).trim_start_matches([' ', '\t']).starts_with(prefix));
    let plen = prefix.chars().count();
    // `#` comments (Python, Shell, …) get a space after the mark, as PEP 8 and shellcheck want.
    let spaced = prefix == "#";
    let changes = targets
        .iter()
        .map(|&l| {
            if uncomment {
                let p = first_non_ws(rope, l);
                let space = spaced && rope.get_char(p + plen) == Some(' ');
                Change { from: p, to: p + plen + usize::from(space), text: String::new() }
            } else {
                let ls = line_start(rope, l);
                Change { from: ls, to: ls, text: if spaced { "# ".into() } else { prefix.into() } }
            }
        })
        .collect();
    let tx = Transaction::new(rope, changes);
    let p = doc.sels().primary();
    let sels = if doc.sels().len() == 1 && p.is_empty() {
        // Like JetBrains: a single caret moves to the next line, same column.
        let col = visual_col(rope, p.head, st.tab_width);
        let mut new = rope.clone();
        tx.apply(&mut new);
        let target = (rope.char_to_line(p.head) + 1).min(last_line(&new));
        Selections::caret(pos_at_col(&new, target, col, st.tab_width))
    } else {
        doc.sels().map(|s| Selection::new(tx.map_pos(s.anchor, Assoc::Before), tx.map_pos(s.head, Assoc::Before)))
    };
    Some(Edit::new(tx, sels))
}

/// The block comment (with its marks) the single caret stands in.
fn comment_around(doc: &Document, open: &str, close: &str) -> Option<(usize, usize)> {
    let (rope, s) = (doc.rope(), doc.sels().primary());
    if !s.is_empty() {
        return None;
    }
    let (before, after) = (rope.slice(..s.head).to_string(), rope.slice(s.head..).to_string());
    let start = before.rfind(open).filter(|&i| !before[i + open.len()..].contains(close))?;
    let end = after.find(close).filter(|&i| !after[..i].contains(open))?;
    let from = before[..start].chars().count();
    // Not the `/*` in a string.
    let line = rope.char_to_line(from);
    let state = line_states(doc.lang, rope)[line];
    let col = from - rope.line_to_char(line);
    let (spans, _) = lex_line(doc.lang, &line_string(rope, line), state);
    let comment = spans.iter().any(|t| t.tok == Tok::Comment && t.start <= col && col < t.end);
    comment.then(|| (from, s.head + after[..end + close.len()].chars().count()))
}

pub fn comment_block(doc: &Document) -> Option<Edit> {
    let (open, close) = doc.lang.block_comment()?;
    let (ol, cl) = (len_of(open), len_of(close));
    let around = if doc.sels().len() == 1 { comment_around(doc, open, close) } else { None };
    Some(per_sel(doc, |rope, s| {
        if let Some((from, to)) = around {
            let inner = rope.slice(from + ol as usize..to - cl as usize).to_string();
            let off = (s.head - from) as isize - ol;
            return (Change { from, to, text: inner }, off, off);
        }
        if s.is_empty() {
            return (Change { from: s.head, to: s.head, text: format!("{open}{close}") }, ol, ol);
        }
        let t = rope.slice(s.from()..s.to()).to_string();
        let n = len_of(&t);
        if t.starts_with(open) && t.ends_with(close) && n >= ol + cl {
            let inner: String = t.chars().skip(ol as usize).take((n - ol - cl) as usize).collect();
            let m = len_of(&inner);
            (Change { from: s.from(), to: s.to(), text: inner }, 0, m)
        } else {
            (Change { from: s.from(), to: s.to(), text: format!("{open}{t}{close}") }, 0, n + ol + cl)
        }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{doc, run, show, st};

    #[cfg(feature = "lang-python")]
    #[test]
    fn hash_comments_get_a_space() {
        use crate::testutil::run_in;
        let cl = |s: &str| run_in("t.py", s, |d| comment_line(d, &st()));
        assert_eq!(cl("x|\ny"), "# x\ny|");
        assert_eq!(cl("# x|\ny"), "x\ny|");
        assert_eq!(cl("#x|\ny"), "x\ny|");
        assert!(run_in("t.py", "|x", comment_block).ends_with("|x"), "Python has no block comment");
    }

    #[test]
    fn duplicate_caret_and_selection_on_one_line() {
        assert_eq!(run("a|b«cd»e", |d| Some(duplicate(d))), "ab«cd»e\na|bcde");
        assert_eq!(run("a»bc«d|e", |d| Some(duplicate(d))), "a»bc«de\nabcd|e");
        assert_eq!(run("«ab»c|d\nx", |d| Some(duplicate(d))), "«ab»cd\nabc|d\nx");
        assert_eq!(run("«ab»\nc|d", |d| Some(duplicate(d))), "ab«ab»\ncd\nc|d");
        // Whole lines selected, a caret on the next line: both are copied.
        assert_eq!(run("«ab\n»c|d", |d| Some(duplicate(d))), "ab\n«ab\n»cd\nc|d");
        // A selection from the end of the caret's line: both are copied.
        assert_eq!(run("a|b«\ncd»", |d| Some(duplicate(d))), "ab\na|b\ncd«\ncd»");
    }

    #[test]
    fn duplicate_line_and_selection() {
        assert_eq!(run("fo|o\nbar", |d| Some(duplicate(d))), "foo\nfo|o\nbar");
        assert_eq!(run("«ab»c", |d| Some(duplicate(d))), "ab«ab»c");
    }

    #[test]
    fn delete_line_cases() {
        let dl = |s: &str| run(s, |d| Some(delete_line(d, &st())));
        assert_eq!(dl("foo\nb|ar\nbaz"), "foo\nb|az");
        assert_eq!(dl("foo\nb|ar"), "f|oo");
        assert_eq!(dl("f|oo"), "|");
        assert_eq!(dl("«a\nb»\nc"), "c|");
        assert_eq!(dl("|a\n|b\nc"), "|c");
    }

    #[test]
    fn cut_without_selection_takes_line() {
        let mut d = doc("foo\nb|ar\nbaz");
        let (e, text, whole) = cut(&d, &st());
        d.apply(e).unwrap();
        assert_eq!((text.as_str(), whole), ("bar\n", true));
        assert_eq!(show(&d), "foo\nb|az");
        let mut d = doc("a«bc»d");
        let (e, text, whole) = cut(&d, &st());
        d.apply(e).unwrap();
        assert_eq!((text.as_str(), whole, show(&d).as_str()), ("bc", false, "a|d"));
    }

    #[test]
    fn move_lines_up_down() {
        assert_eq!(run("a\nb|\nc", |d| move_lines(d, true)), "b|\na\nc");
        assert_eq!(run("a|\nb\nc", |d| move_lines(d, false)), "b\na|\nc");
        assert_eq!(run("«a\nb»\nc", |d| move_lines(d, false)), "c\n«a\nb»");
        assert_eq!(run("a|\nb", |d| move_lines(d, true)), "a|\nb");
        assert_eq!(run("a\nb|", |d| move_lines(d, false)), "a\nb|");
    }

    #[test]
    fn moving_whole_lines_down_and_up_is_a_round_trip() {
        // Whole lines selected (ends at the next line start); the last line has no newline.
        // (A block ending in an empty line moved onto the last line cannot keep that line selected:
        // its end is then the end of the text, which also means "up to the last line break".)
        for start in ["«a\nb\n»c", "x\n«a\nb\n»c", "«a\n»b"] {
            let mut d = doc(start);
            let e = move_lines(&d, false).unwrap();
            d.apply(e).unwrap();
            let e = move_lines(&d, true).unwrap();
            d.apply(e).unwrap();
            assert_eq!(show(&d).replace(['«', '»'], ""), start.replace(['«', '»'], ""), "from {start:?}");
        }
    }

    #[test]
    fn join() {
        assert_eq!(run("foo|\n    bar", join_lines), "foo| bar");
        assert_eq!(run("«a\nb\nc»", join_lines), "a| b c");
        assert_eq!(run("a|\n", join_lines), "a|");
    }

    #[test]
    fn case_toggle() {
        assert_eq!(run("«abc»", |d| Some(toggle_case(d))), "«ABC»");
        assert_eq!(run("«ABC»", |d| Some(toggle_case(d))), "«abc»");
        assert_eq!(run("fo|o bar", |d| Some(toggle_case(d))), "FO|O bar");
        // Two carets, or a selection and a caret, in one word change it once.
        assert_eq!(run("f|o|o bar", |d| Some(toggle_case(d))), "F|O|O bar");
        assert_eq!(run("«fo»o| bar", |d| Some(toggle_case(d))), "«FO»o| bar");
        // `ß` becomes `SS`: a caret whose change was dropped moves with the longer text before
        // it, and one inside a changed word keeps its offset there.
        assert_eq!(run("«ß»x| y", |d| Some(toggle_case(d))), "«SS»x| y");
        assert_eq!(run("ß|ß|", |d| Some(toggle_case(d))), "S|SSS|");
        assert_eq!(run("ß| x|x|x", |d| Some(toggle_case(d))), "S|S X|X|X");
    }

    #[test]
    fn duplicate_keeps_selections_behind_earlier_copies() {
        // Two lines, each with a caret and a selection: the selections stay on their lines,
        // the second one moved down by the first line's copy.
        assert_eq!(run("a|b«c»\nd|e«f»", |d| Some(duplicate(d))), "ab«c»\na|bc\nde«f»\nd|ef");
    }

    #[test]
    fn line_comments() {
        let cl = |s: &str| run(s, |d| comment_line(d, &st()));
        assert_eq!(cl("in|t x;\nint y;"), "//int x;\nin|t y;");
        assert_eq!(cl("//in|t x;\nint y;"), "int x;\nint |y;");
        assert_eq!(cl("«a\nb»"), "«//a\n//b»");
        assert_eq!(cl("«a\n\nb»"), "«//a\n\n//b»");
        assert_eq!(cl("    //x|"), "    x|");
    }

    #[test]
    fn uncomment_never_eats_non_indent_whitespace() {
        // Only spaces and tabs are indentation; a no-break space before `//` is content.
        let cl = |s: &str| run(s, |d| comment_line(d, &st()));
        assert_eq!(cl("\u{a0}//x|"), "//\u{a0}/|/x");
        assert_eq!(cl("«\u{a0}//a\n//b»"), "«//\u{a0}//a\n////b»");
    }

    #[test]
    fn plain_text_has_no_comments() {
        let mut d = doc("a|");
        d.lang = crate::Lang::PLAIN;
        assert!(comment_line(&d, &st()).is_none());
    }

    #[test]
    fn block_comments() {
        assert_eq!(run("«x»", comment_block), "«/*x*/»");
        assert_eq!(run("«/*x*/»", comment_block), "«x»");
        assert_eq!(run("|", comment_block), "/*|*/");
    }
}
