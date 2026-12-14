//! Man pages for Ctrl+Q and „Handbuch öffnen…“: which word to look up, which sections first,
//! what the user typed. Pure; running `man` is the app's part (crates/myde/src/quickdoc.rs).

use ropey::Rope;

/// Sections tried first for a language (then whatever `man` finds): C and C++ look for library
/// functions and system calls, everything else (shell, Markdown answers, text, config files)
/// for commands and admin commands. `[doc.man_sections]` replaces entries by language id.
pub fn default_sections(lang: &str) -> &'static [&'static str] {
    match lang {
        "c" | "cpp" => &["3", "2"],
        _ => &["1", "8"],
    }
}

/// A section as `man` takes it: `1`, `8`, `3p`, `1ssl`, `n`.
pub fn valid_section(s: &str) -> bool {
    (1..=8).contains(&s.len()) && s.chars().all(|c| c.is_ascii_alphanumeric())
}

fn name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '+' | '-')
}

/// A page name: `ssh-keygen`, `iptables-save`, `mount.cifs`, `g++`; never an option (`-rf`), a
/// hidden file or path (`.x`, `a/b`) or empty.
pub fn valid_name(s: &str) -> bool {
    (1..=128).contains(&s.len())
        && s.chars().all(name_char)
        && s.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
}

/// The command name at `pos`: the run of name chars around it without a sentence's full stop.
/// None for options (`-la`), paths (`/etc/passwd`, `./a.out`, `~/x`) and anything else odd.
pub fn word_at(rope: &Rope, pos: usize) -> Option<String> {
    let len = rope.len_chars();
    let pos = pos.min(len);
    let at = |i: usize| i < len && name_char(rope.char(i));
    let (mut a, mut b) = (pos, pos);
    // Bounded: a name is short, a run of 10 000 dashes is no name.
    while a > 0 && at(a - 1) && pos - a <= 128 {
        a -= 1;
    }
    while at(b) && b - pos <= 128 {
        b += 1;
    }
    let word: String = rope.slice(a..b).chars().collect();
    let word = word.trim_end_matches(['.', '-']);
    let path = |i: Option<usize>| i.is_some_and(|i| i < len && matches!(rope.char(i), '/' | '~'));
    if path(a.checked_sub(1)) || path(Some(a + word.chars().count())) {
        return None;
    }
    valid_name(word).then(|| word.to_string())
}

/// What the user typed: `iptables`, `8 iptables`, `iptables(8)`, `man 8 iptables` → (section,
/// name). Err with a German reason.
pub fn parse_query(text: &str) -> Result<(Option<String>, String), String> {
    let mut words: Vec<&str> = text.split_whitespace().collect();
    if words.first() == Some(&"man") && words.len() > 1 {
        words.remove(0);
    }
    let (section, name) = match words.as_slice() {
        [one] => match one.strip_suffix(')').and_then(|w| w.split_once('(')) {
            Some((name, sec)) => (Some(sec), name),
            None => (None, *one),
        },
        [sec, name] => (Some(*sec), *name),
        _ => return Err("Seitenname eingeben, z. B. „iptables“, „8 iptables“ oder „iptables(8)“".into()),
    };
    if !valid_name(name) {
        return Err(format!("„{name}“ ist kein Seitenname (Buchstaben, Ziffern, _ . + -)"));
    }
    match section {
        Some(s) if !valid_section(s) => Err(format!("„{s}“ ist kein Abschnitt (1 bis 9, 3p …)")),
        s => Ok((s.map(str::to_string), name.to_string())),
    }
}

