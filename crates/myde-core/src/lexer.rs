//! Small line-based lexer for highlighting (C first). LSP semantic tokens refine it later.

use crate::text::{is_word_char, line_string};
use ropey::Rope;
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    C,
    Plain,
}

impl Lang {
    pub fn from_path(path: &Path) -> Lang {
        match path.extension().and_then(|e| e.to_str()) {
            Some("c" | "h") => Lang::C,
            _ => Lang::Plain,
        }
    }
    pub fn line_comment(&self) -> Option<&'static str> {
        match self {
            Lang::C => Some("//"),
            Lang::Plain => None,
        }
    }
    pub fn block_comment(&self) -> Option<(&'static str, &'static str)> {
        match self {
            Lang::C => Some(("/*", "*/")),
            Lang::Plain => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tok {
    Keyword,
    Type,
    Function,
    Ident,
    Number,
    String,
    Comment,
    Preproc,
    Punct,
    Text,
}

/// Color categories from semantic tokens (language server) on top of the lexer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sem {
    Function,
    Macro,
    Type,
    Field,
    EnumMember,
    GlobalVar,
    /// Code disabled by the preprocessor (`#if 0`).
    Inactive,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
    pub tok: Tok,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum LexState {
    #[default]
    Normal,
    BlockComment,
    Preproc,
}

const KEYWORDS: &[&str] = &[
    "auto",
    "break",
    "case",
    "const",
    "continue",
    "default",
    "do",
    "else",
    "enum",
    "extern",
    "for",
    "goto",
    "if",
    "inline",
    "register",
    "restrict",
    "return",
    "sizeof",
    "static",
    "struct",
    "switch",
    "typedef",
    "union",
    "volatile",
    "while",
    "_Alignas",
    "_Alignof",
    "_Atomic",
    "_Generic",
    "_Noreturn",
    "_Static_assert",
    "_Thread_local",
    "alignas",
    "alignof",
    "constexpr",
    "false",
    "nullptr",
    "static_assert",
    "thread_local",
    "true",
    "typeof",
    "NULL",
    "EOF",
];
const TYPES: &[&str] = &[
    "void",
    "char",
    "short",
    "int",
    "long",
    "float",
    "double",
    "signed",
    "unsigned",
    "bool",
    "_Bool",
    "_Complex",
    "size_t",
    "ssize_t",
    "ptrdiff_t",
    "intptr_t",
    "uintptr_t",
    "int8_t",
    "int16_t",
    "int32_t",
    "int64_t",
    "uint8_t",
    "uint16_t",
    "uint32_t",
    "uint64_t",
    "FILE",
];

fn find_seq(chars: &[char], from: usize, a: char, b: char) -> Option<usize> {
    (from..chars.len().saturating_sub(1)).find(|&i| chars[i] == a && chars[i + 1] == b)
}

fn ends_with_backslash(chars: &[char]) -> bool {
    chars.iter().rev().find(|c| !c.is_whitespace()) == Some(&'\\')
}

fn scan_string(chars: &[char], start: usize, quote: char) -> usize {
    let mut j = start + 1;
    while j < chars.len() {
        match chars[j] {
            '\\' => j += 2,
            c if c == quote => return j + 1,
            _ => j += 1,
        }
    }
    chars.len()
}

pub fn lex_line(lang: Lang, line: &str, state: LexState) -> (Vec<Span>, LexState) {
    let chars: Vec<char> = line.chars().collect();
    let n = chars.len();
    let mut spans = Vec::new();
    if lang == Lang::Plain {
        if n > 0 {
            spans.push(Span { start: 0, end: n, tok: Tok::Text });
        }
        return (spans, LexState::Normal);
    }
    let mut i = 0;
    let mut preproc = false;
    match state {
        LexState::BlockComment => match find_seq(&chars, 0, '*', '/') {
            Some(e) => {
                spans.push(Span { start: 0, end: e + 2, tok: Tok::Comment });
                i = e + 2;
            }
            None => {
                if n > 0 {
                    spans.push(Span { start: 0, end: n, tok: Tok::Comment });
                }
                return (spans, LexState::BlockComment);
            }
        },
        LexState::Preproc => {
            if n > 0 {
                spans.push(Span { start: 0, end: n, tok: Tok::Preproc });
            }
            let next = if ends_with_backslash(&chars) { LexState::Preproc } else { LexState::Normal };
            return (spans, next);
        }
        LexState::Normal => {}
    }
    while i < n {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        if c.is_whitespace() {
            i += 1;
        } else if c == '/' && next == Some('/') {
            spans.push(Span { start: i, end: n, tok: Tok::Comment });
            i = n;
        } else if c == '/' && next == Some('*') {
            match find_seq(&chars, i + 2, '*', '/') {
                Some(e) => {
                    spans.push(Span { start: i, end: e + 2, tok: Tok::Comment });
                    i = e + 2;
                }
                None => {
                    spans.push(Span { start: i, end: n, tok: Tok::Comment });
                    return (spans, LexState::BlockComment);
                }
            }
        } else if c == '#' && chars[..i].iter().all(|c| c.is_whitespace()) {
            let mut j = i + 1;
            while j < n && chars[j].is_whitespace() {
                j += 1;
            }
            let word_start = j;
            while j < n && is_word_char(chars[j]) {
                j += 1;
            }
            let directive: String = chars[word_start..j].iter().collect();
            spans.push(Span { start: i, end: j, tok: Tok::Preproc });
            preproc = true;
            i = j;
            if directive == "include" {
                while i < n && chars[i].is_whitespace() {
                    i += 1;
                }
                if i < n && chars[i] == '<' {
                    let end = chars[i..].iter().position(|&c| c == '>').map_or(n, |p| i + p + 1);
                    spans.push(Span { start: i, end, tok: Tok::String });
                    i = end;
                }
            }
        } else if c == '"' || c == '\'' {
            let j = scan_string(&chars, i, c);
            spans.push(Span { start: i, end: j, tok: Tok::String });
            i = j;
        } else if c.is_ascii_digit() || (c == '.' && next.is_some_and(|d| d.is_ascii_digit())) {
            let mut j = i + 1;
            while j < n {
                let d = chars[j];
                let exp_sign = (d == '+' || d == '-') && matches!(chars[j - 1], 'e' | 'E' | 'p' | 'P');
                if d.is_ascii_alphanumeric() || d == '.' || d == '_' || exp_sign {
                    j += 1;
                } else {
                    break;
                }
            }
            spans.push(Span { start: i, end: j, tok: Tok::Number });
            i = j;
        } else if is_word_char(c) {
            let mut j = i;
            while j < n && is_word_char(chars[j]) {
                j += 1;
            }
            let word: String = chars[i..j].iter().collect();
            let mut k = j;
            while k < n && chars[k] == ' ' {
                k += 1;
            }
            let tok = if KEYWORDS.contains(&word.as_str()) {
                Tok::Keyword
            } else if TYPES.contains(&word.as_str()) {
                Tok::Type
            } else if chars.get(k) == Some(&'(') {
                Tok::Function
            } else {
                Tok::Ident
            };
            spans.push(Span { start: i, end: j, tok });
            i = j;
        } else {
            spans.push(Span { start: i, end: i + 1, tok: Tok::Punct });
            i += 1;
        }
    }
    let next = if preproc && ends_with_backslash(&chars) { LexState::Preproc } else { LexState::Normal };
    (spans, next)
}

/// Caches the lexer state at the start of each line.
pub struct Highlighter {
    lang: Lang,
    states: Vec<LexState>,
}

impl Highlighter {
    pub fn new(lang: Lang) -> Self {
        Self { lang, states: vec![LexState::Normal] }
    }

    /// Line `line` changed: states of later lines are stale.
    pub fn invalidate_from(&mut self, line: usize) {
        self.states.truncate(line + 1);
    }

    /// Lexer state at the start of `line` (computed incrementally and cached).
    pub fn state_at(&mut self, rope: &Rope, line: usize) -> LexState {
        while self.states.len() <= line {
            let l = self.states.len() - 1;
            let (_, st) = lex_line(self.lang, &line_string(rope, l), self.states[l]);
            self.states.push(st);
        }
        self.states[line]
    }

    pub fn line_spans(&mut self, rope: &Rope, line: usize) -> Vec<Span> {
        let state = self.state_at(rope, line);
        lex_line(self.lang, &line_string(rope, line), state).0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn toks(line: &str) -> Vec<(String, Tok)> {
        let chars: Vec<char> = line.chars().collect();
        lex_line(Lang::C, line, LexState::Normal)
            .0
            .into_iter()
            .filter(|s| s.tok != Tok::Punct)
            .map(|s| (chars[s.start..s.end].iter().collect(), s.tok))
            .collect()
    }

    fn t(s: &str, tok: Tok) -> (String, Tok) {
        (s.to_string(), tok)
    }

    #[test]
    fn basic_tokens() {
        assert_eq!(
            toks("int x = 42; // hi"),
            vec![t("int", Tok::Type), t("x", Tok::Ident), t("42", Tok::Number), t("// hi", Tok::Comment)]
        );
    }

    #[test]
    fn keywords_functions_strings() {
        assert_eq!(
            toks(r#"return printf("a\"b", 'c');"#),
            vec![
                t("return", Tok::Keyword),
                t("printf", Tok::Function),
                t(r#""a\"b""#, Tok::String),
                t("'c'", Tok::String)
            ]
        );
    }

    #[test]
    fn preprocessor_include() {
        assert_eq!(toks("#include <stdio.h>"), vec![t("#include", Tok::Preproc), t("<stdio.h>", Tok::String)]);
        assert_eq!(
            toks("  # define N 10"),
            vec![t("# define", Tok::Preproc), t("N", Tok::Ident), t("10", Tok::Number)]
        );
    }

    #[test]
    fn block_comment_across_lines() {
        let rope = Rope::from_str("a /* b\nc */ d\ne");
        let mut h = Highlighter::new(Lang::C);
        let l1 = h.line_spans(&rope, 1);
        assert_eq!((l1[0].start, l1[0].end, l1[0].tok), (0, 4, Tok::Comment));
        assert_eq!(l1.last().unwrap().tok, Tok::Ident);
        assert_eq!(h.line_spans(&rope, 2)[0].tok, Tok::Ident);
    }

    #[test]
    fn preproc_continuation() {
        let rope = Rope::from_str("#define X \\\n  1\nint");
        let mut h = Highlighter::new(Lang::C);
        assert_eq!(h.line_spans(&rope, 1)[0].tok, Tok::Preproc);
        assert_eq!(h.line_spans(&rope, 2)[0].tok, Tok::Type);
    }

    #[test]
    fn invalidate_recomputes() {
        let mut rope = Rope::from_str("x\ny");
        let mut h = Highlighter::new(Lang::C);
        assert_eq!(h.line_spans(&rope, 1)[0].tok, Tok::Ident);
        rope.insert(0, "/*");
        h.invalidate_from(0);
        assert_eq!(h.line_spans(&rope, 1)[0].tok, Tok::Comment);
    }

    #[test]
    fn lang_from_path() {
        assert_eq!(Lang::from_path(Path::new("a/b.h")), Lang::C);
        assert_eq!(Lang::from_path(Path::new("notes.md")), Lang::Plain);
        assert_eq!(Lang::C.line_comment(), Some("//"));
    }
}
