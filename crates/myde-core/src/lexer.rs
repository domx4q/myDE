//! Small line-based lexer for highlighting (C first). LSP semantic tokens refine it later.

pub use crate::lang::Lang;
use crate::lang::Syntax;
use crate::text::{is_word_char, line_string};
use ropey::Rope;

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
    /// A `//` comment that a `\` at the end of its line carries on (C, C++).
    LineComment,
    Preproc,
    /// Inside a string that continues on the next line.
    Str(StrEnd),
    /// Inside a Markdown code block.
    Fence,
}

/// How an open string ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StrEnd {
    /// `"` (with `\` escapes).
    Double,
    /// Three quotes (`"""` or `'''`).
    Triple(char),
    /// A backtick (no escapes).
    Backtick,
    /// A double quote followed by this many `#` (Rust raw string).
    Raw(u8),
    /// A backtick, with `\` escapes (JavaScript).
    Template,
    /// `'`, no escapes (Shell).
    Single,
    /// `'`, with `\` escapes (Shell `$'…'`).
    Escaped,
    /// A line with only the word of this hash, after tabs if `tabs` (Shell `<<EOF`, `<<-EOF`).
    Heredoc { word: u32, tabs: bool },
}

fn starts(chars: &[char], i: usize, pat: &str) -> bool {
    pat.chars().enumerate().all(|(k, p)| chars.get(i + k) == Some(&p))
}

fn find_str(chars: &[char], from: usize, pat: &str) -> Option<usize> {
    (from..chars.len()).find(|&i| starts(chars, i, pat))
}

fn ends_with_backslash(chars: &[char]) -> bool {
    chars.iter().rev().find(|c| !c.is_whitespace()) == Some(&'\\')
}