/// The section a page names in its first line (`IPTABLES(8)   …   IPTABLES(8)`).
pub fn section_of(page: &str) -> Option<String> {
    let first = page.lines().find(|l| !l.trim().is_empty())?.split_whitespace().next()?;
    let (_, sec) = first.strip_suffix(')')?.rsplit_once('(')?;
    valid_section(sec).then(|| sec.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(line: &str, needle: &str, off: usize) -> Option<String> {
        let r = Rope::from_str(line);
        word_at(&r, line[..line.find(needle).unwrap()].chars().count() + off)
    }

    #[test]
    fn command_names_with_dashes_dots_and_plus() {
        assert_eq!(word("sudo iptables -I INPUT", "iptables", 3).as_deref(), Some("iptables"));
        assert_eq!(word("ssh-keygen -t ed25519", "keygen", 2).as_deref(), Some("ssh-keygen"));
        assert_eq!(word("iptables-save > x", "save", 0).as_deref(), Some("iptables-save"));
        assert_eq!(word("mount.cifs //h/s /mnt", "cifs", 0).as_deref(), Some("mount.cifs"));
        assert_eq!(word("g++ -O2", "g", 1).as_deref(), Some("g++"));
        assert_eq!(word("Mit sed.", "sed", 3).as_deref(), Some("sed"), "caret after it, full stop dropped");
        assert_eq!(word("Mit `xxd`-Ausgabe", "xxd", 0).as_deref(), Some("xxd"));
        assert_eq!(word("printf(\"x\")", "printf", 2).as_deref(), Some("printf"));
    }

    #[test]
    fn options_paths_and_odd_words_are_never_looked_up() {
        assert_eq!(word("ls -la", "la", 0), None);
        assert_eq!(word("rm -rf x", "rf", 1), None);
        assert_eq!(word("cat /etc/passwd", "etc", 1), None);
        assert_eq!(word("cat /etc/passwd", "passwd", 1), None);
        assert_eq!(word("./a.out", "a.out", 0), None);
        assert_eq!(word("ls ~/x", "x", 0), None);
        assert_eq!(word("x = .hidden", "hidden", 0), None);
        assert_eq!(word("a  b", "  ", 1), None, "no word at the caret");
        assert_eq!(word(&"-".repeat(10_000), "-", 5000), None);
        assert_eq!(word("", "", 0), None);
    }

    #[test]
    fn queries() {
        let q = |s: &str| parse_query(s).map(|(s, n)| (s.unwrap_or_default(), n));
        assert_eq!(q("iptables"), Ok((String::new(), "iptables".into())));
        assert_eq!(q(" 8 iptables "), Ok(("8".into(), "iptables".into())));
        assert_eq!(q("iptables(8)"), Ok(("8".into(), "iptables".into())));
        assert_eq!(q("man 3p printf"), Ok(("3p".into(), "printf".into())));
        assert_eq!(q("man"), Ok((String::new(), "man".into())));
        assert!(q("").is_err());
        assert!(q("-rf /").unwrap_err().contains("Seitenname"));
        assert!(q("-rf").unwrap_err().contains("„-rf“"));
        assert!(q("../x").is_err());
        assert!(q("8; rm x").is_err());
        assert!(q("x(8;)").is_err());
        assert!(q("1 2 3").is_err());
    }

    #[test]
    fn sections() {
        assert_eq!(default_sections("c"), ["3", "2"]);
        assert_eq!(default_sections("shellscript"), ["1", "8"]);
        assert_eq!(default_sections("default"), ["1", "8"]);
        assert!(valid_section("3p") && valid_section("1ssl") && valid_section("n"));
        assert!(!valid_section("") && !valid_section("8; rm") && !valid_section("-k") && !valid_section("123456789"));
        assert_eq!(section_of("\nIPTABLES(8)   iptables 1.8   IPTABLES(8)\n").as_deref(), Some("8"));
        assert_eq!(section_of("printf(3)  Library Functions Manual").as_deref(), Some("3"));
        assert_eq!(section_of("OPENSSL-DGST(1SSL)  x").as_deref(), Some("1SSL"));
        assert_eq!(section_of("NAME\n ls"), None);
        assert_eq!(section_of(""), None);
    }
}
