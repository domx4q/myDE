//! Code formatting with `clang-format` (clangd only accepts style names as fallback style).

use crate::app::App;
use crate::clipboard::wait_with_timeout;
use myde_core::diff;
use myde_core::{Assoc, Change, Edit, Selection, Settings, Transaction};
use std::io::{Read, Write};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// One replacement from `--output-replacements-xml`, in bytes of the formatted text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Repl {
    pub offset: usize,
    pub len: usize,
    pub text: String,
}

/// Parses clang-format's replacement list.
pub fn parse_replacements(xml: &str) -> Result<Vec<Repl>, String> {
    let bad = || "clang-format: unerwartete Antwort".to_string();
    let start = xml.find("<replacements").ok_or_else(bad)?;
    let mut rest = &xml[start..];
    let mut out = Vec::new();
    while let Some(i) = rest.find("<replacement ") {
        rest = &rest[i..];
        let head_end = rest.find('>').ok_or_else(bad)?;
        let head = &rest[..head_end];
        let num = |name: &str| -> Result<usize, String> {
            let key = format!("{name}='");
            let v = head.find(&key).map(|k| &head[k + key.len()..]).ok_or_else(bad)?;
            v[..v.find('\'').ok_or_else(bad)?].parse().map_err(|_| bad())
        };
        let (offset, len) = (num("offset")?, num("length")?);
        let text = if head.ends_with('/') {
            rest = &rest[head_end + 1..];
            String::new()
        } else {
            let body = &rest[head_end + 1..];
            let end = body.find("</replacement>").ok_or_else(bad)?;
            rest = &body[end..];
            unescape(&body[..end]).ok_or_else(bad)?
        };
        out.push(Repl { offset, len, text });
    }
    Ok(out)
}

fn unescape(s: &str) -> Option<String> {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let end = rest[i..].find(';')? + i;
        let c = match &rest[i + 1..end] {
            "lt" => '<',
            "gt" => '>',
            "amp" => '&',
            "apos" => '\'',
            "quot" => '"',
            e if e.starts_with("#x") => char::from_u32(u32::from_str_radix(&e[2..], 16).ok()?)?,
            e if e.starts_with('#') => char::from_u32(e[1..].parse().ok()?)?,
            _ => return None,
        };
        out.push(c);
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    Some(out)
}

/// `--style=file` when the project has a `.clang-format`, else the configured or derived style.
pub fn style_arg(file: &Path, style: &str, settings: &Settings) -> String {
    let project =
        file.ancestors().skip(1).any(|d| d.join(".clang-format").is_file() || d.join("_clang-format").is_file());
    if project {
        return "--style=file".into();
    }
    if !style.trim().is_empty() {
        return format!("--style={}", style.trim());
    }
    let use_tab = if settings.indent_unit == "\t" { "ForIndentation" } else { "Never" };
    format!(
        "--style={{BasedOnStyle: LLVM, IndentWidth: {}, TabWidth: {}, UseTab: {use_tab}, ColumnLimit: {}, \
         AllowShortFunctionsOnASingleLine: None, AllowShortIfStatementsOnASingleLine: Never}}",
        settings.indent_width(),
        settings.tab_width,
        crate::editorconfig::max_line_length(file).unwrap_or(120)
    )
}

/// Runs `cmd` on `text` as if it were `file`; `range` limits formatting to those bytes.
pub fn run(
    cmd: &[String],
    style: &str,
    file: &Path,
    text: &str,
    range: Option<(usize, usize)>,
) -> Result<Vec<Repl>, String> {
    let limit =
        range.map_or_else(Vec::new, |(from, to)| vec![format!("--offset={from}"), format!("--length={}", to - from)]);
    run_with(cmd, style, file, text, &limit)
}

/// Like `run`, limited to the line ranges `lines` (1-based, inclusive).
pub fn run_lines(
    cmd: &[String],
    style: &str,
    file: &Path,
    text: &str,
    lines: &[(usize, usize)],
) -> Result<Vec<Repl>, String> {
    let limit: Vec<String> = lines.iter().map(|(a, b)| format!("--lines={a}:{b}")).collect();
    run_with(cmd, style, file, text, &limit)
}

