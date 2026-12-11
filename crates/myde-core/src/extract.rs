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
    /// `case`/`default` without its `switch`.
    Case,
    /// A label of the lines is the target of a `goto` outside them.
    Label,
    /// `#define`/`#undef` (it would reach the code before the lines), half an `#if` group or
    /// part of a macro.
    Preprocessor,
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
    /// Start of the innermost loop of the function around the lines.
    pub loop_start: Option<usize>,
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

/// The word of `code` that ends before `p` (spaces and comments skipped) and where it starts;
/// none: `("", p)`.
fn word_before(rope: &Rope, code: &[(usize, usize, Tok)], p: usize) -> (String, usize) {
    let k = code.partition_point(|t| t.1 <= p);
    match k.checked_sub(1).map(|j| code[j]) {
        Some((a, b, _)) if rope.slice(a..b).chars().all(crate::text::is_word_char) => (rope.slice(a..b).to_string(), a),
        _ => (String::new(), p),
    }
}

/// The keyword that heads the block opening at `open` (`for`, `while`, `switch`, `if`, `do`,
/// `else`) or the name before `(…) {` of a function, and where that word starts (`open` for a
/// plain block). Comments before `{` do not matter (`list` and `code` have none).
fn head(
    rope: &Rope,
    list: &[(usize, char)],
    pairs: &[(usize, usize, char)],
    code: &[(usize, usize, Tok)],
    open: usize,
) -> (String, usize) {
    let i = list.partition_point(|t| t.0 < open);
    if i > 0 && list[i - 1].1 == ')' {
        let close = list[i - 1].0;
        if let Some(&(o, _, _)) = pairs.iter().find(|p| p.1 == close && p.2 == '(') {
            return word_before(rope, code, o);
        }
    }
    word_before(rope, code, open)
}

const LOOPS: [&str; 3] = ["for", "while", "do"];

/// Start of the innermost loop (`for`, `while`, `do`, with or without braces) around the
/// statement starting at `pos`, inside the function body opening at `fn_open`.
fn enclosing_loop(
    rope: &Rope,
    list: &[(usize, char)],
    pairs: &[(usize, usize, char)],
    code: &[(usize, usize, Tok)],
    fn_open: usize,
    pos: usize,
) -> Option<usize> {
    // Blocks of the function in the order they open: the innermost one around a place is the
    // nearest before it that still covers it (a search through all pairs per step was slow on
    // deep nesting).
    let mut blocks: Vec<(usize, usize)> =
        pairs.iter().filter(|q| q.2 == '{' && fn_open < q.0).map(|q| (q.0, q.1)).collect();
    blocks.sort_unstable();
    let mut cur = pos;
    for _ in 0..1000 {
        let k = code.partition_point(|t| t.1 <= cur);
        let prev = k.checked_sub(1).map(|j| (code[j].0, rope.slice(code[j].0..code[j].1).to_string()));
        match prev {
            // The single statement of a braceless head.
            Some((p, t)) if t == ")" => {
                let (w, at) = pairs.iter().find(|q| q.1 == p && q.2 == '(').map(|q| word_before(rope, code, q.0))?;
                match w.as_str() {
                    "for" | "while" => return Some(at),
                    "if" | "switch" => {
                        cur = at;
                        continue;
                    }
                    _ => {}
                }
            }
            Some((p, t)) if t == "do" => return Some(p),
            Some((_, t)) if t == "else" => {
                // Up to the `if` of this `else` (its branch with or without braces): the nearest
                // `if` before it at the same level that no other `else` took.
                let (mut depth, mut elses) = (0usize, 0usize);
                let mut found = None;
                for &(a, b, _) in code[..k - 1].iter().rev() {
                    match rope.slice(a..b).to_string().as_str() {
                        ")" | "]" | "}" => depth += 1,
                        "(" | "[" | "{" if depth == 0 => break,
                        "(" | "[" | "{" => depth -= 1,
                        "else" if depth == 0 => elses += 1,
                        "if" if depth == 0 && elses == 0 => {
                            found = Some(a);
                            break;
                        }
                        "if" if depth == 0 => elses -= 1,
                        _ => {}
                    }
                }
                cur = found?;
                continue;
            }
            _ => {}
        }
        // The innermost block around: a loop ends the search, other blocks go outward.
        let before = blocks.partition_point(|b| b.0 < cur);
        let (o, _) = *blocks[..before].iter().rev().find(|b| cur <= b.1)?;
        let (w, at) = head(rope, list, pairs, code, o);
        if LOOPS.contains(&w.as_str()) {
            return Some(at);
        }
        cur = at;
    }
    None
}

