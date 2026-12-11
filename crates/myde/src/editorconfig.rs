//! What a project's `.editorconfig` (editorconfig.org) sets for a file: read as data only, for
//! the editor's indentation, the final line break on saving and for formatters that run without
//! their own configuration.

use myde_core::Settings;
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// The indentation an `.editorconfig` sets for a file; `None` where it says nothing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Indent {
    pub tabs: Option<bool>,
    pub size: Option<usize>,
    pub tab_width: Option<usize>,
}

impl Indent {
    /// Reads the `.editorconfig` files for `file` (once per open or reload: not per key).
    pub fn of(file: &Path) -> Indent {
        let ec = properties(file);
        let get = |k: &str| ec.get(k).map(String::as_str);
        // At most 16, like config.toml: a huge number would make lines of millions of blanks.
        let num = |k: &str| get(k).and_then(|v| v.parse::<usize>().ok()).filter(|&n| n > 0).map(|n| n.min(16));
        // The way prettier maps it: `indent_size = tab` means tabs.
        let tabs = if get("indent_size") == Some("tab") {
            Some(true)
        } else {
            get("indent_style").and_then(|s| match s {
                "tab" => Some(true),
                "space" => Some(false),
                _ => None,
            })
        };
        Indent { tabs, size: num("indent_size"), tab_width: num("tab_width") }
    }

    /// `base` (config.toml) with what the `.editorconfig` sets: it wins, as in JetBrains IDEs.
    pub fn apply(&self, base: &Settings) -> Settings {
        let mut s = base.clone();
        if let Some(n) = self.tab_width.or(self.size) {
            s.tab_width = n;
        }
        if self.tabs.unwrap_or(base.indent_unit == "\t") {
            s.indent_unit = "\t".into();
        } else if let Some(n) = self.size.or(self.tab_width) {
            s.indent_unit = " ".repeat(n);
        } else if base.indent_unit == "\t" {
            s.indent_unit = " ".repeat(base.tab_width);
        }
        s
    }
}

/// Whether `insert_final_newline = true` for `file`: saving ends it with a line break. `false`
/// removes none (a line break is never wrong).
pub fn final_newline(file: &Path) -> bool {
    properties(file).get("insert_final_newline").is_some_and(|v| v == "true")
}

/// `max_line_length` for `file`, the formatters' line length; at most 1000. `None` without it and
/// for `off` ("use the editor settings"): the formatter's own then.
pub fn max_line_length(file: &Path) -> Option<usize> {
    properties(file).get("max_line_length")?.parse::<usize>().ok().filter(|&n| n > 0).map(|n| n.min(1000))
}

/// One `[glob]` section with its `key = value` pairs.
type Section = (String, Vec<(String, String)>);

/// The properties for `file`, keys and values in lower case: the `.editorconfig` files from its
/// folder up to the one with `root = true`; a closer file and a later section win.
pub fn properties(file: &Path) -> HashMap<String, String> {
    let mut found = Vec::new();
    for dir in file.ancestors().skip(1) {
        let Ok(text) = std::fs::read_to_string(dir.join(".editorconfig")) else { continue };
        let (root, sections) = parse(&text);
        found.push((dir, sections));
        if root {
            break;
        }
    }
    let mut props = HashMap::new();
    for (dir, sections) in found.iter().rev() {
        let Ok(rel) = file.strip_prefix(dir) else { continue };
        let rel: Vec<char> = rel.to_string_lossy().chars().collect();
        for (_, pairs) in sections.iter().filter(|(glob, _)| section_matches(glob, &rel)) {
            for (k, v) in pairs {
                if v == "unset" {
                    props.remove(k);
                } else {
                    props.insert(k.clone(), v.clone());
                }
            }
        }
    }
    props
}

