//! User configuration (`config.toml`). Invalid files fall back to defaults with a message.

use myde_core::Settings;
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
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
    /// `[run]` and `[run.<id>]`: how Shift+F10 runs a file (overrides the automatic choice).
    pub run: RunConfig,
    /// `[debugger]`: the gdb that Shift+F9 starts.
    pub debugger: DebuggerConfig,
    /// `[lint.<id>]`: checker for diagnostics without a language server (C: gcc, Shell: shellcheck).
    pub lint: LintConfig,
    /// `[clipboard]`: programs for the system clipboard.
    pub clipboard: ClipboardConfig,
    /// `[files]`: which language a file name means.
    pub files: FilesConfig,
    /// `[theme]`: colors over the built-in Darcula ones (`keyword = "#CC7832"`).
    pub theme: ThemeConfig,
    /// `[gui]`: window of myde-gui.
    pub gui: GuiConfig,
    /// `[tools.<name>]`: own actions (External Tools): a command, a key, Ctrl+Shift+A.
    pub tools: ToolsConfig,
    /// `[robust]`: what happens when a component (terminal, Run window, language server …) fails inside.
    pub robust: RobustConfig,
    /// `[doc]`: Ctrl+Q's number inspector and man pages.
    pub doc: DocConfig,
    /// `[media]`: PBM/PGM/PPM/XBM pictures as block graphics (picture window, picture notes).
    pub media: MediaConfig,
}

/// `[doc]`: what Ctrl+Q (quickdoc.rs) shows besides the language server's hover.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct DocConfig {
    /// Ctrl+Q on a number, character, IP address or marked text shows its bits and bytes first.
    pub inspect_numbers: bool,
    /// `man` and its first arguments (`-P cat <section> <word>` follow); `[]`: no man pages.
    pub man_command: Vec<String>,
    /// `[doc.man_sections]`: sections tried first per language id (`default`: all others).
    pub man_sections: std::collections::BTreeMap<String, Vec<String>>,
}

impl Default for DocConfig {
    fn default() -> Self {
        Self { inspect_numbers: true, man_command: vec!["man".into()], man_sections: Default::default() }
    }
}

impl DocConfig {
    /// The man program with its arguments; None: switched off. An empty program is `man`.
    pub fn man_program(&self) -> Option<Vec<String>> {
        match self.man_command.first() {
            None => None,
            Some(p) if p.trim().is_empty() => Some(DocConfig::default().man_command),
            Some(_) => Some(self.man_command.clone()),
        }
    }

    /// Sections tried first for language `lang`: its own entry, else the built-in one of C/C++,
    /// else `default` (own, then built-in). Entries `man_sections_problem` reports are left out.
    pub fn man_sections(&self, lang: &str) -> Vec<String> {
        let own = |id: &str| {
            self.man_sections.get(id).filter(|v| v.iter().all(|s| myde_core::manpage::valid_section(s))).cloned()
        };
        let built_in = |id: &str| myde_core::manpage::default_sections(id).iter().map(|s| s.to_string()).collect();
        match own(lang) {
            Some(v) => v,
            None if matches!(lang, "c" | "cpp") => built_in(lang),
            None => own("default").unwrap_or_else(|| built_in(lang)),
        }
    }
}

/// Why `[doc.man_sections] <id> = …` keeps the built-in order.
fn man_sections_problem(id: &str, value: &toml::Value) -> Option<String> {
    let ok =
        value.as_array().is_some_and(|a| a.iter().all(|s| s.as_str().is_some_and(myde_core::manpage::valid_section)));
    (!ok).then(|| {
        format!("[doc.man_sections] {id}: Abschnitte sind kurze Namen wie \"1\", \"8\", \"3p\" – Standard gilt")
    })
}

/// `[media]`: pictures drawn with half blocks in the terminal (crate::media).
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct MediaConfig {
    /// `false`: no picture window, picture notes as before (text or an info line).
    pub preview: bool,
    /// Larger files are not decoded (MB). Signed like `[robust]`: odd values give the default.
    pub max_mb: i64,
    /// Larger pictures are refused before anything is allocated (million pixels).
    pub max_megapixels: i64,
    /// How often the picture window looks for a changed file (ms).
    pub refresh_ms: i64,
}

impl Default for MediaConfig {
    fn default() -> Self {
        Self { preview: true, max_mb: 32, max_megapixels: 16, refresh_ms: 500 }
    }
}

const MEDIA_MB: std::ops::RangeInclusive<i64> = 1..=1024;
const MEDIA_MEGAPIXELS: std::ops::RangeInclusive<i64> = 1..=64;
const MEDIA_REFRESH_MS: std::ops::RangeInclusive<i64> = 50..=60_000;

impl MediaConfig {
    /// Bytes, pixels and refresh interval; odd values give the defaults.
    pub fn limits(&self) -> (u64, usize, std::time::Duration) {
        let d = Self::default();
        let pick = |v: i64, r: &std::ops::RangeInclusive<i64>, d: i64| if r.contains(&v) { v } else { d };
        (
            pick(self.max_mb, &MEDIA_MB, d.max_mb) as u64 * 1024 * 1024,
            pick(self.max_megapixels, &MEDIA_MEGAPIXELS, d.max_megapixels) as usize * 1_000_000,
            std::time::Duration::from_millis(pick(self.refresh_ms, &MEDIA_REFRESH_MS, d.refresh_ms) as u64),
        )
    }
}