/// The `"…"` string whose text starts at `from` runs to the end of the line, where a `\` carries
/// it on (C splices the line break away, also with spaces after the `\`).
fn escapes_line_end(chars: &[char], from: usize) -> bool {
    let mut j = from;
    while j < chars.len() {
        match chars[j] {
            '\\' if chars[j + 1..].iter().all(|c| c.is_whitespace()) => return true,
            '\\' => j += 2,
            '"' => return false,
            _ => j += 1,
        }
    }
    false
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

/// End (exclusive) of a string continuing at `from`; `None` when it runs past the line.
fn string_end(chars: &[char], from: usize, end: StrEnd) -> Option<usize> {
    let n = chars.len();
    match end {
        StrEnd::Double | StrEnd::Triple(_) | StrEnd::Template | StrEnd::Escaped => {
            let mut j = from;
            while j < n {
                match chars[j] {
                    '\\' => j += 2,
                    '"' if end == StrEnd::Double => return Some(j + 1),
                    '`' if end == StrEnd::Template => return Some(j + 1),
                    '\'' if end == StrEnd::Escaped => return Some(j + 1),
                    c if end == StrEnd::Triple(c) && chars.get(j + 1) == Some(&c) && chars.get(j + 2) == Some(&c) => {
                        return Some(j + 3);
                    }
                    _ => j += 1,
                }
            }
            None
        }
        StrEnd::Backtick => (from..n).find(|&j| chars[j] == '`').map(|j| j + 1),
        StrEnd::Single => (from..n).find(|&j| chars[j] == '\'').map(|j| j + 1),
        StrEnd::Heredoc { word, tabs } => {
            let start = if tabs { chars.iter().take_while(|c| **c == '\t').count() } else { 0 };
            (word_hash(&chars[start..]) == word).then_some(n)
        }
        StrEnd::Raw(h) => (from..n)
            .find(|&j| chars[j] == '"' && (1..=usize::from(h)).all(|k| chars.get(j + k) == Some(&'#')))
            .map(|j| j + 1 + usize::from(h)),
    }
}

/// The state between lines has no room for a word: its FNV-1a hash.
fn word_hash(word: &[char]) -> u32 {
    word.iter().fold(0x811c_9dc5, |h, c| (h ^ u32::from(*c)).wrapping_mul(0x0100_0193))
}

/// End of the shell string (`kind` `"`) or expansion (`{`) whose text starts at `from`: quotes and
/// brackets inside its `$(…)` and `${…}` do not end it. `None` when it goes on after this line.
fn shell_end(chars: &[char], from: usize, kind: char) -> Option<usize> {
    // What is open, from outside in: `"`, `(` or `{`.
    let mut open = vec![kind];
    let mut j = from;
    while j < chars.len() {
        let c = chars[j];
        let top = *open.last()?;
        match (top, c) {
            (_, '\\') => j += 1,
            (_, '$') if matches!(chars.get(j + 1), Some('(' | '{')) => {
                j += 1;
                open.push(chars[j]);
            }
            ('"', '"') | ('(', ')') | ('{', '}') => {
                open.pop();
                if open.is_empty() {
                    return Some(j + 1);
                }
            }
            ('(' | '{', '"') | ('(', '(') => open.push(c),
            // In `"${x:-don't}"` it is an ordinary character.
            ('(', '\'') => j = (j + 1..chars.len()).find(|&k| chars[k] == '\'')?,
            ('{', '\'') if !open.contains(&'"') => j = (j + 1..chars.len()).find(|&k| chars[k] == '\'')?,
            _ => {}
        }
        j += 1;
    }
    None
}

/// `<<EOF`, `<<-'EOF'` at `i`: how the document ends. Not `<<<`, not a shift: inside `((…))`, or
/// on a line of a longer `((` (it starts with a number, a command does not). `first` is the line's
/// first non-blank char; `parens` how far the line was scanned and its `((` and `))` up to there:
/// each `<<` of a line counts on from the last one, not from the line start.
fn heredoc_start(chars: &[char], i: usize, first: Option<char>, parens: &mut (usize, usize, usize)) -> Option<StrEnd> {
    let around = chars.get(i + 2) == Some(&'<') || (i > 0 && chars[i - 1] == '<');
    if !starts(chars, i, "<<") || around || first.is_some_and(|c| c.is_ascii_digit()) {
        return None;
    }
    let (scanned, opened, closed) = parens;
    while *scanned + 2 <= i {
        *opened += usize::from(starts(chars, *scanned, "(("));
        *closed += usize::from(starts(chars, *scanned, "))"));
        *scanned += 1;
    }
    if opened > closed {
        return None;
    }
    let tabs = chars.get(i + 2) == Some(&'-');
    let from = i + 2 + usize::from(tabs);
    let from = (from..chars.len()).find(|&k| chars[k] != ' ')?;
    let end = |c: &char| c.is_whitespace() || ";|&<>()".contains(*c);
    let word: Vec<char> =
        chars[from..].iter().take_while(|c| !end(c)).filter(|c| !"'\"\\".contains(**c)).copied().collect();
    (!word.is_empty()).then(|| StrEnd::Heredoc { word: word_hash(&word), tabs })
}

const MAX_REGEX: usize = 1000;

/// End of the regular expression starting with the `/` at `i`; `None` for a division. A value
/// before it means division.
fn regex_end(chars: &[char], spans: &[Span], i: usize) -> Option<usize> {
    let before = spans.last().map(|s| (s.tok, chars[s.start..s.end].iter().collect::<String>()));
    let starts_value = match before {
        None => true,
        Some((Tok::Punct, p)) => "(,=:[!&|?{;".contains(&p),
        Some((Tok::Keyword, k)) => ["return", "typeof", "case", "in", "of", "throw", "await", "yield"].contains(&&*k),
        Some(_) => false,
    };
    // `/>` at the start of a line closes a JSX tag.
    if !starts_value || chars.get(i + 1) == Some(&'>') {
        return None;
    }
    let (mut j, mut class) = (i + 1, false);
    // A longer one is taken for a division: an unclosed `[` would make every `/` of a long line
    // scan to its end, on every frame.
    while j < chars.len().min(i + MAX_REGEX) {
        match chars[j] {
            '\\' => j += 1,
            '[' => class = true,
            ']' => class = false,
            '/' if !class => return Some(j + 1),
            _ => {}
        }
        j += 1;
    }
    None
}

/// Index of the `]` closing the `[` at `open`.
fn closing_bracket(chars: &[char], open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (j, &c) in chars.iter().enumerate().skip(open) {
        match c {
            '[' => depth += 1,
            ']' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(j);
                }
            }
            _ => {}
        }
    }
    None
}

fn push(spans: &mut Vec<Span>, start: usize, end: usize, tok: Tok) {
    if end > start {
        spans.push(Span { start, end, tok });
    }
}

/// A string that ends on this line (`Some(end)`) or carries on (`None`): pushes the span either way.
fn open_string(spans: &mut Vec<Span>, chars: &[char], i: usize, from: usize, end: StrEnd) -> Result<usize, LexState> {
    match string_end(chars, from, end) {
        Some(e) => {
            push(spans, i, e, Tok::String);
            Ok(e)
        }
        None => {
            push(spans, i, chars.len(), Tok::String);
            Err(LexState::Str(end))
        }
    }
}

pub fn lex_line(lang: Lang, line: &str, state: LexState) -> (Vec<Span>, LexState) {
    let chars: Vec<char> = line.chars().collect();
    match lang.syntax {
        Syntax::Plain => {
            let mut spans = Vec::new();
            push(&mut spans, 0, chars.len(), Tok::Text);
            (spans, LexState::Normal)
        }
        Syntax::Code => lex_code(lang, &chars, Vec::new(), 0, state),
        Syntax::Markdown => lex_markdown(&chars, state),
        Syntax::Data => lex_data(lang, &chars, state),
        Syntax::Make => lex_make(lang, &chars, state),
    }
}

