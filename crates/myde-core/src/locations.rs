//! `file:line[:col]` places in compiler, linker and sanitizer output (Spec 7.3).

use regex::{Captures, Regex};
use std::path::PathBuf;
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
    Note,
    /// Sanitizer stack frames, `In file included from`, make.
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Loc {
    /// Char columns of `path:line[:col]` in the line.
    pub start: usize,
    pub end: usize,
    pub path: String,
    /// 1-based.
    pub line: usize,
    /// 1-based; 1 when the output has none.
    pub col: usize,
    pub severity: Severity,
}

/// Extensions of files with places.
const EXT: &str = "c|h|cc|cpp|cxx|hpp|hh|hxx|rs|py|go|java|js|mjs|cjs|jsx|ts|mts|cts|tsx|sh|bash|zsh|sql";

/// `path:line[:col]` without blanks in the path, anywhere in the line.
fn place_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        let names = r"Makefile|makefile|GNUmakefile|CMakeLists\.txt";
        Regex::new(&format!(r"(?:^|[\s(\[])((?:[\w.+\-]*/)*(?:[\w.+\-]+\.(?:{EXT})|{names})):(\d+)(?::(\d+))?"))
            .expect("valid regex")
    })
}

/// Formats that show where the path starts and ends, so it may hold any character. Groups: path,
/// line, column.
fn exact_res() -> &'static [Regex] {
    static RE: OnceLock<Vec<Regex>> = OnceLock::new();
    RE.get_or_init(|| {
        [
            // rustc: `  --> src/main.rs:3:5`.
            r"^\s*(?:-->|:::) (.+):(\d+):(\d+)\s*$",
            // tsc: `a.ts(3,5): error TS2322: …`.
            r"^(\S.*)\((\d+),(\d+)\): (?:error|warning)",
            // psql: `psql:/p/a.sql:3: ERROR:  …`.
            r"^psql:(.+?):(\d+): ",
            // bash and dash: `/p/a.sh: line 4: …` (German: `Zeile 4`), `/p/a.sh: 4: …`.
            r"^([^\s:][^:]*): (?:line |Zeile )?(\d+): ",
            // Node names ES modules by URL: `file:///p/a.mjs:4:9`.
            r"file://(/[^\s:]+):(\d+)(?::(\d+))?",
        ]
        .map(|r| Regex::new(r).expect("valid regex"))
        .into()
    })
}

/// gcc's `path:line:col: error` for paths `place_re` does not know (`main (Kopie).c`).
fn diagnostic_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        let kinds = "fatal error|error|warning|note|runtime error";
        Regex::new(&format!(r"^([^\s:][^:]*\.(?:{EXT})):(\d+)(?::(\d+))?: (?:{kinds})")).expect("valid regex")
    })
}

/// `File "x.py", line 3` in a Python traceback.
fn python_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#"File "([^"]+)", line (\d+)"#).expect("valid regex"))
}