/// Whether `root = true` stands before the first section, and the sections.
fn parse(text: &str) -> (bool, Vec<Section>) {
    let (mut root, mut sections) = (false, Vec::<Section>::new());
    for line in text.trim_start_matches('\u{feff}').lines().map(str::trim) {
        if line.starts_with(['#', ';']) {
            continue;
        }
        if let Some(glob) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            sections.push((glob.to_string(), Vec::new()));
        } else if let Some((k, v)) = line.split_once('=') {
            // The values used here are one word: this also drops a comment behind them.
            let (k, v) = (k.trim().to_lowercase(), v.split_whitespace().next().unwrap_or("").to_lowercase());
            match sections.last_mut() {
                Some(s) => s.1.push((k, v)),
                None => root |= k == "root" && v == "true",
            }
        }
    }
    (root, sections)
}

/// Whether the section `glob` covers `rel`, the file's path below the `.editorconfig`. A glob
/// without `/` matches the file name in every folder, one with `/` the path from there.
fn section_matches(glob: &str, rel: &[char]) -> bool {
    // Real globs are short; a longer one would only cost time and stack (a project's file).
    if glob.chars().count() > MAX_GLOB_CHARS {
        return false;
    }
    let glob = match glob.strip_prefix('/') {
        Some(g) => g.to_string(),
        None if glob.contains('/') => glob.to_string(),
        None => format!("**/{glob}"),
    };
    alternatives(&glob).iter().any(|g| glob_match(&g.chars().collect::<Vec<_>>(), rel))
}

/// The longest section glob read; a longer section matches nothing.
const MAX_GLOB_CHARS: usize = 1024;

/// At most this many bytes of globs from one section's `{a,b}`: `{a,b}` 40 times would be 2^40.
const MAX_ALTERNATIVE_BYTES: usize = 64 * 1024;

/// The globs `{a,b}` stands for (nested too); braces without a comma are plain characters. None
/// (a section that matches nothing) beyond `MAX_ALTERNATIVE_BYTES`.
fn alternatives(glob: &str) -> Vec<String> {
    let mut left = MAX_ALTERNATIVE_BYTES;
    expand(glob, &mut left).unwrap_or_default()
}

fn expand(glob: &str, left: &mut usize) -> Option<Vec<String>> {
    let c: Vec<char> = glob.chars().collect();
    let text = |from: usize, to: usize| c[from..to].iter().collect::<String>();
    let (mut i, mut open, mut depth, mut cuts) = (0, 0, 0, Vec::new());
    while i < c.len() {
        match c[i] {
            '\\' => i += 1,
            '{' => {
                if depth == 0 {
                    (open, cuts) = (i, vec![i]);
                }
                depth += 1;
            }
            ',' if depth == 1 => cuts.push(i),
            '}' if depth > 0 => {
                depth -= 1;
                if depth == 0 && cuts.len() > 1 {
                    cuts.push(i);
                    let (head, tail) = (text(0, open), text(i + 1, c.len()));
                    let mut out = Vec::new();
                    for w in cuts.windows(2) {
                        out.extend(expand(&format!("{head}{}{tail}", text(w[0] + 1, w[1])), left)?);
                    }
                    return Some(out);
                }
            }
            _ => {}
        }
        i += 1;
    }
    *left = left.checked_sub(glob.len().max(1))?;
    Some(vec![glob.to_string()])
}

/// `*` (not over `/`), `**` (also over `/`; `**/` also for no folder), `?`, `[ab]`, `[a-z]`,
/// `[!a]` and `\` before a plain character.
fn glob_match(p: &[char], s: &[char]) -> bool {
    matches(p, s, &mut HashSet::new())
}

