//! Text-changing commands: typing, deleting, newlines, indentation, clipboard.

use crate::Settings;
use crate::brackets;
use crate::document::{Document, Edit};
use crate::history::EditKind;
use crate::lang::{Lang, Syntax};
use crate::lexer::{LexState, Tok, lex_line};
use crate::movement::{next_word_end, prev_word_start};
use crate::selection::{Selection, Selections};
use crate::text::{indent_of, is_word_char, line_end, line_start, line_string, next_char, prev_char, visual_col};
use crate::transaction::{Assoc, Change, Transaction};
use ropey::Rope;

const PAIRS: [(char, char); 5] = [('(', ')'), ('[', ']'), ('{', '}'), ('"', '"'), ('\'', '\'')];

fn closing_of(c: char) -> Option<char> {
    PAIRS.iter().find(|p| p.0 == c).map(|p| p.1)
}

fn is_closer(c: char) -> bool {
    PAIRS.iter().any(|p| p.1 == c)
}

/// What closes `c` around a selection: the pairs plus the backtick (Markdown, shell, JS), which
/// is not paired when typed alone. Not `<`: in most languages it is a comparison.
fn surround_closer(c: char) -> Option<char> {
    closing_of(c).or((c == '`').then_some('`'))
}

/// The pair of `c` (opener or closer) is completed and stepped over automatically.
fn pairing_on(st: &Settings, c: char) -> bool {
    if c == '"' || c == '\'' { st.auto_pair_quotes } else { st.auto_pair_brackets }
}

fn del(from: usize, to: usize) -> (Change, isize, isize) {
    (Change { from, to, text: String::new() }, 0, 0)
}

fn len_of(s: &str) -> isize {
    s.chars().count() as isize
}

/// One change per selection. Offsets are relative to the change start in the new text.
pub(crate) fn per_sel(doc: &Document, mut f: impl FnMut(&Rope, Selection) -> (Change, isize, isize)) -> Edit {
    let rope = doc.rope();
    let mut changes: Vec<Change> = Vec::new();
    let mut offs = Vec::new();
    let mut last_to = 0usize;
    for s in doc.sels().ranges() {
        let (mut c, a, h) = f(rope, *s);
        // A change inside text an earlier one already replaced (two carets in one word, a caret
        // and a selection on one line) is dropped: clipped, its text would be inserted a second
        // time. Its selection stays where it was.
        if c.from < last_to && (!c.text.is_empty() || c.to <= last_to) {
            offs.push((last_to, 0, 0, 0, Some(*s)));
            changes.push(Change { from: last_to, to: last_to, text: String::new() });
            continue;
        }
        // Neighbouring carets may produce overlapping deletions: clip them.
        c.from = c.from.max(last_to);
        c.to = c.to.max(c.from);
        last_to = c.to;
        offs.push((c.from, a, h, len_of(&c.text) - (c.to - c.from) as isize, None));
        changes.push(c);
    }
    let mut delta = 0isize;
    let mut sels = Vec::with_capacity(offs.len());
    for (from, a, h, d, kept) in offs {
        if let Some(s) = kept {
            sels.push(Selection::new(map_kept(&changes, s.anchor), map_kept(&changes, s.head)));
            continue;
        }
        let base = from as isize + delta;
        sels.push(Selection::new((base + a).max(0) as usize, (base + h).max(0) as usize));
        delta += d;
    }
    let tx = Transaction::new(rope, changes);
    Edit::new(tx, Selections::new(sels, doc.sels().primary_index()))
}

/// Maps `pos` through the sorted `changes`. Inside a replaced range it keeps its offset (clipped
/// to the new text), so a caret in a word whose case changed stays where it was.
fn map_kept(changes: &[Change], pos: usize) -> usize {
    let mut delta = 0isize;
    for c in changes {
        if pos < c.from || (pos == c.from && c.from == c.to) {
            break;
        }
        let len = c.text.chars().count();
        if pos < c.to {
            return (c.from as isize + delta) as usize + (pos - c.from).min(len);
        }
        delta += len as isize - (c.to - c.from) as isize;
    }
    (pos as isize + delta) as usize
}

fn unindent_str(indent: &str, st: &Settings) -> String {
    if let Some(s) = indent.strip_suffix('\t') {
        return s.to_string();
    }
    let n = indent.chars().rev().take_while(|c| *c == ' ').count();
    if n == 0 {
        return indent.to_string();
    }
    let remove = (n - 1) % st.indent_width() + 1;
    indent[..indent.len() - remove].to_string()
}

