//! Find/replace inside one document.

use crate::document::{Document, Edit};
use crate::selection::{Selection, Selections};
use crate::transaction::{Assoc, Change, Transaction};
pub use regex::Regex;
use regex::RegexBuilder;
use ropey::Rope;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Query {
    pub text: String,
    pub case_sensitive: bool,
    pub whole_words: bool,
    pub regex: bool,
}

impl Query {
    pub fn compile(&self) -> Result<Option<Regex>, String> {
        if self.text.is_empty() {
            return Ok(None);
        }
        let mut pat = if self.regex { self.text.clone() } else { regex::escape(&self.text) };
        if self.whole_words {
            pat = format!(r"\b(?:{pat})\b");
        }
        RegexBuilder::new(&pat)
            .case_insensitive(!self.case_sensitive)
            .multi_line(true)
            .build()
            .map(Some)
            // Several lines with the pattern and a marker; the last one names the mistake.
            .map_err(|e| {
                let e = e.to_string();
                let last = e.lines().last().unwrap_or_default();
                format!("Ungültiger Ausdruck: {}", last.trim_start_matches("error: "))
            })
    }
}

pub const MAX_MATCHES: usize = 10_000;

pub fn find_all(rope: &Rope, re: &Regex) -> Vec<(usize, usize)> {
    let text = rope.to_string();
    let spans = re.find_iter(&text).filter(|m| !m.is_empty()).take(MAX_MATCHES).map(|m| (m.start(), m.end()));
    spans.map(|(a, b)| (rope.byte_to_char(a), rope.byte_to_char(b))).collect()
}

/// The non-ASCII characters the regex's case folding equates with ASCII letters (ſ: s, K: k).
const FOLD_TO_ASCII: [char; 2] = ['\u{17F}', '\u{212A}'];

/// `find_all` for `q` compiled to `re`. Plain text is looked up with `str::find`: without the
/// regex crate's perf features (+65 KB) its engine reads ~30 MB/s, 120 ms for 200 000 lines.
pub fn find_query(rope: &Rope, q: &Query, re: &Regex) -> Vec<(usize, usize)> {
    let text = rope.to_string();
    match plain_spans(&text, q, re) {
        Some(spans) => spans.into_iter().map(|(a, b)| (rope.byte_to_char(a), rope.byte_to_char(b))).collect(),
        None => find_all(rope, re),
    }
}

/// Byte spans of `q` in `text` as the regex finds them; `None` where that needs the regex.
fn plain_spans(text: &str, q: &Query, re: &Regex) -> Option<Vec<(usize, usize)>> {
    if q.regex || q.text.is_empty() {
        return None;
    }
    let lower;
    let (hay, needle) = if q.case_sensitive {
        (text, q.text.clone())
    } else {
        // ASCII lowercase keeps every byte offset; other folds would need the regex.
        if !q.text.is_ascii() || FOLD_TO_ASCII.iter().any(|c| text.contains(*c)) {
            return None;
        }
        lower = text.to_ascii_lowercase();
        (lower.as_str(), q.text.to_ascii_lowercase())
    };
    let (mut out, mut pos) = (Vec::new(), 0);
    while out.len() < MAX_MATCHES {
        let Some(i) = hay[pos..].find(&needle) else { break };
        let (a, b) = (pos + i, pos + i + needle.len());
        // Whole words: the regex decides on the match and the character after it.
        let end = b + text[b..].chars().next().map_or(0, char::len_utf8);
        if !q.whole_words || re.find_at(&text[..end], a).is_some_and(|m| (m.start(), m.end()) == (a, b)) {
            out.push((a, b));
            pos = b;
        } else {
            pos = a + text[a..].chars().next().map_or(1, char::len_utf8);
        }
    }
    Some(out)
}

