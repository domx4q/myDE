//! Live templates: JetBrains-style `$name$` fields, body indentation and the field session.

use crate::selection::{Selection, Selections};
use crate::transaction::{Assoc, Change, map_through};

/// A template body after parsing: plain text plus field and end positions (char offsets into `text`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Parsed {
    pub text: String,
    /// Fields in order of first appearance, each with all its occurrences `(from, to)`.
    pub fields: Vec<Vec<(usize, usize)>>,
    pub end: Option<usize>,
}

/// Field navigation after an expansion. Positions are document char offsets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Session {
    fields: Vec<Vec<(usize, usize)>>,
    end: usize,
    current: usize,
}

fn is_name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

enum Piece {
    Text(String),
    Field(String, Option<String>),
    End,
}

/// Parses `$name$` (field with start value "name"), `$name:value$`, `$END$` and `$$` (a literal `$`).
/// Later occurrences without a value take the value of the first one that has one.
pub fn parse(body: &str) -> Result<Parsed, String> {
    let chars: Vec<char> = body.chars().collect();
    let mut pieces = Vec::new();
    let mut text = String::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] != '$' {
            text.push(chars[i]);
            i += 1;
            continue;
        }
        if chars.get(i + 1) == Some(&'$') {
            text.push('$');
            i += 2;
            continue;
        }
        let close = chars[i + 1..].iter().position(|&c| c == '$' || c == '\n').map(|k| i + 1 + k);
        let Some(j) = close.filter(|&j| chars[j] == '$') else {
            let line = chars[..i].iter().filter(|&&c| c == '\n').count() + 1;
            return Err(format!("`$` ohne Abschluss in Zeile {line}"));
        };
        let inner: String = chars[i + 1..j].iter().collect();
        let (name, value) = match inner.split_once(':') {
            Some((n, v)) => (n.to_string(), Some(v.to_string())),
            None => (inner, None),
        };
        if name.is_empty() || !name.chars().all(is_name_char) {
            return Err(format!("ungültiger Feldname „{name}“"));
        }
        if !text.is_empty() {
            pieces.push(Piece::Text(std::mem::take(&mut text)));
        }
        pieces.push(if name == "END" { Piece::End } else { Piece::Field(name, value) });
        i = j + 1;
    }
    if !text.is_empty() {
        pieces.push(Piece::Text(text));
    }
    let mut values: Vec<(&str, &str)> = Vec::new();
    for p in &pieces {
        if let Piece::Field(n, Some(v)) = p {
            if !values.iter().any(|x| x.0 == n.as_str()) {
                values.push((n.as_str(), v.as_str()));
            }
        }
    }
    let mut out = Parsed { text: String::new(), fields: Vec::new(), end: None };
    let mut names: Vec<&str> = Vec::new();
    let mut pos = 0;
    for p in &pieces {
        match p {
            Piece::Text(s) => {
                pos += s.chars().count();
                out.text.push_str(s);
            }
            Piece::End => out.end = Some(pos),
            Piece::Field(n, _) => {
                let value = values.iter().find(|x| x.0 == n.as_str()).map_or(n.as_str(), |x| x.1);
                let len = value.chars().count();
                let k = match names.iter().position(|x| *x == n.as_str()) {
                    Some(k) => k,
                    None => {
                        names.push(n.as_str());
                        out.fields.push(Vec::new());
                        out.fields.len() - 1
                    }
                };
                out.fields[k].push((pos, pos + len));
                out.text.push_str(value);
                pos += len;
            }
        }
    }
    Ok(out)
}