/// The text of `pos`'s line before `pos`.
fn line_before(rope: &Rope, pos: usize) -> String {
    rope.slice(line_start(rope, rope.char_to_line(pos))..pos).to_string()
}

/// The string left open at the end of `before` (the caret's line up to the caret): its quote, and
/// whether a `\` escapes the next character. Reads only this line, so typing stays fast in big files.
fn open_quote(before: &str, lang: Lang) -> (Option<char>, bool) {
    let chars: Vec<char> = before.chars().collect();
    let (mut open, mut escaped) = (None, false);
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        match open {
            _ if escaped => escaped = false,
            // SQL and the shell's '…' take a `\` as it is.
            Some(q) if c == '\\' => escaped = !(lang.id == "sql" || (lang.id == "shellscript" && q == '\'')),
            Some(q) if c == q => open = None,
            Some(_) => {}
            None if c == '\\' => escaped = true,
            None if c == '"' => open = Some(c),
            // Rust: `'x'` is skipped, `'\` starts a character, anything else is a lifetime.
            None if c == '\'' && lang.rules.lifetimes => match (chars.get(i + 1), chars.get(i + 2)) {
                (Some('\\'), _) => open = Some(c),
                (_, Some('\'')) => i += 2,
                _ => {}
            },
            None if c == '\'' && !apostrophe(&chars[..i]) => open = Some(c),
            None => {}
        }
        i += 1;
    }
    (open, escaped)
}

/// A `'` after `before` belongs to the word there (`geht's`, `1'000`) instead of opening a string;
/// string prefixes (`f'…'`, `L'x'`) open one.
fn apostrophe(before: &[char]) -> bool {
    let word: String = before.iter().rev().take_while(|c| is_word_char(**c)).collect();
    !word.is_empty() && !(word.len() <= 2 && word.chars().all(|c| "rRbBfFuUL8".contains(c)))
}

/// Typing the quote `c` after `""`: a third one opens a `"""` string (with its end) or ends one.
fn third_quote(rope: &Rope, from: usize, before: &str, c: char) -> Option<String> {
    let (two, three) = (c.to_string().repeat(2), c.to_string().repeat(3));
    if !before.ends_with(&two) || before.ends_with(&three) {
        return None;
    }
    let inside = rope.slice(..from - 2).to_string().matches(&three).count() % 2 == 1;
    Some(if inside { c.to_string() } else { format!("{c}{three}") })
}

/// How far up the `{` of a typed `}` is looked for.
const NEAR_LINES: usize = 1000;

/// The blank start of `line` already stands where the `{` open there has its line.
fn aligned_with_open_brace(rope: &Rope, lang: Lang, line: usize, indent: &str) -> bool {
    if line == 0 {
        return false;
    }
    let list = brackets::scan_lines(rope, lang, line.saturating_sub(NEAR_LINES), line - 1, LexState::Normal);
    let mut closed = 0usize;
    for &(pos, c) in list.iter().rev() {
        if matches!(c, ')' | ']' | '}') {
            closed += 1;
        } else if closed > 0 {
            closed -= 1;
        } else {
            return c == '{' && indent_of(rope, rope.char_to_line(pos)) == indent;
        }
    }
    false
}