/// Why `[media] key = value` keeps the default.
fn media_problem(key: &str, value: &toml::Value) -> Option<String> {
    let n = value.as_integer()?;
    let (ok, range) = match key {
        "max_mb" => (MEDIA_MB.contains(&n), "1 bis 1024"),
        "max_megapixels" => (MEDIA_MEGAPIXELS.contains(&n), "1 bis 64"),
        "refresh_ms" => (MEDIA_REFRESH_MS.contains(&n), "50 bis 60000"),
        _ => return None,
    };
    (!ok).then(|| format!("[media] {key} = {n} geht nicht ({range}) – Standard gilt"))
}

/// `[robust]`: a component that fails inside (a bug) is reset; failing again and again it is
/// switched off until Ctrl+Shift+A „Komponenten neu starten“ (crate::health).
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct RobustConfig {
    /// `false`: no reset, no switching off; the status bar only reports the failure.
    pub isolate: bool,
    /// This many failures of one component within `window_secs` switch it off (signed: a negative
    /// value falls back like any odd one instead of making the whole file unreadable).
    pub max_failures: i64,
    pub window_secs: i64,
}

impl Default for RobustConfig {
    fn default() -> Self {
        Self { isolate: true, max_failures: 3, window_secs: 60 }
    }
}

const MAX_FAILURES: std::ops::RangeInclusive<i64> = 1..=100;
const WINDOW_SECS: std::ops::RangeInclusive<i64> = 1..=86_400;

impl RobustConfig {
    /// Failures that switch a component off and the time they count; odd values give the defaults.
    pub fn limits(&self) -> (usize, std::time::Duration) {
        let d = Self::default();
        let max = if MAX_FAILURES.contains(&self.max_failures) { self.max_failures } else { d.max_failures };
        let secs = if WINDOW_SECS.contains(&self.window_secs) { self.window_secs } else { d.window_secs };
        (max as usize, std::time::Duration::from_secs(secs as u64))
    }
}

/// Why `[robust] key = value` keeps the default.
fn robust_problem(key: &str, value: &toml::Value) -> Option<String> {
    let n = value.as_integer()?;
    let (ok, range) = match key {
        "max_failures" => (MAX_FAILURES.contains(&n), "1 bis 100"),
        "window_secs" => (WINDOW_SECS.contains(&n), "1 bis 86400"),
        _ => return None,
    };
    (!ok).then(|| format!("[robust] {key} = {n} geht nicht ({range}) – Standard gilt"))
}

/// `[run]`: environment of every run and debug session; `[run.<id>] command = […]` replaces the
/// automatic run of one language (placeholders `{file}`, `{dir}`, `{root}`, `{stem}`).
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct RunConfig {
    pub env: std::collections::BTreeMap<String, String>,
    /// After a sanitizer report of a C/C++ automatic build, one line names `myDE.RunPlain`.
    pub sanitizer_hint: bool,
    #[serde(flatten)]
    pub languages: std::collections::BTreeMap<String, CommandConfig>,
}

impl Default for RunConfig {
    fn default() -> Self {
        Self { env: Default::default(), sanitizer_hint: true, languages: Default::default() }
    }
}

/// `[debugger]`.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct DebuggerConfig {
    /// gdb (≥ 14, with DAP); further arguments are passed on before `-i dap`.
    pub command: Vec<String>,
}

impl Default for DebuggerConfig {
    fn default() -> Self {
        Self { command: vec!["gdb".into()] }
    }
}

impl RunConfig {
    /// `[run] env` as it applies: what `env_problem` reports is left out.
    pub fn env_pairs(&self) -> Vec<(String, String)> {
        self.env.iter().filter(|(k, v)| env_problem(k, v).is_none()).map(|(k, v)| (k.clone(), v.clone())).collect()
    }

    /// The own command of language `id` (`[run.<id>] command`); `None`: the automatic run.
    pub fn command_of(&self, id: &str) -> Option<&[String]> {
        let c = &self.languages.get(id)?.command;
        c.first().is_some_and(|p| !p.trim().is_empty()).then_some(c.as_slice())
    }
}

/// Why `[run] env` cannot set `name = value`: a name a shell could not use (like `.myde/run.toml`
/// refuses it), a NUL byte (no process can get it) or a line break (gdb takes each variable as a
/// command line).
pub(crate) fn env_problem(name: &str, value: &str) -> Option<String> {
    let var = name.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    if !var {
        Some(format!("[run] env „{name}“ ist kein Variablenname"))
    } else if value.contains(['\0', '\n', '\r']) {
        Some(format!("[run] env.{name}: Zeilenumbruch oder NUL im Wert"))
    } else {
        None
    }
}

/// `[run.<id>] command` and `[debugger] command` whose first element (the program) is empty: the
/// automatic run and plain gdb take over. `[]` is no mistake, it means just that.
fn empty_programs(table: &toml::Table) -> Vec<String> {
    let runs = table.get("run").and_then(toml::Value::as_table).into_iter().flatten();
    let runs = runs.filter_map(|(id, t)| Some((format!("[run.{id}]"), t.as_table()?.get("command")?)));
    let gdb = table.get("debugger").and_then(|d| d.as_table()?.get("command")).map(|c| ("[debugger]".to_string(), c));
    runs.chain(gdb)
        .filter(|(_, c)| {
            c.as_array().and_then(|a| a.first()).and_then(toml::Value::as_str).is_some_and(|p| p.trim().is_empty())
        })
        .map(|(section, _)| format!("{section} command: das Programm (erstes Element) fehlt"))
        .collect()
}

/// `[lint.<id>] command = […]`: reads the text on stdin, prints `…:line:col: severity: message`
/// lines; `[]` switches the built-in one off.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct LintConfig {
    #[serde(flatten)]
    pub languages: std::collections::BTreeMap<String, CommandConfig>,
}

