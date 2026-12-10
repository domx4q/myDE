//! User configuration (`config.toml`). Invalid files fall back to defaults with a message.

use myde_core::Settings;
use serde::Deserialize;
use std::path::Path;

#[cfg_attr(test, derive(serde::Serialize))]
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Config {
    pub editor: EditorConfig,
    pub history: HistoryConfig,
    pub lsp: LspConfig,
    pub format: FormatConfig,
    pub terminal: TerminalConfig,
    pub build: BuildConfig,
    pub notes: NotesConfig,
    pub features: FeaturesConfig,
    pub sql: SqlConfig,
}

/// `[sql]`: what Shift+F10 runs an SQL file with; a comment in the file (`-- postgres: db`,
/// `-- sqlite: daten.db`) wins.
#[cfg_attr(test, derive(serde::Serialize))]
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(default)]
pub struct SqlConfig {
    /// `sqlite` or `postgres`.
    pub engine: String,
    /// SQLite: database file beside the SQL file (empty: `<name>.db` or the only one there);
    /// PostgreSQL: database name (empty: psql's default).
    pub database: String,
}

impl Default for SqlConfig {
    fn default() -> Self {
        Self { engine: "sqlite".into(), database: String::new() }
    }
}

/// `[features]`: turns built-in functions off (Spec 11.1). Keys as in Cargo (`find-in-path`) work
/// too; unknown keys are reported by `Config::load` without dropping the other settings.
#[cfg_attr(test, derive(serde::Serialize))]
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(default)]
pub struct FeaturesConfig {
    pub lsp: bool,
    pub format: bool,
    pub templates: bool,
    pub run: bool,
    pub terminal: bool,
    #[serde(alias = "find-in-path")]
    pub find_in_path: bool,
    pub notes: bool,
    pub media: bool,
    #[serde(alias = "embedded-notes")]
    pub embedded_notes: bool,
    pub debugger: bool,
    pub git: bool,
    pub vim: bool,
}

/// Keys in `[features]` that name no feature (a typo would otherwise keep a function on).
fn unknown_features(text: &str) -> Option<String> {
    let table: toml::Table = toml::from_str(text).ok()?;
    let features = table.get("features")?.as_table()?;
    let known =
        |k: &str| crate::features::Feature::ALL.iter().any(|f| f.name() == k || f.name().replace('-', "_") == k);
    let bad: Vec<&str> = features.keys().map(String::as_str).filter(|k| !known(k)).collect();
    (!bad.is_empty()).then(|| format!("config.toml [features]: unbekannt: {} (myde --features)", bad.join(", ")))
}

/// `[lsp.py]`, `[format.shell]`: tables for a language that does not exist by that name (they
/// would do nothing, silently). A language this build leaves out is no mistake.
fn unknown_languages(text: &str) -> Option<String> {
    let table: toml::Table = toml::from_str(text).ok()?;
    let complete = myde_core::lang::CATALOG.iter().all(|(f, _)| myde_core::lang::built(f));
    let mut bad = Vec::new();
    for section in ["lsp", "format"] {
        let Some(t) = table.get(section).and_then(toml::Value::as_table) else { continue };
        for id in t.iter().filter(|(_, v)| v.is_table()).map(|(k, _)| k) {
            match myde_core::Lang::from_name(id) {
                Some(l) if l.id == id => {}
                Some(l) => bad.push(format!("[{section}.{id}] – gemeint ist [{section}.{}]", l.id)),
                None if complete => bad.push(format!("[{section}.{id}]")),
                None => {}
            }
        }
    }
    (!bad.is_empty()).then(|| format!("config.toml: unbekannte Sprache: {}", bad.join(", ")))
}

/// Names in the settings that mean nothing.
pub(crate) fn unknown_names(text: &str) -> Option<String> {
    unknown_features(text).or_else(|| unknown_languages(text))
}

impl Default for FeaturesConfig {
    fn default() -> Self {
        Self {
            lsp: true,
            format: true,
            templates: true,
            run: true,
            terminal: true,
            find_in_path: true,
            notes: true,
            media: true,
            embedded_notes: true,
            debugger: true,
            git: true,
            vim: true,
        }
    }
}

#[cfg_attr(test, derive(serde::Serialize))]
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(default)]
pub struct NotesConfig {
    /// Turns a PDF into text: called with the file and `-` (text on stdout).
    pub pdf_text: Vec<String>,
    /// Opens PDFs and images (F4 on such a note).
    pub viewer: Vec<String>,
}