pub fn type_char(doc: &Document, st: &Settings, c: char) -> Edit {
    // In Rust `'` mostly starts a lifetime: no closing quote.
    let pairs = !(c == '\'' && doc.lang.rules.lifetimes) && pairing_on(st, c);
    let mut e = per_sel(doc, |rope, s| {
        let (from, to) = (s.from(), s.to());
        let prev = from.checked_sub(1).map(|i| rope.char(i));
        let next = rope.get_char(to);
        if let Some(close) = surround_closer(c).filter(|_| st.surround_selection && !s.is_empty()) {
            // The content stays selected (same direction): typing `(` again wraps it again.
            let inner = rope.slice(from..to).to_string();
            let n = len_of(&inner);
            let (a, h) = if s.is_backward() { (1 + n, 1) } else { (1, 1 + n) };
            return (Change { from, to, text: format!("{c}{inner}{close}") }, a, h);
        }
        let quote = c == '"' || c == '\'';
        let before = if quote { line_before(rope, from) } else { String::new() };
        let (open, escaped) = open_quote(&before, doc.lang);
        // Not over the closing quote after a `\`: in `"\|"` the typed `"` belongs to the text.
        if s.is_empty() && next == Some(c) && is_closer(c) && !escaped && pairing_on(st, c) {
            return (Change { from, to, text: String::new() }, 1, 1);
        }
        if s.is_empty() {
            if let Some(close) = closing_of(c).filter(|_| pairs) {
                let next_ok = next.is_none_or(|n| n.is_whitespace() || ")]};,".contains(n));
                // In an open string the quote ends it (`f"{x}|`).
                let prev_ok = !quote || (open.is_none() && prev.is_none_or(|p| !is_word_char(p) && p != '\\'));
                if next_ok && prev_ok {
                    if quote && doc.lang.rules.triple_quotes {
                        if let Some(text) = third_quote(rope, from, &before, c) {
                            return (Change { from, to, text }, 1, 1);
                        }
                    }
                    return (Change { from, to, text: format!("{c}{close}") }, 1, 1);
                }
            }
            if c == '}' {
                let line = rope.char_to_line(from);
                let ls = line_start(rope, line);
                let before = line_before(rope, from);
                let blank = before.chars().all(|ch| ch == ' ' || ch == '\t');
                if blank && !aligned_with_open_brace(rope, doc.lang, line, &before) {
                    let new_indent = unindent_str(&before, st);
                    let n = len_of(&new_indent) + 1;
                    return (Change { from: ls, to: from, text: format!("{new_indent}}}") }, n, n);
                }
            }
        }
        (Change { from, to, text: c.to_string() }, 1, 1)
    });
    e.kind = EditKind::Typing;
    e.typed = Some(c);
    e
}

pub fn insert_text(doc: &Document, text: &str) -> Edit {
    let text = text.replace("\r\n", "\n");
    let n = len_of(&text);
    per_sel(doc, |_, s| (Change { from: s.from(), to: s.to(), text: text.clone() }, n, n))
}

pub fn backspace(doc: &Document, st: &Settings) -> Edit {
    per_sel(doc, |rope, s| {
        if !s.is_empty() {
            return del(s.from(), s.to());
        }
        let pos = s.head;
        if pos == 0 {
            return del(0, 0);
        }
        let prev = rope.char(pos - 1);
        let before = line_before(rope, pos);
        if closing_of(prev).is_some() && rope.get_char(pos) == closing_of(prev) && pairing_on(st, prev) {
            if let Some(n) = closers_to_delete(rope, doc.lang, pos, &before, prev) {
                return del(pos - 1, pos + n);
            }
        }
        if !before.is_empty() && before.chars().all(|c| c == ' ') {
            let remove = (before.len() - 1) % st.indent_width() + 1;
            return del(pos - remove, pos);
        }
        // A whole character, as Delete and the caret movement see it (`e` + accent, joined emoji).
        del(prev_char(rope, pos), pos)
    })
}

/// How many closing characters go with the opening `prev` before `pos` (`(|)`, `"|"`, `"""|"""`);
/// `None` when a quote there opens nothing (`"a"|"b"`, `"\"|"`).
fn closers_to_delete(rope: &Rope, lang: Lang, pos: usize, before: &str, prev: char) -> Option<usize> {
    let quote = prev == '"' || prev == '\'';
    if !quote || (prev == '\'' && lang.rules.lifetimes) {
        return Some(1);
    }
    let opens = open_quote(before, lang).0 == Some(prev) && open_quote(&before[..before.len() - 1], lang).0.is_none();
    let three = prev.to_string().repeat(3);
    let triple = lang.rules.triple_quotes
        && before.ends_with(&three)
        && rope.slice(pos..(pos + 3).min(rope.len_chars())) == three.as_str();
    opens.then_some(if triple { 3 } else { 1 })
}

pub fn delete(doc: &Document) -> Edit {
    per_sel(doc, |rope, s| if s.is_empty() { del(s.head, next_char(rope, s.head)) } else { del(s.from(), s.to()) })
}

pub fn delete_word_left(doc: &Document) -> Edit {
    per_sel(
        doc,
        |rope, s| if s.is_empty() { del(prev_word_start(rope, s.head), s.head) } else { del(s.from(), s.to()) },
    )
}