/// `[clipboard]`: empty lists use wl-copy, xclip or xsel (whichever works).
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct ClipboardConfig {
    /// Reads the text on stdin.
    pub copy: Vec<String>,
    /// Writes the text on stdout.
    pub paste: Vec<String>,
}

/// `[files]`.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct FilesConfig {
    /// File name or glob (`"*.inc"`, `"Jenkinsfile"`) → language id (`"c"`, `"shellscript"`).
    pub associations: std::collections::BTreeMap<String, String>,
}

/// `[theme]`: color name (field of the theme) → `"#rrggbb"`.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct ThemeConfig {
    #[serde(flatten)]
    pub colors: std::collections::BTreeMap<String, String>,
}

/// `[gui]`: `MYDE_GUI_FONT` / `MYDE_GUI_SIZE` still win.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct GuiConfig {
    /// Font file (empty: the system's monospace font).
    pub font: String,
    /// Font size in pixels at 100 % (0: the built-in size).
    pub size: u32,
}

/// `[tools.<name>]`.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct ToolsConfig {
    #[serde(flatten)]
    pub tools: std::collections::BTreeMap<String, ToolConfig>,
}

/// One own action (action id `myDE.Tool.<name>`, see tools.rs).
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct ToolConfig {
    /// Program and arguments (no shell); placeholders `{file}`, `{dir}`, `{root}`, `{stem}`,
    /// `{line}`, `{column}`, `{selection}`, `{word}`.
    pub command: Vec<String>,
    /// Key in keymap.xml notation (`"control alt T"`), empty: only Ctrl+Shift+A.
    pub key: String,
    /// What goes to stdin: `none`, `selection` (else the whole file), `file`.
    pub input: String,
    /// Where stdout goes: `run` (Run window), `replace` (the selection, else the file),
    /// `insert` (at the caret), `message` (status bar), `none`.
    pub output: String,
    /// Save all files first.
    pub save: bool,
    /// Seconds until a tool outside the Run window is stopped.
    pub timeout: u64,
}

impl Default for ToolConfig {
    fn default() -> Self {
        Self {
            command: Vec::new(),
            key: String::new(),
            input: "none".into(),
            output: "run".into(),
            save: true,
            timeout: 10,
        }
    }
}

/// Longest `timeout` of a tool (an hour).
pub const TOOL_TIMEOUT_MAX: u64 = 3600;

/// Why the tool `name` cannot be used (it is then not offered at all).
pub(crate) fn tool_error(name: &str, t: &ToolConfig) -> Option<String> {
    let bad = |what: String| Some(format!("[tools.{name}] {what}"));
    if name.is_empty() || !name.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '-') {
        return Some(format!("[tools.{name}]: Name nur aus Buchstaben, Ziffern, _ und -"));
    }
    if t.command.first().is_none_or(|p| p.trim().is_empty()) {
        return bad("command fehlt (z. B. [\"sort\"])".into());
    }
    if !["none", "selection", "file"].contains(&t.input.as_str()) {
        return bad(format!("input „{}“ gibt es nicht (none, selection, file)", t.input));
    }
    if !["run", "replace", "insert", "message", "none"].contains(&t.output.as_str()) {
        return bad(format!("output „{}“ gibt es nicht (run, replace, insert, message, none)", t.output));
    }
    if !t.key.trim().is_empty() && myde_keymap::KeyStroke::parse_java(&t.key).is_none() {
        return bad(format!("key „{}“ ist keine Taste (z. B. \"control alt W\")", t.key));
    }
    if t.timeout == 0 || t.timeout > TOOL_TIMEOUT_MAX {
        return bad(format!("timeout {} – 1 bis {TOOL_TIMEOUT_MAX} Sekunden", t.timeout));
    }
    None
}

/// `[sql]`: what Shift+F10 runs an SQL file with; a comment in the file (`-- postgres: db`,
/// `-- sqlite: daten.db`) wins.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct SqlConfig {
    /// `sqlite` or `postgres`.
    pub engine: String,
    /// SQLite: database file beside the SQL file (empty: `<name>.db` or the only one there);
    /// PostgreSQL: database name (empty: psql's default).
    pub database: String,
    /// A sqlite3 syntax error in a statement with one of these words (whole words, any case; `\`:
    /// the statement starts with a psql meta command) gets the hint to run the file with psql.
    pub postgres_words: Vec<String>,
}

impl Default for SqlConfig {
    fn default() -> Self {
        Self {
            engine: "sqlite".into(),
            database: String::new(),
            postgres_words: [
                "CREATE FUNCTION",
                "CREATE PROCEDURE",
                "CREATE OR REPLACE",
                "LANGUAGE plpgsql",
                "RETURNS trigger",
                "EXECUTE FUNCTION",
                "EXECUTE PROCEDURE",
                "SET statement_timeout",
                "SET search_path",
                "\\",
            ]
            .map(String::from)
            .to_vec(),
        }
    }
}

/// `[features]`: turns built-in functions off (Spec 11.1). Keys as in Cargo (`find-in-path`) work
/// too.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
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