/// Code from `i` on, after `spans`; `state` is the state at the start of the line.
fn lex_code(lang: Lang, chars: &[char], mut spans: Vec<Span>, mut i: usize, state: LexState) -> (Vec<Span>, LexState) {
    let n = chars.len();
    let r = lang.rules;
    let mut preproc = false;
    let mut heredoc = None;
    // Where the line's text starts, and the state of `heredoc_start`: once per line.
    let indent = chars.iter().position(|c| !c.is_whitespace()).unwrap_or(n);
    let mut parens = (0, 0, 0);
    // A shell `"` whose `$(…)` does not close on the line is lexed as a plain string (old rule:
    // `"$(gettext "\` continued over lines). After one such scan to the line end, every later `"`
    // of the line is a plain string at once: each failed scan again would grow with the square.
    let mut shell_failed = false;
    match state {
        LexState::BlockComment => {
            let close = lang.block_comment.map_or("*/", |b| b.1);
            match find_str(chars, 0, close) {
                Some(e) => {
                    let end = e + close.chars().count();
                    push(&mut spans, 0, end, Tok::Comment);
                    i = end;
                }
                None => {
                    push(&mut spans, 0, n, Tok::Comment);
                    return (spans, LexState::BlockComment);
                }
            }
        }
        LexState::Preproc => {
            push(&mut spans, 0, n, Tok::Preproc);
            let next = if ends_with_backslash(chars) { LexState::Preproc } else { LexState::Normal };
            return (spans, next);
        }
        LexState::LineComment => {
            push(&mut spans, 0, n, Tok::Comment);
            let next = if ends_with_backslash(chars) { LexState::LineComment } else { LexState::Normal };
            return (spans, next);
        }
        LexState::Str(end) => match open_string(&mut spans, chars, 0, 0, end) {
            Ok(e) => i = e,
            // In C a string goes on only after a `\`.
            Err(st) if r.multiline_double || end != StrEnd::Double || escapes_line_end(chars, 0) => {
                return (spans, st);
            }
            Err(_) => return (spans, LexState::Normal),
        },
        LexState::Normal | LexState::Fence => {}
    }
    while i < n {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        let word_before = i > 0 && is_word_char(chars[i - 1]);
        if c.is_whitespace() {
            i += 1;
        } else if lang.line_comment.is_some_and(|lc| {
            starts(chars, i, lc) && (!r.comment_after_space || i == 0 || chars[i - 1].is_whitespace())
        }) {
            push(&mut spans, i, n, Tok::Comment);
            if r.preproc && ends_with_backslash(chars) {
                return (spans, LexState::LineComment);
            }
            i = n;
        } else if let Some((open, close)) = lang.block_comment.filter(|(open, _)| starts(chars, i, open)) {
            match find_str(chars, i + open.chars().count(), close) {
                Some(e) => {
                    let end = e + close.chars().count();
                    push(&mut spans, i, end, Tok::Comment);
                    i = end;
                }
                None => {
                    push(&mut spans, i, n, Tok::Comment);
                    return (spans, LexState::BlockComment);
                }
            }
        } else if r.preproc && c == '#' && i == indent {
            let mut j = i + 1;
            while j < n && chars[j].is_whitespace() {
                j += 1;
            }
            let word_start = j;
            while j < n && is_word_char(chars[j]) {
                j += 1;
            }
            let directive: String = chars[word_start..j].iter().collect();
            push(&mut spans, i, j, Tok::Preproc);
            preproc = true;
            i = j;
            if directive == "include" {
                while i < n && chars[i].is_whitespace() {
                    i += 1;
                }
                if i < n && chars[i] == '<' {
                    let end = chars[i..].iter().position(|&c| c == '>').map_or(n, |p| i + p + 1);
                    push(&mut spans, i, end, Tok::String);
                    i = end;
                }
            }
        } else if r.hash_attributes
            && c == '#'
            && (next == Some('[') || (next == Some('!') && chars.get(i + 2) == Some(&'[')))
        {
            let open = if next == Some('[') { i + 1 } else { i + 2 };
            let end = closing_bracket(chars, open).map_or(n, |e| e + 1);
            push(&mut spans, i, end, Tok::Preproc);
            i = end;
        } else if r.at_annotations && c == '@' && next.is_some_and(|d| d.is_alphabetic() || d == '_') {
            let mut j = i + 1;
            while j < n && (is_word_char(chars[j]) || chars[j] == '.') {
                j += 1;
            }
            push(&mut spans, i, j, Tok::Preproc);
            i = j;
        } else if r.shell_quotes && c == '$' && next == Some('\'') {
            match open_string(&mut spans, chars, i, i + 2, StrEnd::Escaped) {
                Ok(e) => i = e,
                Err(st) => return (spans, st),
            }
        } else if r.dollar_vars && c == '$' {
            let end = match next {
                Some('{') if r.shell_quotes && shell_end(chars, i + 2, '{').is_some() => {
                    shell_end(chars, i + 2, '{').unwrap_or(n)
                }
                Some('{') => chars[i..].iter().position(|&d| d == '}').map_or(n, |p| i + p + 1),
                // Code of its own, with its own strings.
                Some('(') if r.shell_quotes => i + 1,
                Some('(') => chars[i..].iter().position(|&d| d == ')').map_or(n, |p| i + p + 1),
                Some(d) if is_word_char(d) => {
                    let mut j = i + 1;
                    while j < n && is_word_char(chars[j]) {
                        j += 1;
                    }
                    j
                }
                Some(d) if "#?$@*!-<^%".contains(d) => i + 2,
                _ => i + 1,
            };
            push(&mut spans, i, end, if end > i + 1 { Tok::Type } else { Tok::Punct });
            i = end;
        } else if let Some((end, from)) = raw_string_start(r, chars, i, word_before) {
            match open_string(&mut spans, chars, i, from, end) {
                Ok(e) => i = e,
                Err(st) => return (spans, st),
            }
        } else if r.triple_quotes && (c == '"' || c == '\'') && next == Some(c) && chars.get(i + 2) == Some(&c) {
            match open_string(&mut spans, chars, i, i + 3, StrEnd::Triple(c)) {
                Ok(e) => i = e,
                Err(st) => return (spans, st),
            }
        } else if r.backtick && c == '`' {
            let end = if r.js_literals { StrEnd::Template } else { StrEnd::Backtick };
            match open_string(&mut spans, chars, i, i + 1, end) {
                Ok(e) => i = e,
                Err(st) => return (spans, st),
            }
        } else if r.lifetimes && c == '\'' {
            // 'x' and '\n' are characters, 'a without a closing quote a lifetime.
            if next == Some('\\') {
                let e = scan_string(chars, i, '\'');
                push(&mut spans, i, e, Tok::String);
                i = e;
            } else if next.is_some() && chars.get(i + 2) == Some(&'\'') {
                push(&mut spans, i, i + 3, Tok::String);
                i += 3;
            } else if next.is_some_and(is_word_char) {
                let mut j = i + 1;
                while j < n && is_word_char(chars[j]) {
                    j += 1;
                }
                push(&mut spans, i, j, Tok::Type);
                i = j;
            } else {
                push(&mut spans, i, i + 1, Tok::Punct);
                i += 1;
            }
        } else if r.shell_quotes && c == '\\' && next.is_some() {
            push(&mut spans, i, i + 2, Tok::Punct);
            i += 2;
        } else if r.shell_quotes && c == '\'' {
            match open_string(&mut spans, chars, i, i + 1, StrEnd::Single) {
                Ok(e) => i = e,
                Err(st) => return (spans, st),
            }
        } else if let Some(e) = (r.shell_quotes && c == '"' && !shell_failed)
            .then(|| shell_end(chars, i + 1, '"').or_else(|| (shell_failed = true, None).1))
            .flatten()
        {
            push(&mut spans, i, e, Tok::String);
            i = e;
        } else if r.raw_single && c == '\'' {
            let e = string_end(chars, i + 1, StrEnd::Single).unwrap_or(n);
            push(&mut spans, i, e, Tok::String);
            i = e;
        } else if let Some(e) = (r.js_literals && c == '/').then(|| regex_end(chars, &spans, i)).flatten() {
            push(&mut spans, i, e, Tok::String);
            i = e;
        } else if c == '"' && r.multiline_double {
            match open_string(&mut spans, chars, i, i + 1, StrEnd::Double) {
                Ok(e) => i = e,
                Err(st) => return (spans, st),
            }
        } else if c == '"' || (c == '\'' && r.single_quote) {
            let j = scan_string(chars, i, c);
            push(&mut spans, i, j, Tok::String);
            if c == '"' && r.preproc && !preproc && escapes_line_end(chars, i + 1) {
                return (spans, LexState::Str(StrEnd::Double));
            }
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
            push(&mut spans, i, j, Tok::Number);
            i = j;
        } else if is_word_char(c) {
            let mut j = i;
            while j < n && is_word_char(chars[j]) {
                j += 1;
            }
            let word: String = chars[i..j].iter().collect();
            if r.bang_macros && chars.get(j) == Some(&'!') && chars.get(j + 1) != Some(&'=') {
                push(&mut spans, i, j + 1, Tok::Function);
                i = j + 1;
                continue;
            }
            let mut k = j;
            while k < n && chars[k] == ' ' {
                k += 1;
            }
            let upper = if r.case_insensitive { word.to_ascii_uppercase() } else { String::new() };
            let key = if r.case_insensitive { upper.as_str() } else { word.as_str() };
            let tok =
                if lang.keywords.contains(&key) && !(lang.id == "shellscript" && shell_argument(chars, &spans, key)) {
                    Tok::Keyword
                } else if lang.types.contains(&key) {
                    Tok::Type
                } else if chars.get(k) == Some(&'(') {
                    Tok::Function
                } else {
                    Tok::Ident
                };
            push(&mut spans, i, j, tok);
            i = j;
        } else {
            if r.shell_quotes && c == '<' {
                heredoc = heredoc_start(chars, i, chars.get(indent).copied(), &mut parens).or(heredoc);
            }
            push(&mut spans, i, i + 1, Tok::Punct);
            i += 1;
        }
    }
    if let Some(end) = heredoc {
        return (spans, LexState::Str(end));
    }
    let next = if preproc && ends_with_backslash(chars) { LexState::Preproc } else { LexState::Normal };
    (spans, next)
}