/// The line holding `colon` is a label: `case …:`, `default:` or `name:`.
fn label_line(rope: &Rope, colon: usize) -> bool {
    let line = line_string(rope, rope.char_to_line(colon));
    let t = line.trim();
    t.ends_with(':')
        && (t.starts_with("case ") || t == "default:" || t[..t.len() - 1].chars().all(crate::text::is_word_char))
}

/// Checks lines `first..=last` of `rope`.
pub fn region(rope: &Rope, lang: Lang, first: usize, last: usize) -> Result<Region, ExtractError> {
    if first > last || last >= rope.len_lines() {
        return Err(ExtractError::OutsideFunction);
    }
    let from = line_start(rope, first);
    let to = if last + 1 < rope.len_lines() { line_start(rope, last + 1) } else { rope.len_chars() };
    let (list, states, pp) = crate::decl::structure(rope, lang);
    let code = spans(rope, lang);
    let pairs = pairs(&list);
    let braces: Vec<(usize, usize)> = pairs.iter().filter(|p| p.2 == '{').map(|p| (p.0, p.1)).collect();
    // The `{` of every top-level block, from one pass in the order they open (blocks nest or
    // follow each other): asking all braces for each candidate was quadratic on deep nesting.
    let mut by_open = braces.clone();
    by_open.sort_unstable();
    let mut top = std::collections::HashSet::new();
    let mut top_close = None;
    for &(o, c) in &by_open {
        if top_close.is_none_or(|tc| o > tc) {
            top.insert(o);
            top_close = Some(c);
        }
    }
    let nested = |o: usize| !top.contains(&o);
    let keyword = |h: &str| ["if", "for", "while", "switch", "do", "else"].contains(&h);
    // The function: a top-level `{…}` right after `name(…)`, with the lines strictly inside.
    let after_paren = |o: usize| {
        let i = list.partition_point(|t| t.0 < o);
        i > 0 && list[i - 1].1 == ')'
    };
    let body = braces.iter().copied().find(|&(o, c)| {
        // Cheap checks first: `nested` and `head` scan all brackets.
        o < from
            && to <= c + 1
            && rope.char_to_line(o) < first
            && last < rope.char_to_line(c)
            && !nested(o)
            && after_paren(o)
            && {
                let h = head(rope, &list, &pairs, &code, o).0;
                !h.is_empty() && !keyword(&h)
            }
    });
    let Some((fn_open, fn_close)) = body else { return Err(ExtractError::OutsideFunction) };
    // Directives move with the lines: a `#define` then reaches the code before them, half an
    // `#if` group or a macro cut in two breaks both functions.
    let continues = |l: usize| pp[l] && line_string(rope, l).trim_end().ends_with('\\');
    if (first > 0 && continues(first - 1)) || continues(last) {
        return Err(ExtractError::Preprocessor);
    }
    let mut groups = 0usize;
    for line in (first..=last).filter(|&l| pp[l] && states[l] == LexState::Normal && (l == 0 || !continues(l - 1))) {
        match crate::constant::directive(&line_string(rope, line)) {
            "define" | "undef" => return Err(ExtractError::Preprocessor),
            "if" | "ifdef" | "ifndef" => groups += 1,
            "else" | "elif" | "elifdef" | "elifndef" if groups == 0 => return Err(ExtractError::Preprocessor),
            "endif" => groups = groups.checked_sub(1).ok_or(ExtractError::Preprocessor)?,
            _ => {}
        }
    }
    if groups != 0 {
        return Err(ExtractError::Preprocessor);
    }
    // A comment or string over the first or last line's edge would be cut in two.
    let end_state = lex_line(lang, &line_string(rope, last), states[last]).1;
    if [states[first], end_state].iter().any(|s| !matches!(s, LexState::Normal | LexState::Preproc)) {
        return Err(ExtractError::Partial);
    }
    let inside: Vec<&(usize, usize, Tok)> = code.iter().filter(|s| from <= s.0 && s.1 <= to).collect();
    let (Some(&&first_tok), Some(&&last_tok)) = (inside.first(), inside.last()) else {
        return Err(ExtractError::Empty);
    };
    // Brackets close inside, the lines start a statement and end one.
    let mut depth = 0i32;
    // Ends of statements at the top level of the lines (`;` and a closing `}` of a block).
    let mut ends_at: Vec<usize> = Vec::new();
    for &(p, c) in list.iter().filter(|t| from <= t.0 && t.0 < to) {
        depth += match c {
            '(' | '[' | '{' => 1,
            ')' | ']' | '}' => -1,
            _ => 0,
        };
        if depth < 0 {
            return Err(ExtractError::Partial);
        }
        if depth == 0 && matches!(c, ';' | '}') {
            ends_at.push(p);
        }
    }
    let text_of = |t: &(usize, usize, Tok)| rope.slice(t.0..t.1).to_string();
    let before_tok = code.iter().rev().find(|s| s.1 <= first_tok.0).copied();
    let before = before_tok.as_ref().map(text_of).unwrap_or_default();
    let label = before.ends_with(':') && before_tok.is_some_and(|t| label_line(rope, t.1 - 1));
    let control = before == ")" || before == "else" || before == "do";
    let starts = before.ends_with([';', '{', '}']) || label || control;
    let ends = text_of(&last_tok).ends_with([';', '}']);
    let after = code.iter().find(|s| s.0 >= to).map(text_of).unwrap_or_default();
    // `else …` and the `while (…);` of a do loop belong to the statement before the lines.
    let do_close = before == "}"
        && before_tok
            .and_then(|t| pairs.iter().find(|q| q.1 == t.0 && q.2 == '{'))
            .is_some_and(|q| head(rope, &list, &pairs, &code, q.0).0 == "do");
    let opening = text_of(&first_tok);
    let tail = opening == "else" || (opening == "while" && do_close);
    if depth != 0 || !starts || !ends || after == "else" || tail {
        return Err(ExtractError::Partial);
    }
    // The body of a braceless `if`/loop/`else` is one statement: more would become conditional.
    if control {
        let head_word = match before.as_str() {
            ")" => {
                let close = before_tok.map(|t| t.0).unwrap_or(0);
                pairs
                    .iter()
                    .find(|q| q.1 == close && q.2 == '(')
                    .map(|q| word_before(rope, &code, q.0).0)
                    .unwrap_or_default()
            }
            w => w.to_string(),
        };
        let statements = ends_at.iter().filter(|&&e| {
            // A `}` followed by `;` (struct/initializer) or `else`/`while` is no end of its own.
            let next = code.iter().find(|s| s.0 > e).map(text_of).unwrap_or_default();
            rope.char(e) == ';' || !(next == ";" || next == "else" || next == "while")
        });
        if ["if", "for", "while", "switch", "else", "do"].contains(&head_word.as_str()) && statements.count() > 1 {
            return Err(ExtractError::Partial);
        }
    }
    // Jumps out of the lines; labels without their switch.
    for t in &inside {
        let word = text_of(t);
        let in_selected_block = |kinds: &[&str]| {
            braces.iter().any(|&(o, c)| {
                from <= o
                    && c < to
                    && o < t.0
                    && t.0 < c
                    && kinds.contains(&head(rope, &list, &pairs, &code, o).0.as_str())
            })
        };
        match word.as_str() {
            "return" => return Err(ExtractError::Return),
            "goto" => return Err(ExtractError::Goto),
            "break" if !in_selected_block(&["for", "while", "do", "switch"]) => return Err(ExtractError::Jump),
            "continue" if !in_selected_block(&LOOPS) => return Err(ExtractError::Jump),
            "case" | "default" if !in_selected_block(&["switch"]) => return Err(ExtractError::Case),
            _ => {}
        }
    }
    // Labels (`name:` at the start of a statement): one of the lines must not be the target of a
    // `goto` outside them; one before them with a `goto` after them makes a loop around them.
    // With the body's `{`: a label opening the body has a token before it like any other.
    let body_code: Vec<&(usize, usize, Tok)> = code.iter().filter(|s| fn_open <= s.0 && s.1 <= fn_close).collect();
    // Where each label is jumped to from, collected once (per label it was a scan of the body).
    let mut targets: std::collections::HashMap<String, Vec<usize>> = std::collections::HashMap::new();
    for w in body_code.windows(2).filter(|w| text_of(w[0]) == "goto") {
        targets.entry(text_of(w[1])).or_default().push(w[0].0);
    }
    let gotos =
        |name: &str, place: &dyn Fn(usize) -> bool| targets.get(name).is_some_and(|ps| ps.iter().any(|&p| place(p)));
    let mut goto_loop = None;
    for k in 1..body_code.len().saturating_sub(1) {
        let t = body_code[k];
        if t.2 != Tok::Ident
            || text_of(body_code[k + 1]) != ":"
            || !text_of(body_code[k - 1]).ends_with([';', '{', '}', ':'])
        {
            continue;
        }
        let name = text_of(t);
        if from <= t.0 && t.0 < to && gotos(&name, &|p| p < from || p >= to) {
            return Err(ExtractError::Label);
        }
        if t.0 < from && gotos(&name, &|p| p >= to) {
            goto_loop = Some(t.0);
        }
    }
    let loop_start = enclosing_loop(rope, &list, &pairs, &code, fn_open, first_tok.0).max(goto_loop);
    // The definition starts at the function's name (its comment and type included).
    let name_end = list.iter().rev().find(|t| t.0 < fn_open && t.1 == '(').map_or(fn_open, |t| t.0);
    let mut np = name_end;
    while np > 0 && rope.char(np - 1).is_whitespace() {
        np -= 1;
    }
    let fn_start = crate::decl::decl_extent_in(rope, lang, (list, states, pp), np.saturating_sub(1))
        .map_or(line_start(rope, rope.char_to_line(np)), |e| e.from);
    Ok(Region { from, to, first, last, fn_start, fn_open, fn_close, loop_start })
}

