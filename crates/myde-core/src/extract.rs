//! Extract Function (Spec 13.3): whether the selected lines can become a function of their own,
//! the names they use, and the text of the new function and its call.

use crate::lexer::{Lang, LexState, Tok, lex_line};
use crate::text::{line_start, line_string};
use crate::transaction::Change;
use ropey::Rope;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExtractError {
    /// Not inside the body of a function, or over its edges.
    OutsideFunction,
    /// Starts or ends inside a statement, or brackets do not close.
    Partial,
    /// Nothing but space and comments.
    Empty,
    Return,
    Goto,
    /// `break`/`continue` whose loop or `switch` is not selected too.
    Jump,
}

/// The selected lines inside their function.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Region {
    /// Start of the first line and start of the line after the last one.
    pub from: usize,
    pub to: usize,
    pub first: usize,
    pub last: usize,
    /// The function: start of its definition (with a comment above) and its body braces.
    pub fn_start: usize,
    pub fn_open: usize,
    pub fn_close: usize,
    /// The lines stand in a loop of the function.
    pub in_loop: bool,
}

/// Code spans (no comments, no preprocessor lines) as absolute (from, to, kind).
fn spans(rope: &Rope, lang: Lang) -> Vec<(usize, usize, Tok)> {
    let mut out = Vec::new();
    let mut state = LexState::Normal;
    let mut continued = false;
    for line in 0..rope.len_lines() {
        let text = line_string(rope, line);
        let (list, next) = lex_line(lang, &text, state);
        state = next;
        let directive = continued || text.trim_start().starts_with('#');
        continued = directive && text.trim_end().ends_with('\\');
        if directive {
            continue;
        }
        let ls = line_start(rope, line);
        let chars: Vec<char> = text.chars().collect();
        for sp in list.iter().filter(|sp| sp.tok != Tok::Comment) {
            // Split off spaces a span may carry.
            let (mut a, mut b) = (sp.start, sp.end);
            while a < b && chars[a].is_whitespace() {
                a += 1;
            }
            while b > a && chars[b - 1].is_whitespace() {
                b -= 1;
            }
            if a < b {
                out.push((ls + a, ls + b, sp.tok));
            }
        }
    }
    out
}

/// Bracket pairs (open, close, kind) of the text.
fn pairs(list: &[(usize, char)]) -> Vec<(usize, usize, char)> {
    let mut out = Vec::new();
    let mut stack: Vec<(usize, char)> = Vec::new();
    for &(p, c) in list {
        match c {
            '(' | '[' | '{' => stack.push((p, c)),
            ')' | ']' | '}' => {
                if let Some((o, k)) = stack.pop() {
                    out.push((o, p, k));
                }
            }
            _ => {}
        }
    }
    out
}

/// The keyword that heads the block opening at `open` (`for`, `while`, `switch`, `if`, `do`,
/// `else`) or the name before `(…) {` of a function.
fn head(rope: &Rope, list: &[(usize, char)], pairs: &[(usize, usize, char)], open: usize) -> String {
    let i = list.partition_point(|t| t.0 < open);
    let word_before = |mut p: usize| {
        while p > 0 && rope.char(p - 1).is_whitespace() {
            p -= 1;
        }
        let end = p;
        while p > 0 && crate::text::is_word_char(rope.char(p - 1)) {
            p -= 1;
        }
        (rope.slice(p..end).to_string(), p)
    };
    if i > 0 && list[i - 1].1 == ')' && rope.slice(list[i - 1].0 + 1..open).chars().all(char::is_whitespace) {
        let close = list[i - 1].0;
        if let Some(&(o, _, _)) = pairs.iter().find(|p| p.1 == close && p.2 == '(') {
            return word_before(o).0;
        }
    }
    word_before(open).0
}

const LOOPS: [&str; 3] = ["for", "while", "do"];