fn run_with(cmd: &[String], style: &str, file: &Path, text: &str, limit: &[String]) -> Result<Vec<Repl>, String> {
    let Some((exe, extra)) = cmd.split_first() else {
        return Err("Formatieren ist abgeschaltet ([format] command)".into());
    };
    let mut c = Command::new(myde_core::paths::program(exe));
    c.args(extra).arg(style).arg(format!("--assume-filename={}", file.display())).arg("--output-replacements-xml");
    c.args(limit);
    // Own process group: a wrapper script's helpers die with it and release the pipes.
    c.process_group(0);
    let mut child = match c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn() {
        Ok(ch) => ch,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(format!("{exe} nicht gefunden – sudo apt install clang-format"));
        }
        Err(e) => return Err(format!("{exe}: {e}")),
    };
    let (mut stdin, mut stdout, mut stderr) = (child.stdin.take(), child.stdout.take(), child.stderr.take());
    let input = text.to_owned();
    std::thread::spawn(move || stdin.as_mut().map(|i| i.write_all(input.as_bytes())));
    let out = std::thread::spawn(move || {
        let mut s = String::new();
        stdout.as_mut().map(|o| o.read_to_string(&mut s));
        s
    });
    let err = std::thread::spawn(move || {
        let mut s = String::new();
        stderr.as_mut().map(|e| e.read_to_string(&mut s));
        s
    });
    let finished = wait_with_timeout(&mut child, Duration::from_secs(5));
    // SAFETY: plain kill(2) on the group this call created; its leader is reaped already.
    unsafe { libc::kill(-(child.id() as i32), libc::SIGKILL) };
    if !finished {
        let msg = err.join().unwrap_or_default();
        return Err(match msg.lines().find(|l| !l.trim().is_empty()) {
            Some(l) => format!("{exe}: {}", l.trim()),
            None => format!("{exe} antwortet nicht oder ist fehlgeschlagen"),
        });
    }
    parse_replacements(&out.join().unwrap_or_default())
}

/// clang-format's byte replacements as char changes; `None` when one does not fit the text.
pub(crate) fn replacement_changes(rope: &myde_core::Rope, repls: Vec<crate::format::Repl>) -> Option<Vec<Change>> {
    let mut changes = Vec::new();
    for r in repls {
        let end = r.offset.checked_add(r.len).filter(|&e| e <= rope.len_bytes())?;
        let (from, to) = (rope.byte_to_char(r.offset), rope.byte_to_char(end));
        if rope.char_to_byte(from) != r.offset || rope.char_to_byte(to) != end {
            return None;
        }
        // Documents keep LF inside; a CRLF style must not put `\r` into the text.
        changes.push(Change { from, to, text: r.text.replace('\r', "") });
    }
    changes.sort_by_key(|c| (c.from, c.to));
    if changes.windows(2).any(|w| w[0].to > w[1].from) {
        return None;
    }
    Some(changes)
}