/// The names the region uses (not fields after `.`/`->`, not tags after `struct`/`union`/
/// `enum`; called names too), each with all its places in the region, in order.
pub fn names(rope: &Rope, lang: Lang, r: &Region) -> Vec<(String, Vec<usize>)> {
    let code = spans(rope, lang);
    let mut out: Vec<(String, Vec<usize>)> = Vec::new();
    for (k, t) in code
        .iter()
        .enumerate()
        .filter(|(_, t)| r.from <= t.0 && t.1 <= r.to && matches!(t.2, Tok::Ident | Tok::Function))
    {
        let word = rope.slice(t.0..t.1).to_string();
        let prev = k.checked_sub(1).map(|j| rope.slice(code[j].0..code[j].1).to_string()).unwrap_or_default();
        let mut q = t.0;
        while q > 0 && rope.char(q - 1).is_whitespace() {
            q -= 1;
        }
        let field = q > 0 && (rope.char(q - 1) == '.' || (q > 1 && rope.char(q - 1) == '>' && rope.char(q - 2) == '-'));
        let tag = matches!(prev.as_str(), "struct" | "union" | "enum");
        if field || tag {
            continue;
        }
        match out.iter_mut().find(|o| o.0 == word) {
            Some(o) => o.1.push(t.0),
            None => out.push((word, vec![t.0])),
        }
    }
    out
}