/// What in `text` (config.toml) has no effect: keys that name no setting (a typo would silently
/// keep the default) and texts a setting cannot use. The other settings still apply.
pub(crate) fn problems(text: &str) -> Option<String> {
    let table: toml::Table = toml::from_str(text).ok()?;
    let known = toml::Table::try_from(Config::default()).ok()?;
    let (mut unknown, mut wrong) = (Vec::new(), Vec::new());
    for (name, value) in &table {
        let (Some(keys), Some(entries)) = (known.get(name).and_then(|t| t.as_table()), value.as_table()) else {
            unknown.push(if value.is_table() { format!("[{name}]") } else { name.clone() });
            continue;
        };
        for (k, v) in entries {
            match v.as_table() {
                // [run] env = { NAME = "wert" }
                Some(own) if name == "run" && k == "env" => {
                    wrong.extend(own.iter().filter_map(|(n, x)| match x.as_str() {
                        Some(s) => env_problem(n, s),
                        None => Some(format!("[run] env.{n} ist kein Text")),
                    }));
                }
                // [lsp.rust], [format.python], [run.python], [lint.shellscript]
                Some(own) if ["lsp", "format", "run", "lint"].contains(&name.as_str()) => {
                    unknown.extend(unknown_language(name, k));
                    unknown.extend(own.keys().filter(|o| *o != "command").map(|o| format!("[{name}.{k}] {o}")));
                }
                // [tools.kompilieren]
                Some(own) if name == "tools" => wrong.extend(tool_problem(k, own)),
                // [files] associations = { "*.inc" = "c" }
                Some(own) if name == "files" && k == "associations" => {
                    wrong.extend(own.iter().filter_map(|(pat, lang)| association_problem(pat, lang)));
                }
                // [theme] keyword = "#CC7832"
                None if name == "theme" => wrong.extend(theme_problem(k, v)),
                None if name == "gui" && k == "size" => wrong.extend(gui_size_problem(v)),
                None if name == "robust" && keys.contains_key(k) => wrong.extend(robust_problem(k, v)),
                // [doc.man_sections] c = ["3", "2"]
                Some(own) if name == "doc" && k == "man_sections" => {
                    for (id, v) in own {
                        // `plaintext` (text files) is no language `Lang::from_name` knows.
                        if id != "default" && id != "plaintext" {
                            unknown.extend(unknown_language("doc.man_sections", id));
                        }
                        wrong.extend(man_sections_problem(id, v));
                    }
                }
                None if name == "doc" && k == "man_command" => wrong.extend(
                    v.as_array()
                        .and_then(|a| a.first())
                        .and_then(toml::Value::as_str)
                        .filter(|p| p.trim().is_empty())
                        .map(|_| "[doc] man_command: das Programm (erstes Element) fehlt – man gilt".to_string()),
                ),
                None if name == "media" && keys.contains_key(k) => wrong.extend(media_problem(k, v)),
                // A word without letters or digits matches no statement.
                None if name == "sql" && k == "postgres_words" => wrong.extend(
                    v.as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(toml::Value::as_str)
                        .filter(|w| !w.starts_with('\\') && !w.chars().any(char::is_alphanumeric))
                        .map(|w| format!("[sql] postgres_words: „{w}“ ist kein Wort – zählt nicht")),
                ),
                // Clamped in `settings`: say so instead of silently using another width.
                None if name == "editor" && (k == "tab_width" || k == "indent_size") => wrong.extend(
                    v.as_integer()
                        .filter(|n| !(1..=16).contains(n))
                        .map(|n| format!("[editor] {k} {n} liegt nicht zwischen 1 und 16")),
                ),
                None if name == "editor" && k == "autosave_idle_ms" => wrong.extend(
                    v.as_integer()
                        .filter(|n| !AUTOSAVE_IDLE_MS.contains(n))
                        .map(|n| format!("[editor] {k} = {n} geht nicht (1 bis 60000) – Standard gilt")),
                ),
                None if name == "editor" && k == "hex_view_max_mib" => wrong.extend(
                    v.as_integer()
                        .filter(|n| !HEX_VIEW_MAX_MIB.contains(n))
                        .map(|n| format!("[editor] {k} = {n} geht nicht (1 bis 64) – Standard gilt")),
                ),
                _ if !keys.contains_key(k) && !(name == "features" && keys.contains_key(&k.replace('-', "_"))) => {
                    unknown.push(format!("[{name}] {k}"));
                }
                _ => wrong.extend(v.as_str().and_then(|s| text_problem(k, s))),
            }
        }
    }
    wrong.extend(empty_programs(&table));
    if !unknown.is_empty() {
        wrong.insert(0, format!("unbekannt: {}", unknown.join(", ")));
    }
    (!wrong.is_empty()).then(|| format!("config.toml: {}", wrong.join("; ")))
}

/// Why the setting `key` cannot use the text `v`.
pub(crate) fn text_problem(key: &str, v: &str) -> Option<String> {
    match key {
        "exam_end" if !v.trim().is_empty() && myde_core::clock::parse_hm(v).is_none() => {
            Some(format!("exam_end „{v}“ ist keine Uhrzeit (HH:MM)"))
        }
        "engine"
            if !["", "sqlite", "sqlite3", "postgres", "postgresql", "psql"]
                .contains(&v.to_ascii_lowercase().as_str()) =>
        {
            Some(format!("engine „{v}“ gibt es nicht (sqlite oder postgres)"))
        }
        "makefile" if myde_core::build::MakeMode::parse(v).is_none() => {
            Some(format!("[build] makefile „{v}“ gibt es nicht (auto, always oder never) – auto gilt"))
        }
        _ => None,
    }
}