pub fn next_index(matches: &[(usize, usize)], pos: usize, forward: bool) -> Option<usize> {
    if matches.is_empty() {
        return None;
    }
    if forward {
        matches.iter().position(|m| m.0 >= pos).or(Some(0))
    } else {
        matches.iter().rposition(|m| m.0 < pos).or(Some(matches.len() - 1))
    }
}

/// `replacement` for the regex crate, read as in JetBrains: `$1a` is group 1 and `a`, `$12` with
/// one group is group 1 and `2`; `\n` `\t` are a line break and a tab, `\\` and `\$` the characters.
/// A group that `re` does not have stays as typed (`$HOME`): the crate would drop it.
pub fn template(re: &Regex, replacement: &str) -> String {
    let mut out = String::new();
    let mut rest = replacement;
    while let Some(i) = rest.find(['$', '\\']) {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let escape = [("$$", "$$"), ("\\$", "$$"), ("\\\\", "\\"), ("\\n", "\n"), ("\\t", "\t")];
        if let Some((from, to)) = escape.iter().find(|(from, _)| rest.starts_with(from)) {
            out.push_str(to);
            rest = &rest[from.len()..];
        } else if let Some((name, len)) = group(re, rest) {
            out.push_str(&format!("${{{name}}}"));
            rest = &rest[len..];
        } else {
            out.push_str(if rest.starts_with('$') { "$$" } else { "\\" });
            rest = &rest[1..];
        }
    }
    out + rest
}

/// The group of `re` that `s` starts with (`$1`, `$name`, `${name}`) and the bytes it takes.
fn group<'a>(re: &Regex, s: &'a str) -> Option<(&'a str, usize)> {
    let exists = |n: &str| match n.parse::<usize>() {
        Ok(i) => i < re.captures_len(),
        Err(_) => re.capture_names().flatten().any(|g| g == n),
    };
    let s = s.strip_prefix('$')?;
    if let Some(n) = s.strip_prefix('{').and_then(|r| r.split_once('}')).map(|(n, _)| n) {
        return exists(n).then_some((n, n.len() + 3));
    }
    let end = |part: fn(char) -> bool| s.find(|c| !part(c)).unwrap_or(s.len());
    let (word, digits) = (end(|c| c.is_ascii_alphanumeric() || c == '_'), end(|c| c.is_ascii_digit()));
    let ends = if digits > 0 { (1..=digits).rev() } else { (word.max(1)..=word).rev() };
    ends.map(|e| &s[..e]).find(|n| exists(n)).map(|n| (n, n.len() + 1))
}

pub fn expand(re: &Regex, hay: &str, replacement: &str, regex: bool) -> String {
    if !regex {
        return replacement.to_string();
    }
    let mut dst = String::new();
    if let Some(caps) = re.captures(hay) {
        caps.expand(&template(re, replacement), &mut dst);
    }
    dst
}

/// The replacement for the match at `range`, with groups taken where the match really is: `\B`,
/// `^` or `$` at its edges need the surrounding text.
fn expand_at(rope: &Rope, range: (usize, usize), re: &Regex, replacement: &str, regex: bool) -> String {
    let hay = rope.slice(range.0..range.1).to_string();
    if regex {
        let full = rope.to_string();
        let (a, b) = (rope.char_to_byte(range.0), rope.char_to_byte(range.1));
        if let Some(caps) = re.captures_at(&full, a) {
            if caps.get(0).is_some_and(|m| (m.start(), m.end()) == (a, b)) {
                let mut dst = String::new();
                caps.expand(&template(re, replacement), &mut dst);
                return dst;
            }
        }
    }
    expand(re, &hay, replacement, regex)
}

pub fn replace_one(doc: &Document, range: (usize, usize), re: &Regex, replacement: &str, regex: bool) -> Option<Edit> {
    let rope = doc.rope();
    if range.1 > rope.len_chars() || range.0 >= range.1 {
        return None;
    }
    let text = expand_at(rope, range, re, replacement, regex);
    let end = range.0 + text.chars().count();
    let tx = Transaction::new(rope, vec![Change { from: range.0, to: range.1, text }]);
    Some(Edit::new(tx, Selections::caret(end)))
}

