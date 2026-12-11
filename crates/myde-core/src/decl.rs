//! The text of a C declaration (Safe Delete, Spec 13.1): from the name to the whole statement or
//! function definition, with a comment glued to it; and the places of a name in a text.

use crate::lexer::{Lang, LexState, Tok, lex_line};
use crate::text::{line_start, line_string};
use ropey::Rope;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeclError {
    /// The name is a parameter or declared in `for (…)`.
    Parameter,
    /// The declaration declares more names (`int a, b;`).
    Several,
    /// No declaration statement around the name.
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Extent {
    pub from: usize,
    pub to: usize,
    /// Outside any `{}` (a global, function, type or macro).
    pub top_level: bool,
}

/// Preprocessor lines, with their `\\` continuations.
fn preprocessor_lines(rope: &Rope) -> Vec<bool> {
    let mut out = Vec::with_capacity(rope.len_lines());
    let mut continued = false;
    for line in 0..rope.len_lines() {
        let text = line_string(rope, line);
        let pp = continued || text.trim_start().starts_with('#');
        continued = pp && text.trim_end().ends_with('\\');
        out.push(pp);
    }
    out
}

/// What `structure` finds: punctuation by position, the lexer state at each line start and the
/// preprocessor lines. Computed once, it serves many queries on the same text (the `*_in` variants).
pub type Structure = (Vec<(usize, char)>, Vec<LexState>, Vec<bool>);

/// `; , ( ) [ ] { }` and a lone `=` outside comments, strings and preprocessor lines, by
/// position; the lexer state at the start of every line; the preprocessor lines.
pub fn structure(rope: &Rope, lang: Lang) -> Structure {
    let pp = preprocessor_lines(rope);
    let mut out = Vec::new();
    let mut states = Vec::with_capacity(rope.len_lines());
    let mut state = LexState::Normal;
    for (line, &directive) in pp.iter().enumerate() {
        states.push(state);
        let text = line_string(rope, line);
        let chars: Vec<char> = text.chars().collect();
        let ls = line_start(rope, line);
        let (spans, next) = lex_line(lang, &text, state);
        state = next;
        if directive {
            continue;
        }
        for s in spans.iter().filter(|s| s.tok == Tok::Punct) {
            for (i, &c) in chars.iter().enumerate().take(s.end).skip(s.start) {
                // Not `==`, `<=`, `+=` …; `x=-1` and `p=&a` assign.
                let op = |j: Option<usize>| j.and_then(|j| chars.get(j)).is_some_and(|c| "=!<>+-*/%&|^".contains(*c));
                let lone_eq = c == '=' && !op(i.checked_sub(1)) && chars.get(i + 1) != Some(&'=');
                if matches!(c, ';' | ',' | '(' | ')' | '[' | ']' | '{' | '}') || lone_eq {
                    out.push((ls + i, c));
                }
            }
        }
    }
    (out, states, pp)
}

/// The first code at or after `from` (no space, comment or preprocessor line); `limit` if none.
fn first_code(rope: &Rope, lang: Lang, states: &[LexState], pp: &[bool], from: usize, limit: usize) -> usize {
    let lines = rope.char_to_line(from)..=rope.char_to_line(limit);
    for (line, &state) in states.iter().enumerate().take(*lines.end() + 1).skip(*lines.start()) {
        let text = line_string(rope, line);
        if pp[line] {
            continue;
        }
        let ls = line_start(rope, line);
        let chars: Vec<char> = text.chars().collect();
        let (spans, _) = lex_line(lang, &text, state);
        let hit = spans
            .iter()
            .filter(|s| s.tok != Tok::Comment)
            .flat_map(|s| s.start..s.end)
            .find(|&i| ls + i >= from && !chars[i].is_whitespace());
        if let Some(i) = hit {
            return (ls + i).min(limit);
        }
    }
    limit
}

/// The last code before `pos` (no space, comment or preprocessor line).
fn last_code(rope: &Rope, lang: Lang, states: &[LexState], pp: &[bool], pos: usize) -> Option<usize> {
    for line in (0..=rope.char_to_line(pos)).rev().filter(|&l| !pp[l]) {
        let text = line_string(rope, line);
        let ls = line_start(rope, line);
        let chars: Vec<char> = text.chars().collect();
        let (spans, _) = lex_line(lang, &text, states[line]);
        let hit = spans
            .iter()
            .filter(|s| s.tok != Tok::Comment)
            .flat_map(|s| s.start..s.end)
            .rfind(|&i| ls + i < pos && !chars[i].is_whitespace());
        if let Some(i) = hit {
            return Some(ls + i);
        }
    }
    None
}

/// The `{` at `open` starts a function or statement body (after `)`, `else`, `do`, `;`, `{`,
/// `}`, `:` or at the start; comments between do not matter), not a type body or an initializer.
fn ends_statement(rope: &Rope, lang: Lang, states: &[LexState], pp: &[bool], open: usize) -> bool {
    let Some(p) = last_code(rope, lang, states, pp, open) else { return true };
    if ";{}:)".contains(rope.char(p)) {
        return true;
    }
    let start = (0..=p).rev().take_while(|&q| crate::text::is_word_char(rope.char(q))).last().unwrap_or(p + 1);
    let word = rope.slice(start..p + 1).to_string();
    word == "else" || word == "do"
}

fn opener(c: char) -> char {
    match c {
        ')' => '(',
        ']' => '[',
        _ => '{',
    }
}

/// `{…}` bodies a declaration may have before its name (`struct p {…} v;` has one).
const MAX_BODIES: usize = 4;

/// The declaration statement around the name at `pos`.
pub fn decl_extent(rope: &Rope, lang: Lang, pos: usize) -> Result<Extent, DeclError> {
    decl_extent_in(rope, lang, structure(rope, lang), pos)
}

/// Like `decl_extent` with the `structure` of `rope`.
pub fn decl_extent_in(rope: &Rope, lang: Lang, s: Structure, pos: usize) -> Result<Extent, DeclError> {
    let (list, states, pp) = s;
    let line = rope.char_to_line(pos);
    if pp[line] {
        // The directive this line belongs to (a continuation line belongs to the one above).
        let first = (0..=line).rev().find(|&l| line_string(rope, l).trim_start().starts_with('#')).unwrap_or(line);
        let directive = line_string(rope, first);
        if !directive.trim_start()[1..].trim_start().starts_with("define") {
            return Err(DeclError::Unknown);
        }
        let mut last = first;
        while last + 1 < rope.len_lines() && line_string(rope, last).trim_end().ends_with('\\') {
            last += 1;
        }
        return Ok(widen(rope, lang, &states, line_start(rope, first), crate::text::line_end(rope, last), true));
    }
    let at = list.partition_point(|t| t.0 < pos);
    // Backwards to the start of the statement.
    let mut stack: Vec<char> = Vec::new();
    let mut last_close = 0;
    let mut comma = false;
    let mut start = 0;
    // A `{…}` before the name that belongs to the declaration (`struct p {…} v;`): its `{`.
    let mut body = None;
    // Bodies passed that end no statement: each looks at its line again, so thousands of them
    // (`x {} x {} …`) are no declaration worth the time.
    let mut bodies = 0;
    let mut i = at;
    while i > 0 {
        i -= 1;
        let (p, c) = list[i];
        match c {
            ')' | ']' | '}' => {
                if stack.is_empty() {
                    last_close = p;
                }
                stack.push(c);
            }
            '(' | '[' | '{' => match stack.pop() {
                Some(close) if opener(close) == c => {
                    if stack.is_empty() && c == '{' {
                        // A function or statement body ended there: the declaration starts after it.
                        if ends_statement(rope, lang, &states, &pp, p) {
                            start = last_close + 1;
                            break;
                        }
                        body = Some(p);
                        bodies += 1;
                        if bodies > MAX_BODIES {
                            return Err(DeclError::Unknown);
                        }
                    }
                }
                Some(_) => return Err(DeclError::Unknown),
                None if c == '{' => {
                    start = p + 1;
                    break;
                }
                // `int (*fp)(int)`: a declarator in parentheses, not a parameter.
                None if c == '(' && rope.slice(p + 1..pos).to_string().trim().starts_with('*') => {
                    return Err(DeclError::Unknown);
                }
                None => return Err(DeclError::Parameter),
            },
            ';' if stack.is_empty() => {
                start = p + 1;
                break;
            }
            ',' if stack.is_empty() => comma = true,
            _ => {}
        }
    }
    if comma {
        return Err(DeclError::Several);
    }
    // Forwards to its end.
    let mut depth = 0usize;
    let mut end = None;
    // The `;` that ends it (not for a function definition).
    let mut semi = None;
    let mut init = false;
    for (j, &(p, c)) in list.iter().enumerate().skip(at) {
        match c {
            '=' if depth == 0 => init = true,
            '(' | '[' => depth += 1,
            '{' if depth == 0 && !init && j > 0 && list[j - 1].1 == ')' && list[j - 1].0 > pos => {
                // A function definition: its body closes it.
                let mut d = 0usize;
                end = list[j..].iter().find_map(|&(q, k)| {
                    match k {
                        '{' => d += 1,
                        '}' => {
                            d -= 1;
                            if d == 0 {
                                return Some(q + 1);
                            }
                        }
                        _ => {}
                    }
                    None
                });
                break;
            }
            '{' => depth += 1,
            ')' | ']' | '}' if depth == 0 => return Err(DeclError::Unknown),
            ')' | ']' | '}' => depth -= 1,
            ';' if depth == 0 => {
                end = Some(p + 1);
                semi = Some(j);
                break;
            }
            ',' if depth == 0 => return Err(DeclError::Several),
            _ => {}
        }
    }
    let end = end.ok_or(DeclError::Unknown)?;
    // Inside a function body (a `{` right after `)`) the name is local; struct fields are not.
    let mut open: Vec<bool> = Vec::new();
    for (j, &(_, c)) in list[..at].iter().enumerate() {
        match c {
            '{' => open.push(j > 0 && list[j - 1].1 == ')'),
            '}' => {
                open.pop();
            }
            _ => {}
        }
    }
    let top_level = !open.contains(&true);
    // K&R (`int f(c) int c; {…}`): its parameter declarations end right before the body, which
    // would stay behind.
    if top_level {
        if let Some(k) = semi {
            if let Some(b) = list[k + 1..].iter().position(|t| matches!(t.1, '{' | '}')).map(|b| k + 1 + b) {
                if list[b].1 == '{'
                    && list[b - 1].1 == ';'
                    && first_code(rope, lang, &states, &pp, list[b - 1].0 + 1, list[b].0) == list[b].0
                {
                    return Err(DeclError::Unknown);
                }
            }
        }
    }
    let first = first_code(rope, lang, &states, &pp, start, pos);
    // Only type words may stand before the name: no label, `case`, `else` …
    let prefix = rope.slice(first..pos).to_string();
    let words: Vec<&str> = prefix.split(|c: char| !(c.is_alphanumeric() || c == '_')).collect();
    let statement = ["else", "do", "return", "case", "default", "goto", "if", "while", "for", "switch"];
    if prefix.replace("::", "").contains(':') || words.iter().any(|w| statement.contains(w)) {
        return Err(DeclError::Unknown);
    }
    // `struct p {…} v;` declares the type `p` as well.
    if let Some(b) = body {
        let head = rope.slice(first..b).to_string();
        let head: Vec<&str> = head.split_whitespace().collect();
        if head.len() >= 2 && ["struct", "union", "enum"].contains(&head[head.len() - 2]) {
            return Err(DeclError::Several);
        }
    }
    Ok(widen(rope, lang, &states, first, end, top_level))
}

/// Line `line` (starting in `state`) holds nothing but comments.
fn comment_only(rope: &Rope, lang: Lang, state: LexState, line: usize) -> bool {
    let (spans, _) = lex_line(lang, &line_string(rope, line), state);
    !spans.is_empty() && spans.iter().all(|s| s.tok == Tok::Comment)
}

/// `from..to` plus a comment right above, a comment after it on its last line and the line
/// breaks, when the declaration has its lines to itself.
fn widen(rope: &Rope, lang: Lang, states: &[LexState], from: usize, to: usize, top_level: bool) -> Extent {
    let first_line = rope.char_to_line(from);
    let ls = line_start(rope, first_line);
    let from = if rope.slice(ls..from).chars().all(char::is_whitespace) { ls } else { from };
    let mut top = rope.char_to_line(from);
    if from == line_start(rope, top) {
        while let Some(above) = top.checked_sub(1).filter(|&a| comment_only(rope, lang, states[a], a)) {
            top = above;
        }
        // A comment that began after code on its line: only its lines after the code go.
        while top < first_line && states[top] != LexState::Normal {
            top += 1;
        }
    }
    let from = if top < rope.char_to_line(from) { line_start(rope, top) } else { from };
    let last = rope.char_to_line(to);
    let next = if last + 1 < rope.len_lines() { line_start(rope, last + 1) } else { rope.len_chars() };
    let rest: String = rope.slice(to..next).chars().collect();
    let rest = rest.trim();
    let to = if rest.is_empty() || rest.starts_with("//") { next } else { to };
    // Between two blank lines (or at the start) one of them goes too.
    let blank = |l: usize| line_string(rope, l).trim().is_empty();
    let after = rope.char_to_line(to);
    let lone = to == line_start(rope, after) && after + 1 < rope.len_lines() && blank(after);
    let above_blank = from == 0 || rope.char_to_line(from).checked_sub(1).is_some_and(blank);
    let to = if lone && above_blank { line_start(rope, after + 1) } else { to };
    Extent { from, to, top_level }
}

/// Places (line, column) of the identifier `word` in `text`, outside comments and strings.
pub fn word_hits(text: &str, lang: Lang, word: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut state = LexState::Normal;
    for (n, line) in text.split('\n').enumerate() {
        let (spans, next) = lex_line(lang, line, state);
        // A macro's continuation line is one preprocessor span: its names count too.
        let spans = if state == LexState::Preproc { lex_line(lang, line, LexState::Normal).0 } else { spans };
        state = next;
        if !line.contains(word) {
            continue;
        }
        let chars: Vec<char> = line.chars().collect();
        for s in spans.iter().filter(|s| matches!(s.tok, Tok::Ident | Tok::Function | Tok::Type | Tok::Text)) {
            if s.end - s.start == word.chars().count() && chars[s.start..s.end].iter().copied().eq(word.chars()) {
                out.push((n, s.start));
            }
        }
    }
    out
}

/// Why a declaration's start value cannot be used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InitError {
    /// No `=` after the name.
    None,
    /// `= {…}` (array or struct).
    Braced,
}