pub fn delete_word_right(doc: &Document) -> Edit {
    per_sel(doc, |rope, s| if s.is_empty() { del(s.head, next_word_end(rope, s.head)) } else { del(s.from(), s.to()) })
}

/// What opens a block at the end of `before`, so Enter indents: `{`, `[`, `(` (not in C and C++,
/// whose calls go on as they are), else `:` for Python's and YAML's `:` and the shell's `then`, `do`,
/// `else` and `case … in`. A comment after it does not matter; in comments and strings nothing opens.
fn block_opener(before: &str, lang: Lang) -> Option<char> {
    let chars: Vec<char> = before.chars().collect();
    let (spans, _) = lex_line(lang, before, LexState::Normal);
    // The span of every char, in one pass: searching all spans per char of a long comment took
    // quadratic time on every Enter.
    let mut of = vec![None; chars.len()];
    for sp in spans.iter().rev() {
        for slot in of.iter_mut().take(sp.end).skip(sp.start) {
            *slot = Some(sp);
        }
    }
    let tok_at = |i: usize| of[i];
    let last = (0..chars.len())
        .rev()
        .find(|&i| !chars[i].is_whitespace() && tok_at(i).is_none_or(|s| s.tok != Tok::Comment))?;
    let span = tok_at(last);
    if span.is_some_and(|s| s.tok == Tok::String) {
        return None;
    }
    match chars[last] {
        c @ ('{' | '[') => Some(c),
        '(' if lang.syntax == Syntax::Code && !matches!(lang.id, "c" | "cpp") => Some('('),
        ':' if lang.indent_after_colon => Some(':'),
        _ if lang.id == "shellscript" => {
            let word: String =
                span.filter(|s| s.tok == Tok::Keyword).map(|s| chars[s.start..s.end].iter().collect())?;
            let case = word == "in" && before.trim_start().starts_with("case ");
            (case || matches!(word.as_str(), "then" | "do" | "else")).then_some(':')
        }
        _ => None,
    }
}

fn newline_change(rope: &Rope, st: &Settings, lang: Lang, from: usize, to: usize) -> (Change, isize, isize) {
    let before = line_before(rope, from);
    let indent: String = before.chars().take_while(|c| *c == ' ' || *c == '\t').collect();
    // After `target: deps` the recipe follows, and make wants it behind a tab.
    if lang.syntax == Syntax::Make && make_rule_line(&before) {
        return (Change { from, to, text: "\n\t".into() }, 2, 2);
    }
    let Some(open) = block_opener(&before, lang) else {
        let off = 1 + len_of(&indent);
        return (Change { from, to, text: format!("\n{indent}") }, off, off);
    };
    // Tabs stay tabs: Python refuses a block indented with both.
    let inner = format!("{indent}{}", crate::template::unit_at(&indent, &st.indent_unit));
    let off = 1 + len_of(&inner);
    let closed = open != ':' && rope.get_char(to) == closing_of(open);
    let text = if closed { format!("\n{inner}\n{indent}") } else { format!("\n{inner}") };
    (Change { from, to, text }, off, off)
}

/// A Makefile rule head (`all: main.o`, `%.o: %.c`), not a recipe, comment or assignment
/// (`CC := gcc`, `X ::= y`, `A = b:c`).
pub fn make_rule_line(line: &str) -> bool {
    if line.starts_with([' ', '\t', '#']) || line.trim().is_empty() {
        return false;
    }
    let Some(i) = line.find(':') else { return false };
    !line[..i].contains('=') && !line[i..].trim_start_matches(':').starts_with('=')
}

/// Recipe lines of a Makefile that start with spaces instead of a tab (1-based line numbers):
/// make stops there with "missing separator".
pub fn make_space_recipes(text: &str) -> Vec<usize> {
    let mut out = Vec::new();
    let mut in_rule = false;
    for (n, line) in text.lines().enumerate() {
        if make_rule_line(line) {
            in_rule = true;
        } else if line.starts_with(' ') && !line.trim().is_empty() && !line.trim_start().starts_with('#') {
            if in_rule {
                out.push(n + 1);
            }
        } else if !line.starts_with('\t') && !line.trim().is_empty() && !line.trim_start().starts_with('#') {
            in_rule = false;
        }
    }
    out
}

#[cfg(test)]
mod make_tests {
    use super::*;