impl App {
    /// Ctrl+Alt+L: clang-format on the file or the selected lines, applied as one undo step.
    pub fn reformat(&mut self) {
        let Some(dv) = self.active_doc() else { return };
        if dv.note.is_some() {
            self.set_status("Notizen werden nicht formatiert");
            return;
        }
        // C and C++ with clang-format (selection only, style rules); other languages through
        // their formatter (Spec 11.2).
        if !matches!(dv.doc.lang.id, "c" | "cpp") {
            return self.reformat_with_formatter();
        }
        let rope = dv.doc.rope();
        let p = dv.doc.sels().primary();
        let range = (!p.is_empty()).then(|| (rope.char_to_byte(p.from()), rope.char_to_byte(p.to())));
        let style = crate::format::style_arg(&dv.doc.path, &self.config.format.style, &dv.settings(&self.settings));
        let result = crate::format::run(&self.config.format.command, &style, &dv.doc.path, &rope.to_string(), range);
        let repls = match result {
            Ok(r) => r,
            Err(e) => return self.set_error(e),
        };
        let Some(changes) = self.active_doc().and_then(|dv| replacement_changes(dv.doc.rope(), repls)) else {
            return self.set_error("clang-format: Antwort passt nicht zur Datei");
        };
        if changes.is_empty() {
            self.set_status("Bereits formatiert");
            return;
        }
        let Some(dv) = self.docs.get_mut(self.active) else { return };
        let tx = Transaction::new(dv.doc.rope(), changes);
        let sels = dv
            .doc
            .sels()
            .map(|s| Selection::new(tx.map_pos(s.anchor, Assoc::Before), tx.map_pos(s.head, Assoc::Before)));
        // Formatting moves text around fields: end a live-template session.
        dv.template = None;
        match dv.doc.apply(Edit::new(tx, sels)) {
            Ok(()) => {
                dv.last_edit = Some(Instant::now());
                dv.view.follow = true;
            }
            Err(r) => self.set_error(format!("Schreibgeschützt: {}", r.0)),
        }
    }
}

impl App {
    /// Ctrl+Alt+L outside C: the language's formatter (`[format.<id>] command` or the table's)
    /// gets the whole text on stdin; its output replaces the text as one undo step.
    fn reformat_with_formatter(&mut self) {
        let Some(dv) = self.active_doc() else { return };
        let lang = dv.doc.lang;
        let (cmd, own): (Vec<String>, bool) = match self.config.format.languages.get(lang.id) {
            Some(c) => (c.command.clone(), true),
            None => (lang.formatter.iter().map(|a| a.to_string()).collect(), false),
        };
        if cmd.first().is_none_or(String::is_empty) {
            return self.set_status(format!("Kein Formatierer für {} ([format.{}] command)", lang.name, lang.id));
        }
        let file = dv.doc.path.display().to_string();
        let place = |a: &String| match a.as_str() {
            "{edition}" => rust_edition(&dv.doc.path),
            _ => a.replace("{file}", &file),
        };
        let mut argv: Vec<String> = cmd.iter().map(place).collect();
        // The folder of a new file may not exist yet.
        let cwd = dv.doc.path.ancestors().skip(1).find(|d| d.is_dir()).unwrap_or(&self.root).to_path_buf();
        if !own {
            argv.extend(indent_flags(&argv[0], &self.doc_settings(), &dv.doc.path));
            argv.extend(width_flags(&argv[0], &dv.doc.path));
        }
        let text = dv.doc.rope().to_string();
        let formatted = match pipe(&argv, &text, &cwd) {
            // A formatter that rewrites the file itself prints nothing: never empty the text.
            Ok(t) if t.is_empty() && !text.is_empty() => {
                return self.set_error(format!(
                    "{} lieferte keine Ausgabe – der Formatierer muss stdin lesen und stdout schreiben",
                    argv[0]
                ));
            }
            // Documents keep LF inside. sqlformat leaves out the last line break.
            Ok(t) => {
                let t = t.replace('\r', "");
                if text.ends_with('\n') && !t.ends_with('\n') { t + "\n" } else { t }
            }
            Err(e) => return self.set_error(e),
        };
        if formatted == text {
            return self.set_status("Bereits formatiert");
        }
        let Some(dv) = self.docs.get_mut(self.active) else { return };
        // Only the lines that differ are replaced: everything else keeps its place, a caret in
        // such a line stays at its code.
        let mut changes: Vec<Change> = diff::hunks(&formatted, &text)
            .iter()
            .map(|h| diff::rollback(&formatted, &text, h))
            .map(|(from, to, text)| Change { from, to, text })
            .collect();
        // For the diff a last line with and without its line break is the same.
        let result = |changes: &[Change]| {
            let mut new = dv.doc.rope().clone();
            Transaction::new(dv.doc.rope(), changes.to_vec()).apply(&mut new);
            new
        };
        if result(&changes) != formatted.as_str() {
            let end = dv.doc.rope().len_chars();
            changes.push(Change { from: end, to: end, text: "\n".into() });
            if result(&changes) != formatted.as_str() {
                changes = vec![Change { from: 0, to: end, text: formatted }];
            }
        }
        let tx = Transaction::new(dv.doc.rope(), changes.clone());
        let map = |p: usize| match changes.iter().find(|c| c.from < p && p < c.to) {
            Some(c) => {
                let before = dv.doc.rope().slice(c.from..p).to_string();
                tx.map_pos(c.from, Assoc::Before) + same_code(&before, &c.text)
            }
            None => tx.map_pos(p, Assoc::Before),
        };
        let sels = dv.doc.sels().map(|s| Selection::new(map(s.anchor), map(s.head)));
        dv.template = None;
        match dv.doc.apply(Edit::new(tx, sels)) {
            Ok(()) => {
                dv.last_edit = Some(Instant::now());
                dv.view.follow = true;
            }
            Err(r) => self.set_error(format!("Schreibgeschützt: {}", r.0)),
        }
    }
}