/// The start value of the declaration of the name at `pos` that ends at `end` (its `;`
/// included): the text between `=` and `;`, without surrounding space.
pub fn initializer(rope: &Rope, lang: Lang, pos: usize, end: usize) -> Result<(usize, usize), InitError> {
    let (list, states, _) = structure(rope, lang);
    let mut depth = 0usize;
    let mut eq = None;
    for &(p, c) in list.iter().filter(|t| t.0 > pos && t.0 < end) {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            '=' if depth == 0 => {
                eq = Some(p);
                break;
            }
            _ => {}
        }
    }
    let eq = eq.ok_or(InitError::None)?;
    let stop = if end > 0 && rope.char(end - 1) == ';' { end - 1 } else { end };
    // Comments at its ends stay out: `a + b // why` would swallow the rest of the line it goes to.
    let mut comments: Vec<(usize, usize)> = Vec::new();
    let first = rope.char_to_line(eq);
    for (line, &state) in states.iter().enumerate().take(rope.char_to_line(stop) + 1).skip(first) {
        let ls = line_start(rope, line);
        let (spans, _) = lex_line(lang, &line_string(rope, line), state);
        comments.extend(spans.iter().filter(|s| s.tok == Tok::Comment).map(|s| (ls + s.start, ls + s.end)));
    }
    let skip = |p: usize| rope.char(p).is_whitespace() || comments.iter().any(|c| c.0 <= p && p < c.1);
    let mut a = eq + 1;
    while a < stop && skip(a) {
        a += 1;
    }
    let mut b = stop;
    while b > a && skip(b - 1) {
        b -= 1;
    }
    if a == b {
        return Err(InitError::None);
    }
    if rope.char(a) == '{' {
        return Err(InitError::Braced);
    }
    Ok((a, b))
}