impl Default for NotesConfig {
    fn default() -> Self {
        Self { pdf_text: vec!["pdftotext".into(), "-layout".into()], viewer: vec!["xdg-open".into()] }
    }
}

#[cfg_attr(test, derive(serde::Serialize))]
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(default)]
pub struct EditorConfig {
    pub tab_width: usize,
    pub indent_size: usize,
    pub use_tabs: bool,
    /// A quote or opening bracket typed over a selection surrounds it (Smart Keys).
    pub surround_selection: bool,
    pub autosave_idle_ms: u64,
    /// Vim mode at start (feature `vim`, Spec 11.6).
    pub vim: bool,
    /// Highlight the places of the name at the caret (Spec 13.1).
    pub highlight_usages: bool,
    /// Parameter names before call arguments (Spec 13.5).
    pub inlay_hints: bool,
    /// Clock at the right of the status bar.
    pub clock: bool,
    /// End of the exam as `HH:MM`: the clock shows the time left (empty: none).
    pub exam_end: String,
}

impl Default for EditorConfig {
    fn default() -> Self {
        Self {
            tab_width: 4,
            indent_size: 4,
            use_tabs: false,
            surround_selection: true,
            autosave_idle_ms: 2000,
            vim: false,
            highlight_usages: true,
            inlay_hints: true,
            clock: true,
            exam_end: String::new(),
        }
    }
}

#[cfg_attr(test, derive(serde::Serialize))]
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(default)]
pub struct HistoryConfig {
    pub max_versions: usize,
    pub max_mb: u64,
}

impl Default for HistoryConfig {
    fn default() -> Self {
        Self { max_versions: 50, max_mb: 20 }
    }
}

#[cfg_attr(test, derive(serde::Serialize))]
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(default)]
pub struct FormatConfig {
    /// clang-format command; Ctrl+Alt+L formats with it.
    pub command: Vec<String>,
    /// clang-format style (`Google` or `{BasedOnStyle: LLVM, ...}`); empty: LLVM with the editor's indent.
    /// A `.clang-format` in the project always wins.
    pub style: String,
    /// `[format.<id>] command = […]` for other languages: text on stdin, formatted on stdout,
    /// `{file}` is the file's path; `[]` switches one off.
    #[serde(flatten)]
    pub languages: std::collections::BTreeMap<String, CommandConfig>,
}

impl Default for FormatConfig {
    fn default() -> Self {
        Self { command: vec!["clang-format".into()], style: String::new(), languages: Default::default() }
    }
}

#[cfg_attr(test, derive(serde::Serialize))]
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(default)]
pub struct BuildConfig {
    /// Compiler of the automatic build (no Makefile/CMakeLists.txt).
    pub cc: String,
    /// The same for C++ files (feature `lang-cpp`).
    pub cxx: String,
    pub cflags: Vec<String>,
    pub ldflags: Vec<String>,
}

impl Default for BuildConfig {
    fn default() -> Self {
        let cflags = ["-Wall", "-Wextra", "-O3", "-g", "-fsanitize=address,undefined"];
        Self {
            cc: "gcc".into(),
            cxx: "g++".into(),
            cflags: cflags.map(String::from).to_vec(),
            ldflags: vec!["-lm".into()],
        }
    }
}

#[cfg_attr(test, derive(serde::Serialize))]
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct TerminalConfig {
    /// Shell for Alt+F12; empty: `$SHELL`, else `/bin/sh`.
    pub shell: Vec<String>,
}

#[cfg_attr(test, derive(serde::Serialize))]
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(default)]
pub struct LspConfig {
    /// Server command for C (and C++) files; an empty list disables language features.
    pub command: Vec<String>,
    /// `[lsp.<id>] command = […]` for other languages (`rust`, `python`, …); `[]` switches one off.
    #[serde(flatten)]
    pub languages: std::collections::BTreeMap<String, CommandConfig>,
}

/// A command for one language (`[lsp.rust]`, `[format.python]`).
#[cfg_attr(test, derive(serde::Serialize))]
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct CommandConfig {
    pub command: Vec<String>,
}

impl Default for LspConfig {
    fn default() -> Self {
        let args = [
            "clangd",
            "--header-insertion=never",
            "--header-insertion-decorators=0",
            "--function-arg-placeholders=0",
            "--log=error",
        ];
        Self { command: args.map(String::from).to_vec(), languages: Default::default() }
    }
}