/// A shell reserved word (`then`, `fi`, `do` …) where no command starts: an argument like any
/// other word (`echo then`), so it neither looks like a keyword nor opens a block.
fn shell_argument(chars: &[char], spans: &[Span], word: &str) -> bool {
    const RESERVED: [&str; 15] = [
        "if", "then", "else", "elif", "fi", "case", "esac", "for", "while", "until", "do", "done", "select",
        "function", "time",
    ];
    if !RESERVED.contains(&word) {
        return false;
    }
    // A command starts at the line start, after `;` `&` `|` `(` `{` `}` `!`, a case pattern's `)`,
    // the words followed by a command and the end of a compound command (`esac done`).
    let text = |s: &Span| chars[s.start..s.end].iter().collect::<String>();
    let Some(last) = spans.last() else { return false };
    let command = match last.tok {
        Tok::Punct => text(last).ends_with([';', '&', '|', '(', '{', '}', ')', '!', '`']),
        Tok::Keyword => ["then", "do", "else", "elif", "if", "while", "until", "time", "fi", "done", "esac"]
            .contains(&text(last).as_str()),
        // `for name do` loops over the arguments.
        _ => word == "do" && spans.len() >= 2 && ["for", "select"].contains(&text(&spans[spans.len() - 2]).as_str()),
    };
    !command
}