/// What in `[tools.<name>]` has no effect (unknown keys, an unknown `input`/`output`, an empty
/// command, a key that is no keystroke).
pub(crate) fn tool_problem(name: &str, tool: &toml::Table) -> Option<String> {
    let known = toml::Table::try_from(ToolConfig::default()).ok()?;
    let unknown: Vec<&str> = tool.keys().filter(|k| !known.contains_key(*k)).map(String::as_str).collect();
    let unknown = (!unknown.is_empty()).then(|| format!("unbekannt: [tools.{name}] {}", unknown.join(", ")));
    // A value of the wrong type makes the whole file unreadable: `Config::parse` reports that.
    let error = ToolConfig::deserialize(toml::Value::Table(tool.clone())).ok().and_then(|t| tool_error(name, &t));
    match (unknown, error) {
        (Some(u), Some(e)) => Some(format!("{u}; {e}")),
        (u, e) => u.or(e),
    }
}

/// Why `[files] associations` cannot use `pattern = lang`.
pub(crate) fn association_problem(pattern: &str, lang: &toml::Value) -> Option<String> {
    let Some(id) = lang.as_str() else {
        return Some(format!("[files] associations „{pattern}“: Sprache als Text"));
    };
    // Matched against the file name only (myde_core::lang::set_associations skips these).
    if pattern.is_empty() || pattern.contains('/') {
        return Some(format!("[files] associations „{pattern}“: nur Dateiname oder Muster wie „*.inc“, ohne Ordner"));
    }
    match myde_core::Lang::from_name(id) {
        Some(l) if l.id == id => None,
        Some(l) => Some(format!("[files] associations „{pattern}“ = „{id}“ – gemeint ist „{}“", l.id)),
        // A language this build leaves out is no mistake (the same file serves every build).
        None => myde_core::lang::CATALOG
            .iter()
            .all(|(f, _)| myde_core::lang::built(f))
            .then(|| format!("[files] associations „{pattern}“: Sprache „{id}“ gibt es nicht")),
    }
}

/// Why `[theme] key = value` changes no color.
pub(crate) fn theme_problem(key: &str, value: &toml::Value) -> Option<String> {
    let Some(text) = value.as_str() else { return Some(format!("[theme] {key}: Farbe als Text (\"#rrggbb\")")) };
    myde_tui::theme::Theme::darcula().with_overrides([(&key.to_string(), &text.to_string())]).1.pop()
}

/// Why `[gui] size = value` keeps the built-in size.
fn gui_size_problem(value: &toml::Value) -> Option<String> {
    let size = value.as_integer()?;
    (size != 0 && !GUI_SIZES.contains(&size)).then(|| {
        format!("[gui] size {size} liegt nicht zwischen {} und {} (0: Standard)", GUI_SIZES.start(), GUI_SIZES.end())
    })
}

/// Font sizes myde-gui takes (pixels at 100 %); others are clamped.
pub const GUI_SIZES: std::ops::RangeInclusive<i64> = 6..=96;

impl GuiConfig {
    /// The font file: absolute, `~/…`, or relative to the config folder (a font brought along
    /// with config.toml); `None` without one.
    pub fn font_file(&self, config_dir: &Path) -> Option<std::path::PathBuf> {
        let f = self.font.trim();
        if f.is_empty() {
            return None;
        }
        Some(match (f.strip_prefix("~/"), std::env::var_os("HOME")) {
            (Some(rest), Some(home)) => std::path::PathBuf::from(home).join(rest),
            _ => config_dir.join(f),
        })
    }

    /// The font size in pixels at 100 %: `None` for the built-in one.
    pub fn font_size(&self) -> Option<f32> {
        let max = *GUI_SIZES.end() as u32;
        (self.size != 0).then(|| self.size.clamp(*GUI_SIZES.start() as u32, max) as f32)
    }
}

/// A TOML error in one line that starts with the place: a narrow status bar shows only the start.
pub(crate) fn toml_error(text: &str, e: &toml::de::Error) -> String {
    let Some(at) = e.span().map(|s| s.start.min(text.len())) else { return e.message().to_string() };
    let before = text.get(..at).unwrap_or_default();
    let line = before.matches('\n').count();
    format!("Zeile {}: {} – {}", line + 1, text.lines().nth(line).unwrap_or_default().trim(), e.message())
}

