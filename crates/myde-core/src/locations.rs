//! `file:line[:col]` places in compiler, linker and sanitizer output (Spec 7.3).

use regex::Regex;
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

fn place_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(?:^|[\s(\[])((?:[\w.+\-]*/)*(?:[\w.+\-]+\.(?:c|h|cc|cpp|cxx|hpp|hh|hxx|rs|py|go|java|js|mjs|cjs|ts|mts|sh)|Makefile|makefile|GNUmakefile|CMakeLists\.txt)):(\d+)(?::(\d+))?",
        )
        .expect("valid regex")
    })
}

/// `File "x.py", line 3` in a Python traceback.
fn python_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#"File "([^"]+)", line (\d+)"#).expect("valid regex"))
}

/// The first place in `line`, if any.
pub fn find(line: &str) -> Option<Loc> {
    if let Some(c) = python_re().captures(line) {
        let path = c.get(1)?;
        let end = c.get(0)?.end();
        return Some(Loc {
            start: line[..path.start()].chars().count(),
            end: line[..end].chars().count(),
            path: path.as_str().to_string(),
            line: c.get(2)?.as_str().parse::<usize>().ok()?.max(1),
            col: 1,
            severity: Severity::Error,
        });
    }
    let c = place_re().captures(line)?;
    let path = c.get(1)?;
    let number: usize = c.get(2)?.as_str().parse().ok()?;
    let col: usize = c.get(3).and_then(|m| m.as_str().parse().ok()).unwrap_or(1);
    let end = c.get(0)?.end();
    let rest = &line[end..];
    let severity = if rest.starts_with(": error")
        || rest.starts_with(": fatal error")
        || rest.contains("runtime error")
        || line.contains("undefined reference")
        || line.contains("multiple definition")
    {
        Severity::Error
    } else if rest.starts_with(": warning") {
        Severity::Warning
    } else if rest.starts_with(": note") {
        Severity::Note
    } else {
        Severity::Other
    };
    // gcc starts a diagnostic with the path as it got it, blanks included (`Übung 1/main.c`, an
    // absolute path below `Uni Kram/`): then the whole start of the line is the path.
    let head = &line[..path.start()];
    let diagnostic =
        [": error", ": fatal error", ": warning", ": note", ": runtime error"].iter().any(|k| rest.starts_with(k));
    let spaced = diagnostic
        && head.ends_with(' ')
        && !head.starts_with(char::is_whitespace)
        && !head.contains(':')
        && (head.contains('/') || path.as_str().contains('/'));
    let from = if spaced { 0 } else { path.start() };
    Some(Loc {
        start: line[..from].chars().count(),
        end: line[..end].chars().count(),
        path: line[from..path.end()].to_string(),
        line: number.max(1),
        col: col.max(1),
        severity,
    })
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
    for l in lines {
        match find(l).map(|p| p.severity) {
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