    #[test]
    fn rule_heads_and_space_recipes() {
        for l in ["all: main.o", "%.o: %.c", "clean:", ".PHONY: all", "a b: c"] {
            assert!(make_rule_line(l), "{l}");
        }
        for l in ["CC := gcc", "X ::= y", "A = b:c", "\tgcc x.c", "# a: b", "", "  x: y"] {
            assert!(!make_rule_line(l), "{l}");
        }
        let mk = "CC = gcc\n  # Kommentar\nall: x\n    gcc x.c\n\tok\n\nX = 1\n    weiter\nclean:\n  rm x\n";
        assert_eq!(make_space_recipes(mk), vec![4, 10]);
    }
}

pub fn enter(doc: &Document, st: &Settings) -> Edit {
    per_sel(doc, |rope, s| newline_change(rope, st, doc.lang, s.from(), s.to()))
}

pub fn start_new_line(doc: &Document, st: &Settings) -> Edit {
    per_sel(doc, |rope, s| {
        let e = line_end(rope, rope.char_to_line(s.head));
        newline_change(rope, st, doc.lang, e, e)
    })
}

pub fn start_new_line_before(doc: &Document) -> Edit {
    per_sel(doc, |rope, s| {
        let line = rope.char_to_line(s.head);
        let ls = line_start(rope, line);
        let indent = indent_of(rope, line);
        let n = len_of(&indent);
        (Change { from: ls, to: ls, text: format!("{indent}\n") }, n, n)
    })
}

pub fn split_line(doc: &Document, st: &Settings) -> Edit {
    per_sel(doc, |rope, s| {
        let (c, _, _) = newline_change(rope, st, doc.lang, s.from(), s.to());
        (c, 0, 0)
    })
}

pub fn spans_lines(rope: &Rope, s: Selection) -> bool {
    rope.char_to_line(s.from()) != rope.char_to_line(s.to())
}

/// Lines touched by the selections; a selection ending at column 0 excludes that line.
pub fn selected_lines(rope: &Rope, sels: &Selections) -> Vec<usize> {
    let mut v = Vec::new();
    for s in sels.ranges() {
        let a = rope.char_to_line(s.from());
        let mut b = rope.char_to_line(s.to());
        if b > a && s.to() == line_start(rope, b) {
            b -= 1;
        }
        v.extend(a..=b);
    }
    v.sort_unstable();
    v.dedup();
    v
}

pub fn tab(doc: &Document, st: &Settings) -> Edit {
    if doc.sels().ranges().iter().any(|s| spans_lines(doc.rope(), *s)) {
        return indent_lines(doc, st);
    }
    per_sel(doc, |rope, s| {
        let text = if st.indent_unit == "\t" {
            "\t".to_string()
        } else {
            let w = st.indent_width();
            " ".repeat(w - visual_col(rope, s.from(), st.tab_width) % w)
        };
        let n = len_of(&text);
        (Change { from: s.from(), to: s.to(), text }, n, n)
    })
}

fn map_sels(doc: &Document, tx: &Transaction) -> Selections {
    doc.sels().map(|s| Selection::new(tx.map_pos(s.anchor, Assoc::Before), tx.map_pos(s.head, Assoc::Before)))
}

pub fn indent_lines(doc: &Document, st: &Settings) -> Edit {
    let rope = doc.rope();
    let lines = selected_lines(rope, doc.sels());
    let skip_blank = lines.len() > 1;
    let changes = lines
        .iter()
        .filter(|&&l| !(skip_blank && line_string(rope, l).trim().is_empty()))
        .map(|&l| {
            let ls = line_start(rope, l);
            Change { from: ls, to: ls, text: st.indent_unit.clone() }
        })
        .collect();
    let tx = Transaction::new(rope, changes);
    let sels = map_sels(doc, &tx);
    Edit::new(tx, sels)
}

pub fn unindent_lines(doc: &Document, st: &Settings) -> Edit {
    let rope = doc.rope();
    let changes = selected_lines(rope, doc.sels())
        .into_iter()
        .filter_map(|l| {
            let ls = line_start(rope, l);
            let indent = indent_of(rope, l);
            let n = if indent.starts_with('\t') {
                1
            } else {
                indent.chars().take_while(|c| *c == ' ').count().min(st.indent_width())
            };
            (n > 0).then(|| Change { from: ls, to: ls + n, text: String::new() })
        })
        .collect();
    let tx = Transaction::new(rope, changes);
    let sels = map_sels(doc, &tx);
    Edit::new(tx, sels)
}