impl Config {
    pub fn load(dir: &Path) -> (Config, Option<String>) {
        match std::fs::read_to_string(dir.join("config.toml")) {
            Ok(s) => match toml::from_str(&s) {
                Ok(c) => (c, unknown_names(&s)),
                Err(e) => (Config::default(), Some(format!("config.toml: {e}"))),
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (Config::default(), None),
            Err(e) => (Config::default(), Some(format!("config.toml: {e}"))),
        }
    }

    pub fn settings(&self) -> Settings {
        let indent_unit =
            if self.editor.use_tabs { "\t".to_string() } else { " ".repeat(self.editor.indent_size.clamp(1, 16)) };
        Settings {
            tab_width: self.editor.tab_width.clamp(1, 16),
            indent_unit,
            surround_selection: self.editor.surround_selection,
        }
    }
}

/// `s` as a TOML basic string.
pub fn toml_string(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push_str(&format!("\\u{:04X}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// `list` as a TOML array of strings.
pub fn toml_strings(list: &[String]) -> String {
    format!("[{}]", list.iter().map(|s| toml_string(s)).collect::<Vec<_>>().join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_partial_and_invalid() {
        let d = std::env::temp_dir().join(format!("myde-cfg-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let _ = std::fs::remove_file(d.join("config.toml"));
        assert_eq!(Config::load(&d), (Config::default(), None));
        std::fs::write(d.join("config.toml"), "[editor]\ntab_width = 8\nuse_tabs = true\n").unwrap();
        let (c, e) = Config::load(&d);
        assert!(e.is_none());
        assert_eq!((c.editor.tab_width, c.editor.autosave_idle_ms), (8, 2000));
        assert_eq!(c.settings(), Settings { tab_width: 8, indent_unit: "\t".into(), surround_selection: true });
        std::fs::write(d.join("config.toml"), "[editor\n").unwrap();
        let (c, e) = Config::load(&d);
        assert_eq!(c, Config::default());
        assert!(e.unwrap().starts_with("config.toml"));
    }

    #[test]
    fn toml_strings_parse_back() {
        let list: Vec<String> = ["", "a\"b", "c\\d", "zeile\nzwei\t", "\u{7f}\u{1}", "ä ö"].map(String::from).to_vec();
        let t: toml::Table = toml::from_str(&format!("x = {}", toml_strings(&list))).unwrap();
        let back: Vec<String> = t["x"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect();
        assert_eq!(back, list);
    }

    #[test]
    fn lsp_command_default_and_override() {
        assert_eq!(Config::default().lsp.command[0], "clangd");
        assert!(Config::default().lsp.command.iter().any(|a| a == "--function-arg-placeholders=0"));
        let c: Config = toml::from_str("[lsp]\ncommand = []\n").unwrap();
        assert!(c.lsp.command.is_empty());
    }

    #[test]
    fn terminal_shell_default_and_override() {
        assert!(Config::default().terminal.shell.is_empty());
        let c: Config = toml::from_str("[terminal]\nshell = [\"/bin/sh\"]\n").unwrap();
        assert_eq!(c.terminal.shell, vec!["/bin/sh".to_string()]);
    }

    #[test]
    fn build_flags_default_and_override() {
        let b = Config::default().build;
        assert_eq!(b.cc, "gcc");
        assert_eq!(b.cflags, ["-Wall", "-Wextra", "-O3", "-g", "-fsanitize=address,undefined"]);
        assert_eq!(b.ldflags, ["-lm"]);
        let c: Config = toml::from_str("[build]\ncflags = [\"-Wall\"]\n").unwrap();
        assert_eq!((c.build.cflags.len(), c.build.cc.as_str()), (1, "gcc"));
    }

    #[test]
    fn shipped_template_lists_every_default() {
        const T: &str = include_str!("../../../dist/config.toml");
        assert_eq!(toml::from_str::<Config>(T).unwrap(), Config::default(), "commented out, it changes nothing");
        let is_key = |r: &str| {
            r.split_once(" = ")
                .is_some_and(|(k, _)| !k.is_empty() && k.chars().all(|c| c.is_ascii_lowercase() || c == '_'))
        };
        let on: Vec<&str> = T.lines().map(|l| l.strip_prefix("# ").filter(|r| is_key(r)).unwrap_or(l)).collect();
        let on: toml::Table = toml::from_str(&on.join("\n")).unwrap();
        let defaults: toml::Table = toml::from_str(&toml::to_string(&Config::default()).unwrap()).unwrap();
        assert_eq!(on, defaults);
    }
}
