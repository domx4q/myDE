//! Change Signature (Spec 13.4): the parts of a parameter or argument list, parameter names, and
//! whether a place of a function name declares it or calls it.

use crate::decl::Structure;
use crate::lexer::Lang;
use ropey::Rope;

/// The comma-separated parts between `open` and `close` (the parentheses), trimmed; commas in
/// brackets, strings and comments do not split.
pub fn parts(rope: &Rope, lang: Lang, open: usize, close: usize) -> Vec<(usize, usize)> {
    parts_in(rope, &crate::decl::structure(rope, lang), open, close)
}

/// Like `parts` with the `structure` of `rope` (once for all places of a function).
pub fn parts_in(rope: &Rope, s: &Structure, open: usize, close: usize) -> Vec<(usize, usize)> {
    let list = &s.0;
    let mut cuts = vec![open + 1];
    let mut depth = 0usize;
    let first = list.partition_point(|t| t.0 <= open);
    for &(p, c) in &list[first..list.partition_point(|t| t.0 < close).max(first)] {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => cuts.push(p + 1),
            _ => {}
        }
    }
    cuts.push(close + 1);
    let out: Vec<(usize, usize)> = cuts.windows(2).map(|w| trim(rope, w[0], w[1] - 1)).collect();
    if out.len() == 1 && out[0].0 == out[0].1 { Vec::new() } else { out }
}

/// `from..to` without space and comments at both ends.
fn trim(rope: &Rope, mut from: usize, mut to: usize) -> (usize, usize) {
    let at = |p: usize, s: &str| p + s.len() <= to && rope.slice(p..p + s.len()) == s;
    loop {
        if from < to && rope.char(from).is_whitespace() {
            from += 1;
        } else if at(from, "/*") {
            let end = (from + 2..to.saturating_sub(1)).find(|&p| at(p, "*/")).map_or(to, |p| p + 2);
            from = end;
        } else if at(from, "//") {
            from = (from..to).find(|&p| rope.char(p) == '\n').unwrap_or(to);
        } else {
            break;
        }
    }
    loop {
        // A `//` comment on the last line (outside strings) ends there.
        let line_from = (from..to).rev().find(|&p| rope.char(p) == '\n').map_or(from, |p| p + 1);
        if let Some(c) = line_comment(&rope.slice(line_from..to).to_string()) {
            to = line_from + c;
            continue;
        }
        if to > from && rope.char(to - 1).is_whitespace() {
            // All of them at once: the comment check above scans the whole last line, once per
            // blank it made a long blank line quadratic. Blanks never start a comment.
            while to > from && rope.char(to - 1).is_whitespace() {
                to -= 1;
            }
        } else if to >= from + 2 && rope.slice(to - 2..to) == "*/" {
            match (from..to - 2).rev().find(|&p| p + 2 <= to && rope.slice(p..p + 2) == "/*") {
                Some(p) => to = p,
                None => break,
            }
        } else {
            break;
        }
    }
    (from, to.max(from))
}