/// The `{` of the function body around `pos`.
pub fn function_body(rope: &Rope, lang: Lang, pos: usize) -> Option<usize> {
    let (list, _, _) = structure(rope, lang);
    let at = list.partition_point(|t| t.0 < pos);
    // Each open `{` and whether a `)` came right before (a body, not a type or initializer).
    let mut open: Vec<(usize, bool)> = Vec::new();
    for (j, &(p, c)) in list[..at].iter().enumerate() {
        match c {
            '{' => open.push((p, j > 0 && list[j - 1].1 == ')')),
            '}' => {
                open.pop();
            }
            _ => {}
        }
    }
    open.into_iter().find(|o| o.1).map(|o| o.0)
}

/// The text `from..to` fills a whole slot (comments and spaces around do not count): an
/// argument or index `(…)`, `[…]`, `,…,`, the right side of `=` or `+=`, a `return` value, a
/// statement or an element of `{…}`. Any expression but a comma expression goes in there
/// without parentheses – as long as no macro stands around it, which only the syntax tree tells.
pub fn fills_slot(rope: &Rope, lang: Lang, from: usize, to: usize) -> bool {
    fills_slot_in(rope, lang, &structure(rope, lang), from, to)
}

/// Like `fills_slot` with the `structure` of `rope` (once for all places of a name).
pub fn fills_slot_in(rope: &Rope, lang: Lang, s: &Structure, from: usize, to: usize) -> bool {
    let (_, states, pp) = s;
    let after = first_code(rope, lang, states, pp, to, rope.len_chars());
    if after >= rope.len_chars() || !")],;}".contains(rope.char(after)) {
        return false;
    }
    let Some(p) = last_code(rope, lang, states, pp, from) else { return false };
    match rope.char(p) {
        '(' | '[' | ',' | '{' | ';' | '}' => true,
        // `=` and `+=` …, not `==`, `<=`, `>=`, `!=` (nor `<<=`, `>>=` – that is only careful).
        '=' => p == 0 || !"=!<>".contains(rope.char(p - 1)),
        _ => {
            let start = (0..=p).rev().take_while(|&q| crate::text::is_word_char(rope.char(q))).last();
            start.is_some_and(|s| {
                rope.slice(s..p + 1) == "return" && (s == 0 || !crate::text::is_word_char(rope.char(s - 1)))
            })
        }
    }
}