/// Prepares a body for insertion: leading tabs become `unit`; every non-empty line after the first
/// starts with `indent` (the indentation of the caret line).
pub fn indent_body(body: &str, indent: &str, unit: &str) -> String {
    body.split('\n')
        .enumerate()
        .map(|(i, line)| {
            let tabs = line.chars().take_while(|&c| c == '\t').count();
            let lead = if i == 0 || line.is_empty() { "" } else { indent };
            format!("{lead}{}{}", unit.repeat(tabs), &line[tabs..])
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Prepares a multi-line completion snippet for a line indented by `indent`, like `indent_body`.
/// Servers send keyword snippets unindented (clangd: `while (${1:expression}) {\n${0:statements}\n}`):
/// such lines get one level per `{` still open, so the body sits one level deeper and `}` under
/// the statement. Lines the server indented itself keep that indentation.
pub fn indent_snippet(snippet: &str, indent: &str, unit: &str) -> String {
    let mut depth = 0usize;
    let leveled: Vec<String> = snippet
        .split('\n')
        .enumerate()
        .map(|(i, line)| {
            let level = if line.starts_with('}') { depth.saturating_sub(1) } else { depth };
            let mut prev = ' ';
            for c in line.chars() {
                match c {
                    '{' if prev != '\\' => depth += 1,
                    '}' if prev != '\\' => depth = depth.saturating_sub(1),
                    _ => {}
                }
                prev = c;
            }
            if i == 0 || line.is_empty() || line.starts_with([' ', '\t']) {
                line.to_string()
            } else {
                format!("{}{line}", "\t".repeat(level))
            }
        })
        .collect();
    indent_body(&leveled.join("\n"), indent, unit)
}

/// One indentation step at a line indented by `indent`: a tab where the line is indented with
/// tabs (as Complete Statement does), else the editor's `unit`.
pub fn unit_at<'a>(indent: &str, unit: &'a str) -> &'a str {
    if indent.contains('\t') { "\t" } else { unit }
}

impl Session {
    /// `offset` is where `p.text` was inserted. `None` when the template has no fields.
    pub fn new(p: &Parsed, offset: usize) -> Option<Session> {
        if p.fields.is_empty() {
            return None;
        }
        let fields = p.fields.iter().map(|occ| occ.iter().map(|&(a, b)| (offset + a, offset + b)).collect()).collect();
        let end = offset + p.end.unwrap_or(p.text.chars().count());
        Some(Session { fields, end, current: 0 })
    }

    /// One field linking `places` (e.g. all uses of a name being renamed); `places[primary]`
    /// becomes the first occurrence and the session ends at its end.
    pub fn linked(places: &[(usize, usize)], primary: usize) -> Session {
        let mut field = places.to_vec();
        let first = field.remove(primary);
        field.insert(0, first);
        Session { fields: vec![field], end: first.1, current: 0 }
    }

    /// The occurrences of the current field, the primary one first.
    pub fn places(&self) -> &[(usize, usize)] {
        &self.fields[self.current]
    }

    /// One selection per occurrence of the current field; the first occurrence is primary.
    pub fn selections(&self) -> Selections {
        let ranges = self.fields[self.current].iter().map(|&(a, b)| Selection::new(a, b)).collect();
        Selections::new(ranges, 0)
    }

    /// Moves to the next or previous field. `false` after the last field: the session is over and
    /// must be dropped (the caret goes to `end()`).
    pub fn step(&mut self, forward: bool) -> bool {
        if forward {
            self.current += 1;
            self.current < self.fields.len()
        } else {
            self.current = self.current.saturating_sub(1);
            true
        }
    }

    pub fn end(&self) -> usize {
        self.end
    }

    /// Whether `pos` lies in the first occurrence of the current field (both ends included).
    pub fn contains(&self, pos: usize) -> bool {
        let (a, b) = self.fields[self.current][0];
        a <= pos && pos <= b
    }

    /// Whether an edit of `from..to` stays inside an occurrence of the current field.
    pub fn covers(&self, from: usize, to: usize) -> bool {
        self.fields[self.current].iter().any(|&(a, b)| a <= from && to <= b)
    }

    /// Follows document edits; text typed at a field's edges belongs to the field.
    pub fn map(&mut self, log: &[Vec<Change>]) {
        for occ in &mut self.fields {
            for r in occ.iter_mut() {
                let a = map_through(log, r.0, Assoc::Before);
                *r = (a, map_through(log, r.1, Assoc::After).max(a));
            }
        }
        self.end = map_through(log, self.end, Assoc::After);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FORI: &str = "for (int $i$ = 0; $i$ < $n$; $i$++) {\n\t$END$\n}";

    fn ranges(s: &Selections) -> Vec<(usize, usize)> {
        s.ranges().iter().map(|r| (r.from(), r.to())).collect()
    }

    #[test]
    fn linked_places_put_the_primary_first_and_end_there() {
        let mut s = Session::linked(&[(4, 9), (30, 35), (50, 55)], 1);
        assert_eq!(s.places(), &[(30, 35), (4, 9), (50, 55)]);
        assert_eq!(ranges(&s.selections()), vec![(4, 9), (30, 35), (50, 55)]);
        assert_eq!(s.selections().primary().from(), 30);
        assert_eq!(s.end(), 35);
        assert!(s.covers(5, 7) && s.covers(52, 55) && !s.covers(10, 11));
        assert!(!s.step(true), "a single field: Tab ends the session");
    }

    #[test]
    fn parse_fields_occurrences_and_end() {
        let p = parse(FORI).unwrap();
        assert_eq!(p.text, "for (int i = 0; i < n; i++) {\n\t\n}");
        assert_eq!(p.fields, vec![vec![(9, 10), (16, 17), (23, 24)], vec![(20, 21)]]);
        assert_eq!(p.end, Some(31));
    }

    #[test]
    fn defaults_dollar_and_inherited_values() {
        let p = parse("printf(\"$fmt:%d\\n$\", $x$);$$ $t:int$ $t$").unwrap();
        assert_eq!(p.text, "printf(\"%d\\n\", x);$ int int");
        assert_eq!(p.fields, vec![vec![(8, 12)], vec![(15, 16)], vec![(20, 23), (24, 27)]]);
        assert_eq!(p.end, None);
    }

    #[test]
    fn parse_errors_name_the_problem() {
        assert!(parse("a $b").unwrap_err().contains("Zeile 1"));
        assert!(parse("x\ny $b\n$").unwrap_err().contains("Zeile 2"));
        assert!(parse("$a b$").unwrap_err().contains("Feldname"));
        assert!(parse("$:x$").unwrap_err().contains("Feldname"));
    }

    #[test]
    fn parse_counts_chars_not_bytes() {
        let p = parse("// Grüße $who:Wörld$ $who$").unwrap();
        assert_eq!(p.text, "// Grüße Wörld Wörld");
        assert_eq!(p.fields, vec![vec![(9, 14), (15, 20)]]);
    }

    #[test]
    fn indent_body_converts_tabs_and_indents_following_lines() {
        assert_eq!(indent_body("if {\n\tx;\n\n}", "  ", "    "), "if {\n      x;\n\n  }");
        assert_eq!(indent_body("\tx", "  ", "\t"), "\tx");
    }

    #[test]
    fn snippet_bodies_go_one_level_deeper_and_the_brace_under_the_statement() {
        // clangd's `while` snippet has no indentation at all.
        let w = "while (${1:expression}) {\n${0:statements}\n}";
        assert_eq!(
            indent_snippet(w, "        ", "    "),
            "while (${1:expression}) {\n            ${0:statements}\n        }"
        );
        assert_eq!(indent_snippet(w, "\t", "\t"), "while (${1:expression}) {\n\t\t${0:statements}\n\t}");
        let nested = "if (x) {\nif (y) {\n$0\n}\n} else {\n}";
        assert_eq!(indent_snippet(nested, "", "  "), "if (x) {\n  if (y) {\n    $0\n  }\n} else {\n}");
        assert_eq!(indent_snippet("a {\n  b\n}", "  ", "    "), "a {\n    b\n  }", "own indentation stays");
        assert_eq!(indent_snippet("x\n\ty", "", "  "), "x\n  y", "a leading tab is one level");
        assert_eq!(indent_snippet("s(\"\\}\")\nt", " ", "  "), "s(\"\\}\")\n t", "escaped braces do not count");
        assert_eq!(indent_snippet("one", "    ", "    "), "one");
    }

    #[test]
    fn a_line_indented_with_tabs_steps_by_tabs() {
        assert_eq!(unit_at("\t\t", "    "), "\t");
        assert_eq!(unit_at("    ", "  "), "  ");
        assert_eq!(unit_at("", "\t"), "\t");
    }

    #[test]
    fn session_selects_fields_follows_edits_and_ends() {
        let p = parse(FORI).unwrap();
        let mut s = Session::new(&p, 2).unwrap();
        assert_eq!(ranges(&s.selections()), vec![(11, 12), (18, 19), (25, 26)]);
        // Typing "idx" over every occurrence of `i` grows each occurrence.
        let ch = |from, to| Change { from, to, text: "idx".into() };
        s.map(&[vec![ch(11, 12), ch(18, 19), ch(25, 26)]]);
        assert_eq!(ranges(&s.selections()), vec![(11, 14), (20, 23), (29, 32)]);
        assert!(s.contains(14) && !s.contains(15));
        assert!(s.step(true));
        assert_eq!(ranges(&s.selections()), vec![(26, 27)], "two grown `i` before `n`");
        assert!(s.step(false));
        assert_eq!(ranges(&s.selections()), vec![(11, 14), (20, 23), (29, 32)]);
        assert!(s.step(false), "stays on the first field");
        assert!(s.step(true));
        assert!(!s.step(true), "after the last field the session is over");
        assert_eq!(s.end(), 2 + 31 + 6);
    }

    #[test]
    fn empty_field_grows_when_typing_at_it() {
        let p = parse("$a:$;").unwrap();
        let mut s = Session::new(&p, 0).unwrap();
        assert_eq!(ranges(&s.selections()), vec![(0, 0)]);
        s.map(&[vec![Change { from: 0, to: 0, text: "q".into() }]]);
        assert_eq!(ranges(&s.selections()), vec![(0, 1)]);
        assert!(s.contains(1));
        assert_eq!(s.end(), 2, "no $END$: end of text");
    }

    #[test]
    fn templates_without_fields_have_no_session() {
        assert!(Session::new(&parse("int main(void) {\n\t$END$\n}").unwrap(), 0).is_none());
    }

    #[test]
    fn covers_only_edits_inside_the_current_field() {
        let s = Session::new(&parse(FORI).unwrap(), 0).unwrap();
        assert!(s.covers(9, 10) && s.covers(16, 16) && s.covers(24, 24));
        assert!(!s.covers(8, 9), "Backspace at the field start");
        assert!(!s.covers(20, 21), "another field");
    }
}