/// `%C3%9C` in a URL's path → `Ü`.
fn percent_decoded(s: &str) -> String {
    let mut out = Vec::with_capacity(s.len());
    let mut rest = s.as_bytes();
    while let Some((&b, tail)) = rest.split_first() {
        let hex = tail.get(..2).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok());
        match hex {
            Some(v) if b == b'%' => {
                out.push(v);
                rest = &tail[2..];
            }
            _ => {
                out.push(b);
                rest = tail;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// What the text after a place (`rest`) or the whole `line` says about it.
fn severity(line: &str, rest: &str) -> Severity {
    let starts = |keys: &[&str]| keys.iter().any(|k| rest.starts_with(k));
    // `: ***`: make; `: Error`: the assembler; `: ERROR`, `: FEHLER`, `: FATAL`: psql.
    if starts(&[": error", ": fatal error", ": ***", ": Error", ": ERROR", ": FEHLER", ": FATAL"])
        || rest.contains("runtime error")
        || line.contains("undefined reference")
        || line.contains("multiple definition")
        || line.starts_with("CMake Error")
    {
        Severity::Error
    } else if starts(&[": warning", ": WARNING", ": WARNUNG"]) || line.starts_with("CMake Warning") {
        Severity::Warning
    } else if starts(&[": note", ": NOTICE", ": HINWEIS", ": INFO"]) {
        Severity::Note
    } else {
        Severity::Other
    }
}

/// The place in groups 1 to 3 (path, line, column) of `c`.
fn place(line: &str, c: &Captures, severity: Severity) -> Option<Loc> {
    let path = c.get(1)?;
    let number = c.get(2)?;
    Some(Loc {
        start: line[..path.start()].chars().count(),
        end: line[..c.get(3).unwrap_or(number).end()].chars().count(),
        path: path.as_str().to_string(),
        line: number.as_str().parse::<usize>().ok()?.max(1),
        col: c.get(3).and_then(|m| m.as_str().parse().ok()).unwrap_or(1).max(1),
        severity,
    })
}

/// The first place in `line`, if any.
pub fn find(line: &str) -> Option<Loc> {
    if !line.bytes().any(|b| b.is_ascii_digit()) {
        return None;
    }
    if let Some(c) = python_re().captures(line) {
        return place(line, &c, Severity::Error);
    }
    let [arrow, tsc, psql, shell, url] = exact_res() else { return None };
    if let Some(c) = arrow.captures(line) {
        return place(line, &c, Severity::Other);
    }
    for re in [tsc, psql] {
        if let Some(c) = re.captures(line) {
            let end = c.get(3).map_or(c.get(2)?.end(), |m| m.end() + 1);
            return place(line, &c, severity(line, &line[end..]));
        }
    }
    if let Some(c) = url.captures(line) {
        return place(line, &c, Severity::Other).map(|l| Loc { path: percent_decoded(&l.path), ..l });
    }
    // Not the shell itself: `/bin/sh: 1: gcc: not found` names a line of a make recipe.
    // Nor a mere word before a place: `FAIL: 3: test.c:45: …`.
    let script = |c: &Captures| {
        !matches!(c[1].rsplit('/').next(), Some("sh" | "bash" | "dash" | "zsh"))
            && (c[1].contains(['/', '.']) || !place_re().is_match(line))
    };
    if let Some(c) = shell.captures(line).filter(script) {
        return place(line, &c, Severity::Error);
    }
    let c = place_re().captures(line).or_else(|| diagnostic_re().captures(line))?;
    let rest = &line[c.get(3).or(c.get(2))?.end()..];
    let loc = place(line, &c, severity(line, rest))?;
    // gcc starts a diagnostic with the path as it got it, blanks included (`Übung 1/main.c`, an
    // absolute path below `Uni Kram/`): then the whole start of the line is the path.
    let path = c.get(1)?;
    let head = &line[..path.start()];
    let diagnostic =
        [": error", ": fatal error", ": warning", ": note", ": runtime error"].iter().any(|k| rest.starts_with(k));
    let spaced = diagnostic
        && head.ends_with(' ')
        && !head.starts_with(char::is_whitespace)
        && !head.contains(':')
        && (head.contains('/') || path.as_str().contains('/'));
    Some(if spaced { Loc { start: 0, path: line[..path.end()].to_string(), ..loc } } else { loc })
}

/// `find` for one line after the other: a place of rustc (`--> x.rs:3:5`) is as severe as the
/// message above it, which `header` keeps between the calls (start: `Severity::Other`).
pub fn find_next(line: &str, header: &mut Severity) -> Option<Loc> {
    let kinds = [("error", Severity::Error), ("warning", Severity::Warning), ("note", Severity::Note)];
    if let Some((_, s)) =
        kinds.iter().find(|(k, _)| line.strip_prefix(k).is_some_and(|r| r.starts_with(':') || r.starts_with('[')))
    {
        *header = *s;
    }
    let mut loc = find(line)?;
    if line.trim_start().starts_with("-->") {
        loc.severity = std::mem::replace(header, Severity::Other);
    }
    Some(loc)
}

/// The file of a place found in `line`; `file` looks a path up. `find` cuts a path at a blank
/// where the format does not tell its start (`in main /home/s/Uni Kram/main.c:3`): then longer
/// paths to the left are tried. The whole start of the line comes first (gcc: `Blatt 1.c:3:5`),
/// because a file named like its last word may exist too.
pub fn resolve(line: &str, loc: Loc, file: &dyn Fn(&str) -> Option<PathBuf>) -> Option<(Loc, PathBuf)> {
    /// Words tried to the left.
    const MAX_WORDS: usize = 8;
    let at = line.char_indices().nth(loc.start).map_or(line.len(), |(i, _)| i);
    let (head, tail) = line.split_at(at);
    // A decoded URL is not in the line as such.
    if head.is_empty() || !tail.starts_with(&loc.path) {
        return file(&loc.path).map(|p| (loc, p));
    }
    let words =
        head.char_indices().rev().filter(|(_, c)| " ([".contains(*c)).map(|(i, _)| i + 1).skip_while(|i| *i == at);
    let starts = [0, at].into_iter().chain(words.take(MAX_WORDS));
    for s in starts {
        let path = &line[s..at + loc.path.len()];
        if path.starts_with(char::is_whitespace) {
            continue;
        }
        if let Some(p) = file(path) {
            return Some((Loc { start: line[..s].chars().count(), path: path.to_string(), ..loc }, p));
        }
    }
    None
}

/// Line of the file an error of sqlite3 is about (`Parse error near line 2: …`, older versions
/// `Error: near line 2: …`): sqlite3 does not name the file.
pub fn sqlite_line(line: &str) -> Option<usize> {
    let (kind, rest) = line.split_once("near line ")?;
    if !["Parse error ", "Runtime error ", "Error: ", "Error "].contains(&kind) {
        return None;
    }
    // sqlite3 from 3.50 on: `near line 2 of /p/a.sql: …`.
    rest.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()
}

/// The symbol of an `undefined reference to `foo'` line.
pub fn undefined_reference(line: &str) -> Option<&str> {
    const KEY: &str = "undefined reference to ";
    let rest = &line[line.find(KEY)? + KEY.len()..];
    let rest = rest.trim_start_matches(['`', '\'', '‘']);
    let end = rest.find(|c: char| !(c.is_alphanumeric() || c == '_')).unwrap_or(rest.len());
    (end > 0).then(|| &rest[..end])
}

/// Errors and warnings in build output; linker errors without a place count as errors.
pub fn count(lines: &[String]) -> (usize, usize) {
    let (mut errors, mut warnings) = (0, 0);
    let mut header = Severity::Other;
    for l in lines {
        match find_next(l, &mut header).map(|p| p.severity) {
            Some(Severity::Error) => errors += 1,
            Some(Severity::Warning) => warnings += 1,
            _ if l.contains("undefined reference") => errors += 1,
            _ => {}
        }
    }
    (errors, warnings)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn loc(line: &str) -> Loc {
        find(line).unwrap_or_else(|| panic!("no place in {line:?}"))
    }

    #[test]
    fn places_of_other_languages() {
        let r = loc("  --> src/main.rs:2:5");
        assert_eq!((r.path.as_str(), r.line, r.col), ("src/main.rs", 2, 5));
        let p = loc("  File \"/home/s/x.py\", line 3, in <module>");
        assert_eq!((p.path.as_str(), p.line, p.col, p.severity), ("/home/s/x.py", 3, 1, Severity::Error));
        let j = loc("Main.java:3: error: ';' expected");
        assert_eq!((j.path.as_str(), j.line, j.severity), ("Main.java", 3, Severity::Error));
        let g = loc("./main.go:7:2: undefined: x");
        assert_eq!((g.path.as_str(), g.line, g.col), ("./main.go", 7, 2));
        let c = loc("a.cpp:1:1: error: x");
        assert_eq!(c.path, "a.cpp");
        assert!(find("    at Object.<anonymous> (/t/a.js:4:9)").is_some_and(|l| l.path == "/t/a.js" && l.line == 4));
    }

    #[test]
    fn gcc_errors_warnings_and_notes() {
        let l = loc("main.c:12:5: error: expected ';' before 'return'");
        assert_eq!((l.start, l.end, l.path.as_str(), l.line, l.col), (0, 11, "main.c", 12, 5));
        assert_eq!(l.severity, Severity::Error);
        let w = loc("src/liste.c:3:10: warning: unused variable 'x' [-Wunused-variable]");
        assert_eq!((w.path.as_str(), w.line, w.col, w.severity), ("src/liste.c", 3, 10, Severity::Warning));
        assert_eq!(loc("main.c:2:1: fatal error: liste.h: No such file").severity, Severity::Error);
        assert_eq!(loc("liste.h:1:6: note: declared here").severity, Severity::Note);
        assert_eq!(loc("In file included from main.c:2:").severity, Severity::Other);
    }

    #[test]
    fn linker_sanitizer_and_make_places() {
        let l = loc("/usr/bin/ld: main.c:5:(.text+0x9): undefined reference to `foo'");
        assert_eq!((l.path.as_str(), l.line, l.col, l.severity), ("main.c", 5, 1, Severity::Error));
        assert_eq!(l.start, "/usr/bin/ld: ".len());
        let a = loc("    #0 0x55d0c2a3b1c9 in main /tmp/p/main.c:12");
        assert_eq!((a.path.as_str(), a.line, a.severity), ("/tmp/p/main.c", 12, Severity::Other));
        assert_eq!(loc("main.c:7:9: runtime error: signed integer overflow").severity, Severity::Error);
        let m = loc("make: *** [Makefile:3: all] Error 1");
        assert_eq!((m.path.as_str(), m.line), ("Makefile", 3));
    }

    #[test]
    fn no_false_places_and_char_columns() {
        for s in ["http://example.com:80/x", "Zahl: 12", "a.c:", "main.c: In function 'main':", "x.o:12"] {
            assert_eq!(find(s), None, "{s}");
        }
        let l = loc("Fehler in äöü main.c:1:2: error: x");
        assert_eq!((l.start, l.end), (14, 24), "char columns, not bytes");
    }

    #[test]
    fn undefined_names_and_counts() {
        assert_eq!(undefined_reference("main.c:5:(.text+0x9): undefined reference to `hilfe'"), Some("hilfe"));
        assert_eq!(undefined_reference("main.c:(.text+0x9): undefined reference to ‘hilfe’"), Some("hilfe"));
        assert_eq!(undefined_reference("main.c:3:1: error: x"), None);
        let out: Vec<String> = [
            "main.c:3:5: error: a",
            "main.c:4:5: warning: b",
            "main.c:(.text+0x9): undefined reference to `f'",
            "collect2: error: ld returned 1 exit status",
        ]
        .map(String::from)
        .to_vec();
        assert_eq!(count(&out), (2, 1));
    }
}

#[cfg(test)]
mod qa_tests {
    use super::*;

    #[test]
    fn diagnostics_of_files_in_folders_with_spaces_name_the_whole_path() {
        // gcc prints the path as it got it: `Übung 1/main.c` (auto build, relative to the
        // root) or absolute (CMake). Cut at the blank, the place pointed to a missing `1/main.c`.
        let l = find("Übung 1/main.c:3:5: error: expected ';'").unwrap();
        assert_eq!((l.start, l.path.as_str(), l.line, l.col), (0, "Übung 1/main.c", 3, 5));
        assert_eq!(l.severity, Severity::Error);
        let a = find("/home/s/Uni Kram/Blatt 2/liste.c:10:1: warning: x [-Wall]").unwrap();
        assert_eq!((a.path.as_str(), a.severity), ("/home/s/Uni Kram/Blatt 2/liste.c", Severity::Warning));
        let n = find("Übung 1/liste.h:1:6: note: declared here").unwrap();
        assert_eq!(n.path, "Übung 1/liste.h");
        let u = find("Übung 1/main.c:7:9: runtime error: signed integer overflow").unwrap();
        assert_eq!(u.path, "Übung 1/main.c");
        // Lines that are no diagnostic of their own keep the place after the last blank.
        assert_eq!(find("In file included from main.c:2:").unwrap().path, "main.c");
        assert_eq!(find("    #0 0x55 in main /tmp/p/main.c:12").unwrap().path, "/tmp/p/main.c");
        assert_eq!(find("/usr/bin/ld: main.c:5:(.text+0x9): undefined reference to `f'").unwrap().path, "main.c");
        assert_eq!(find("Fehler in äöü main.c:1:2: error: x").unwrap().path, "main.c");
    }
}

#[cfg(test)]
mod qa2_tests {
    use super::*;

    fn loc(line: &str) -> (String, usize, usize, Severity) {
        let l = find(line).unwrap_or_else(|| panic!("no place in {line:?}"));
        (l.path, l.line, l.col, l.severity)
    }

    #[test]
    fn places_of_every_tool_myde_starts() {
        let e = Severity::Error;
        for (line, path, at, col, sev) in [
            ("src/a b.ts(3,5): error TS2322: Type 'string' is not", "src/a b.ts", 3, 5, e),
            ("psql:/p/Blatt 1.sql:4: ERROR:  syntax error", "/p/Blatt 1.sql", 4, 1, e),
            ("psql:/p/a.sql:4: FEHLER:  Syntaxfehler", "/p/a.sql", 4, 1, e),
            ("psql:/p/a.sql:1: NOTICE:  table \"x\" does not exist, skipping", "/p/a.sql", 1, 1, Severity::Note),
            ("/p/Ü 1/s.sh: line 4: gibtsnicht: command not found", "/p/Ü 1/s.sh", 4, 1, e),
            ("/p/s.sh: Zeile 4: gibtsnicht: Kommando nicht gefunden.", "/p/s.sh", 4, 1, e),
            ("/p/s.sh: 4: gibtsnicht: not found", "/p/s.sh", 4, 1, e),
            ("file:///p/%C3%9C%20b/a.mjs:2", "/p/Ü b/a.mjs", 2, 1, Severity::Other),
            ("    at f (file:///p/100%/a.mjs:1:22)", "/p/100%/a.mjs", 1, 22, Severity::Other),
            (" --> main (Kopie).rs:2:5", "main (Kopie).rs", 2, 5, Severity::Other),
            ("main (Kopie).c:3:12: error: x", "main (Kopie).c", 3, 12, e),
            ("Makefile:3: *** missing separator.  Stop.", "Makefile", 3, 1, e),
            ("CMake Error at CMakeLists.txt:3 (add_executabel):", "CMakeLists.txt", 3, 1, e),
        ] {
            assert_eq!(loc(line), (path.to_string(), at, col, sev), "{line}");
        }
        for line in ["/bin/sh: 1: gcc: not found", "bash: line 1: x: command not found", "Summe: 12"] {
            assert_eq!(find(line), None, "{line}");
        }
    }

    #[test]
    fn rustc_places_take_the_severity_of_their_message() {
        let out: Vec<String> = [
            "warning: unused variable: `u`",
            " --> a.rs:2:9",
            "error[E0308]: mismatched types",
            " --> a.rs:3:18",
            "note: function defined here",
            " --> a.rs:9:4",
            "error: aborting due to 1 previous error; 1 warning emitted",
        ]
        .map(String::from)
        .into();
        assert_eq!(count(&out), (1, 1));
    }

    #[test]
    fn a_path_with_blanks_is_found_where_the_line_does_not_tell_its_start() {
        let disk = ["/h/Uni Kram/main.c", "Blatt 1.c", "1.c", "/h/Uni Kram/a.js"];
        let file = |p: &str| disk.contains(&p).then(|| PathBuf::from(p));
        let at =
            |line: &str| resolve(line, find(line).unwrap(), &file).map(|(l, p)| (l.start, p.display().to_string()));
        let some = |s: usize, p: &str| Some((s, p.to_string()));
        assert_eq!(at("    #0 0x55 in main /h/Uni Kram/main.c:12"), some(20, "/h/Uni Kram/main.c"));
        assert_eq!(at("    at f (/h/Uni Kram/a.js:1:22)"), some(10, "/h/Uni Kram/a.js"));
        assert_eq!(at("Blatt 1.c:3:5: error: x"), some(0, "Blatt 1.c"), "not the 1.c beside it");
        assert_eq!(at("In file included from Blatt 1.c:3:"), some(28, "1.c"), "shortest when nothing tells");
        assert_eq!(at("In file included from fehlt.c:3:"), None);
    }

    #[test]
    fn sqlite_names_only_the_line() {
        assert_eq!(sqlite_line("Parse error near line 2: near \"selct\": syntax error"), Some(2));
        assert_eq!(sqlite_line("Runtime error near line 12: UNIQUE constraint failed: t.a"), Some(12));
        assert_eq!(sqlite_line("Error: near line 7: no such table: x"), Some(7));
        assert_eq!(sqlite_line("Parse error near line 2 of /p/q.sql: near \"selct\": syntax error"), Some(2));
        assert_eq!(sqlite_line("it is near line 7: x"), None);
    }

    #[test]
    fn a_word_and_a_number_before_a_place_are_no_script() {
        let l = find("FAIL: 3: test.c:45: expected 1").unwrap();
        assert_eq!((l.path.as_str(), l.line), ("test.c", 45));
        assert_eq!(find("skript: line 4: foo: command not found").unwrap().path, "skript");
        assert_eq!(find("./t.sh: line 4: a.c:3: x").unwrap().path, "./t.sh");
    }
}