/// A Rust raw string (`r"`, `r#"`, `br##"`) at `i`: how it ends and where its text starts.
fn raw_string_start(r: crate::lang::Rules, chars: &[char], i: usize, word_before: bool) -> Option<(StrEnd, usize)> {
    if !r.raw_strings || word_before {
        return None;
    }
    let after = match (chars.get(i), chars.get(i + 1)) {
        (Some('r'), _) => i + 1,
        (Some('b'), Some('r')) => i + 2,
        _ => return None,
    };
    let mut j = after;
    while chars.get(j) == Some(&'#') {
        j += 1;
    }
    (chars.get(j) == Some(&'"')).then(|| (StrEnd::Raw(u8::try_from(j - after).unwrap_or(u8::MAX)), j + 1))
}

/// Text between `from` and `to` without the blanks around it.
fn push_text(spans: &mut Vec<Span>, chars: &[char], from: usize, to: usize) {
    let a = (from..to).find(|&k| !chars[k].is_whitespace()).unwrap_or(to);
    let b = (a..to).rev().find(|&k| !chars[k].is_whitespace()).map_or(a, |k| k + 1);
    push(spans, a, b, Tok::Text);
}

fn lex_markdown(chars: &[char], state: LexState) -> (Vec<Span>, LexState) {
    let n = chars.len();
    let mut spans = Vec::new();
    let ts = (0..n).find(|&k| !chars[k].is_whitespace()).unwrap_or(n);
    if starts(chars, ts, "```") || starts(chars, ts, "~~~") {
        push(&mut spans, ts, n, Tok::Preproc);
        return (spans, if state == LexState::Fence { LexState::Normal } else { LexState::Fence });
    }
    if state == LexState::Fence {
        push(&mut spans, 0, n, Tok::String);
        return (spans, LexState::Fence);
    }
    match chars.get(ts) {
        Some('#') => {
            push(&mut spans, ts, n, Tok::Keyword);
            return (spans, LexState::Normal);
        }
        Some('>') => {
            push(&mut spans, ts, n, Tok::Comment);
            return (spans, LexState::Normal);
        }
        _ => {}
    }
    let mut i = ts;
    if matches!(chars.get(i), Some('-' | '*' | '+')) && chars.get(i + 1) == Some(&' ') {
        push(&mut spans, i, i + 1, Tok::Punct);
        i += 1;
    } else {
        let digits = (i..n).take_while(|&k| chars[k].is_ascii_digit()).count();
        if digits > 0 && chars.get(i + digits) == Some(&'.') {
            push(&mut spans, i, i + digits + 1, Tok::Punct);
            i += digits + 1;
        }
    }
    let mut text = i;
    while i < n {
        if let Some(e) = (chars[i] == '`').then(|| (i + 1..n).find(|&k| chars[k] == '`')).flatten() {
            push_text(&mut spans, chars, text, i);
            push(&mut spans, i, e + 1, Tok::String);
            i = e + 1;
            text = i;
        } else {
            i += 1;
        }
    }
    push_text(&mut spans, chars, text, n);
    (spans, LexState::Normal)
}