/// `[lsp.py]`, `[format.shell]`: a language that does not exist by that name (its table would do
/// nothing, silently). A language this build leaves out is no mistake.
fn unknown_language(section: &str, id: &str) -> Option<String> {
    match myde_core::Lang::from_name(id) {
        Some(l) if l.id == id => None,
        Some(l) => Some(format!("[{section}.{id}] – gemeint ist [{section}.{}]", l.id)),
        None => {
            myde_core::lang::CATALOG.iter().all(|(f, _)| myde_core::lang::built(f)).then(|| format!("[{section}.{id}]"))
        }
    }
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

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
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

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct EditorConfig {
    pub tab_width: usize,
    pub indent_size: usize,
    pub use_tabs: bool,
    /// A quote or opening bracket typed over a selection surrounds it (Smart Keys).
    pub surround_selection: bool,
    /// `(`, `[`, `{` get their closer (and it is stepped over, Backspace takes both).
    pub auto_pair_brackets: bool,
    /// The same for `"` and `'`.
    pub auto_pair_quotes: bool,
    /// Home goes to the first non-blank character first (off: always to the line start).
    pub smart_home: bool,
    /// The completion list opens while typing (off: only with Ctrl+Space).
    pub completion_auto_popup: bool,
    /// Save after this many ms without a key, 1 to 60000; others give the default (autosave
    /// protects the exam: a huge value must not switch it off). Signed: a negative value falls
    /// back like any odd one instead of making the whole file unreadable.
    pub autosave_idle_ms: i64,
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
    /// Binary files open in the hex view (off: as lossy text, read-only).
    pub hex_view_binary: bool,
    /// The hex view shows at most this many MiB of a file, 1 to 64; others give the default.
    /// Signed like `autosave_idle_ms`.
    pub hex_view_max_mib: i64,
    /// Control chars in the text drawn as a dimmed `⎋`/`⍰` (`text::control_picture`); off: `?`.
    pub control_chars: bool,
}

const AUTOSAVE_IDLE_MS: std::ops::RangeInclusive<i64> = 1..=60_000;
const HEX_VIEW_MAX_MIB: std::ops::RangeInclusive<i64> = 1..=64;

impl EditorConfig {
    /// The pause before autosave; outside 1 to 60000 ms the default (reported by `problems`).
    pub fn autosave_idle(&self) -> std::time::Duration {
        let ms = Some(self.autosave_idle_ms).filter(|ms| AUTOSAVE_IDLE_MS.contains(ms));
        std::time::Duration::from_millis(ms.unwrap_or(Self::default().autosave_idle_ms) as u64)
    }

    /// Bytes the hex view reads at most; outside 1 to 64 MiB the default (reported by `problems`).
    pub fn hex_view_cap(&self) -> u64 {
        let mib = Some(self.hex_view_max_mib).filter(|m| HEX_VIEW_MAX_MIB.contains(m));
        mib.unwrap_or(Self::default().hex_view_max_mib) as u64 * 1024 * 1024
    }
}

impl Default for EditorConfig {
    fn default() -> Self {
        Self {
            tab_width: 4,
            indent_size: 4,
            use_tabs: false,
            surround_selection: true,
            auto_pair_brackets: true,
            auto_pair_quotes: true,
            smart_home: true,
            completion_auto_popup: true,
            autosave_idle_ms: 2000,
            vim: false,
            highlight_usages: true,
            inlay_hints: true,
            clock: true,
            exam_end: String::new(),
            hex_view_binary: true,
            hex_view_max_mib: 16,
            control_chars: true,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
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

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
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

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct BuildConfig {
    /// Compiler of the automatic build (no Makefile/CMakeLists.txt).
    pub cc: String,
    /// The same for C++ files (feature `lang-cpp`).
    pub cxx: String,
    pub cflags: Vec<String>,
    pub ldflags: Vec<String>,
    /// Shift+F10 of a C/C++ file in a folder with a Makefile: `auto` uses make only when it
    /// plausibly builds the file (`myde_core::build::makefile_use`), `always`, `never`.
    pub makefile: String,
    /// `myDE.RunPlain` („Ausführen wie in der Aufgabe“): compiler flags instead of `cflags`.
    pub plain_cflags: Vec<String>,
    /// Programs that only upload (`avrdude`): `all:` running one of them builds nothing
    /// (`myde_core::build::UPLOAD_TOOLS`).
    pub upload_tools: Vec<String>,
    /// `myDE.RunPlain` also takes the `-O…` flags of the project's compiler options
    /// (`.myde/build.toml` `add`, `buildopts::OPTIMISATION`); never those of `cflags`.
    pub plain_optimization: bool,
}

impl Default for BuildConfig {
    fn default() -> Self {
        let cflags = ["-Wall", "-Wextra", "-O3", "-g", "-fsanitize=address,undefined"];
        Self {
            cc: "gcc".into(),
            cxx: "g++".into(),
            cflags: cflags.map(String::from).to_vec(),
            ldflags: vec!["-lm".into()],
            makefile: "auto".into(),
            plain_cflags: vec!["-Wall".into()],
            upload_tools: myde_core::build::UPLOAD_TOOLS.map(String::from).to_vec(),
            plain_optimization: true,
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct TerminalConfig {
    /// Shell for Alt+F12; empty: `$SHELL`, else `/bin/sh`.
    pub shell: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct LspConfig {
    /// Server command for C (and C++) files; an empty list disables language features.
    pub command: Vec<String>,
    /// `[lsp.<id>] command = […]` for other languages (`rust`, `python`, …); `[]` switches one off.
    #[serde(flatten)]
    pub languages: std::collections::BTreeMap<String, CommandConfig>,
}

/// A command for one language (`[lsp.rust]`, `[format.python]`).
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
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
    /// The settings in `dir`; a broken file gives the defaults and the error.
    pub fn load(dir: &Path) -> (Config, Option<String>) {
        Config::read(dir).unwrap_or_else(|e| (Config::default(), Some(e)))
    }

    /// The settings with what in them has no effect; `Err` when the file cannot be used at all.
    pub fn read(dir: &Path) -> Result<(Config, Option<String>), String> {
        match myde_core::fileio::read_text(&dir.join("config.toml"), myde_core::fileio::MAX_EDITABLE) {
            Ok(s) => Config::parse(&s).map(|c| {
                let missing =
                    c.gui.font_file(dir).filter(|f| !f.is_file()).map(|f| {
                        format!("[gui] font: {} gibt es nicht (myde-gui nimmt die Standardschrift)", f.display())
                    });
                let p = match (problems(&s), missing) {
                    (Some(p), Some(m)) => Some(format!("{p}; {m}")),
                    (p, m) => p.or(m.map(|m| format!("config.toml: {m}"))),
                };
                (c, p)
            }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok((Config::default(), None)),
            Err(e) => Err(format!("config.toml: {e}")),
        }
    }

    pub(crate) fn parse(text: &str) -> Result<Config, String> {
        toml::from_str(text).map_err(|e| {
            let error = toml_error(text, &e);
            // An unknown key in [lsp] or [format] is read as a language: its name says more.
            problems(text).map_or_else(|| format!("config.toml {error}"), |p| format!("{p}; {error}"))
        })
    }

    pub fn settings(&self) -> Settings {
        let indent_unit =
            if self.editor.use_tabs { "\t".to_string() } else { " ".repeat(self.editor.indent_size.clamp(1, 16)) };
        Settings {
            tab_width: self.editor.tab_width.clamp(1, 16),
            indent_unit,
            surround_selection: self.editor.surround_selection,
            auto_pair_brackets: self.editor.auto_pair_brackets,
            auto_pair_quotes: self.editor.auto_pair_quotes,
            control_chars: self.editor.control_chars,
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
        assert_eq!(c.settings(), Settings { tab_width: 8, indent_unit: "\t".into(), ..Settings::default() });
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
    fn tools_default_override_and_problems() {
        assert!(Config::default().tools.tools.is_empty());
        let ok = "[tools.sortieren]\ncommand = [\"sort\"]\ninput = \"selection\"\noutput = \"replace\"\nkey = \"control alt S\"\n";
        let c = Config::parse(ok).unwrap();
        let t = &c.tools.tools["sortieren"];
        assert_eq!((t.command.len(), t.save, t.timeout, t.output.as_str()), (1, true, 10, "replace"));
        assert_eq!(problems(ok), None);
        assert_eq!(tool_error("sortieren", t), None);
        for name in ["datum", "Datum_einfügen", "a-b", "x1"] {
            assert_eq!(tool_error(name, t), None, "{name}");
        }
        for name in ["", "a b", "a.b", "a/b", "{x}", "a\"b", "a\nb"] {
            assert!(tool_error(name, t).is_some(), "{name:?}");
        }
        let bad = |body: &str| problems(&format!("[tools.t]\n{body}\n")).unwrap_or_default();
        assert!(bad("command = []").contains("command fehlt"));
        assert!(bad("command = [\" \", \"x\"]").contains("command fehlt"));
        assert!(bad("command = [\"x\"]\ninput = \"alles\"").contains("input „alles“"));
        assert!(bad("command = [\"x\"]\noutput = \"\"").contains("output „“"));
        assert!(bad("command = [\"x\"]\nkey = \"control\"").contains("key „control“"));
        assert!(bad("command = [\"x\"]\ntimeout = 99999").contains("timeout 99999"));
        assert!(bad("command = [\"x\"]\nfoo = 1").contains("unbekannt: [tools.t] foo"));
        assert!(bad("foo = 1").contains("unbekannt: [tools.t] foo; [tools.t] command fehlt"));
        assert_eq!(bad("command = [\"x\"]\nkey = \"\""), "", "no key: only Ctrl+Shift+A");
        assert!(problems("[tools]\nx = 1\n").unwrap().contains("[tools] x"));
        // A wrong type makes the file unreadable as a whole (as everywhere), never a panic.
        assert!(Config::parse("[tools.t]\ncommand = \"sort\"\n").is_err());
        assert!(Config::parse("[tools.t]\ntimeout = -1\n").is_err());
        let huge = format!("[tools.t]\ncommand = [{}]\n", vec!["\"x\""; 10_000].join(","));
        assert_eq!(problems(&huge), None);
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

#[cfg(test)]
mod qa7_tests {
    use super::*;

    #[test]
    fn postgres_words_without_a_word_are_reported() {
        assert_eq!(problems("[sql]\npostgres_words = []\n"), None);
        assert_eq!(problems("[sql]\npostgres_words = [\"ILIKE\", \"\\\\\"]\n"), None);
        let p = problems("[sql]\npostgres_words = [\"CREATE FUNCTION\", \" \", \"$$\"]\n").unwrap();
        assert!(p.contains("„ “") && p.contains("„$$“") && !p.contains("CREATE"), "{p}");
    }

    #[test]
    fn an_empty_exam_end_is_no_problem_but_a_wrong_one_is() {
        assert_eq!(problems("[editor]\nexam_end = \"\"\n"), None);
        assert_eq!(problems("[editor]\nexam_end = \"  \"\n"), None);
        assert_eq!(problems("[editor]\nexam_end = \"14:30\"\n"), None);
        assert!(problems("[editor]\nexam_end = \"halb drei\"\n").unwrap().contains("exam_end"));
    }

    #[test]
    fn a_size_key_outside_gui_and_other_gui_keys_are_checked_as_usual() {
        assert_eq!(problems("[editor]\nsize = 12\n").as_deref(), Some("config.toml: unbekannt: [editor] size"));
        assert_eq!(problems("[gui]\nsiz = 12\n").as_deref(), Some("config.toml: unbekannt: [gui] siz"));
        assert!(problems("[gui]\nsize = 200\n").unwrap().contains("[gui] size 200"));
    }

    #[test]
    fn associations_are_only_checked_in_files() {
        let unknown = problems("[editor]\nassociations = { \"*.x\" = \"c\" }\n");
        assert_eq!(unknown.as_deref(), Some("config.toml: unbekannt: [editor] associations"));
        let other = problems("[files]\nsonst = { \"*.x\" = \"c\" }\n");
        assert_eq!(other.as_deref(), Some("config.toml: unbekannt: [files] sonst"));
    }

    #[test]
    fn a_misspelt_feature_is_unknown_and_dashes_only_stand_for_underscores() {
        assert_eq!(problems("[features]\nfind-in-path = false\n"), None);
        assert_eq!(problems("[features]\nlspp = false\n").as_deref(), Some("config.toml: unbekannt: [features] lspp"));
    }

    #[test]
    fn an_indent_outside_1_to_16_is_reported_and_clamped() {
        for k in ["tab_width", "indent_size"] {
            for n in [0, 17, 400] {
                let p = problems(&format!("[editor]\n{k} = {n}\n"));
                assert_eq!(p, Some(format!("config.toml: [editor] {k} {n} liegt nicht zwischen 1 und 16")));
            }
            for n in [1, 16] {
                assert_eq!(problems(&format!("[editor]\n{k} = {n}\n")), None);
            }
        }
        let c: Config = toml::from_str("[editor]\ntab_width = 0\nindent_size = 400\n").unwrap();
        assert_eq!((c.settings().tab_width, c.settings().indent_unit.len()), (1, 16));
    }

    #[test]
    #[cfg(feature = "lang-python")]
    fn a_language_by_its_alias_names_the_right_table() {
        let p = problems("[lsp.py]\ncommand = [\"pylsp\"]\n").unwrap();
        assert!(p.contains("[lsp.py] – gemeint ist [lsp.python]"), "{p}");
        assert_eq!(problems("[lsp.python]\ncommand = [\"pylsp\"]\n"), None);
    }

    #[test]
    fn a_config_toml_that_cannot_be_read_is_an_error_not_the_defaults() {
        let d = std::env::temp_dir().join(format!("myde-qa7-cfg-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("config.toml")).unwrap();
        let r = Config::read(&d);
        std::fs::remove_dir_all(&d).unwrap();
        assert!(r.unwrap_err().starts_with("config.toml: "));
    }

    #[test]
    fn a_tool_may_run_for_exactly_the_longest_timeout() {
        let tool = |timeout: u64| format!("[tools.t]\ncommand = [\"sort\"]\ntimeout = {timeout}\n");
        assert_eq!(problems(&tool(TOOL_TIMEOUT_MAX)), None);
        assert_eq!(problems(&tool(1)), None);
        assert!(problems(&tool(TOOL_TIMEOUT_MAX + 1)).unwrap().contains("timeout"));
        assert!(problems(&tool(0)).unwrap().contains("timeout"));
    }
}

#[cfg(test)]
mod ex1_doc_tests {
    use super::*;

    fn doc(text: &str) -> DocConfig {
        Config::parse(text).unwrap().doc
    }

    #[test]
    fn man_sections_own_entry_then_built_in_then_default() {
        let d = DocConfig::default();
        assert!(d.inspect_numbers);
        assert_eq!(d.man_program(), Some(vec!["man".to_string()]));
        assert_eq!(d.man_sections("c"), ["3", "2"]);
        assert_eq!(d.man_sections("shellscript"), ["1", "8"]);
        let d = doc("[doc.man_sections]\nshellscript = [\"8\"]\ndefault = [\"1\"]\nmarkdown = []\nc = [\"x y\"]\n");
        assert_eq!(d.man_sections("shellscript"), ["8"]);
        assert_eq!(d.man_sections("plaintext"), ["1"], "default for the others");
        assert_eq!(d.man_sections("cpp"), ["3", "2"], "C/C++ keep their built-in entry");
        assert!(d.man_sections("markdown").is_empty(), "[] = no man");
        assert_eq!(d.man_sections("c"), ["3", "2"], "a broken entry falls back");
        assert_eq!(doc("[doc]\nman_command = []\n").man_program(), None);
        assert_eq!(doc("[doc]\nman_command = [\" \"]\n").man_program(), Some(vec!["man".to_string()]));
        let own = doc("[doc]\nman_command = [\"man\", \"-L\", \"de\"]\n").man_program().unwrap();
        assert_eq!(own, ["man", "-L", "de"]);
    }

    #[test]
    fn doc_problems_name_the_entry() {
        assert_eq!(problems("[doc]\ninspect_numbers = false\nman_command = []\n"), None);
        assert_eq!(problems("[doc.man_sections]\nc = [\"3\", \"3p\"]\ndefault = []\nplaintext = []\n"), None);
        let p = problems("[doc.man_sections]\nshellscript = [\"8; rm\"]\n").unwrap();
        assert!(p.contains("[doc.man_sections] shellscript: Abschnitte"), "{p}");
        let p = problems("[doc]\nman_command = [\"\"]\n").unwrap();
        assert!(p.contains("[doc] man_command: das Programm"), "{p}");
        let p = problems("[doc]\nman_sektionen = 1\n").unwrap();
        assert!(p.contains("unbekannt: [doc] man_sektionen"), "{p}");
        // A wrong type makes the file unusable like everywhere else, with the line named.
        assert!(Config::parse("[doc.man_sections]\nc = 3\n").unwrap_err().contains("Zeile 2"));
    }
}

#[cfg(test)]
mod ex1_media_tests {
    use super::*;

    #[test]
    fn media_limits_fall_back_and_are_reported() {
        let cfg: Config = toml::from_str("[media]\nmax_mb = 0\nmax_megapixels = 65\nrefresh_ms = 10\n").unwrap();
        assert_eq!(cfg.media.limits(), MediaConfig::default().limits());
        assert_eq!(MediaConfig::default().limits().0, 32 * 1024 * 1024);
        let msg = problems("[media]\nmax_mb = 0\nrefresh_ms = 10\n").unwrap();
        assert!(msg.contains("[media] max_mb = 0 geht nicht (1 bis 1024)") && msg.contains("refresh_ms = 10"), "{msg}");
        assert_eq!(problems("[media]\npreview = false\nmax_mb = 2\n"), None);
        assert!(problems("[media]\nvorschau = 1\n").unwrap().contains("[media] vorschau"));
        let cfg: Config = toml::from_str("[media]\nmax_mb = 2\nmax_megapixels = 1\nrefresh_ms = 100\n").unwrap();
        assert_eq!(cfg.media.limits(), (2 * 1024 * 1024, 1_000_000, std::time::Duration::from_millis(100)));
    }
}