/// Checks lines `first..=last` of `rope`.
pub fn region(rope: &Rope, lang: Lang, first: usize, last: usize) -> Result<Region, ExtractError> {
    if first > last || last >= rope.len_lines() {
        return Err(ExtractError::OutsideFunction);
    }
    let from = line_start(rope, first);
    let to = if last + 1 < rope.len_lines() { line_start(rope, last + 1) } else { rope.len_chars() };
    let (list, _, _) = crate::decl::structure(rope, lang);
    let pairs = pairs(&list);
    let braces: Vec<(usize, usize)> = pairs.iter().filter(|p| p.2 == '{').map(|p| (p.0, p.1)).collect();
    let nested = |o: usize| braces.iter().any(|b| b.0 < o && o < b.1);
    let keyword = |h: &str| ["if", "for", "while", "switch", "do", "else"].contains(&h);
    // The function: a top-level `{…}` after `name(…)`, with the lines strictly inside.
    let body = braces.iter().copied().find(|&(o, c)| {
        !nested(o) && o < from && to <= c + 1 && rope.char_to_line(o) < first && last < rope.char_to_line(c) && {
            let h = head(rope, &list, &pairs, o);
            !h.is_empty() && !keyword(&h)
        }
    });
    let Some((fn_open, fn_close)) = body else { return Err(ExtractError::OutsideFunction) };
    let code = spans(rope, lang);
    let inside: Vec<&(usize, usize, Tok)> = code.iter().filter(|s| from <= s.0 && s.1 <= to).collect();
    let (Some(&&first_tok), Some(&&last_tok)) = (inside.first(), inside.last()) else {
        return Err(ExtractError::Empty);
    };
    // Brackets close inside, the lines start a statement and end one.
    let mut depth = 0i32;
    for &(_, c) in list.iter().filter(|t| from <= t.0 && t.0 < to) {
        depth += match c {
            '(' | '[' | '{' => 1,
            ')' | ']' | '}' => -1,
            _ => 0,
        };
        if depth < 0 {
            return Err(ExtractError::Partial);
        }
    }
    let text_of = |t: &(usize, usize, Tok)| rope.slice(t.0..t.1).to_string();
    let before = code.iter().rev().find(|s| s.1 <= first_tok.0).map(text_of).unwrap_or_default();
    let starts = before.ends_with([';', '{', '}', ':', ')']) || before == "else" || before == "do";
    let ends = text_of(&last_tok).ends_with([';', '}']);
    let after = code.iter().find(|s| s.0 >= to).map(text_of).unwrap_or_default();
    if depth != 0 || !starts || !ends || after == "else" {
        return Err(ExtractError::Partial);
    }
    // Jumps out of the lines.
    for t in &inside {
        let word = text_of(t);
        match word.as_str() {
            "return" => return Err(ExtractError::Return),
            "goto" => return Err(ExtractError::Goto),
            "break" | "continue" => {
                let ok = braces.iter().any(|&(o, c)| {
                    let h = head(rope, &list, &pairs, o);
                    from <= o
                        && c < to
                        && o < t.0
                        && t.0 < c
                        && (LOOPS.contains(&h.as_str()) || (h == "switch" && word == "break"))
                });
                if !ok {
                    return Err(ExtractError::Jump);
                }
            }
            _ => {}
        }
    }
    let in_loop = braces.iter().any(|&(o, c)| {
        fn_open < o && o < from && to <= c + 1 && LOOPS.contains(&head(rope, &list, &pairs, o).as_str())
    });
    // The definition starts at the function's name (its comment and type included).
    let name_end = list.iter().rev().find(|t| t.0 < fn_open && t.1 == '(').map_or(fn_open, |t| t.0);
    let mut np = name_end;
    while np > 0 && rope.char(np - 1).is_whitespace() {
        np -= 1;
    }
    let fn_start = crate::decl::decl_extent(rope, lang, np.saturating_sub(1))
        .map_or(line_start(rope, rope.char_to_line(np)), |e| e.from);
    Ok(Region { from, to, first, last, fn_start, fn_open, fn_close, in_loop })
}