/// As many lines as carets: each caret gets its own (whole lines end with a line break).
fn distributes(doc: &Document, text: &str, whole_line: bool) -> bool {
    let lines = if whole_line { text.strip_suffix('\n').unwrap_or(text) } else { text };
    doc.sels().len() > 1 && lines.split('\n').count() == doc.sels().len()
}

/// The chars `paste` inserts in all (to refuse a huge one before building it).
pub fn paste_len(doc: &Document, text: &str, whole_line: bool) -> usize {
    let text = text.replace("\r\n", "\n");
    let n = len_of(&text) as usize;
    if distributes(doc, &text, whole_line) {
        // One line per caret: whole lines each end with a break, else the breaks between go.
        if whole_line { n + usize::from(!text.ends_with('\n')) } else { n + 1 - doc.sels().len() }
    } else {
        n.saturating_mul(doc.sels().len())
    }
}

pub fn paste(doc: &Document, text: &str, whole_line: bool) -> Edit {
    let text = text.replace("\r\n", "\n");
    let lines = if whole_line { text.strip_suffix('\n').unwrap_or(&text) } else { &text };
    let end = if whole_line { "\n" } else { "" };
    let parts: Vec<String> = lines.split('\n').map(|l| format!("{l}{end}")).collect();
    let distribute = distributes(doc, &text, whole_line);
    let mut i = 0;
    per_sel(doc, |rope, s| {
        let piece = if distribute { parts[i].clone() } else { text.clone() };
        i += 1;
        let n = len_of(&piece);
        if whole_line && s.is_empty() {
            let ls = line_start(rope, rope.char_to_line(s.head));
            let off = (s.head - ls) as isize + n;
            (Change { from: ls, to: ls, text: piece }, off, off)
        } else {
            (Change { from: s.from(), to: s.to(), text: piece }, n, n)
        }
    })
}

