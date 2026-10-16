//! Arguments typed as one line, split and joined like a POSIX shell (run configurations, Spec 14.1).

/// Splits `line` into words: spaces separate, `"…"` (with `\"`, `\\`, `\$`, `` \` ``), `'…'` and `\x`
/// outside quotes keep characters together. An unclosed quote is an error.
pub fn split(line: &str) -> Result<Vec<String>, String> {
    const UNCLOSED: &str = "Anführungszeichen nicht geschlossen";
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            c if c.is_whitespace() => words.extend(word.take()),
            '\\' => word.get_or_insert_default().push(chars.next().ok_or("\\ am Ende")?),
            '\'' => {
                let w = word.get_or_insert_default();
                loop {
                    match chars.next().ok_or(UNCLOSED)? {
                        '\'' => break,
                        c => w.push(c),
                    }
                }
            }
            '"' => {
                let w = word.get_or_insert_default();
                loop {
                    match chars.next().ok_or(UNCLOSED)? {
                        '"' => break,
                        '\\' => match chars.next().ok_or(UNCLOSED)? {
                            c @ ('"' | '\\' | '$' | '`') => w.push(c),
                            c => {
                                w.push('\\');
                                w.push(c);
                            }
                        },
                        c => w.push(c),
                    }
                }
            }
            c => word.get_or_insert_default().push(c),
        }
    }
    words.extend(word);
    Ok(words)
}

/// Joins `words` so that `split` (and a shell) gives them back: plain words bare, others in `'…'`.
pub fn join(words: &[String]) -> String {
    // `=ls` expands in zsh, `%self` in fish: such words get quotes too.
    let plain = |w: &str| {
        !w.is_empty() && !w.starts_with('=') && w.chars().all(|c| c.is_alphanumeric() || "-_./=:,+@".contains(c))
    };
    let quoted = |w: &String| if plain(w) { w.clone() } else { format!("'{}'", w.replace('\'', r"'\''")) };
    words.iter().map(quoted).collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(line: &str) -> Vec<String> {
        split(line).unwrap()
    }

    #[test]
    fn splits_like_a_shell() {
        assert_eq!(s("  10  daten.txt "), ["10", "daten.txt"]);
        assert_eq!(s(r#""zwei Wörter" 'a b' c\ d"#), ["zwei Wörter", "a b", "c d"]);
        assert_eq!(s(r#""" ''"#), ["", ""]);
        assert_eq!(s(r#"a"b"'c'd"#), ["abcd"]);
        assert_eq!(s(r#""x\"y\\z\n""#), [r#"x"y\z\n"#]);
        assert_eq!(s(r"'a\b'"), [r"a\b"]);
        assert_eq!(s(r"a\\b \'"), [r"a\b", "'"]);
        assert!(s("").is_empty());
        assert!(s("\t \n").is_empty());
    }

    #[test]
    fn unclosed_quotes_and_trailing_backslash_are_errors() {
        assert!(split("\"a").is_err());
        assert!(split("'a").is_err());
        assert!(split("a\\").is_err());
    }

    #[test]
    fn join_round_trips() {
        let cases: &[&[&str]] = &[
            &["10", "daten.txt"],
            &["zwei Wörter", "", "it's", "a\"b", "back\\slash", "$HOME", "*.c", "<", "a\tb"],
            &["-n", "--name=x", "./build/a.out", "ä/ö"],
        ];
        for c in cases {
            let words: Vec<String> = c.iter().map(|w| w.to_string()).collect();
            assert_eq!(s(&join(&words)), words, "{}", join(&words));
        }
        assert_eq!(join(&["10".into(), "a b".into(), "it's".into()]), r"10 'a b' 'it'\''s'");
        assert_eq!(join(&["=ls".into(), "%self".into(), "--a=b".into()]), "'=ls' '%self' --a=b");
    }
}
