//! Code folding (Spec 12.2): which regions fold, which lines a fold hides, its placeholder.
//! Folds are char positions that move with edits (`map`); a fold whose text no longer fits is
//! dropped (`valid`).

use crate::lexer::{Lang, LexState, Tok, lex_line};
use crate::text::{line_end, line_start, line_string};
use crate::transaction::{Assoc, Change};
use ropey::Rope;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum FoldKind {
    /// `{` … `}`: `open`/`close` are the brackets.
    Block,
    /// `/*` … `*/`: `open` is the `/` of `/*`, `close` the `/` of `*/`.
    Comment,
    /// `#include` lines: starts of the first and the last.
    Includes,
    /// Selected lines (`Ctrl+.`): start and end of the selection.
    Selection,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Fold {
    pub open: usize,
    pub close: usize,
    pub kind: FoldKind,
}

fn line_of(rope: &Rope, pos: usize) -> usize {
    rope.char_to_line(pos.min(rope.len_chars()))
}

/// Line `line` shows nothing but `end` and then `;`, `,` or `)` (`}`, `};`, `*/`). No allocation:
/// this runs for every fold on every edit.
fn line_is_bare(rope: &Rope, line: usize, end: &str) -> bool {
    let mut cs = rope.line(line).chars().filter(|c| !c.is_whitespace()).peekable();
    end.chars().all(|e| cs.next() == Some(e)) && cs.all(|c| matches!(c, ';' | ',' | ')'))
}

/// First and last hidden line of `f`; `None` when it would hide nothing.
pub fn hidden_range(rope: &Rope, f: &Fold) -> Option<(usize, usize)> {
    let header = line_of(rope, f.open);
    let close = line_of(rope, f.close);
    // `{` and `}` on neighbouring lines: nothing worth hiding.
    if f.kind == FoldKind::Block && close < header + 2 {
        return None;
    }
    let last = match f.kind {
        FoldKind::Block if line_is_bare(rope, close, "}") => close,
        FoldKind::Comment if rope.line(close).chars().skip_while(|c| *c != '*').collect::<String>().trim() == "*/" => {
            close
        }
        FoldKind::Block | FoldKind::Comment => close.checked_sub(1)?,
        FoldKind::Selection if f.close == line_start(rope, close) => close.checked_sub(1)?,
        _ => close,
    };
    (last > header).then_some((header + 1, last))
}

/// What the header line shows after its text: `…`, `…}` or `…};` when the closing line is hidden.
pub fn placeholder(rope: &Rope, f: &Fold) -> String {
    match f.kind {
        FoldKind::Block => {
            let close = line_of(rope, f.close);
            match hidden_range(rope, f) {
                Some((_, last)) if last == close => format!("…{}", line_string(rope, close).trim()),
                _ => "…".into(),
            }
        }
        FoldKind::Comment => match hidden_range(rope, f) {
            Some((_, last)) if last == line_of(rope, f.close) => "…*/".into(),
            _ => "…".into(),
        },
        _ => "…".into(),
    }
}

/// The fold still fits its text after edits.
pub fn valid(rope: &Rope, f: &Fold) -> bool {
    let at = |p: usize, s: &str| p + s.chars().count() <= rope.len_chars() && rope.slice(p..p + s.chars().count()) == s;
    let fits = match f.kind {
        FoldKind::Block => f.close < rope.len_chars() && rope.char(f.open) == '{' && rope.char(f.close) == '}',
        FoldKind::Comment => f.close >= 1 && at(f.open, "/*") && at(f.close - 1, "*/"),
        FoldKind::Includes | FoldKind::Selection => true,
    };
    f.open < f.close && fits && hidden_range(rope, f).is_some()
}

/// Moves folds through applied changes.
pub fn map(folds: &mut [Fold], log: &[Vec<Change>]) {
    for f in folds {
        f.open = crate::map_through(log, f.open, Assoc::After);
        // A selection fold ends before the next line: text typed there stays outside.
        let end = if f.kind == FoldKind::Selection { Assoc::Before } else { Assoc::After };
        f.close = crate::map_through(log, f.close, end);
    }
}

/// Every region of the text that can fold, by start: `{}` blocks over several lines, block
/// comments, groups of `#include` lines. `brackets` is the bracket list of the text.
pub fn regions(rope: &Rope, lang: Lang, brackets: &[(usize, char)]) -> Vec<Fold> {
    let mut out = Vec::new();
    let mut open: Vec<usize> = Vec::new();
    for &(p, c) in brackets {
        match c {
            '{' => open.push(p),
            '}' => {
                if let Some(o) = open.pop() {
                    out.push(Fold { open: o, close: p, kind: FoldKind::Block });
                }
            }
            _ => {}
        }
    }
    if lang.is_code() {
        let mut state = LexState::Normal;
        let mut comment: Option<usize> = None;
        let mut includes: Option<(usize, usize)> = None;
        for line in 0..rope.len_lines() {
            let text = line_string(rope, line);
            let ls = line_start(rope, line);
            let (spans, next) = lex_line(lang, &text, state);
            // The open comment ends at the first `*/`, even when another one opens after it.
            let end = if state == LexState::BlockComment { text.find("*/") } else { None };
            if let Some(i) = end {
                if let Some(o) = comment.take() {
                    out.push(Fold { open: o, close: ls + text[..i].chars().count() + 1, kind: FoldKind::Comment });
                }
            }
            if next == LexState::BlockComment && (state != LexState::BlockComment || end.is_some()) {
                comment = spans.iter().rfind(|s| s.tok == Tok::Comment).map(|s| ls + s.start);
            }
            state = next;
            if text.trim_start().starts_with("#include") {
                includes = Some((includes.map_or(ls, |g| g.0), ls));
            } else if let Some((a, b)) = includes.take() {
                if b > a {
                    out.push(Fold { open: a, close: b, kind: FoldKind::Includes });
                }
            }
        }
        if let Some((a, b)) = includes {
            if b > a {
                out.push(Fold { open: a, close: b, kind: FoldKind::Includes });
            }
        }
    }
    out.retain(|f| hidden_range(rope, f).is_some());
    out.sort();
    out
}

/// The hidden lines of all folds: sorted, merged ranges.
pub fn hidden_lines(rope: &Rope, folds: &[Fold]) -> Vec<(usize, usize)> {
    let mut r: Vec<(usize, usize)> = folds.iter().filter_map(|f| hidden_range(rope, f)).collect();
    r.sort();
    let mut out: Vec<(usize, usize)> = Vec::new();
    for (a, b) in r {
        match out.last_mut() {
            Some(l) if a <= l.1 + 1 => l.1 = l.1.max(b),
            _ => out.push((a, b)),
        }
    }
    out
}

/// End of the header line of `f` (where a caret goes when its lines fold).
pub fn header_end(rope: &Rope, f: &Fold) -> usize {
    line_end(rope, line_of(rope, f.open))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::brackets;

    fn regions_of(text: &str) -> (Rope, Vec<Fold>) {
        let r = Rope::from_str(text);
        let b = brackets::scan(&r, Lang::C);
        let f = regions(&r, Lang::C, &b);
        (r, f)
    }

    fn ranges(r: &Rope, f: &[Fold]) -> Vec<(usize, usize, String)> {
        f.iter()
            .map(|f| {
                let (a, b) = hidden_range(r, f).unwrap();
                (a, b, placeholder(r, f))
            })
            .collect()
    }

    #[test]
    fn blocks_comments_and_includes() {
        let text = "#include <a.h>\n#include \"b.h\"\n/* one\n   two */\nint main() {\n    if (x) {\n        y();\n    } else {\n        z();\n    }\n    char *s = \"{\";\n}\nstruct p {\n    int x;\n};\n";
        let (r, f) = regions_of(text);
        assert_eq!(
            ranges(&r, &f),
            vec![
                (1, 1, "…".into()),
                (3, 3, "…*/".into()),
                (5, 11, "…}".into()),
                (6, 6, "…".into()),
                (8, 9, "…}".into()),
                (13, 14, "…};".into()),
            ],
            "{f:#?}"
        );
    }

    #[test]
    fn single_lines_do_not_fold() {
        let (_, f) = regions_of("int f() { return 1; }\nint g() {\n}\n#include <x.h>\n");
        assert!(f.is_empty(), "{f:?}");
    }

    #[test]
    fn folds_move_with_edits_and_break_when_their_text_goes() {
        let (mut r, mut f) = regions_of("int f() {\n    x();\n}\n");
        let tx = crate::Transaction::new(&r, vec![Change { from: 0, to: 0, text: "// a\n".into() }]);
        tx.apply(&mut r);
        map(&mut f, &[tx.changes().to_vec()]);
        assert!(valid(&r, &f[0]));
        assert_eq!(hidden_range(&r, &f[0]), Some((2, 3)));
        let close = f[0].close;
        let tx = crate::Transaction::new(&r, vec![Change { from: close, to: close + 1, text: String::new() }]);
        tx.apply(&mut r);
        map(&mut f, &[tx.changes().to_vec()]);
        assert!(!valid(&r, &f[0]), "the closing bracket is gone");
    }

    #[test]
    fn nested_hidden_lines_merge() {
        let (r, f) = regions_of("int f() {\n    if (x) {\n        y();\n    }\n}\nint g() {\n    z();\n}\n");
        assert_eq!(hidden_lines(&r, &f), vec![(1, 4), (6, 7)]);
    }

    #[test]
    fn folds_with_the_same_header_merge() {
        let r = Rope::from_str("a {\n b\n c\n d\n e\n}\nz\n");
        let sel = Fold { open: 0, close: r.line_to_char(3), kind: FoldKind::Selection };
        let block = Fold { open: 2, close: r.line_to_char(5), kind: FoldKind::Block };
        assert_eq!(hidden_lines(&r, &[sel, block]), vec![(1, 5)]);
    }

    #[test]
    fn a_new_line_after_a_selection_fold_stays_visible() {
        let mut r = Rope::from_str("a\nb\nc\nd\n");
        let mut f = [Fold { open: r.line_to_char(1), close: r.line_to_char(3), kind: FoldKind::Selection }];
        let at = r.line_to_char(3);
        let tx = crate::Transaction::new(&r, vec![Change { from: at, to: at, text: "\n".into() }]);
        tx.apply(&mut r);
        map(&mut f, &[tx.changes().to_vec()]);
        assert_eq!(hidden_range(&r, &f[0]), Some((2, 2)));
    }

    #[test]
    fn a_comment_opened_where_another_ends_is_a_fold_of_its_own() {
        // One fold from the first `/*` to the last `*/` would hide `int z;`.
        let (r, f) = regions_of("/* x\n y */ int z; /* w\n v */\n");
        assert_eq!(ranges(&r, &f), vec![(2, 2, "…*/".into())]);
    }

    #[test]
    fn code_after_a_comment_end_stays_visible() {
        let (r, f) = regions_of("/* a\n b\n c */ int x;\nint y;\n");
        assert_eq!(ranges(&r, &f), vec![(1, 1, "…".into())]);
    }

    #[test]
    fn selection_folds_end_before_a_line_start() {
        let r = Rope::from_str("a\nb\nc\nd\n");
        let f = Fold { open: 0, close: r.line_to_char(3), kind: FoldKind::Selection };
        assert_eq!(hidden_range(&r, &f), Some((1, 2)));
    }
}