pub fn copy_text(doc: &Document) -> (String, bool) {
    let rope = doc.rope();
    if doc.sels().ranges().iter().all(|s| s.is_empty()) {
        let mut out = String::new();
        for l in selected_lines(rope, doc.sels()) {
            out.push_str(&line_string(rope, l));
            out.push('\n');
        }
        (out, true)
    } else {
        let parts: Vec<String> = doc
            .sels()
            .ranges()
            .iter()
            .filter(|s| !s.is_empty())
            .map(|s| rope.slice(s.from()..s.to()).to_string())
            .collect();
        (parts.join("\n"), false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Document;
    use crate::testutil::{doc, run, st};
    use proptest::prelude::*;

    fn typed(s: &str, c: char) -> String {
        run(s, |d| Some(type_char(d, &st(), c)))
    }

    #[test]
    fn typing_basic_and_multi_caret() {
        assert_eq!(typed("fo|o", 'a'), "foa|o");
        assert_eq!(typed("|a\n|b", 'x'), "x|a\nx|b");
    }

    #[test]
    fn enter_opens_brackets_and_keeps_c_after_colon() {
        use crate::testutil::run_in;
        let enter_in = |name: &str, s: &str| run_in(name, s, |d| Some(enter(d, &st())));
        assert_eq!(enter_in("t.c", "x = [|]"), "x = [\n    |\n]");
        assert_eq!(enter_in("t.c", "case 1:|"), "case 1:\n|");
        assert_eq!(enter_in("t.c", "f(|)"), "f(\n|)", "C calls unchanged");
    }

    #[cfg(feature = "lang-python")]
    #[test]
    fn python_indents_after_a_colon() {
        use crate::testutil::run_in;
        assert_eq!(run_in("t.py", "if x:|", |d| Some(enter(d, &st()))), "if x:\n    |");
        assert_eq!(run_in("t.py", "    def f(self):  |", |d| Some(enter(d, &st()))), "    def f(self):  \n        |");
    }

    #[cfg(feature = "lang-rust")]
    #[test]
    fn rust_does_not_pair_single_quotes() {
        use crate::testutil::run_in;
        assert_eq!(run_in("t.rs", "fn f<|", |d| Some(type_char(d, &st(), '\''))), "fn f<'|");
        assert_eq!(run_in("t.rs", "x = |", |d| Some(type_char(d, &st(), '"'))), "x = \"|\"");
    }

    #[test]
    fn auto_pairs() {
        assert_eq!(typed("foo|", '('), "foo(|)");
        assert_eq!(typed("|foo", '('), "(|foo");
        assert_eq!(typed("foo(|)", ')'), "foo()|");
        assert_eq!(typed("«foo»", '('), "(«foo»)");
        assert_eq!(typed("x = |;", '"'), "x = \"|\";");
        assert_eq!(typed("\"abc|\"", '"'), "\"abc\"|");
        assert_eq!(typed("don|", '\''), "don'|");
    }

    #[test]
    fn auto_pairs_can_be_switched_off_apart() {
        let no_brackets = Settings { auto_pair_brackets: false, ..st() };
        let no_quotes = Settings { auto_pair_quotes: false, ..st() };
        let t = |s: &str, st: &Settings, c: char| run(s, |d| Some(type_char(d, st, c)));
        let bs = |s: &str, st: &Settings| run(s, |d| Some(backspace(d, st)));
        assert_eq!(t("foo|", &no_brackets, '('), "foo(|");
        assert_eq!(t("x = |", &no_brackets, '['), "x = [|");
        assert_eq!(t("f(|)", &no_brackets, ')'), "f()|)", "no stepping over a closer it did not add");
        assert_eq!(bs("(|)", &no_brackets), "|)");
        assert_eq!(t("x = |;", &no_brackets, '"'), "x = \"|\";", "quotes still pair");
        assert_eq!(t("x = |;", &no_quotes, '"'), "x = \"|;");
        assert_eq!(t("\"abc|\"", &no_quotes, '"'), "\"abc\"|\"");
        assert_eq!(bs("\"|\"", &no_quotes), "|\"");
        assert_eq!(t("foo|", &no_quotes, '('), "foo(|)", "brackets still pair");
        // Surrounding a selection is its own setting.
        assert_eq!(t("«foo»", &no_brackets, '('), "(«foo»)");
        assert_eq!(typed("{\n    |", '}'), t("{\n    |", &no_brackets, '}'), "a typed closing brace still dedents");
    }

    #[test]
    fn typing_an_opener_or_quote_surrounds_the_selection() {
        assert_eq!(typed("«foo»", '`'), "`«foo»`");
        assert_eq!(typed("x = |", '`'), "x = `|", "backticks pair only around a selection");
        assert_eq!(run("«foo»", |d| Some(type_char(d, &st(), '['))), "[«foo»]");
        // Again: the content stays selected, so wrapping twice works.
        let twice = run("«foo»", |d| Some(type_char(d, &st(), '(')));
        assert_eq!(run(&twice, |d| Some(type_char(d, &st(), '('))), "((«foo»))");
        assert_eq!(typed("«a\n  b»", '{'), "{«a\n  b»}");
        assert_eq!(typed("«a» «b»", '"'), "\"«a»\" \"«b»\"");
        assert_eq!(typed("»foo«", '('), "(»foo«)", "the selection keeps its direction");
        assert_eq!(typed("«foo»", ')'), ")|", "a closer replaces the selection");
        assert_eq!(typed("«foo»", '<'), "<|", "no angle brackets: `<` is mostly a comparison");
        let off = Settings { surround_selection: false, ..st() };
        assert_eq!(run("«foo»", |d| Some(type_char(d, &off, '('))), "(|", "setting off: typing replaces");
        let mut d = doc("«a»\n«b»");
        d.apply(type_char(&d, &st(), '[')).unwrap();
        assert_eq!(crate::testutil::show(&d), "[«a»]\n[«b»]");
        assert!(d.undo());
        assert_eq!(d.rope().to_string(), "a\nb", "one undo step");
    }

    #[test]
    fn closing_brace_dedents() {
        assert_eq!(typed("{\n    foo;\n    |", '}'), "{\n    foo;\n}|");
        assert_eq!(typed("{\n        |", '}'), "{\n    }|");
    }

    #[test]
    fn backspace_cases() {
        let bs = |s: &str| run(s, |d| Some(backspace(d, &st())));
        assert_eq!(bs("(|)"), "|");
        assert_eq!(bs("        |x"), "    |x");
        assert_eq!(bs("      |x"), "    |x");
        assert_eq!(bs("ab|c"), "a|c");
        assert_eq!(bs("a«bc»d"), "a|d");
        assert_eq!(bs("|a"), "|a");
        // Combined characters go whole, as with Delete.
        assert_eq!(bs("ae\u{301}|b"), "a|b");
        assert_eq!(bs("x\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}|"), "x|");
        assert_eq!(bs("a\n|b"), "a|b");
    }

    #[test]
    fn delete_cases() {
        assert_eq!(run("a|bc", |d| Some(delete(d))), "a|c");
        assert_eq!(run("ab|", |d| Some(delete(d))), "ab|");
        assert_eq!(run("foo bar|", |d| Some(delete_word_left(d))), "foo |");
        assert_eq!(run("|foo bar", |d| Some(delete_word_right(d))), "| bar");
    }

    #[test]
    fn overlapping_word_deletes_do_not_panic() {
        assert_eq!(run("f|o|o bar", |d| Some(delete_word_right(d))), "f| bar");
        assert_eq!(run("fo|o|o bar", |d| Some(delete_word_left(d))), "|o bar");
    }

    #[test]
    fn enter_cases() {
        let en = |s: &str| run(s, |d| Some(enter(d, &st())));
        assert_eq!(en("    foo|"), "    foo\n    |");
        assert_eq!(en("int main() {|}"), "int main() {\n    |\n}");
        assert_eq!(en("if (x) {|"), "if (x) {\n    |");
        assert_eq!(en("f(|)"), "f(\n|)");
        assert_eq!(run("fo|o", |d| Some(start_new_line(d, &st()))), "foo\n|");
        assert_eq!(run("    fo|o", |d| Some(start_new_line(d, &st()))), "    foo\n    |");
        assert_eq!(run("    fo|o", |d| Some(start_new_line_before(d))), "    |\n    foo");
        assert_eq!(run("foo|bar", |d| Some(split_line(d, &st()))), "foo|\nbar");
    }

    #[test]
    fn tab_and_unindent() {
        let tb = |s: &str| run(s, |d| Some(tab(d, &st())));
        assert_eq!(tb("|x"), "    |x");
        assert_eq!(tb("ab|"), "ab  |");
        assert_eq!(tb("«a\nb»"), "«    a\n    b»");
        assert_eq!(tb("«a\n\nb»"), "«    a\n\n    b»");
        let un = |s: &str| run(s, |d| Some(unindent_lines(d, &st())));
        assert_eq!(un("    a|"), "a|");
        assert_eq!(un("  «a\n    b»"), "«a\nb»");
        assert_eq!(un("\t\ta|"), "\ta|");
    }

    #[test]
    fn paste_cases() {
        assert_eq!(run("a|b", |d| Some(paste(d, "XY", false))), "aXY|b");
        assert_eq!(run("a|b\nc", |d| Some(paste(d, "line\n", true))), "line\na|b\nc");
        assert_eq!(run("|a\n|b", |d| Some(paste(d, "1\n2", false))), "1|a\n2|b");
        assert_eq!(run("|", |d| Some(paste(d, "a\r\nb", false))), "a\nb|");
        assert_eq!(run("«x»", |d| Some(paste(d, "line\n", true))), "line\n|");
    }

    #[test]
    fn copy_cases() {
        assert_eq!(copy_text(&doc("a«bc»d")), ("bc".to_string(), false));
        assert_eq!(copy_text(&doc("fo|o\nbar")), ("foo\n".to_string(), true));
        assert_eq!(copy_text(&doc("foo\nba|r")), ("bar\n".to_string(), true));
    }

    proptest! {
        #[test]
        fn undo_all_restores_original(text in "[a-c {}\n]{0,20}", ops in prop::collection::vec((0u8..8, 0usize..30), 0..25)) {
            let mut d = Document::new("t.c".into(), &text);
            let s = Settings::default();
            for (op, pos) in ops {
                let len = d.rope().len_chars();
                d.set_sels(Selections::caret(pos.min(len)));
                let e = match op {
                    0 => type_char(&d, &s, 'x'),
                    1 => type_char(&d, &s, '{'),
                    2 => type_char(&d, &s, '"'),
                    3 => backspace(&d, &s),
                    4 => delete(&d),
                    5 => enter(&d, &s),
                    6 => delete_word_left(&d),
                    _ => paste(&d, "p\nq", false),
                };
                d.apply(e).unwrap();
            }
            let fin = d.rope().to_string();
            while d.undo() {}
            prop_assert_eq!(d.rope().to_string(), text);
            while d.redo() {}
            prop_assert_eq!(d.rope().to_string(), fin);
        }
    }
}
