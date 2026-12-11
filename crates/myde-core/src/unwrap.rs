//! Unwrap (Spec 13.2): removes the `if`, loop or block around the caret and keeps its lines,
//! one indentation step to the left; with `else`: remove or keep only the else branch.

use crate::brackets::scan;
use crate::lexer::{Lang, LexState};
use crate::text::{line_start, line_string};
use crate::transaction::Change;
use ropey::Rope;

/// Enclosing blocks the Unwrap menu offers at most (innermost first).
const UNWRAP_DEPTH: usize = 32;

/// The options at `pos`, innermost block first: menu text and the change.
pub fn options(rope: &Rope, lang: Lang, pos: usize, unit: &str) -> Vec<(String, Change)> {
    let list = scan(rope, lang);
    let states = crate::lexer::line_states(lang, rope);
    // `{}` and `()` pairs.
    let mut pairs: Vec<(usize, usize, char)> = Vec::new();
    let mut stack: Vec<(usize, char)> = Vec::new();
    for &(p, c) in &list {
        match c {
            '{' | '(' | '[' => stack.push((p, c)),
            _ => {
                if let Some((o, oc)) = stack.pop() {
                    pairs.push((o, p, oc));
                }
            }
        }
    }
    let mut around: Vec<(usize, usize)> =
        pairs.iter().filter(|&&(o, c, k)| k == '{' && o < pos && pos <= c).map(|&(o, c, _)| (o, c)).collect();
    around.sort_by_key(|&(o, _)| std::cmp::Reverse(o));
    // Each option holds its block's text: on thousands of nested blocks that was quadratic, and
    // a menu that long helps nobody.
    around.truncate(UNWRAP_DEPTH);
    let paren_open = |close: usize| pairs.iter().find(|&&(_, c, k)| k == '(' && c == close).map(|&(o, _, _)| o);
    let mut out = Vec::new();
    for (o, c) in around {
        // Outside every block: a function body (also K&R's after `int a;`), a type or an initializer.
        if !pairs.iter().any(|&(po, pc, k)| k == '{' && po < o && c < pc) {
            break;
        }
        let Some(b) = Block::read(rope, o, c, &paren_open) else { continue };
        match b.head {
            Head::Function => break,
            Head::Skip => {}
            Head::Keyword(k) => {
                if let Some(ch) = b.unwrap_lines(rope, &states, unit, b.head_line, b.close_line) {
                    out.push((format!("{k} auspacken"), ch));
                }
            }
            Head::If => match b.else_block(rope, &pairs) {
                Err(()) => {}
                Ok(None) => out.extend(
                    b.unwrap_lines(rope, &states, unit, b.head_line, b.close_line)
                        .map(|ch| ("if auspacken".into(), ch)),
                ),
                Ok(Some(e)) => {
                    let then = b.body(rope, &states, unit).map(|text| Change {
                        from: line_start(rope, b.head_line),
                        to: next_line(rope, e.close_line),
                        text,
                    });
                    out.extend(then.map(|ch| ("if auspacken (else fällt weg)".into(), ch)));
                }
            },
            Head::Else(then_close) => {
                // Remove the branch: `} else {` becomes `}`.
                let to = crate::text::line_end(rope, b.close_line);
                out.push(("else entfernen".into(), Change { from: then_close + 1, to, text: String::new() }));
                // Keep only the branch: the whole `if` goes.
                let if_open = pairs.iter().find(|&&(_, c, k)| k == '{' && c == then_close).map(|&(o, _, _)| o);
                let if_head = if_open.and_then(|io| Block::read(rope, io, then_close, &paren_open));
                if let Some(h) = if_head.filter(|h| h.head == Head::If) {
                    if let Some(text) = b.body(rope, &states, unit) {
                        let ch =
                            Change { from: line_start(rope, h.head_line), to: next_line(rope, b.close_line), text };
                        out.push(("else auspacken".into(), ch));
                    }
                }
            }
        }
    }
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Head {
    If,
    /// `else {` after the then-branch closing at this `}`.
    Else(usize),
    Keyword(&'static str),
    Function,
    /// A block that cannot be unwrapped (`switch`, `else if`, struct, initializer, one line).
    Skip,
}

struct Block {
    open: usize,
    close: usize,
    head: Head,
    head_line: usize,
    close_line: usize,
}

fn next_line(rope: &Rope, line: usize) -> usize {
    if line + 1 < rope.len_lines() { line_start(rope, line + 1) } else { rope.len_chars() }
}

/// The word that ends just before `pos` (after spaces) and where it starts.
fn word_before(rope: &Rope, pos: usize) -> (String, usize) {
    let mut p = pos;
    while p > 0 && rope.char(p - 1).is_whitespace() {
        p -= 1;
    }
    let end = p;
    while p > 0 && (rope.char(p - 1).is_alphanumeric() || rope.char(p - 1) == '_') {
        p -= 1;
    }
    (rope.slice(p..end).to_string(), p)
}

fn only_space_before(rope: &Rope, pos: usize) -> bool {
    let ls = line_start(rope, rope.char_to_line(pos));
    rope.slice(ls..pos).chars().all(char::is_whitespace)
}

impl Block {
    /// The block `open..=close`; a block with code after its `}` cannot be unwrapped (that code
    /// would go with the line).
    fn read(rope: &Rope, open: usize, close: usize, paren_open: &dyn Fn(usize) -> Option<usize>) -> Option<Block> {
        let mut b = Block::read_head(rope, open, close, paren_open)?;
        let rest = rope.slice(close + 1..crate::text::line_end(rope, b.close_line)).to_string();
        let rest = rest.trim();
        let fits = match b.head {
            Head::Function | Head::Skip => true,
            Head::If => rest.is_empty() || rest.starts_with("else"),
            Head::Keyword("do") => rest.starts_with("while") && rest.ends_with(';') && rest.matches(';').count() == 1,
            _ => rest.is_empty(),
        };
        if !fits {
            b.head = Head::Skip;
        }
        Some(b)
    }

    fn read_head(rope: &Rope, open: usize, close: usize, paren_open: &dyn Fn(usize) -> Option<usize>) -> Option<Block> {
        let (open_line, close_line) = (rope.char_to_line(open), rope.char_to_line(close));
        // `{` ends its line and `}` starts its line: otherwise there are no lines to keep.
        let ends_line = line_string(rope, open_line).trim_end().ends_with('{');
        if open_line == close_line || !ends_line || !only_space_before(rope, close) {
            return Some(Block { open, close, head: Head::Skip, head_line: open_line, close_line });
        }
        let mut b = Block { open, close, head: Head::Skip, head_line: open_line, close_line };
        let mut p = open;
        while p > 0 && rope.char(p - 1).is_whitespace() {
            p -= 1;
        }
        let before = if p > 0 { rope.char(p - 1) } else { '\0' };
        if before == ')' {
            let po = paren_open(p - 1)?;
            let (word, start) = word_before(rope, po);
            let (prev, _) = word_before(rope, start);
            b.head_line = rope.char_to_line(start);
            b.head = match word.as_str() {
                "if" if prev != "else" && only_space_before(rope, start) => Head::If,
                "while" | "for" if only_space_before(rope, start) => {
                    Head::Keyword(if word == "while" { "while" } else { "for" })
                }
                "if" | "while" | "for" | "switch" => Head::Skip,
                w if !w.is_empty() && is_function_head(rope, start) => Head::Function,
                _ => Head::Skip,
            };
            return Some(b);
        }
        let (word, start) = word_before(rope, p);
        match word.as_str() {
            "else" => {
                let mut q = start;
                while q > 0 && rope.char(q - 1).is_whitespace() {
                    q -= 1;
                }
                if q > 0 && rope.char(q - 1) == '}' {
                    b.head = Head::Else(q - 1);
                }
            }
            "do" if only_space_before(rope, start) => {
                // `} while (…);` closes it.
                let rest = line_string(rope, close_line);
                if rest.trim_start().starts_with('}') && rest.contains("while") && rest.trim_end().ends_with(';') {
                    b.head = Head::Keyword("do");
                    b.head_line = rope.char_to_line(start);
                }
            }
            "" if matches!(before, ';' | '{' | '}' | ':' | '\0') && only_space_before(rope, open) => {
                b.head = Head::Keyword("Block")
            }
            _ => {}
        }
        Some(b)
    }

    /// The lines between `{` and `}`, one step to the left (a line going on with a string as it is).
    fn body(&self, rope: &Rope, states: &[LexState], unit: &str) -> Option<String> {
        let (a, z) = (rope.char_to_line(self.open) + 1, self.close_line);
        let mut out = String::new();
        for (l, state) in states.iter().enumerate().take(z).skip(a) {
            let line = line_string(rope, l);
            if matches!(state, LexState::Str(_)) {
                out.push_str(&line);
                out.push('\n');
                continue;
            }
            let line = line.strip_prefix(unit).map(str::to_string).unwrap_or_else(|| {
                let n = line.chars().take(unit.chars().count()).take_while(|c| *c == ' ' || *c == '\t').count();
                line.chars().skip(n).collect()
            });
            out.push_str(&line);
            out.push('\n');
        }
        Some(out)
    }

    /// Lines `head..=close` replaced by the body.
    fn unwrap_lines(&self, rope: &Rope, states: &[LexState], unit: &str, head: usize, close: usize) -> Option<Change> {
        let text = self.body(rope, states, unit)?;
        Some(Change { from: line_start(rope, head), to: next_line(rope, close), text })
    }

    /// The `else {…}` right after this block's `}`; `Err` for an `else if` chain or a form
    /// without its own lines.
    fn else_block(&self, rope: &Rope, pairs: &[(usize, usize, char)]) -> Result<Option<Block>, ()> {
        let skip = |mut p: usize| {
            while p < rope.len_chars() && rope.char(p).is_whitespace() {
                p += 1;
            }
            p
        };
        let p = skip(self.close + 1);
        let word = |p: usize, w: &str| rope.slice(p..(p + w.len()).min(rope.len_chars())) == w;
        if !word(p, "else") {
            return Ok(None);
        }
        let q = skip(p + 4);
        if q >= rope.len_chars() || rope.char(q) != '{' {
            return Err(()); // `else if …` or `else x();`
        }
        let &(o, c, _) = pairs.iter().find(|&&(o, _, k)| k == '{' && o == q).ok_or(())?;
        let close_line = rope.char_to_line(c);
        let after = rope.slice(c + 1..crate::text::line_end(rope, close_line)).to_string();
        if !only_space_before(rope, c) || rope.char_to_line(o) == close_line || !after.trim().is_empty() {
            return Err(());
        }
        Ok(Some(Block { open: o, close: c, head: Head::Else(self.close), head_line: rope.char_to_line(o), close_line }))
    }
}

/// `name(…) {` at the start of a line outside any block: a function definition.
fn is_function_head(rope: &Rope, start: usize) -> bool {
    let line = line_string(rope, rope.char_to_line(start));
    !line.starts_with(char::is_whitespace)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Text after applying option `label` with the caret on `at`.
    fn apply(text: &str, at: &str, label: &str) -> Result<String, Vec<String>> {
        let r = Rope::from_str(text);
        let pos = r.byte_to_char(text.find(at).expect("caret text"));
        let opts = options(&r, Lang::C, pos, "    ");
        let Some((_, ch)) = opts.iter().find(|o| o.0 == label) else {
            return Err(opts.into_iter().map(|o| o.0).collect());
        };
        let mut r2 = r.clone();
        r2.remove(ch.from..ch.to);
        r2.insert(ch.from, &ch.text);
        Ok(r2.to_string())
    }

    fn labels(text: &str, at: &str) -> Vec<String> {
        let r = Rope::from_str(text);
        let pos = r.byte_to_char(text.find(at).unwrap());
        options(&r, Lang::C, pos, "    ").into_iter().map(|o| o.0).collect()
    }

    const IF: &str = "void f(void) {\n    if (x) {\n        a();\n        b();\n    }\n}\n";
    const ELSE: &str = "void f(void) {\n    if (x) {\n        a();\n    } else {\n        b();\n    }\n}\n";

    #[test]
    fn unwrap_if_keeps_the_body() {
        assert_eq!(apply(IF, "a()", "if auspacken"), Ok("void f(void) {\n    a();\n    b();\n}\n".into()));
        assert_eq!(labels(IF, "a()"), ["if auspacken"], "the function body is not offered");
    }

    #[test]
    fn else_branches() {
        assert_eq!(labels(ELSE, "a()"), ["if auspacken (else fällt weg)"]);
        assert_eq!(apply(ELSE, "a()", "if auspacken (else fällt weg)"), Ok("void f(void) {\n    a();\n}\n".into()));
        assert_eq!(labels(ELSE, "b()"), ["else entfernen", "else auspacken"]);
        assert_eq!(
            apply(ELSE, "b()", "else entfernen"),
            Ok("void f(void) {\n    if (x) {\n        a();\n    }\n}\n".into())
        );
        assert_eq!(apply(ELSE, "b()", "else auspacken"), Ok("void f(void) {\n    b();\n}\n".into()));
    }

    #[test]
    fn loops_and_blocks_innermost_first() {
        let t = "void f(void) {\n    for (i = 0; i < n; i++) {\n        while (y) {\n            a();\n        }\n    }\n    {\n        c();\n    }\n    do {\n        d();\n    } while (z);\n}\n";
        assert_eq!(labels(t, "a()"), ["while auspacken", "for auspacken"]);
        assert_eq!(
            apply(t, "a()", "for auspacken").unwrap(),
            "void f(void) {\n    while (y) {\n        a();\n    }\n    {\n        c();\n    }\n    do {\n        d();\n    } while (z);\n}\n"
        );
        assert_eq!(
            apply(t, "c()", "Block auspacken").unwrap(),
            t.replace("    {\n        c();\n    }\n", "    c();\n")
        );
        assert_eq!(
            apply(t, "d()", "do auspacken").unwrap(),
            t.replace("    do {\n        d();\n    } while (z);\n", "    d();\n")
        );
    }

    #[test]
    fn not_offered() {
        assert!(labels("void f(void) {\n    if (x) { a(); }\n}\n", "a()").is_empty(), "one line");
        let chain = "void f(void) {\n    if (x) {\n        a();\n    } else if (y) {\n        b();\n    }\n}\n";
        assert!(labels(chain, "b()").is_empty(), "else if");
        assert!(labels("void f(int k) {\n    switch (k) {\n    case 1:\n        a();\n    }\n}\n", "a()").is_empty());
        assert!(labels("struct p {\n    int x;\n};\n", "int x").is_empty());
    }

    #[test]
    fn review_a_string_continued_by_a_backslash_keeps_its_text() {
        let t = "void f(void) {\n    if (x) {\n        puts(\"a\\\n    b\");\n    }\n}\n";
        assert_eq!(apply(t, "puts", "if auspacken"), Ok("void f(void) {\n    puts(\"a\\\n    b\");\n}\n".into()));
    }

    #[test]
    fn review_a_knr_body_is_no_block() {
        let t = "int f(a)\nint a;\n{\n    if (a) {\n        g();\n    }\n    return a;\n}\n";
        assert!(labels(t, "return").is_empty(), "the function body of a K&R definition");
        assert_eq!(labels(t, "g()"), ["if auspacken"]);
    }

    #[test]
    fn review_code_after_the_closing_brace_is_not_lost() {
        assert!(labels("void f(void) {\n    while (x) {\n        a();\n    } c();\n}\n", "a()").is_empty());
        let t = "void f(void) {\n    if (x) {\n        a();\n    } else {\n        b();\n    }}\n";
        assert!(labels(t, "b()").is_empty(), "the function's brace follows");
        assert!(labels("void f(void) {\n    while (x) {\n        a();\n    } // end\n}\n", "a()").is_empty());
    }
}
