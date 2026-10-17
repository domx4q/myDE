//! Settings dialog (Ctrl+Alt+S, Spec 14.2): every change goes into `config.toml`, line by line,
//! so that comments and order stay.

/// `text` with `key = value` in `[table]`: replaces the key's line (or its `# key = …` example),
/// else adds it below the table line, else appends the table. `value` is a TOML value.
pub fn set_line(text: &str, table: &str, key: &str, value: &str) -> Result<String, String> {
    let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut lines: Vec<String> = text.split_inclusive('\n').map(String::from).collect();
    let Some(head) = lines.iter().position(|l| header(l) == Some(table)) else {
        let mut out = text.to_string();
        if !out.is_empty() {
            if !out.ends_with('\n') {
                out.push_str(eol);
            }
            out.push_str(eol);
        }
        return Ok(format!("{out}[{table}]{eol}{key} = {value}{eol}"));
    };
    match find(&lines, head, key)? {
        Some(i) => lines[i] = with_ending(&lines[i], format!("{}{key} = {value}", indent(&lines[i]))),
        None => {
            if !lines[head].ends_with('\n') {
                lines[head].push_str(eol);
            }
            lines.insert(head + 1, format!("{key} = {value}{eol}"));
        }
    }
    Ok(lines.concat())
}

/// `text` with the key's line in `[table]` commented out as `# key = default` (the default
/// applies again); unchanged when the key is not set.
pub fn reset_line(text: &str, table: &str, key: &str, default: &str) -> Result<String, String> {
    let mut lines: Vec<String> = text.split_inclusive('\n').map(String::from).collect();
    let Some(head) = lines.iter().position(|l| header(l) == Some(table)) else { return Ok(text.to_string()) };
    match find(&lines, head, key)? {
        Some(i) if entry(&lines[i]).is_some_and(|(active, ..)| active) => {
            lines[i] = with_ending(&lines[i], format!("{}# {key} = {default}", indent(&lines[i])));
            Ok(lines.concat())
        }
        _ => Ok(text.to_string()),
    }
}

/// Name of the table a `[table]` line opens.
fn header(line: &str) -> Option<&str> {
    let t = line.trim().strip_prefix('[')?;
    if t.starts_with('[') {
        return None;
    }
    Some(t[..t.find(']')?].trim())
}

/// `(set, key, value)` of a `key = value` or `# key = value` line; prose (`## …`) is none.
fn entry(line: &str) -> Option<(bool, &str, &str)> {
    let t = line.trim_start();
    let (active, t) = match t.strip_prefix('#') {
        Some(r) if r.starts_with('#') => return None,
        Some(r) => (false, r.trim_start()),
        None => (true, t),
    };
    let (k, v) = t.split_once('=')?;
    Some((active, k.trim().trim_matches('"'), v.trim()))
}

/// The key's line in the table starting at `head`: the set one, else its example. A set value
/// over several lines cannot be changed line by line.
fn find(lines: &[String], head: usize, key: &str) -> Result<Option<usize>, String> {
    let end =
        lines[head + 1..].iter().position(|l| l.trim_start().starts_with('[')).map_or(lines.len(), |e| head + 1 + e);
    let one_line = |v: &str| toml::from_str::<toml::Table>(&format!("x = {v}")).is_ok();
    let mut example = None;
    for (i, l) in lines.iter().enumerate().take(end).skip(head + 1) {
        match entry(l) {
            Some((true, k, v)) if k == key => {
                if !one_line(v) {
                    return Err(format!("{key} steht über mehrere Zeilen – bitte direkt in config.toml ändern"));
                }
                return Ok(Some(i));
            }
            Some((false, k, v)) if k == key && example.is_none() && one_line(v) => example = Some(i),
            _ => {}
        }
    }
    Ok(example)
}

fn indent(line: &str) -> &str {
    &line[..line.len() - line.trim_start().len()]
}