pub fn replace_all(doc: &Document, re: &Regex, replacement: &str, regex: bool) -> Option<Edit> {
    let rope = doc.rope();
    let text = rope.to_string();
    // Plain text goes in as typed: only a regex replacement is a template.
    let replacement = &if regex { template(re, replacement) } else { replacement.to_string() };
    let changes: Vec<Change> = re
        .captures_iter(&text)
        .filter_map(|caps| {
            let m = caps.get(0)?;
            if m.is_empty() {
                return None;
            }
            let mut dst = String::new();
            if regex {
                caps.expand(replacement, &mut dst);
            } else {
                dst = replacement.to_string();
            }
            Some(Change { from: rope.byte_to_char(m.start()), to: rope.byte_to_char(m.end()), text: dst })
        })
        .collect();
    if changes.is_empty() {
        return None;
    }
    let tx = Transaction::new(rope, changes);
    let sels = doc.sels().map(|s| Selection::caret(tx.map_pos(s.head, Assoc::After)));
    Some(Edit::new(tx, sels))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{doc, run};

    fn q(text: &str) -> Query {
        Query { text: text.into(), ..Default::default() }
    }

    #[test]
    fn case_and_words() {
        let r = Rope::from_str("Foo foo foobar");
        assert_eq!(find_all(&r, &q("foo").compile().unwrap().unwrap()).len(), 3);
        let cs = Query { case_sensitive: true, ..q("foo") };
        assert_eq!(find_all(&r, &cs.compile().unwrap().unwrap()), vec![(4, 7), (8, 11)]);
        let ww = Query { whole_words: true, ..q("foo") };
        assert_eq!(find_all(&r, &ww.compile().unwrap().unwrap()), vec![(0, 3), (4, 7)]);
    }

    #[test]
    fn literal_escapes_and_invalid_regex() {
        let r = Rope::from_str("a.b axb");
        assert_eq!(find_all(&r, &q("a.b").compile().unwrap().unwrap()), vec![(0, 3)]);
        assert!(Query { regex: true, ..q("(") }.compile().is_err());
        assert!(q("").compile().unwrap().is_none());
    }

    #[test]
    fn unicode_positions_are_chars() {
        let r = Rope::from_str("äöü x");
        assert_eq!(find_all(&r, &q("x").compile().unwrap().unwrap()), vec![(4, 5)]);
    }

    #[test]
    fn only_kelvin_and_long_s_fold_to_ascii() {
        let re = Query { regex: true, ..q("^[a-z]$") }.compile().unwrap().unwrap();
        let odd: Vec<char> =
            (0x80..=0x10FFFF).filter_map(char::from_u32).filter(|c| re.is_match(c.encode_utf8(&mut [0; 4]))).collect();
        assert_eq!(odd, FOLD_TO_ASCII);
    }

    proptest::proptest! {
        #[test]
        fn plain_text_finds_what_the_regex_finds(
            hay in proptest::collection::vec(
                proptest::sample::select(vec!["a", "A", "b", "ab", "AB", " ", "_", "\n", "ä", "Ä", "s", "ſ", "K", "\u{212A}", "aa"]),
                0..30,
            ),
            needle in proptest::sample::select(vec!["a", "ab", "aB", "a a", "aa", "ä", "s", "k", "_a", "b\na"]),
            case_sensitive: bool,
            whole_words: bool,
        ) {
            let r = Rope::from_str(&hay.concat());
            let query = Query { text: needle.into(), case_sensitive, whole_words, regex: false };
            let re = query.compile().unwrap().unwrap();
            proptest::prop_assert_eq!(find_query(&r, &query, &re), find_all(&r, &re));
        }
    }

    #[test]
    fn next_index_wraps() {
        let m = [(2, 3), (8, 9)];
        assert_eq!(next_index(&m, 0, true), Some(0));
        assert_eq!(next_index(&m, 3, true), Some(1));
        assert_eq!(next_index(&m, 9, true), Some(0));
        assert_eq!(next_index(&m, 2, false), Some(1));
        assert_eq!(next_index(&[], 0, true), None);
    }

    #[test]
    fn replace_all_with_groups() {
        let re = Query { regex: true, ..q("f(o+)") }.compile().unwrap().unwrap();
        assert_eq!(run("foo fooo|", |d| replace_all(d, &re, "$1", true)), "oo ooo|");
        let re = q("$").compile().unwrap().unwrap();
        assert_eq!(run("a$b|", |d| replace_all(d, &re, "$1", false)), "a$1b|");
        // Without regex the text goes in as typed, like `replace_one`.
        assert_eq!(run("a$b|", |d| replace_all(d, &re, "$1y", false)), "a$1yb|");
    }

    #[test]
    fn review_a_group_number_followed_by_a_word_char_keeps_both() {
        let re = Query { regex: true, ..q("(\\w+)=(\\d)") }.compile().unwrap().unwrap();
        assert_eq!(run("x=1 y=2|", |d| replace_all(d, &re, "$1_old=$2a", true)), "x_old=1a y_old=2a|");
        assert_eq!(run("k=5|", |d| replace_all(d, &re, "$1a $$1a ${2}b $12 $", true)), "ka $1a 5b k2 $|");
        let d = doc("|k=5");
        let mut d2 = doc("|k=5");
        d2.apply(replace_one(&d, (0, 3), &re, "$1x$2", true).unwrap()).unwrap();
        assert_eq!(d2.rope().to_string(), "kx5");
    }

    #[test]
    fn replace_one_puts_caret_after() {
        let re = q("ab").compile().unwrap().unwrap();
        let d = doc("|ab ab");
        let mut d2 = doc("|ab ab");
        d2.apply(replace_one(&d, (3, 5), &re, "XYZ", false).unwrap()).unwrap();
        assert_eq!(crate::testutil::show(&d2), "ab XYZ|");
    }

    #[test]
    fn replace_one_expands_in_context() {
        // `\B` after the match only holds in the full text, not in the cut-out "o".
        let re = Query { regex: true, ..q("o\\B") }.compile().unwrap().unwrap();
        let d = doc("|foo bar");
        let mut d2 = doc("|foo bar");
        d2.apply(replace_one(&d, (1, 2), &re, "0", true).unwrap()).unwrap();
        assert_eq!(d2.rope().to_string(), "f0o bar");
    }

    #[test]
    fn replacement_escapes_and_unknown_groups() {
        let re = Query { regex: true, ..q("(?P<k>\\w+), ") }.compile().unwrap().unwrap();
        let all = |repl: &str| run("a, |", |d| replace_all(d, &re, repl, true));
        assert_eq!(all(r"$1,\n"), "a,\n|");
        assert_eq!(all(r"\t$1"), "\ta|");
        assert_eq!(all(r"$1\\n\$1"), "a\\n$1|", "an escaped backslash and dollar");
        assert_eq!(all(r"\d\"), "\\d\\|", "other escapes stay as typed");
        assert_eq!(all("${k}x$k"), "axa|");
        assert_eq!(all("$HOME/$2/${no}$"), "$HOME/$2/${no}$|", "no such group: the text stays");
        assert_eq!(all("$ä$"), "$ä$|");
        // Without regex nothing is special.
        assert_eq!(run("a, |", |d| replace_all(d, &re, r"\n$1", false)), "\\n$1|");
    }

    #[test]
    fn regex_errors_name_the_mistake() {
        let e = Query { regex: true, ..q("foo(") }.compile().unwrap_err();
        assert_eq!(e, "Ungültiger Ausdruck: unclosed group");
        let e = Query { regex: true, ..q("(?=x)") }.compile().unwrap_err();
        assert!(e.contains("look-ahead") && !e.contains('\n'), "{e}");
    }
}
