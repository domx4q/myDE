//! Surround With (Spec 13.2): whole lines wrapped in `if`, a loop, a block, `#if 0` or a
//! comment, as a template whose fields are the condition or name.

use crate::template::{Parsed, parse};
use crate::text::{indent_of, line_end, line_start, line_string};
use ropey::Rope;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    If,
    IfElse,
    While,
    DoWhile,
    For,
    Block,
    IfZero,
    IfDef,
    Comment,
}

/// The menu: kind and name, in the order of their digits 1–9.
pub const KINDS: [(Kind, &str); 9] = [
    (Kind::If, "if"),
    (Kind::IfElse, "if / else"),
    (Kind::While, "while"),
    (Kind::DoWhile, "do / while"),
    (Kind::For, "for"),
    (Kind::Block, "{ }"),
    (Kind::IfZero, "#if 0"),
    (Kind::IfDef, "#ifdef"),
    (Kind::Comment, "/* */"),
];

/// Replaces lines `first..=last` (from the start of `first` to the end of `last`, line break
/// kept): the range and the template that goes there. `unit` is one indentation step.
pub fn surround(rope: &Rope, first: usize, last: usize, kind: Kind, unit: &str) -> (usize, usize, Parsed) {
    let lines: Vec<String> = (first..=last).map(|l| line_string(rope, l)).collect();
    // The head stands where the first non-blank line starts.
    let indent = (first..=last)
        .find(|&l| !line_string(rope, l).trim().is_empty())
        .map_or_else(String::new, |l| indent_of(rope, l));
    let esc = |s: &str| s.replace('$', "$$");
    let raw = lines.iter().map(|l| esc(l)).collect::<Vec<_>>().join("\n");
    // A line going on with a string (after a `\`) keeps its text.
    let states = crate::lexer::line_states(crate::Lang::C, rope);
    let inner = lines
        .iter()
        .zip(first..)
        .map(|(l, k)| {
            if l.trim().is_empty() || matches!(states[k], crate::lexer::LexState::Str(_)) {
                esc(l)
            } else {
                format!("{unit}{}", esc(l))
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    let i = esc(&indent);
    let body = match kind {
        Kind::If => format!("{i}if ($c:bedingung$) {{\n{inner}\n{i}}}"),
        Kind::IfElse => format!("{i}if ($c:bedingung$) {{\n{inner}\n{i}}} else {{\n{i}{unit}$END$\n{i}}}"),
        Kind::While => format!("{i}while ($c:bedingung$) {{\n{inner}\n{i}}}"),
        Kind::DoWhile => format!("{i}do {{\n{inner}\n{i}}} while ($c:bedingung$);"),
        Kind::For => format!("{i}for ($f:int i = 0; i < n; i++$) {{\n{inner}\n{i}}}"),
        Kind::Block => format!("{i}{{\n{inner}\n{i}}}"),
        Kind::IfZero => format!("#if 0\n{raw}\n#endif"),
        Kind::IfDef => format!("#ifdef $n:NAME$\n{raw}\n#endif"),
        Kind::Comment => format!("{i}/*\n{raw}\n{i}*/"),
    };
    let parsed = parse(&body).expect("escaped body parses");
    (line_start(rope, first), line_end(rope, last), parsed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wrap(text: &str, first: usize, last: usize, kind: Kind, unit: &str) -> (String, Vec<String>) {
        let r = Rope::from_str(text);
        let (a, b, p) = surround(&r, first, last, kind, unit);
        let mut out = r.clone();
        out.remove(a..b);
        out.insert(a, &p.text);
        let chars: Vec<char> = p.text.chars().collect();
        let fields = p.fields.iter().map(|f| chars[f[0].0..f[0].1].iter().collect()).collect();
        (out.to_string(), fields)
    }

    const F: &str = "int f(void) {\n    a();\n\n    b($x);\n}\n";

    #[test]
    fn if_indents_the_body_and_asks_for_the_condition() {
        let (t, fields) = wrap(F, 1, 3, Kind::If, "    ");
        assert_eq!(t, "int f(void) {\n    if (bedingung) {\n        a();\n\n        b($x);\n    }\n}\n");
        assert_eq!(fields, ["bedingung"]);
    }

    #[test]
    fn if_else_ends_in_the_else_branch() {
        let r = Rope::from_str(F);
        let (_, _, p) = surround(&r, 1, 1, Kind::IfElse, "    ");
        assert_eq!(p.text, "    if (bedingung) {\n        a();\n    } else {\n        \n    }");
        assert_eq!(p.end, Some(p.text.find("} else {\n").unwrap() + 9 + 8));
    }

    #[test]
    fn loops_blocks_and_tabs() {
        assert_eq!(wrap("\tx();\n", 0, 0, Kind::DoWhile, "\t").0, "\tdo {\n\t\tx();\n\t} while (bedingung);\n");
        assert_eq!(wrap("x();\n", 0, 0, Kind::For, "  ").1, ["int i = 0; i < n; i++"]);
        assert_eq!(wrap("x();\n", 0, 0, Kind::Block, "  ").0, "{\n  x();\n}\n");
        assert_eq!(wrap("x();\n", 0, 0, Kind::While, "  ").0, "while (bedingung) {\n  x();\n}\n");
    }

    #[test]
    fn review_a_string_continued_by_a_backslash_keeps_its_text() {
        let t = "    puts(\"a\\\nb\");\n";
        assert_eq!(wrap(t, 0, 1, Kind::Block, "    ").0, "    {\n        puts(\"a\\\nb\");\n    }\n");
    }

    #[test]
    fn preprocessor_and_comment_keep_the_lines() {
        assert_eq!(wrap(F, 1, 1, Kind::IfZero, "    ").0, "int f(void) {\n#if 0\n    a();\n#endif\n\n    b($x);\n}\n");
        let (t, fields) = wrap(F, 1, 1, Kind::IfDef, "    ");
        assert_eq!(t, "int f(void) {\n#ifdef NAME\n    a();\n#endif\n\n    b($x);\n}\n");
        assert_eq!(fields, ["NAME"]);
        assert_eq!(
            wrap(F, 1, 1, Kind::Comment, "    ").0,
            "int f(void) {\n    /*\n    a();\n    */\n\n    b($x);\n}\n"
        );
    }
}