/// TOML and YAML: `[section]`, keys before `=` / `:`, values like code.
fn lex_data(lang: Lang, chars: &[char], state: LexState) -> (Vec<Span>, LexState) {
    if state != LexState::Normal {
        return lex_code(lang, chars, Vec::new(), 0, state);
    }
    let n = chars.len();
    let mut spans = Vec::new();
    let mut i = (0..n).find(|&k| !chars[k].is_whitespace()).unwrap_or(n);
    let toml = lang.id == "toml";
    if toml && chars.get(i) == Some(&'[') {
        let end = closing_bracket(chars, i).map_or(n, |e| e + 1);
        push(&mut spans, i, end, Tok::Type);
        return lex_code(lang, chars, spans, end, LexState::Normal);
    }
    if !toml && (starts(chars, i, "---") || starts(chars, i, "...")) {
        push(&mut spans, i, n, Tok::Preproc);
        return (spans, LexState::Normal);
    }
    if !toml && chars.get(i) == Some(&'-') && chars.get(i + 1).is_none_or(|c| *c == ' ') {
        push(&mut spans, i, i + 1, Tok::Punct);
        i = (i + 1..n).find(|&k| !chars[k].is_whitespace()).unwrap_or(n);
    }
    let key_end = (i..n).take_while(|&k| is_word_char(chars[k]) || matches!(chars[k], '.' | '-' | '"' | '\'')).last();
    if let Some(last) = key_end {
        let mut k = last + 1;
        while k < n && chars[k] == ' ' {
            k += 1;
        }
        let is_key = if toml {
            chars.get(k) == Some(&'=')
        } else {
            chars.get(k) == Some(&':') && chars.get(k + 1).is_none_or(|c| c.is_whitespace())
        };
        if is_key {
            push(&mut spans, i, last + 1, Tok::Function);
            i = last + 1;
        }
    }
    lex_code(lang, chars, spans, i, LexState::Normal)
}

/// Makefile: targets before `:`, variables before `=`, recipes (after a tab) like shell.
fn lex_make(lang: Lang, chars: &[char], state: LexState) -> (Vec<Span>, LexState) {
    if state != LexState::Normal || chars.first() == Some(&'\t') {
        return lex_code(lang, chars, Vec::new(), 0, state);
    }
    let n = chars.len();
    let mut spans = Vec::new();
    let ts = (0..n).find(|&k| !chars[k].is_whitespace()).unwrap_or(n);
    let mut i = ts;
    if let Some(j) = (ts..n).find(|&k| matches!(chars[k], ':' | '=' | '#' | '$' | '(')) {
        // `NAME =`, `NAME :=`, `NAME ?=`, `NAME +=` are variables; `target: deps` a target.
        let assign = chars[j] == '=' || (chars[j] == ':' && chars.get(j + 1) == Some(&'='));
        let target = chars[j] == ':' && !assign;
        let mut end = (ts..j).rev().find(|&k| !chars[k].is_whitespace()).map_or(ts, |k| k + 1);
        if assign && end > ts && matches!(chars[end - 1], '?' | '+') {
            end -= 1;
        }
        let first: String = chars[ts..end].iter().take_while(|c| is_word_char(**c)).collect();
        if (assign || target) && end > ts && !lang.keywords.contains(&first.as_str()) {
            push(&mut spans, ts, end, if assign { Tok::Type } else { Tok::Function });
            i = end;
        }
    }
    lex_code(lang, chars, spans, i, LexState::Normal)
}