/// `failed`: the (pattern, path) rests already known not to match, by length. Without it every
/// further `*` multiplies the work by the path's length (`*a*a*a…b`: minutes). A star either ends
/// here or takes one more character: at most pattern + path calls deep.
fn matches(p: &[char], s: &[char], failed: &mut HashSet<(usize, usize)>) -> bool {
    if failed.contains(&(p.len(), s.len())) {
        return false;
    }
    let found = match p {
        [] => s.is_empty(),
        ['*', '*', rest @ ..] => {
            rest.strip_prefix(&['/']).is_some_and(|r| matches(r, s, failed))
                || matches(rest, s, failed)
                || (!s.is_empty() && matches(p, &s[1..], failed))
        }
        ['*', rest @ ..] => {
            matches(rest, s, failed) || (s.first().is_some_and(|&c| c != '/') && matches(p, &s[1..], failed))
        }
        ['?', rest @ ..] => s.first().is_some_and(|&c| c != '/') && matches(rest, &s[1..], failed),
        ['[', rest @ ..] if rest.contains(&']') => {
            let not = rest.first() == Some(&'!');
            let set = &rest[not as usize..];
            let end = set.iter().position(|&c| c == ']').unwrap_or(set.len());
            let Some(&c) = s.first() else { return false };
            let (mut i, mut hit) = (0, false);
            while i < end {
                if i + 2 < end && set[i + 1] == '-' {
                    hit |= set[i] <= c && c <= set[i + 2];
                    i += 3;
                } else {
                    hit |= set[i] == c;
                    i += 1;
                }
            }
            c != '/' && hit != not && end < set.len() && matches(&set[end + 1..], &s[1..], failed)
        }
        ['\\', c, rest @ ..] | [c, rest @ ..] => s.first() == Some(c) && matches(rest, &s[1..], failed),
    };
    if !found {
        failed.insert((p.len(), s.len()));
    }
    found
}

#[cfg(test)]
mod qa4_tests {
    use super::*;

    fn m(glob: &str, path: &str) -> bool {
        section_matches(glob, &path.chars().collect::<Vec<_>>())
    }

    #[test]
    fn globs_match_like_editorconfig() {
        assert!(m("*", "a.js") && m("*", "x/y/a.js"));
        assert!(m("*.js", "x/a.js") && !m("*.js", "a.jsx"));
        assert!(m("*.{js,ts}", "a.ts") && m("{a,b{c,d}}.js", "bd.js") && !m("*.{js,ts}", "a.css"));
        assert!(m("{x}.js", "{x}.js") && !m("{x}.js", "x.js"), "no comma: plain braces");
        assert!(m("[ab].c", "b.c") && !m("[ab].c", "c.c") && m("[!ab].c", "c.c") && m("[a-c]x", "bx"));
        assert!(!m("[a-c]x", "-x") && m("[a-]x", "-x"));
        assert!(m("a?c", "abc") && !m("a?c", "a/c") && m(r"\*.c", "*.c") && !m(r"\*.c", "a.c"));
        assert!(m("lib/*.js", "lib/a.js") && !m("lib/*.js", "lib/x/a.js") && !m("lib/*.js", "x/lib/a.js"));
        assert!(m("lib/**.js", "lib/x/y/a.js") && m("lib/**/a.js", "lib/a.js") && m("/a.js", "a.js"));
        assert!(!m("/a.js", "x/a.js") && m("[ab", "[ab"));
    }

    #[test]
    fn parsing_keeps_root_sections_and_unset() {
        let (root, s) = parse("\u{feff}root = TRUE\n[*]\nindent_size = 2 ; zwei\n[*.c]\nindent_size = unset\n");
        assert!(root);
        assert_eq!(s.len(), 2);
        assert_eq!(s[0].1, vec![("indent_size".to_string(), "2".to_string())]);
        let (root, _) = parse("[*]\nroot = true\n");
        assert!(!root, "root only counts before the first section");
    }
}

#[cfg(test)]
mod qa7_tests {
    use super::*;