/// The char offset in the formatted `new` that comes after as much code as `before` holds: a
/// formatter moves spaces and line breaks, hardly anything else.
fn same_code(before: &str, new: &str) -> usize {
    let code = before.chars().filter(|c| !c.is_whitespace()).count();
    let after = |n: usize| new.chars().enumerate().filter(|(_, c)| !c.is_whitespace()).nth(n).map(|(i, _)| i);
    // At the start of a word: before that word, else right behind the last char.
    let at_word = before.chars().last().is_none_or(char::is_whitespace);
    let pos = if at_word { after(code) } else { after(code - 1).map(|i| i + 1) };
    pos.unwrap_or(new.trim_end().chars().count())
}

/// The `.editorconfig` keys shfmt reads: with one of them for the file it gets no flags.
const SHFMT_KEYS: [&str; 11] = [
    "indent_style",
    "indent_size",
    "shell_variant",
    "binary_next_line",
    "switch_case_indent",
    "space_redirects",
    "keep_padding",
    "function_next_line",
    "simplify",
    "minify",
    "never_split",
];

/// The indentation for shfmt and prettier, which take their own otherwise (tabs, 2 spaces): the
/// editor's for `file` (`st` from `DocView::settings`, with the project's `.editorconfig`: prettier
/// runs with `--no-config` and does not read it). Nothing for prettier with a config of its own
/// (not read: it can load plugins). shfmt reads the `.editorconfig` itself, but only without
/// indent flags and on stdin only for the name given with `--filename`; it gets flags when the
/// file's own indentation beat the `.editorconfig`.
fn indent_flags(exe: &str, st: &Settings, file: &Path) -> Vec<String> {
    let tabs = st.indent_unit == "\t";
    let width = st.indent_width().to_string();
    let flags: &[&str] = match exe.rsplit('/').next() {
        Some("shfmt") => {
            let ec = crate::editorconfig::properties(file);
            if SHFMT_KEYS.iter().any(|k| ec.contains_key(*k)) && crate::editorconfig::Indent::of(file).apply(st) == *st
            {
                return vec!["--filename".into(), file.display().to_string()];
            }
            &["-i", if tabs { "0" } else { &width }]
        }
        Some("prettier") if !prettier_config(file) => {
            if tabs {
                &["--use-tabs", "--tab-width", &width]
            } else {
                &["--tab-width", &width]
            }
        }
        _ => &[],
    };
    flags.iter().map(|f| f.to_string()).collect()
}