/// The lexer state at the start of every line of `rope`.
pub fn line_states(lang: Lang, rope: &Rope) -> Vec<LexState> {
    let mut out = Vec::with_capacity(rope.len_lines());
    let mut state = LexState::Normal;
    for line in 0..rope.len_lines() {
        out.push(state);
        state = lex_line(lang, &line_string(rope, line), state).1;
    }
    out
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
        // Plain text has no state across lines: a jump to the end of a big one (a hex view's
        // dump) must not lex every line before it.
        if self.lang.syntax == Syntax::Plain {
            return LexState::Normal;
        }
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

    /// Tokens (without punctuation) of each line of `text`, the state carried from line to line.
    #[allow(dead_code)]
    fn lines_of(lang: Lang, text: &str) -> Vec<Vec<(String, Tok)>> {
        let mut state = LexState::Normal;
        text.lines()
            .map(|line| {
                let chars: Vec<char> = line.chars().collect();
                let (spans, next) = lex_line(lang, line, state);
                state = next;
                spans
                    .into_iter()
                    .filter(|s| s.tok != Tok::Punct)
                    .map(|s| (chars[s.start..s.end].iter().collect(), s.tok))
                    .collect()
            })
            .collect()
    }

    #[test]
    fn review_backslash_continues_c_strings_and_line_comments() {
        let l = lines_of(Lang::C, "char *s = \"a{\\\n};\"; int x;\nint y;");
        assert_eq!(l[1], vec![t("};\"", Tok::String), t("int", Tok::Type), t("x", Tok::Ident)]);
        assert_eq!(l[2], vec![t("int", Tok::Type), t("y", Tok::Ident)]);
        let l = lines_of(Lang::C, "char *s = \"a\\\\\";\nint y;");
        assert_eq!(l[1][0], t("int", Tok::Type), "an escaped backslash ends nothing");
        let l = lines_of(Lang::C, "char *s = \"open\nint y;");
        assert_eq!(l[1][0], t("int", Tok::Type), "without `\\` an unclosed string ends at the line");
        let l = lines_of(Lang::C, "x = 1; // note \\\n{ int y; \\  \nz();\nint w;");
        assert_eq!(l[1], vec![t("{ int y; \\  ", Tok::Comment)]);
        assert_eq!(l[2], vec![t("z();", Tok::Comment)]);
        assert_eq!(l[3], vec![t("int", Tok::Type), t("w", Tok::Ident)]);
        let rope = Rope::from_str("a \"b\\\nc\" d\ne");
        assert_eq!(
            line_states(Lang::C, &rope),
            vec![LexState::Normal, LexState::Str(StrEnd::Double), LexState::Normal]
        );
    }

    #[allow(dead_code)]
    fn lang(id: &str) -> Lang {
        crate::lang::all().into_iter().find(|l| l.id == id).unwrap()
    }

    #[cfg(feature = "lang-rust")]
    #[test]
    fn rust_raw_strings_lifetimes_attributes_macros() {
        let r = lang("rust");
        assert_eq!(
            lines_of(r, r###"let s = r#"a "b" c"#; // x"###)[0],
            vec![
                t("let", Tok::Keyword),
                t("s", Tok::Ident),
                t(r###"r#"a "b" c"#"###, Tok::String),
                t("// x", Tok::Comment)
            ]
        );
        let l = &lines_of(r, "fn f<'a>(x: &'a str) -> char { 'x' }")[0];
        assert!(l.contains(&t("'a", Tok::Type)), "{l:?}");
        assert!(l.contains(&t("'x'", Tok::String)), "{l:?}");
        assert!(l.contains(&t("str", Tok::Type)), "{l:?}");
        assert_eq!(lines_of(r, "#[derive(Debug)]")[0], vec![t("#[derive(Debug)]", Tok::Preproc)]);
        assert_eq!(lines_of(r, "println!(\"x\");")[0], vec![t("println!", Tok::Function), t("\"x\"", Tok::String)]);
        assert!(lines_of(r, "if a != b {}")[0].contains(&t("a", Tok::Ident)), "!= is no macro");
    }

    #[cfg(feature = "lang-rust")]
    #[test]
    fn rust_strings_and_raw_strings_span_lines() {
        let r = lang("rust");
        let l = lines_of(r, "let s = \"abc\ndef\"; x");
        assert_eq!(l[1], vec![t("def\"", Tok::String), t("x", Tok::Ident)]);
        let l = lines_of(r, "let s = r#\"a\n\"b\"#; y");
        assert_eq!(l[1], vec![t("\"b\"#", Tok::String), t("y", Tok::Ident)]);
    }

    #[cfg(feature = "lang-python")]
    #[test]
    fn python_triple_quotes_decorators_comments() {
        let p = lang("python");
        let l = lines_of(p, "x = \"\"\"doc\nmore\nend\"\"\" + y  # c");
        assert_eq!(l[1], vec![t("more", Tok::String)]);
        assert_eq!(l[2], vec![t("end\"\"\"", Tok::String), t("y", Tok::Ident), t("# c", Tok::Comment)]);
        assert_eq!(lines_of(p, "@app.route(\"/\")")[0][0], t("@app.route", Tok::Preproc));
        assert_eq!(lines_of(p, "def f(self): pass")[0][0], t("def", Tok::Keyword));
        assert_eq!(lines_of(p, "s = 'it''s'")[0][1], t("'it'", Tok::String));
    }

    #[cfg(feature = "lang-shell")]
    #[test]
    fn shell_comments_need_a_space_and_variables_are_marked() {
        let sh = lang("shellscript");
        let l = &lines_of(sh, "echo a#b $# ${HOME} $1 # real")[0];
        assert!(l.contains(&t("a", Tok::Ident)) && l.contains(&t("b", Tok::Ident)), "{l:?}");
        assert!(l.contains(&t("$#", Tok::Type)), "{l:?}");
        assert!(l.contains(&t("${HOME}", Tok::Type)), "{l:?}");
        assert!(l.contains(&t("$1", Tok::Type)), "{l:?}");
        assert_eq!(l.last(), Some(&t("# real", Tok::Comment)));
        assert_eq!(lines_of(sh, "#!/bin/sh")[0], vec![t("#!/bin/sh", Tok::Comment)]);
    }

    #[cfg(feature = "lang-go")]
    #[test]
    fn go_backtick_strings_span_lines() {
        let l = lines_of(lang("go"), "x := `a\nb` + y");
        assert_eq!(l[1], vec![t("b`", Tok::String), t("y", Tok::Ident)]);
    }

    #[cfg(feature = "lang-js")]
    #[test]
    fn js_template_strings_and_ts_decorators() {
        assert!(lines_of(lang("javascript"), "const s = `a ${b}`;")[0].contains(&t("`a ${b}`", Tok::String)));
        assert_eq!(lines_of(lang("typescript"), "@Component()")[0][0], t("@Component", Tok::Preproc));
        assert_eq!(lines_of(lang("typescript"), "interface A {}")[0][0], t("interface", Tok::Keyword));
    }

    #[cfg(feature = "lang-java")]
    #[test]
    fn java_annotations() {
        let l = &lines_of(lang("java"), "@Override public String f() { return \"x\"; }")[0];
        assert_eq!(l[0], t("@Override", Tok::Preproc));
        assert!(l.contains(&t("String", Tok::Type)));
    }

    #[cfg(feature = "lang-data")]
    #[test]
    fn markdown_headings_code_blocks_inline_code() {
        let l = lines_of(lang("markdown"), "# Title\n```rust\nlet x\n```\n- item `code`\ntext");
        assert_eq!(l[0], vec![t("# Title", Tok::Keyword)]);
        assert_eq!(l[1], vec![t("```rust", Tok::Preproc)]);
        assert_eq!(l[2], vec![t("let x", Tok::String)]);
        assert_eq!(l[3], vec![t("```", Tok::Preproc)]);
        assert!(l[4].contains(&t("`code`", Tok::String)), "{:?}", l[4]);
        assert_eq!(l[5], vec![t("text", Tok::Text)]);
    }

    #[cfg(feature = "lang-data")]
    #[test]
    fn toml_and_yaml_keys_sections_comments() {
        let l = lines_of(lang("toml"), "[package]\nname = \"myde\" # c\nlto = true");
        assert_eq!(l[0], vec![t("[package]", Tok::Type)]);
        assert_eq!(l[1], vec![t("name", Tok::Function), t("\"myde\"", Tok::String), t("# c", Tok::Comment)]);
        assert_eq!(l[2], vec![t("lto", Tok::Function), t("true", Tok::Keyword)]);
        let y = lines_of(lang("yaml"), "key: value # c\n- name: x\nurl: http://a#b");
        assert_eq!(y[0][0], t("key", Tok::Function));
        assert_eq!(y[0].last(), Some(&t("# c", Tok::Comment)));
        assert_eq!(y[1][0], t("name", Tok::Function));
        assert!(!y[2].iter().any(|x| x.1 == Tok::Comment), "{:?}", y[2]);
    }

    #[cfg(feature = "lang-data")]
    #[test]
    fn makefile_targets_variables_recipes() {
        let l = lines_of(lang("makefile"), "all: main.o\n\tgcc $(CFLAGS) -o $@\nCC := gcc\nifeq ($(X),1)");
        assert_eq!(l[0][0], t("all", Tok::Function));
        assert!(l[1].contains(&t("$(CFLAGS)", Tok::Type)) && l[1].contains(&t("$@", Tok::Type)), "{:?}", l[1]);
        assert_eq!(l[2][0], t("CC", Tok::Type));
        assert_eq!(l[3][0], t("ifeq", Tok::Keyword));
    }

    #[cfg(feature = "lang-cpp")]
    #[test]
    fn cpp_keeps_the_c_rules_with_more_words() {
        let l = &lines_of(lang("cpp"), "#include <vector>\nclass A { public: std::string s; };");
        assert_eq!(l[0], vec![t("#include", Tok::Preproc), t("<vector>", Tok::String)]);
        assert!(l[1].contains(&t("class", Tok::Keyword)) && l[1].contains(&t("public", Tok::Keyword)));
    }
}