/// The value needs parentheses where the name stood (not for one name, number, string, call or
/// an already fully parenthesized value).
pub fn needs_parens(value: &str) -> bool {
    let c: Vec<char> = value.trim().chars().collect();
    let ident = |i: usize| i < c.len() && (c[i].is_alphanumeric() || c[i] == '_');
    // The index after the bracket group opening at `i`, honouring quotes.
    let group_end = |mut i: usize| -> Option<usize> {
        let mut depth = 0usize;
        let mut quote = None;
        while i < c.len() {
            match (quote, c[i]) {
                (Some(_), '\\') => i += 1,
                (Some(q), ch) if ch == q => quote = None,
                (Some(_), _) => {}
                (None, '"' | '\'') => quote = Some(c[i]),
                (None, '(' | '[') => depth += 1,
                (None, ')' | ']') => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(i + 1);
                    }
                }
                _ => {}
            }
            i += 1;
        }
        None
    };
    if c.is_empty() {
        return true;
    }
    // A string or character literal.
    if matches!(c[0], '"' | '\'') {
        let mut i = 1;
        while i < c.len() && c[i] != c[0] {
            i += if c[i] == '\\' { 2 } else { 1 };
        }
        return i + 1 != c.len();
    }
    if c[0] == '(' {
        return group_end(0) != Some(c.len());
    }
    // A name or number with calls, indexes and members after it.
    let mut i = 0;
    if !ident(0) {
        return true;
    }
    while ident(i) || (i > 0 && c.get(i) == Some(&'.') && ident(i + 1)) {
        i += 1;
    }
    loop {
        match c.get(i) {
            None => return false,
            Some('(' | '[') => match group_end(i) {
                Some(j) => i = j,
                None => return true,
            },
            Some('.') if ident(i + 1) => {
                i += 1;
                while ident(i) {
                    i += 1;
                }
            }
            Some('-') if c.get(i + 1) == Some(&'>') && ident(i + 2) => {
                i += 2;
                while ident(i) {
                    i += 1;
                }
            }
            Some(_) => return true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The text that goes when the name `name` (its `nth` occurrence) is deleted.
    fn cut(text: &str, name: &str, nth: usize) -> Result<(String, bool), DeclError> {
        let r = Rope::from_str(text);
        let byte = text.match_indices(name).nth(nth).expect("name in text").0;
        let e = decl_extent(&r, Lang::C, r.byte_to_char(byte))?;
        Ok((r.slice(e.from..e.to).to_string(), e.top_level))
    }

    const PROG: &str = "#include <stdio.h>\n\n// Adds.\n// Twice.\nint sum(int n) {\n    int a = 1, b = 2;\n    for (int i = 0; i < n; i++) {\n        a += i;\n    }\n    return a + b;\n}\n\nstatic int count = 0; // calls\nint sum(int n);\n";

    #[test]
    fn a_function_with_its_comment() {
        let want = "// Adds.\n// Twice.\nint sum(int n) {\n    int a = 1, b = 2;\n    for (int i = 0; i < n; i++) {\n        a += i;\n    }\n    return a + b;\n}\n\n";
        assert_eq!(cut(PROG, "sum", 0), Ok((want.into(), true)));
    }

    #[test]
    fn a_prototype_and_a_global_with_trailing_comment() {
        assert_eq!(cut(PROG, "sum", 1), Ok(("int sum(int n);\n".into(), true)));
        assert_eq!(cut(PROG, "count", 0), Ok(("static int count = 0; // calls\n".into(), true)));
    }

    #[test]
    fn parameters_loop_variables_and_shared_declarations_are_refused() {
        let r = Rope::from_str(PROG);
        let n = r.byte_to_char(PROG.find("int n").unwrap() + 4);
        assert_eq!(decl_extent(&r, Lang::C, n), Err(DeclError::Parameter));
        assert_eq!(cut(PROG, "i = 0", 0), Err(DeclError::Parameter));
        assert_eq!(cut(PROG, "a = 1", 0), Err(DeclError::Several));
        assert_eq!(cut(PROG, "b = 2", 0), Err(DeclError::Several));
    }

    #[test]
    fn locals_types_and_macros() {
        let t = "#define MAX 10\nstruct p {\n    int x;\n};\ntypedef struct {\n    int y;\n} punkt;\nint f(void) {\n    int local = g(1, 2);\n    int arr[] = {1, 2};\n    return local;\n}\n";
        assert_eq!(cut(t, "MAX", 0), Ok(("#define MAX 10\n".into(), true)));
        assert_eq!(cut(t, "p {", 0), Ok(("struct p {\n    int x;\n};\n".into(), true)));
        assert_eq!(cut(t, "punkt", 0), Ok(("typedef struct {\n    int y;\n} punkt;\n".into(), true)));
        assert_eq!(cut(t, "local", 0), Ok(("    int local = g(1, 2);\n".into(), false)));
        assert_eq!(cut(t, "arr", 0), Ok(("    int arr[] = {1, 2};\n".into(), false)));
    }

    #[test]
    fn a_declaration_sharing_its_line_keeps_the_rest() {
        assert_eq!(cut("int a; int b;\n", "b", 0), Ok(("int b;\n".into(), true)));
        assert_eq!(cut("int a; int b;\n", "a", 0), Ok(("int a;".into(), true)));
    }

    #[test]
    fn no_double_blank_line_is_left_behind() {
        assert_eq!(cut("int a;\n\nint b;\n\nint c;\n", "b", 0), Ok(("int b;\n\n".into(), true)));
        assert_eq!(cut("int a;\nint b;\n\nint c;\n", "b", 0), Ok(("int b;\n".into(), true)));
    }

    #[test]
    fn review_first_line_mid_line_does_not_panic() {
        assert_eq!(cut("int a; int b;\n\nint c;\n", "b", 0), Ok(("int b;\n".into(), true)));
    }

    #[test]
    fn review_indented_defines_and_macro_continuations() {
        assert_eq!(
            cut("#ifndef X\n#  define LIMIT 4\n#endif\nint g;\n", "LIMIT", 0),
            Ok(("#  define LIMIT 4\n".into(), true))
        );
        let t = "#define M(x) \\\n  do { f(x); } while (0)\nint g;\n";
        assert_eq!(cut(t, "g;", 0), Ok(("int g;\n".into(), true)));
    }

    #[test]
    fn review_statements_before_the_declaration_stay() {
        let t = "void f(void) {\n  if (a) {\n    g();\n  } else {\n    h();\n  }\n  int y = 0;\n}\n";
        assert_eq!(cut(t, "y", 0), Ok(("  int y = 0;\n".into(), false)));
        let t = "void f(void) {\n  { int t = 1; }\n  int y = 0;\n}\n";
        assert_eq!(cut(t, "y", 0), Ok(("  int y = 0;\n".into(), false)));
        let t = "int f(a)\nint a;\n{\n  return a;\n}\nint g;\n";
        assert_eq!(cut(t, "g;", 0), Ok(("int g;\n".into(), true)));
        assert_eq!(cut("void f(void) {\nout:\n  int y;\n}\n", "y", 0), Err(DeclError::Unknown));
        assert_eq!(
            cut("void f(int k) {\n  switch (k) {\n  default: int y = 2;\n  }\n}\n", "y", 0),
            Err(DeclError::Unknown)
        );
    }

    #[test]
    fn review_named_types_function_pointers_and_compound_literals() {
        assert_eq!(cut("struct p { int x; } v;\n", "v", 0), Err(DeclError::Several));
        assert_eq!(cut("typedef struct q { int x; } Q;\n", "Q", 0), Err(DeclError::Several));
        assert_eq!(cut("int (*fp)(int) = 0;\n", "fp", 0), Err(DeclError::Unknown));
        let t = "struct p v = (struct p){1, 2};\nint z;\n";
        assert_eq!(cut(t, "v =", 0), Ok(("struct p v = (struct p){1, 2};\n".into(), true)));
    }

    #[test]
    fn initializers() {
        let r = Rope::from_str("    int d = i * (2 + k);\n    int e;\n    int a[] = {1, 2};\n    char *s = \"a;b\";\n");
        let init = |name: &str| {
            let text = r.to_string();
            let pos = r.byte_to_char(text.find(name).unwrap());
            let e = decl_extent(&r, Lang::C, pos).unwrap();
            let end = (e.from..e.to).rev().find(|&p| r.char(p) == ';').unwrap() + 1;
            initializer(&r, Lang::C, pos, end).map(|(a, b)| r.slice(a..b).to_string())
        };
        assert_eq!(init("d ="), Ok("i * (2 + k)".into()));
        assert_eq!(init("e;"), Err(InitError::None));
        assert_eq!(init("a[]"), Err(InitError::Braced));
        assert_eq!(init("s ="), Ok("\"a;b\"".into()));
    }

    #[test]
    fn review_knr_bodies_and_comments_after_code_stay() {
        let knr = "int f(c)\nint c;\n{\n  return c;\n}\nint g;\n";
        assert_eq!(cut(knr, "f(", 0), Err(DeclError::Unknown), "the body would stay behind");
        assert_eq!(cut(knr, "c;", 0), Err(DeclError::Unknown));
        assert_eq!(cut(knr, "g;", 0), Ok(("int g;\n".into(), true)));
        let two = "int f(a, b)\nint a;\nint b;\n{\n  return a;\n}\n";
        assert_eq!(cut(two, "f(", 0), Err(DeclError::Unknown));
        assert_eq!(cut("int g;\nstruct s {\n  int a;\n};\n", "g;", 0), Ok(("int g;\n".into(), true)), "no K&R");
        let t = "/* a */ int y; /* b\n   c */\nint x;\n";
        assert_eq!(cut(t, "x;", 0), Ok(("int x;\n".into(), true)), "`int y;` before the comment stays");
        let t = "int y; /* b\n   c */\n// d\nint x;\n";
        assert_eq!(cut(t, "x;", 0), Ok(("// d\nint x;\n".into(), true)));
        let t = "int y;\n/* a\n * b */\nint x;\n";
        assert_eq!(cut(t, "x;", 0), Ok(("/* a\n * b */\nint x;\n".into(), true)));
    }

    #[test]
    fn review_a_comment_before_a_function_body_ends_that_function() {
        let t = "int g;\nint f(void) // why\n{\n    g = 1;\n}\nint h(void) {\n    g = 2;\n}\n";
        assert_eq!(cut(t, "h(", 0), Ok(("int h(void) {\n    g = 2;\n}\n".into(), true)), "f stays");
        let t = "int g;\nint f(void) /* c */ {\n    g = 1;\n}\nint x;\n";
        assert_eq!(cut(t, "x;", 0), Ok(("int x;\n".into(), true)));
        let t = "void f(void) {\n    if (a) /* c */ {\n        g();\n    }\n    int y = 0;\n}\n";
        assert_eq!(cut(t, "y", 0), Ok(("    int y = 0;\n".into(), false)));
    }

    #[test]
    fn review_comments_at_the_ends_of_an_initializer_stay_out() {
        let r = Rope::from_str("    int d = /* c */ a + b // why\n        ;\n    int e = a; /* x */\n");
        let init = |name: &str| {
            let text = r.to_string();
            let pos = r.byte_to_char(text.find(name).unwrap());
            let e = decl_extent(&r, Lang::C, pos).unwrap();
            let end = (e.from..e.to).rev().find(|&p| r.char(p) == ';').unwrap() + 1;
            initializer(&r, Lang::C, pos, end).map(|(a, b)| r.slice(a..b).to_string())
        };
        assert_eq!(init("d ="), Ok("a + b".into()));
        assert_eq!(init("e ="), Ok("a".into()));
        let r = Rope::from_str("    int x=-1;\n    int *p=&x;\n    int y=x==1;\n");
        let init = |name: &str| {
            let text = r.to_string();
            let pos = r.byte_to_char(text.find(name).unwrap());
            let e = decl_extent(&r, Lang::C, pos).unwrap();
            initializer(&r, Lang::C, pos, e.to - 1).map(|(a, b)| r.slice(a..b).to_string())
        };
        assert_eq!(init("x="), Ok("-1".into()), "no space around `=`");
        assert_eq!(init("p="), Ok("&x".into()));
        assert_eq!(init("y="), Ok("x==1".into()));
        let b = Rope::from_str("    struct p v = /* c */ {1, 2};\n");
        let pos = 13;
        assert_eq!(initializer(&b, Lang::C, pos, b.len_chars() - 1), Err(InitError::Braced));
    }

    #[test]
    fn parentheses_only_where_needed() {
        for v in ["x", "42", "\"a b\"", "f(a, b)", "(a + b)", "'c'", "p->x", "a[2]"] {
            assert!(!needs_parens(v), "{v}");
        }
        for v in ["a + b", "i * 2", "(a) + (b)", "-x", "f(a) + 1", "x ? 1 : 2"] {
            assert!(needs_parens(v), "{v}");
        }
    }

    #[test]
    fn function_bodies_and_whole_slots() {
        let t = "struct s { int a; };\nint f(int v) {\n    if (v) {\n        g(v, x[v]);\n    }\n    return v /* c */;\n}\n";
        let r = Rope::from_str(t);
        let at = |s: &str, nth: usize| r.byte_to_char(t.match_indices(s).nth(nth).unwrap().0);
        assert_eq!(function_body(&r, Lang::C, at("g(", 0)), Some(at("{", 1)), "not the `if` block");
        assert_eq!(function_body(&r, Lang::C, at("int a", 0)), None);
        let slot = |nth: usize| {
            let p = at("v", nth);
            fills_slot(&r, Lang::C, p, p + 1)
        };
        // Not after a type word: `int f(int v)`.
        assert!(!slot(0) && (1..=4).all(slot), "`(v)`, `g(v,`, `[v]`, `return v /* c */;`");
        let r = Rope::from_str("x = v * 2; y == v; y <= v; -v; return_v;\n");
        let s = |a: usize| fills_slot(&r, Lang::C, a, a + 1);
        assert!(!s(4) && !s(16) && !s(24) && !s(28));
    }

    #[test]
    fn word_hits_skip_comments_strings_and_longer_names() {
        let t = "int sum;\n// sum\nchar *s = \"sum\";\nint summe = sum + 1;\n";
        assert_eq!(word_hits(t, Lang::C, "sum"), vec![(0, 4), (3, 12)]);
    }

    #[test]
    fn review_word_hits_in_macro_continuation_lines() {
        let t = "#define TWICE(x) \\\n    (sum(x) + \\\n     sum(x))\nint sum(int a);\n";
        assert_eq!(word_hits(t, Lang::C, "sum"), vec![(1, 5), (2, 5), (3, 4)], "every use stays visible");
        let t = "#define S \\\n    \"sum\"\nint y;\n";
        assert!(word_hits(t, Lang::C, "sum").is_empty(), "not in a string");
    }
}