/// `new` with the line ending of `old`.
fn with_ending(old: &str, new: String) -> String {
    let ending = if old.ends_with("\r\n") {
        "\r\n"
    } else if old.ends_with('\n') {
        "\n"
    } else {
        ""
    };
    new + ending
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEMPLATE: &str = include_str!("../../../dist/config.toml");

    fn parse(t: &str) -> toml::Table {
        toml::from_str(t).unwrap()
    }

    #[test]
    fn replaces_the_commented_example_in_place() {
        let t = set_line(TEMPLATE, "editor", "tab_width", "8").unwrap();
        assert_eq!(parse(&t)["editor"]["tab_width"].as_integer(), Some(8));
        assert!(t.contains("[editor]\n# tab_width = 4\n".replace("# tab_width = 4", "tab_width = 8").as_str()), "{t}");
        assert!(!t.contains("# tab_width = 4"));
        // Everything else is untouched.
        assert_eq!(t.lines().count(), TEMPLATE.lines().count());
        let back = t.replace("tab_width = 8", "# tab_width = 4");
        assert_eq!(back, TEMPLATE);
    }

    #[test]
    fn replaces_a_set_value_and_prefers_it_over_the_example() {
        let text = "[build]\n# cc = \"gcc\"\ncc = \"clang\"   # mein Compiler\n\n[editor]\ntab_width = 2\n";
        let t = set_line(text, "build", "cc", "\"tcc\"").unwrap();
        assert_eq!(t, "[build]\n# cc = \"gcc\"\ncc = \"tcc\"\n\n[editor]\ntab_width = 2\n");
        // The same key in another table is not touched.
        let t = set_line(text, "editor", "cc", "\"x\"").unwrap();
        assert!(t.contains("cc = \"clang\"") && t.contains("[editor]\ncc = \"x\"\ntab_width = 2\n"), "{t}");
    }

    #[test]
    fn adds_missing_tables_and_keeps_subtables_apart() {
        let text = "[lsp]\ncommand = []\n\n[lsp.rust]\ncommand = [\"rust-analyzer\"]\n";
        let t = set_line(text, "lsp", "command", "[\"clangd\"]").unwrap();
        assert_eq!(parse(&t)["lsp"]["command"][0].as_str(), Some("clangd"));
        assert_eq!(parse(&t)["lsp"]["rust"]["command"][0].as_str(), Some("rust-analyzer"));
        let t = set_line(text, "editor", "use_tabs", "true").unwrap();
        assert!(t.ends_with("\n[editor]\nuse_tabs = true\n"), "{t}");
        assert_eq!(set_line("", "editor", "vim", "true").unwrap(), "[editor]\nvim = true\n");
        let no_newline = set_line("[editor]\ntab_width = 2", "editor", "vim", "true").unwrap();
        assert_eq!(no_newline, "[editor]\nvim = true\ntab_width = 2");
        let no_newline = set_line("[build]\ncc = \"x\"", "editor", "vim", "true").unwrap();
        assert_eq!(no_newline, "[build]\ncc = \"x\"\n\n[editor]\nvim = true\n");
    }

    #[test]
    fn keeps_crlf_and_indentation() {
        let text = "[editor]\r\n  tab_width = 2\r\n";
        assert_eq!(set_line(text, "editor", "tab_width", "8").unwrap(), "[editor]\r\n  tab_width = 8\r\n");
        assert_eq!(set_line(text, "editor", "vim", "true").unwrap(), "[editor]\r\nvim = true\r\n  tab_width = 2\r\n");
    }

    #[test]
    fn refuses_values_over_several_lines() {
        let text = "[build]\ncflags = [\n  \"-Wall\",\n]\n";
        let e = set_line(text, "build", "cflags", "[]").unwrap_err();
        assert!(e.contains("mehrere Zeilen"), "{e}");
        assert!(reset_line(text, "build", "cflags", "[]").is_err());
    }

    #[test]
    fn reset_comments_the_line_out() {
        let text = "[editor]\n# tab_width = 4\ntab_width = 8\nvim = true\n";
        assert_eq!(
            reset_line(text, "editor", "tab_width", "4").unwrap(),
            "[editor]\n# tab_width = 4\n# tab_width = 4\nvim = true\n"
        );
        assert_eq!(reset_line(TEMPLATE, "editor", "tab_width", "4").unwrap(), TEMPLATE);
        // Prose comments ("## …") and other keys starting alike stay.
        let text = "[editor]\n## tab_width erklärt\ntab_widths = 1\n";
        assert_eq!(
            set_line(text, "editor", "tab_width", "3").unwrap(),
            "[editor]\ntab_width = 3\n## tab_width erklärt\ntab_widths = 1\n"
        );
    }
}