/// The line length of the `.editorconfig` (`max_line_length`) for black, rustfmt and prettier. Not
/// when the project configures the formatter: its flags beat the files it reads (black's
/// `pyproject.toml` with `[tool.black]`, `rustfmt.toml`), and prettier keeps its own (see
/// `indent_flags`).
fn width_flags(exe: &str, file: &Path) -> Vec<String> {
    let Some(n) = crate::editorconfig::max_line_length(file) else { return Vec::new() };
    let black = |d: &Path| {
        let toml = myde_core::fileio::read_text(&d.join("pyproject.toml"), 1 << 20).unwrap_or_default();
        toml::from_str::<toml::Table>(&toml).is_ok_and(|t| t.get("tool").and_then(|t| t.get("black")).is_some())
    };
    let rustfmt = |d: &Path| d.join("rustfmt.toml").is_file() || d.join(".rustfmt.toml").is_file();
    let mut above = file.ancestors().skip(1);
    match exe.rsplit('/').next() {
        Some("black") if !above.any(black) => vec!["-l".into(), n.to_string()],
        Some("rustfmt") if !above.any(rustfmt) => vec!["--config".into(), format!("max_width={n}")],
        Some("prettier") if !prettier_config(file) => vec!["--print-width".into(), n.to_string()],
        _ => Vec::new(),
    }
}

/// Whether the project has a prettier configuration (`.prettierrc*`, `prettier.config.*`).
fn prettier_config(file: &Path) -> bool {
    let config = |n: &str| n.starts_with(".prettierrc") || n.starts_with("prettier.config.");
    file.ancestors().skip(1).any(|d| {
        std::fs::read_dir(d).is_ok_and(|mut es| es.any(|e| e.is_ok_and(|e| e.file_name().to_str().is_some_and(config))))
    })
}

/// The edition `cargo fmt` would use for `file`: that of its package, 2021 without one.
pub fn rust_edition(file: &Path) -> String {
    let manifest = |d: &Path| -> Option<toml::Table> {
        toml::from_str(&myde_core::fileio::read_text(&d.join("Cargo.toml"), 1 << 20).ok()?).ok()
    };
    let mut found = file.ancestors().skip(1).filter_map(manifest).skip_while(|t| !t.contains_key("package"));
    let Some(own) = found.next() else { return "2021".into() };
    let inherited = |t: &toml::Table| Some(t.get("workspace")?.get("package")?.get("edition")?.as_str()?.to_string());
    let edition = match own["package"].get("edition") {
        None => Some("2015".into()),
        Some(toml::Value::String(e)) => Some(e.clone()),
        Some(_) => inherited(&own).or_else(|| found.find_map(|t| inherited(&t))),
    };
    edition.filter(|e| e.len() == 4 && e.bytes().all(|b| b.is_ascii_digit())).unwrap_or_else(|| "2021".into())
}

/// Why the formatter `exe` could not be started, and where it comes from.
pub fn missing(exe: &str) -> String {
    if exe.contains('/') {
        return format!("{exe} gibt es nicht ([format.…] command in config.toml)");
    }
    let source = match crate::check::apt_package(exe) {
        Some(pkg) => format!("apt install {pkg}"),
        None if exe == "prettier" => "npm install -g prettier".into(),
        None => "installieren".into(),
    };
    format!("{exe} nicht gefunden – {source} oder [format.…] command ändern")
}