/// The names the region uses (not called functions, not fields after `.`/`->`, not tags after
/// `struct`/`union`/`enum`), each with its first place, in order.
pub fn names(rope: &Rope, lang: Lang, r: &Region) -> Vec<(String, usize)> {
    let code = spans(rope, lang);
    let mut out: Vec<(String, usize)> = Vec::new();
    for (k, t) in code.iter().enumerate().filter(|(_, t)| r.from <= t.0 && t.1 <= r.to && t.2 == Tok::Ident) {
        let word = rope.slice(t.0..t.1).to_string();
        let prev = k.checked_sub(1).map(|j| rope.slice(code[j].0..code[j].1).to_string()).unwrap_or_default();
        let next = code.get(k + 1).map(|n| rope.slice(n.0..n.1).to_string()).unwrap_or_default();
        let mut q = t.0;
        while q > 0 && rope.char(q - 1).is_whitespace() {
            q -= 1;
        }
        let field = q > 0 && (rope.char(q - 1) == '.' || (q > 1 && rope.char(q - 1) == '>' && rope.char(q - 2) == '-'));
        let tag = matches!(prev.as_str(), "struct" | "union" | "enum");
        if field || tag || next.starts_with('(') || out.iter().any(|o| o.0 == word) {
            continue;
        }
        out.push((word, t.0));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const P: &str = "#include <stdio.h>\n\n// Sum.\nint sum(int n) {\n    int s = 0;\n    for (int i = 0; i < n; i++) {\n        s += i;\n        if (s > 100)\n            break;\n    }\n    printf(\"%d\\n\", s);\n    return s;\n}\n";

    fn reg(text: &str, first: usize, last: usize) -> Result<Region, ExtractError> {
        region(&Rope::from_str(text), Lang::C, first, last)
    }

    #[test]
    fn a_loop_with_its_break() {
        let r = reg(P, 5, 9).unwrap();
        let rope = Rope::from_str(P);
        assert_eq!(
            rope.slice(r.from..r.to).to_string(),
            "    for (int i = 0; i < n; i++) {\n        s += i;\n        if (s > 100)\n            break;\n    }\n"
        );
        assert_eq!(r.fn_start, P.find("// Sum.").unwrap());
        assert!(!r.in_loop);
        let inner = reg(P, 6, 6).unwrap();
        assert!(inner.in_loop, "s += i stands in the for loop");
    }

    #[test]
    fn refusals() {
        assert_eq!(reg(P, 7, 8), Err(ExtractError::Jump), "break without its loop");
        assert_eq!(reg(P, 10, 11), Err(ExtractError::Return));
        assert_eq!(reg(P, 5, 6), Err(ExtractError::Partial), "the loop's brace stays open");
        assert_eq!(reg(P, 8, 8), Err(ExtractError::Jump));
        assert_eq!(reg(P, 0, 0), Err(ExtractError::OutsideFunction));
        assert_eq!(reg(P, 3, 4), Err(ExtractError::OutsideFunction), "the header is not body");
        assert_eq!(reg(P, 1, 1), Err(ExtractError::OutsideFunction));
        let cont = "int f(int a) {\n    int x = g(a,\n              a);\n    return x;\n}\n";
        assert_eq!(reg(cont, 2, 2), Err(ExtractError::Partial), "mid statement");
        let els = "void f(int a) {\n    if (a) {\n        g();\n    }\n    else {\n        h();\n    }\n}\n";
        assert_eq!(reg(els, 1, 3), Err(ExtractError::Partial), "the else would stay behind");
        let lbl = "void f(void) {\n    goto x;\nx:\n    g();\n}\n";
        assert_eq!(reg(lbl, 1, 1), Err(ExtractError::Goto));
        assert_eq!(reg("void f(void) {\n    // only\n}\n", 1, 1), Err(ExtractError::Empty));
    }

    #[test]
    fn names_in_order_without_calls_and_fields() {
        let t = "void f(struct p *q, int n) {\n    int k = n + q->n;\n    g(k, n);\n    q->x.n = k;\n}\n";
        let r = reg(t, 1, 3).unwrap();
        let got: Vec<String> = names(&Rope::from_str(t), Lang::C, &r).into_iter().map(|n| n.0).collect();
        assert_eq!(got, ["k", "n", "q"]);
    }
}