/// How a variable reaches the new function.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pass {
    /// A copy (read only, or changed but not needed afterwards).
    Value,
    /// Returned: `x = f(…, x);`.
    Return,
    /// Through a pointer: `T *x`, `(*x)` in the body, `&x` in the call.
    Pointer,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Var {
    pub name: String,
    /// The C type as clangd shows it (`int`, `char *`, `int[10]`).
    pub ty: String,
    pub pass: Pass,
}

/// `ty name` as a declaration: `int n`, `char *s`, `int a[10]`.
pub fn declare(ty: &str, name: &str) -> String {
    let ty = ty.trim();
    match ty.find('[') {
        Some(i) => format!("{} {name}{}", ty[..i].trim_end(), &ty[i..]),
        None if ty.ends_with('*') => format!("{ty}{name}"),
        None => format!("{ty} {name}"),
    }
}

/// The new function `name` before the function around `r` and its call in place of the lines;
/// the places of `name` in the text after the changes.
pub fn build(
    rope: &Rope,
    lang: Lang,
    r: &Region,
    vars: &[Var],
    name: &str,
    unit: &str,
) -> (Vec<Change>, Vec<(usize, usize)>) {
    // The body: pointer outputs become `(*x)` (not after `.`/`->`, only whole names).
    let pointers: Vec<&str> = vars.iter().filter(|v| v.pass == Pass::Pointer).map(|v| v.name.as_str()).collect();
    let mut body = String::new();
    let mut at = r.from;
    for (a, b, tok) in spans(rope, lang) {
        if a < r.from || b > r.to || tok != Tok::Ident {
            continue;
        }
        let word = rope.slice(a..b).to_string();
        let mut q = a;
        while q > 0 && rope.char(q - 1).is_whitespace() {
            q -= 1;
        }
        let field = q > 0 && (rope.char(q - 1) == '.' || (q > 1 && rope.char(q - 1) == '>' && rope.char(q - 2) == '-'));
        if pointers.contains(&word.as_str()) && !field {
            body.push_str(&rope.slice(at..a).to_string());
            body.push_str(&format!("(*{word})"));
            at = b;
        }
    }
    body.push_str(&rope.slice(at..r.to).to_string());
    // Common indentation off, one step on; a line that goes on with a string stays as it is.
    let lines: Vec<&str> = body.split_inclusive('\n').collect();
    let states = crate::lexer::line_states(lang, rope);
    let in_string = |k: usize| matches!(states.get(r.first + k), Some(LexState::Str(_)));
    let lead = |l: &str| l.chars().take_while(|c| *c == ' ' || *c == '\t').count();
    let common = lines
        .iter()
        .enumerate()
        .filter(|&(k, l)| !l.trim().is_empty() && !in_string(k))
        .map(|(_, l)| lead(l))
        .min()
        .unwrap_or(0);
    let mut inner = String::new();
    for (k, l) in lines.iter().enumerate() {
        if in_string(k) {
            inner.push_str(l);
        } else if l.trim().is_empty() {
            inner.push_str(if l.ends_with('\n') { "\n" } else { "" });
        } else {
            inner.push_str(unit);
            inner.push_str(&l.chars().skip(common).collect::<String>());
        }
    }
    if !inner.ends_with('\n') {
        inner.push('\n');
    }
    let ret = vars.iter().find(|v| v.pass == Pass::Return);
    if let Some(v) = ret {
        inner.push_str(&format!("{unit}return {};\n", v.name));
    }
    let params: Vec<String> = vars
        .iter()
        .map(|v| match v.pass {
            Pass::Pointer => declare(&format!("{} *", v.ty.trim()).replace("* *", "**"), &v.name),
            _ => declare(&v.ty, &v.name),
        })
        .collect();
    let params = if params.is_empty() { "void".to_string() } else { params.join(", ") };
    let head = match ret {
        Some(v) => declare(&v.ty, name),
        None => format!("void {name}"),
    };
    let function = format!("static {head}({params}) {{\n{inner}}}\n\n");
    let indent: String =
        lines.iter().find(|l| !l.trim().is_empty()).map_or(String::new(), |l| l.chars().take(lead(l)).collect());
    let args: Vec<String> =
        vars.iter().map(|v| if v.pass == Pass::Pointer { format!("&{}", v.name) } else { v.name.clone() }).collect();
    let assign = ret.map_or(String::new(), |v| format!("{} = ", v.name));
    let call = format!("{indent}{assign}{name}({});\n", args.join(", "));
    // Where the name stands afterwards: in the definition (before the region) and in the call.
    let n = name.chars().count();
    // From the known prefixes: a search would also hit `static`, the type or the assigned variable.
    let in_head = head[..head.rfind(name).unwrap_or(0)].chars().count();
    let in_fn = r.fn_start + "static ".len() + in_head;
    let in_call = r.from + function.chars().count() + indent.chars().count() + assign.chars().count();
    let places = vec![(in_fn, in_fn + n), (in_call, in_call + n)];
    let changes = vec![
        Change { from: r.fn_start, to: r.fn_start, text: function },
        Change { from: r.from, to: r.to, text: call },
    ];
    (changes, places)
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
        assert_eq!(r.loop_start, None);
        let inner = reg(P, 6, 6).unwrap();
        assert_eq!(inner.loop_start, Some(P.find("for").unwrap()), "s += i stands in the for loop");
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

    fn apply(text: &str, first: usize, last: usize, vars: &[Var]) -> (String, Vec<String>) {
        let rope = Rope::from_str(text);
        let r = region(&rope, Lang::C, first, last).unwrap();
        let (changes, places) = build(&rope, Lang::C, &r, vars, "teil", "    ");
        let mut out = rope.clone();
        for c in changes.iter().rev() {
            out.remove(c.from..c.to);
            out.insert(c.from, &c.text);
        }
        let names = places.iter().map(|&(a, b)| out.slice(a..b).to_string()).collect();
        (out.to_string(), names)
    }

    fn var(name: &str, ty: &str, pass: Pass) -> Var {
        Var { name: name.into(), ty: ty.into(), pass }
    }

    #[test]
    fn declarations_from_types() {
        assert_eq!(declare("int", "n"), "int n");
        assert_eq!(declare("char *", "s"), "char *s");
        assert_eq!(declare("const char *", "s"), "const char *s");
        assert_eq!(declare("int[10]", "a"), "int a[10]");
        assert_eq!(declare("struct point", "p"), "struct point p");
    }

    #[test]
    fn returned_variable_and_value_parameters() {
        let (t, names) = apply(P, 5, 9, &[var("n", "int", Pass::Value), var("s", "int", Pass::Return)]);
        assert_eq!(
            t,
            "#include <stdio.h>\n\nstatic int teil(int n, int s) {\n    for (int i = 0; i < n; i++) {\n        s += i;\n        if (s > 100)\n            break;\n    }\n    return s;\n}\n\n// Sum.\nint sum(int n) {\n    int s = 0;\n    s = teil(n, s);\n    printf(\"%d\\n\", s);\n    return s;\n}\n"
        );
        assert_eq!(names, ["teil", "teil"]);
    }

    #[test]
    fn name_places_are_the_function_name_not_an_earlier_match() {
        // `s` also stands in `static` and is the variable the call assigns.
        let rope = Rope::from_str(P);
        let r = region(&rope, Lang::C, 5, 9).unwrap();
        let vars = [var("n", "int", Pass::Value), var("s", "int", Pass::Return)];
        let (changes, places) = build(&rope, Lang::C, &r, &vars, "s", "    ");
        let mut out = rope.clone();
        for c in changes.iter().rev() {
            out.remove(c.from..c.to);
            out.insert(c.from, &c.text);
        }
        for (a, b) in places {
            assert_eq!(out.slice(a..b + 1).to_string(), "s(");
        }
    }

    #[test]
    fn pointer_outputs_and_no_parameters() {
        let t = "void f(void) {\n    int a = 0, b = 0;\n    a = 1;\n    b = a + b;\n    g(a, b);\n}\n";
        let (out, _) = apply(t, 2, 3, &[var("a", "int", Pass::Pointer), var("b", "int", Pass::Pointer)]);
        assert_eq!(
            out,
            "static void teil(int *a, int *b) {\n    (*a) = 1;\n    (*b) = (*a) + (*b);\n}\n\nvoid f(void) {\n    int a = 0, b = 0;\n    teil(&a, &b);\n    g(a, b);\n}\n"
        );
        let (out, _) = apply(t, 4, 4, &[]);
        assert!(out.starts_with("static void teil(void) {\n    g(a, b);\n}\n\n"), "{out}");
    }

    #[test]
    fn names_in_order_without_calls_and_fields() {
        let t = "void f(struct p *q, int n) {\n    int k = n + q->n;\n    g(k, n);\n    q->x.n = k;\n}\n";
        let r = reg(t, 1, 3).unwrap();
        let got: Vec<String> = names(&Rope::from_str(t), Lang::C, &r).into_iter().map(|n| n.0).collect();
        assert_eq!(got, ["k", "n", "q", "g"]);
    }

    #[test]
    fn review_braceless_bodies_labels_and_struct_bodies() {
        let t = "void f(int c) {\n    int a = 0, b = 0;\n    if (c)\n        a = 1;\n    b = 2;\n    else_x();\n}\n";
        assert_eq!(reg(t, 3, 4), Err(ExtractError::Partial), "a second statement would become conditional");
        assert!(reg(t, 3, 3).is_ok(), "the one statement of the if is fine");
        let tern = "int f(int c) {\n    int x = c ? 1 :\n        2;\n    return x;\n}\n";
        assert_eq!(reg(tern, 2, 2), Err(ExtractError::Partial));
        let sw = "void f(int k) {\n    switch (k) {\n    case 1:\n        g();\n    case 2:\n        h();\n    }\n}\n";
        assert_eq!(reg(sw, 2, 3), Err(ExtractError::Case));
        assert!(reg(sw, 3, 3).is_ok(), "a statement after a case label");
        assert!(reg(sw, 1, 6).is_ok(), "the whole switch");
        assert_eq!(reg("struct P {\n    int x;\n};\n", 1, 1), Err(ExtractError::OutsideFunction));
    }

    #[test]
    fn review_loops_without_braces_and_with_comments() {
        let c = "void f(int n) {\n    int s = 0;\n    for (int i = 0; i < n; i++) // loop\n    {\n        s += i;\n    }\n}\n";
        let r = reg(c, 4, 4).unwrap();
        assert_eq!(r.loop_start, Some(c.find("for").unwrap()));
        let b = "void f(int n) {\n    int s = 0;\n    for (int i = 0; i < n; i++)\n        if (i) {\n            s += i;\n        }\n}\n";
        assert_eq!(reg(b, 4, 4).unwrap().loop_start, Some(b.find("for").unwrap()));
        let w = "void f(int n) {\n    while (n) {\n        if (n > 2) {\n            n--;\n        }\n    }\n}\n";
        assert_eq!(reg(w, 3, 3).unwrap().loop_start, Some(w.find("while").unwrap()));
        assert_eq!(reg(P, 4, 4).unwrap().loop_start, None);
    }

    #[test]
    fn review_braceless_else_branches_inside_loops() {
        let t = "void f(int n) {\n    int s = 0;\n    while (n)\n        if (n > 2)\n            s++;\n        else\n            s--;\n}\n";
        assert_eq!(reg(t, 6, 6).unwrap().loop_start, Some(t.find("while").unwrap()), "the next round reads s");
        let c = "void f(int n) {\n    int s = 0;\n    while (n--)\n        if (n)\n            s++;\n        else if (s)\n            s--;\n        else\n            s += 2;\n}\n";
        assert_eq!(reg(c, 8, 8).unwrap().loop_start, Some(c.find("while").unwrap()), "an else-if chain");
        let b = "void f(int n) {\n    int s = 0;\n    for (;;) {\n        if (n) {\n            s++;\n        } else\n            s--;\n    }\n}\n";
        assert_eq!(reg(b, 6, 6).unwrap().loop_start, Some(b.find("for").unwrap()));
        let n = "void f(int n) {\n    int s = 0;\n    if (n) { s++; } else\n        s--;\n    while (n--) {\n        s++;\n    }\n}\n";
        assert_eq!(reg(n, 3, 3).unwrap().loop_start, None, "no loop around");
    }

    #[test]
    fn review_an_else_or_the_while_of_a_do_alone_is_refused() {
        let e = "void f(int x) {\n    if (x) {\n        a();\n    }\n    else {\n        b();\n    }\n}\n";
        assert_eq!(reg(e, 4, 6), Err(ExtractError::Partial), "else without its if");
        let d = "void f(int x) {\n    do {\n        x++;\n    }\n    while (x < 3);\n    g(x);\n}\n";
        assert_eq!(reg(d, 4, 4), Err(ExtractError::Partial), "the end of the do loop");
        assert!(reg(d, 4, 5).is_err());
        let w = "void f(int x) {\n    {\n        x++;\n    }\n    while (x < 3)\n        x++;\n}\n";
        assert!(reg(w, 4, 5).is_ok(), "a while loop after a block");
    }

    #[test]
    fn review_comments_before_a_do_body_and_over_the_edges() {
        let d = "int main(void) {\n    int last = 0, k = 0;\n    do // c\n    {\n        g(last);\n        last = k * 2;\n        k++;\n    } while (k < 3);\n    return 0;\n}\n";
        assert_eq!(reg(d, 5, 5).unwrap().loop_start, Some(d.find("do").unwrap()), "the do loop despite the comment");
        let b = "int main(void) {\n    int k = 0;\n    do /* c */ {\n        if (k > 5)\n            break;\n        k++;\n    } while (k < 9);\n    return k;\n}\n";
        assert!(reg(b, 2, 6).is_ok(), "the break belongs to the selected do loop");
        let e = "int main(void) {\n    int x = 0;\n    if (x) // c\n    {\n        x = 1;\n    }\n    else // d\n    {\n        x = 2;\n    }\n    return x;\n}\n";
        assert_eq!(reg(e, 2, 5), Err(ExtractError::Partial), "the else would stay behind");
        assert!(reg(e, 2, 9).is_ok());
        let c = "int main(void) {\n    int x = 0;\n    x++; /* starts\n    ends */ x++;\n    return x;\n}\n";
        assert_eq!(reg(c, 2, 2), Err(ExtractError::Partial), "the comment would lose its end");
        assert_eq!(reg(c, 3, 3), Err(ExtractError::Partial), "the comment would lose its start");
        assert!(reg(c, 2, 3).is_ok());
        let l = "int main(void) {\n    int x = 0;\n    x++; // goes on \\\n    x++;\n    return x;\n}\n";
        assert_eq!(reg(l, 2, 2), Err(ExtractError::Partial));
    }

    #[test]
    fn review_directives_and_labels_in_the_lines() {
        let e =
            "int main(void) {\n    int v = 1;\n#ifdef NOPE\n    v = 2;\n#else\n    v = 3;\n#endif\n    return v;\n}\n";
        assert!(reg(e, 2, 6).is_ok(), "a whole #ifdef group");
        assert!(reg(e, 5, 5).is_ok(), "inside one branch");
        assert_eq!(reg(e, 3, 5), Err(ExtractError::Preprocessor), "#else without its #ifdef");
        assert_eq!(reg(e, 1, 2), Err(ExtractError::Preprocessor), "#ifdef without its #endif");
        assert_eq!(reg(e, 5, 6), Err(ExtractError::Preprocessor), "#endif without its #ifdef");
        let d = "int N = 5;\nint main(void) {\n    int a = N;\n    int b = 0;\n#define N 7\n    b = N;\n    return a + b;\n}\n";
        assert_eq!(reg(d, 4, 5), Err(ExtractError::Preprocessor), "the define would reach `int a = N`");
        let m = "int main(void) {\n    int a = 0;\n#define M(x) \\\n    x\n    a = M(1);\n    return a;\n}\n";
        assert_eq!(reg(m, 3, 4), Err(ExtractError::Preprocessor), "the rest of a macro");
        let g =
            "int main(void) {\n    int i = 0;\nloop:\n    i++;\n    if (i < 3)\n        goto loop;\n    return i;\n}\n";
        assert_eq!(reg(g, 2, 3), Err(ExtractError::Label));
        assert!(reg(g, 3, 3).is_ok(), "the statement after the label");
        let t = "int f(int c) {\n    int x = 0;\n    x = c ? c : 2;\n    return x;\n}\n";
        assert!(reg(t, 2, 2).is_ok(), "`?:` holds no label");
        let back = "int main(void) {\n    int last = 0, i = 0;\nagain:\n    g(last);\n    last = i;\n    i++;\n    if (i < 3)\n        goto again;\n    return 0;\n}\n";
        assert_eq!(reg(back, 4, 4).unwrap().loop_start, Some(back.find("again:").unwrap()), "a goto back is a loop");
        let fwd = "int main(void) {\n    int i = 0;\n    if (i)\n        goto out;\n    i++;\nout:\n    return i;\n}\n";
        assert_eq!(reg(fwd, 4, 4).unwrap().loop_start, None, "a goto forward is none");
    }

    #[test]
    fn review_a_string_continued_by_a_backslash_keeps_its_text() {
        let t = "void f(int q) {\n    printf(\"%d\\\n!\\n\", q);\n    g();\n}\n";
        let (out, _) = apply(t, 1, 2, &[var("q", "int", Pass::Value)]);
        assert_eq!(
            out,
            "static void teil(int q) {\n    printf(\"%d\\\n!\\n\", q);\n}\n\nvoid f(int q) {\n    teil(q);\n    g();\n}\n"
        );
    }

    #[test]
    fn review_names_with_calls_and_every_place() {
        let t = "void f(int n) {\n    int k = n;\n    k = g(k) + n;\n}\n";
        let r = reg(t, 1, 2).unwrap();
        let got = names(&Rope::from_str(t), Lang::C, &r);
        let words: Vec<(&str, usize)> = got.iter().map(|(w, p)| (w.as_str(), p.len())).collect();
        assert_eq!(words, [("k", 3), ("n", 2), ("g", 1)]);
    }
}