    #[test]
    fn a_zero_indent_says_nothing_and_a_huge_one_stops_at_16() {
        let d = std::env::temp_dir().join(format!("myde-qa7-ec-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let of = |text: &str| {
            std::fs::write(d.join(".editorconfig"), text).unwrap();
            Indent::of(&d.join("a.c"))
        };
        let zero = of("root = true\n[*]\nindent_size = 0\ntab_width = 0\n");
        let big = of("root = true\n[*]\nindent_size = 17\ntab_width = 1\n");
        std::fs::remove_dir_all(&d).unwrap();
        assert_eq!(zero, Indent::default());
        assert_eq!(big, Indent { tabs: None, size: Some(16), tab_width: Some(1) });
    }

    #[test]
    fn a_zero_line_length_says_nothing() {
        let d = std::env::temp_dir().join(format!("myde-qa7-ml-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let of = |text: &str| {
            std::fs::write(d.join(".editorconfig"), text).unwrap();
            max_line_length(&d.join("a.c"))
        };
        let (zero, one) =
            (of("root = true\n[*]\nmax_line_length = 0\n"), of("root = true\n[*]\nmax_line_length = 1\n"));
        std::fs::remove_dir_all(&d).unwrap();
        assert_eq!((zero, one), (None, Some(1)));
    }

    #[test]
    fn only_root_equals_true_before_the_sections_makes_a_root() {
        assert!(!parse("root = false\n[*]\n").0);
        assert!(!parse("charset = true\n[*]\n").0);
        assert!(parse("root = true\n").0);
    }

    #[test]
    fn escaped_and_unmatched_braces_are_plain_characters() {
        let m = |glob: &str, path: &str| section_matches(glob, &path.chars().collect::<Vec<_>>());
        assert!(m(r"\{a,b\}.c", "{a,b}.c") && !m(r"\{a,b\}.c", "a.c"));
        assert!(m("a}.c", "a}.c"));
        assert!(m("}{a,b}.c", "}b.c") && !m("}{a,b}.c", "}{a,b}.c"));
        // The closing `]` of a set is no member of it.
        assert!(!m("[ab].c", "].c") && m("[!ab].c", "].c") && !m("[!ab].c", "a.c"));
    }

    /// A project's `.editorconfig` is read on every open: no glob in it may hang the editor.
    #[test]
    fn many_stars_take_linear_time() {
        let name: Vec<char> = "a".repeat(60).chars().collect();
        assert!(!section_matches(&("*a".repeat(30) + "b"), &name));
        assert!(!section_matches(&("**a".repeat(30) + "b"), &name));
        assert!(section_matches(&"*a".repeat(30), &name));
    }

    #[test]
    fn a_huge_section_header_is_ignored_instead_of_overflowing_the_stack() {
        let name: Vec<char> = "a".repeat(60).chars().collect();
        assert!(!section_matches(&"*".repeat(400_000), &name));
        assert!(!section_matches(&("{".to_string() + &"aaaaaaaa,".repeat(3000) + "a}"), &name));
        assert!(section_matches(&"*".repeat(1000), &name), "a long but sane glob still counts");
        assert!(section_matches(&"*".repeat(MAX_GLOB_CHARS), &name), "the limit itself still counts");
        assert!(!section_matches(&"*".repeat(MAX_GLOB_CHARS + 1), &name));
    }

    #[test]
    fn long_alternatives_stay_within_a_byte_budget() {
        // 512 alternatives of 959 characters each: about 500 KB, over the budget.
        let glob = "{a,b}".repeat(9) + &"?".repeat(950);
        let name: Vec<char> = ("a".repeat(9) + &"x".repeat(950)).chars().collect();
        assert!(!section_matches(&glob, &name));
        // 8 alternatives of the same length are fine.
        let glob = "{a,b}".repeat(3) + &"?".repeat(950);
        let name: Vec<char> = ("a".repeat(3) + &"x".repeat(950)).chars().collect();
        assert!(section_matches(&glob, &name));
    }

    #[test]
    fn a_glob_with_too_many_alternatives_matches_nothing_instead_of_filling_memory() {
        let name: Vec<char> = "ab".repeat(40).chars().collect();
        assert!(!section_matches(&"{a,b}".repeat(40), &name));
        assert!(section_matches(&"{a,b}".repeat(10), &"ab".repeat(5).chars().collect::<Vec<_>>()));
    }
}