/// Where a `//` comment starts in `line` (outside strings, characters and `/* */`).
fn line_comment(line: &str) -> Option<usize> {
    let c: Vec<char> = line.chars().collect();
    let mut quote = None;
    let mut i = 0;
    while i < c.len() {
        match (quote, c[i]) {
            (Some(_), '\\') => i += 1,
            (Some(q), ch) if ch == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c[i]),
            (None, '/') if c.get(i + 1) == Some(&'/') => return Some(i),
            (None, '/') if c.get(i + 1) == Some(&'*') => {
                i = (i + 2..c.len()).find(|&k| c[k] == '*' && c.get(k + 1) == Some(&'/')).map_or(c.len(), |k| k + 1);
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// The name a parameter declaration declares: `int n` → `n`, `char *s[]` → `s`,
/// `int (*f)(int)` → `f`; `None` for `void` or a bare type.
pub fn param_name(decl: &str) -> Option<String> {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    if let Some(i) = decl.find("(*") {
        let name: String = decl[i + 2..].trim_start().chars().take_while(|c| word(*c)).collect();
        return (!name.is_empty()).then_some(name);
    }
    // Without `[…]` at the end the last word is the name, if a type stands before it.
    let base = decl.split('[').next().unwrap_or(decl).trim_end();
    let words: Vec<&str> = base.split(|c: char| !word(c)).filter(|w| !w.is_empty()).collect();
    let last = *words.last()?;
    let types = [
        "void", "int", "char", "short", "long", "float", "double", "signed", "unsigned", "const", "volatile", "struct",
        "union", "enum", "_Bool", "bool", "restrict", "_Atomic", "register",
    ];
    let after_tag = words.len() >= 2 && ["struct", "union", "enum"].contains(&words[words.len() - 2]);
    let has_type = words.len() >= 2 || base.contains('*');
    (has_type && !types.contains(&last) && !after_tag).then(|| last.to_string())
}

/// The parentheses after the name starting at `name_pos` (`None` when no `(` follows).
pub fn call_parens(rope: &Rope, lang: Lang, name_pos: usize) -> Option<(usize, usize)> {
    call_parens_in(rope, &crate::decl::structure(rope, lang), name_pos)
}

/// Like `call_parens` with the `structure` of `rope`.
pub fn call_parens_in(rope: &Rope, s: &Structure, name_pos: usize) -> Option<(usize, usize)> {
    let mut p = name_pos;
    while p < rope.len_chars() && crate::text::is_word_char(rope.char(p)) {
        p += 1;
    }
    while p < rope.len_chars() && rope.char(p).is_whitespace() {
        p += 1;
    }
    let list = &s.0;
    // Sorted by position, one entry per position.
    let i = list.partition_point(|t| t.0 < p);
    list.get(i).filter(|t| t.0 == p && t.1 == '(')?;
    let mut depth = 0usize;
    for &(q, c) in &list[i..] {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                depth -= 1;
                if depth == 0 {
                    return (c == ')').then_some((p, q));
                }
            }
            _ => {}
        }
    }
    None
}

/// The name at `name_pos` is declared there: `(…)` follows, then `;` or `{`, outside functions.
pub fn is_declaration(rope: &Rope, lang: Lang, name_pos: usize) -> bool {
    is_declaration_in(rope, &crate::decl::structure(rope, lang), name_pos)
}

/// Like `is_declaration` with the `structure` of `rope`.
pub fn is_declaration_in(rope: &Rope, s: &Structure, name_pos: usize) -> bool {
    let Some((_, close)) = call_parens_in(rope, s, name_pos) else { return false };
    let list = &s.0;
    let depth: i32 = list[..list.partition_point(|t| t.0 < name_pos)]
        .iter()
        .map(|t| match t.1 {
            '{' => 1,
            '}' => -1,
            _ => 0,
        })
        .sum();
    let next = list.get(list.partition_point(|t| t.0 <= close)).map(|t| t.1);
    let (a, _) = trim(rope, close + 1, rope.len_chars());
    // `int A::f(…) {`: the type stands before the class.
    let mut name_pos = name_pos;
    let mut qualified = false;
    while name_pos > 2 && rope.char(name_pos - 1) == ':' && rope.char(name_pos - 2) == ':' {
        qualified = true;
        name_pos -= 2;
        while name_pos > 0 && crate::text::is_word_char(rope.char(name_pos - 1)) {
            name_pos -= 1;
        }
    }
    // Inside a function only a prototype: a type word stands before the name (not `return`).
    let (word, _) = {
        let mut p = name_pos;
        while p > 0 && rope.char(p - 1).is_whitespace() {
            p -= 1;
        }
        let end = p;
        while p > 0 && crate::text::is_word_char(rope.char(p - 1)) {
            p -= 1;
        }
        (rope.slice(p..end).to_string(), p)
    };
    let typed = !word.is_empty() && !["return", "case", "else", "do", "sizeof", "goto"].contains(&word.as_str());
    let mut q = name_pos;
    while q > 0 && rope.char(q - 1).is_whitespace() {
        q -= 1;
    }
    let pointer = q > 0 && rope.char(q - 1) == '*' && depth == 0;
    // `A::A(…) {` has no type; outside functions nothing is called before a `{`.
    let constructor = qualified && depth == 0 && next == Some('{');
    (typed || pointer || constructor)
        && matches!(next, Some(';' | '{'))
        && a < rope.len_chars()
        && matches!(rope.char(a), ';' | '{')
}

/// Dropping this argument could drop an effect: a call, `++`, `--` or an assignment.
pub fn side_effect(arg: &str) -> bool {
    let c: Vec<char> = arg.chars().collect();
    let mut quote = None;
    let mut escaped = false;
    for i in 0..c.len() {
        match (quote, c[i]) {
            (Some(_), _) if escaped => escaped = false,
            (Some(_), '\\') => escaped = true,
            (Some(q), ch) if ch == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c[i]),
            (None, '(') => {
                let before = c[..i].iter().rev().find(|x| !x.is_whitespace());
                if before.is_some_and(|b| b.is_alphanumeric() || *b == '_' || *b == ')') {
                    return true; // a call
                }
            }
            (None, '+' | '-') if c.get(i + 1) == Some(&c[i]) => return true,
            (None, '=') => {
                let prev = i.checked_sub(1).map(|j| c[j]);
                let next = c.get(i + 1).copied();
                let shift = i >= 2 && (c[i - 1] == '<' || c[i - 1] == '>') && c[i - 2] == c[i - 1];
                let compare = matches!(prev, Some('=' | '!' | '<' | '>')) || next == Some('=');
                if shift || !compare {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: &str = "int sum(int a, char *s[], int (*f)(int, int));\nint sum(int a, char *s[], int (*f)(int, int)) {\n    return a;\n}\nint main(void) {\n    return sum(g(1, 2), \"x,y\", /* , */ 0) + sum (3, 0, 0);\n}\n";

    fn at(s: &str, nth: usize) -> usize {
        T.match_indices(s).nth(nth).unwrap().0
    }

    fn texts(r: &Rope, p: &[(usize, usize)]) -> Vec<String> {
        p.iter().map(|&(a, b)| r.slice(a..b).to_string()).collect()
    }

    #[test]
    fn parts_of_lists() {
        let r = Rope::from_str(T);
        let (o, c) = call_parens(&r, Lang::C, at("sum", 2)).unwrap();
        assert_eq!(texts(&r, &parts(&r, Lang::C, o, c)), ["g(1, 2)", "\"x,y\"", "0"]);
        let (o, c) = call_parens(&r, Lang::C, at("sum", 0)).unwrap();
        assert_eq!(texts(&r, &parts(&r, Lang::C, o, c)), ["int a", "char *s[]", "int (*f)(int, int)"]);
        let (o, c) = call_parens(&r, Lang::C, at("sum", 3)).unwrap();
        assert_eq!(texts(&r, &parts(&r, Lang::C, o, c)), ["3", "0", "0"], "space before (");
        let e = Rope::from_str("void f(void);\nvoid g();\n");
        let (o, c) = call_parens(&e, Lang::C, 5).unwrap();
        assert_eq!(texts(&e, &parts(&e, Lang::C, o, c)), ["void"]);
        let (o, c) = call_parens(&e, Lang::C, 19).unwrap();
        assert!(parts(&e, Lang::C, o, c).is_empty());
    }

    #[test]
    fn names_of_parameters() {
        assert_eq!(param_name("int n").as_deref(), Some("n"));
        assert_eq!(param_name("const char *s").as_deref(), Some("s"));
        assert_eq!(param_name("char *s[]").as_deref(), Some("s"));
        assert_eq!(param_name("int a[10]").as_deref(), Some("a"));
        assert_eq!(param_name("int (*f)(int, int)").as_deref(), Some("f"));
        assert_eq!(param_name("void"), None);
        assert_eq!(param_name("struct point"), None, "a type without a name");
    }

    #[test]
    fn declarations_and_calls() {
        let r = Rope::from_str(T);
        assert!(is_declaration(&r, Lang::C, at("sum", 0)), "prototype");
        assert!(is_declaration(&r, Lang::C, at("sum", 1)), "definition");
        assert!(!is_declaration(&r, Lang::C, at("sum", 2)), "call");
        assert!(call_parens(&Rope::from_str("p = sum;\n"), Lang::C, 4).is_none(), "used as a pointer");
    }

    #[test]
    fn effects() {
        for a in ["g(1)", "i++", "--i", "x = 2", "a += 1"] {
            assert!(side_effect(a), "{a}");
        }
        for a in ["x", "1 + 2", "a == b", "\"(\"", "p->x", "a[i]", "x <= 2"] {
            assert!(!side_effect(a), "{a}");
        }
    }

    #[test]
    fn review_slashes_in_block_comments_escaped_quotes_and_qualifiers() {
        let t = "int x = sum(a /* // */, b /* c */);\n";
        let r = Rope::from_str(t);
        let (o, c) = call_parens(&r, Lang::C, t.find("sum").unwrap()).unwrap();
        assert_eq!(texts(&r, &parts(&r, Lang::C, o, c)), ["a", "b"], "`//` in a block comment starts nothing");
        assert!(side_effect("x == '\\\\' ? g() : 0"), "the call after an escaped backslash");
        assert!(side_effect("\"a\\\\\" + f(1)"));
        assert!(!side_effect("'\\''"));
        assert_eq!(param_name("int *restrict"), None);
        assert_eq!(param_name("char *restrict s").as_deref(), Some("s"));
        assert_eq!(param_name("_Atomic int"), None);
    }

    #[test]
    fn review_line_comments_and_local_prototypes() {
        let t = "int x = sum(1, /*first*/ 2 // second\n);\nint f(void) {\n    int sum(int, int);\n    return sum(1, 2);\n}\n";
        let r = Rope::from_str(t);
        let (o, c) = call_parens(&r, Lang::C, t.find("sum").unwrap()).unwrap();
        assert_eq!(texts(&r, &parts(&r, Lang::C, o, c)), ["1", "2"]);
        let local = t.match_indices("sum").nth(1).unwrap().0;
        assert!(is_declaration(&r, Lang::C, local), "a prototype inside a function");
        let call = t.match_indices("sum").nth(2).unwrap().0;
        assert!(!is_declaration(&r, Lang::C, call));
        assert!(!is_declaration(&r, Lang::C, t.find("sum").unwrap()), "an initializer calls it");
        let ptr = Rope::from_str("static char *sum(int a);\n");
        assert!(is_declaration(&ptr, Lang::C, 13));
        let lead = Rope::from_str("sum( // a\n    1, 2);\n");
        let (o, c) = call_parens(&lead, Lang::C, 0).unwrap();
        assert_eq!(texts(&lead, &parts(&lead, Lang::C, o, c)), ["1", "2"]);
    }
}

#[cfg(test)]
mod qa2_tests {
    use super::*;

    #[test]
    fn qualified_cpp_definitions_are_declarations() {
        let t = "int A::f(int a) { return B::g(a); }\nA::A(int x) { h::i(x); }\n";
        let r = Rope::from_str(t);
        let at = |w: &str| is_declaration(&r, Lang::C, t.find(w).unwrap());
        assert!(at("f(int"));
        assert!(at("A(int"));
        assert!(!at("g(a)"));
        assert!(!at("i(x)"));
    }
}