/// Runs `argv` with `input` on stdin and returns stdout; a failure gives the first error line.
pub fn pipe(argv: &[String], input: &str, cwd: &Path) -> Result<String, String> {
    let Some((exe, args)) = argv.split_first() else { return Err("kein Formatierer".into()) };
    let mut c = Command::new(myde_core::paths::program(exe));
    c.args(args).current_dir(cwd).process_group(0);
    let mut child = match c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn() {
        Ok(ch) => ch,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(missing(exe));
        }
        Err(e) => return Err(format!("{exe}: {e}")),
    };
    let (mut stdin, mut stdout, mut stderr) = (child.stdin.take(), child.stdout.take(), child.stderr.take());
    let text = input.to_owned();
    std::thread::spawn(move || stdin.as_mut().map(|i| i.write_all(text.as_bytes())));
    let out = std::thread::spawn(move || {
        let mut s = String::new();
        stdout.as_mut().map(|o| o.read_to_string(&mut s));
        s
    });
    let err = std::thread::spawn(move || {
        let mut s = String::new();
        stderr.as_mut().map(|e| e.read_to_string(&mut s));
        s
    });
    let ok = wait_with_timeout(&mut child, Duration::from_secs(10));
    // SAFETY: plain kill(2) on the group this call created; its leader is reaped already.
    unsafe { libc::kill(-(child.id() as i32), libc::SIGKILL) };
    if !ok {
        let msg = err.join().unwrap_or_default();
        return Err(match msg.lines().find(|l| !l.trim().is_empty()) {
            Some(l) => format!("{exe}: {}", l.trim()),
            None => format!("{exe} antwortet nicht oder ist fehlgeschlagen"),
        });
    }
    Ok(out.join().unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(offset: usize, len: usize, text: &str) -> Repl {
        Repl { offset, len, text: text.into() }
    }

    #[test]
    fn replacements_with_entities() {
        let xml = "<?xml version='1.0'?>\n<replacements xml:space='preserve' incomplete_format='false'>\n\
            <replacement offset='14' length='0'> </replacement>\n\
            <replacement offset='15' length='1'>&#10;    </replacement>\n\
            <replacement offset='20' length='2'>&lt;&amp;&gt;&apos;&quot;&#x9;&#13;</replacement>\n\
            <replacement offset='30' length='3'></replacement>\n\
            <replacement offset='31' length='0'/>\n</replacements>\n";
        assert_eq!(
            parse_replacements(xml).unwrap(),
            vec![r(14, 0, " "), r(15, 1, "\n    "), r(20, 2, "<&>'\"\t\r"), r(30, 3, ""), r(31, 0, "")]
        );
        assert_eq!(parse_replacements("<replacements xml:space='preserve'>\n</replacements>").unwrap(), vec![]);
    }

    #[test]
    fn broken_replacements_are_errors() {
        assert!(parse_replacements("error: something").is_err());
        assert!(parse_replacements("<replacements><replacement offset='x' length='0'>a</replacement>").is_err());
        assert!(parse_replacements("<replacements><replacement offset='1' length='0'>a").is_err());
        assert!(parse_replacements("<replacements><replacement offset='1' length='0'>&bogus;</replacement>").is_err());
    }

    #[test]
    fn style_follows_settings_config_and_project_file() {
        let d = std::env::temp_dir().join(format!("myde-style-{}", std::process::id()));
        let sub = d.join("src");
        std::fs::create_dir_all(&sub).unwrap();
        let _ = std::fs::remove_file(d.join(".clang-format"));
        let file = sub.join("a.c");
        let four = Settings::default();
        let s = style_arg(&file, "", &four);
        assert!(s.starts_with("--style={BasedOnStyle: LLVM, IndentWidth: 4, TabWidth: 4, UseTab: Never"), "{s}");
        let tabs = Settings { tab_width: 8, indent_unit: "\t".into(), ..Settings::default() };
        let s = style_arg(&file, "", &tabs);
        assert!(s.contains("IndentWidth: 8, TabWidth: 8, UseTab: ForIndentation"), "{s}");
        assert_eq!(style_arg(&file, "Google", &four), "--style=Google");
        std::fs::write(d.join(".clang-format"), "BasedOnStyle: GNU\n").unwrap();
        assert_eq!(style_arg(&file, "Google", &four), "--style=file");
        std::fs::remove_file(d.join(".clang-format")).unwrap();
        std::fs::write(sub.join("_clang-format"), "BasedOnStyle: GNU\n").unwrap();
        assert_eq!(style_arg(&file, "", &four), "--style=file");
    }

    #[test]
    fn a_hanging_wrapper_cannot_block_formatting() {
        // `sh` keeps `sleep` as its own child: the grandchild holds the output pipes open.
        let cmd: Vec<String> = ["sh", "-c", "sleep 30; true"].map(String::from).to_vec();
        let start = std::time::Instant::now();
        assert!(run(&cmd, "--style=LLVM", Path::new("x.c"), "int  x;\n", None).is_err());
        assert!(start.elapsed() < Duration::from_secs(15), "{:?}", start.elapsed());
    }
}
