//! `TODO` and `FIXME` in comments (Spec 14.5).

use crate::Lang;
use crate::lexer::{LexState, Tok, lex_line};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Todo {
    pub line: usize,
    /// Char column of the word.
    pub col: usize,
    /// From the word to the end of the comment on that line.
    pub text: String,
}

const WORDS: [&str; 2] = ["TODO", "FIXME"];

/// Char column of the first `TODO`/`FIXME` (a whole word) in `chars`.
pub fn word_at(chars: &[char]) -> Option<usize> {
    let part = |c: char| c.is_alphanumeric() || c == '_';
    (0..chars.len()).find(|&i| {
        (i == 0 || !part(chars[i - 1]))
            && WORDS.iter().any(|w| {
                let n = w.chars().count();
                chars.len() >= i + n
                    && chars[i..i + n].iter().copied().eq(w.chars())
                    && chars.get(i + n).is_none_or(|&c| !part(c))
            })
    })
}

/// Every comment of `text` with one of the words, the first per comment piece and line.
pub fn find(text: &str, lang: Lang) -> Vec<Todo> {
    let mut out = Vec::new();
    let mut state = LexState::Normal;
    for (n, line) in text.lines().enumerate() {
        let (spans, next) = lex_line(lang, line, state);
        state = next;
        let chars: Vec<char> = line.chars().collect();
        for s in spans.iter().filter(|s| s.tok == Tok::Comment) {
            let Some(at) = word_at(&chars[s.start..s.end]) else { continue };
            let rest: String = chars[s.start + at..s.end].iter().collect();
            let text = rest.trim_end().trim_end_matches("*/").trim_end().to_string();
            out.push(Todo { line: n, col: s.start + at, text });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(s: &str) -> Option<usize> {
        word_at(&s.chars().collect::<Vec<_>>())
    }

    #[test]
    fn whole_upper_case_words_only() {
        assert_eq!(w("// TODO: x"), Some(3));
        assert_eq!(w("/* FIXME */"), Some(3));
        assert_eq!(w("// todo"), None);
        assert_eq!(w("// TODOS"), None);
        assert_eq!(w("// MY_TODO"), None);
        assert_eq!(w("// ä TODO"), Some(5));
    }

    #[test]
    fn found_in_comments_not_in_code_or_strings() {
        let text = "int TODO = 1; // TODO: Grenze prüfen\nputs(\"FIXME\");\n/* mehrzeilig\n   FIXME: Speicher frei */\n# TODO kein C\n";
        let found = find(text, Lang::C);
        assert_eq!(
            found,
            [
                Todo { line: 0, col: 17, text: "TODO: Grenze prüfen".into() },
                Todo { line: 3, col: 3, text: "FIXME: Speicher frei".into() },
            ]
        );
    }
}
