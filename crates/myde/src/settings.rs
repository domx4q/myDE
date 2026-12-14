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
    match find(&lines, head, table, key)? {
        Some(i) => {
            let keep = comment_after(&lines[i]).to_string();
            lines[i] = with_ending(&lines[i], format!("{}{key} = {value}{keep}", indent(&lines[i])));
        }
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
    match find(&lines, head, table, key)? {
        Some(i) if entry(&lines[i]).is_some_and(|(active, ..)| active) => {
            let keep = comment_after(&lines[i]).to_string();
            lines[i] = with_ending(&lines[i], format!("{}# {key} = {default}{keep}", indent(&lines[i])));
            Ok(lines.concat())
        }
        _ => Ok(text.to_string()),
    }
}

/// Name of the table a `[table]` line opens (the first line may start with a byte order mark).
fn header(line: &str) -> Option<&str> {
    let t = line.trim_start_matches('\u{feff}').trim().strip_prefix('[')?;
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

/// `k` names `key` in `table`; in `[features]` also in the Cargo spelling (`find-in-path`).
fn same_key(table: &str, k: &str, key: &str) -> bool {
    k == key || (table == "features" && k.replace('-', "_") == key)
}

/// The key's line in the table starting at `head`: the set one, else its example. A set value
/// over several lines cannot be changed line by line.
fn find(lines: &[String], head: usize, table: &str, key: &str) -> Result<Option<usize>, String> {
    let end =
        lines[head + 1..].iter().position(|l| l.trim_start().starts_with('[')).map_or(lines.len(), |e| head + 1 + e);
    let one_line = |v: &str| toml::from_str::<toml::Table>(&format!("x = {v}")).is_ok();
    let mut example = None;
    for (i, l) in lines.iter().enumerate().take(end).skip(head + 1) {
        match entry(l) {
            Some((true, k, v)) if same_key(table, k, key) => {
                if !one_line(v) {
                    return Err(format!("{key} steht über mehrere Zeilen – bitte direkt in config.toml ändern"));
                }
                return Ok(Some(i));
            }
            Some((false, k, v)) if same_key(table, k, key) && example.is_none() && one_line(v) => example = Some(i),
            _ => {}
        }
    }
    Ok(example)
}

/// The comment after the value of a set `key = value  # …` line, with the spaces before it.
fn comment_after(line: &str) -> &str {
    let line = line.trim_end_matches(['\n', '\r']);
    let Some((_, value)) = line.split_once('=').filter(|_| !line.trim_start().starts_with('#')) else { return "" };
    let base = line.len() - value.len();
    for (i, _) in value.match_indices('#') {
        let v = value[..i].trim();
        if !v.is_empty() && toml::from_str::<toml::Table>(&format!("x = {v}")).is_ok() {
            return &line[base + value[..i].trim_end().len()..];
        }
    }
    ""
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

// ---- the list of settings ----

use crate::app::App;
use crate::config::{Config, toml_string, toml_strings};
use crate::features::Feature;
use crate::overlay::Overlay;
use myde_core::shellwords;
use myde_tui::field::TextField;
use myde_tui::input;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

#[derive(Clone, Debug, PartialEq)]
pub enum Val {
    Bool(bool),
    Int(u64),
    Text(String),
    List(Vec<String>),
}

impl Val {
    /// As the dialog shows it.
    fn show(&self) -> String {
        match self {
            Val::Bool(b) => (if *b { "ja" } else { "nein" }).into(),
            Val::Int(n) => n.to_string(),
            Val::Text(s) if s.is_empty() => "(leer)".into(),
            Val::List(l) if l.is_empty() => "(leer)".into(),
            Val::Text(s) => s.clone(),
            Val::List(l) => shellwords::join(l),
        }
    }

    /// As the input field starts.
    fn edit_text(&self) -> String {
        match self {
            Val::Text(s) => s.clone(),
            Val::List(l) => shellwords::join(l),
            v => v.show(),
        }
    }

    fn toml(&self) -> String {
        match self {
            Val::Bool(b) => b.to_string(),
            Val::Int(n) => n.to_string(),
            Val::Text(s) => toml_string(s),
            Val::List(l) => toml_strings(l),
        }
    }

    /// `input` read as a value of this kind; numbers within `range`.
    fn parse(&self, input: &str, range: (u64, u64)) -> Result<Val, String> {
        match self {
            Val::Bool(_) => Ok(Val::Bool(!matches!(self, Val::Bool(true)))),
            Val::Int(_) => {
                let n: u64 = input.trim().parse().map_err(|_| format!("„{}“ ist keine Zahl", input.trim()))?;
                if n < range.0 || n > range.1 {
                    return Err(format!("Erlaubt sind {} bis {}", range.0, range.1));
                }
                Ok(Val::Int(n))
            }
            Val::Text(_) => Ok(Val::Text(input.to_string())),
            Val::List(_) => shellwords::split(input).map(Val::List),
        }
    }
}

pub struct Setting {
    pub group: &'static str,
    pub table: &'static str,
    pub key: String,
    pub label: String,
    /// Applies only after a restart of myDE.
    pub restart: bool,
    /// Allowed numbers.
    pub range: (u64, u64),
    get: Box<dyn Fn(&Config) -> Val>,
}

impl Setting {
    pub fn value(&self, c: &Config) -> Val {
        (self.get)(c)
    }

    fn title(&self) -> String {
        format!("{} › {}", self.group, self.label)
    }
}

fn s(
    group: &'static str,
    table: &'static str,
    key: &str,
    label: &str,
    get: impl Fn(&Config) -> Val + 'static,
) -> Setting {
    // TOML integers end at i64::MAX.
    let range = (0, i64::MAX as u64);
    Setting { group, table, key: key.into(), label: label.into(), restart: false, range, get: Box::new(get) }
}

/// The settings of the functions built into this program.
pub fn all() -> Vec<Setting> {
    use Val::{Bool, Int, List, Text};
    let built = |f: Feature| f.built();
    let small = |mut s: Setting| {
        s.range = (1, 16);
        s
    };
    let mut v = vec![
        small(s("Editor", "editor", "tab_width", "Tab-Breite", |c| Int(c.editor.tab_width as u64))),
        small(s("Editor", "editor", "indent_size", "Einrückung (Leerzeichen)", |c| Int(c.editor.indent_size as u64))),
        s("Editor", "editor", "use_tabs", "Tabs statt Leerzeichen", |c| Bool(c.editor.use_tabs)),
        s("Editor", "editor", "clock", "Uhr in der Statusleiste", |c| Bool(c.editor.clock)),
        s("Editor", "editor", "exam_end", "Klausurende (HH:MM, Restzeit neben der Uhr)", |c| {
            Text(c.editor.exam_end.clone())
        }),
        s("Editor", "editor", "surround_selection", "Auswahl mit Klammer/Anführungszeichen umschließen", |c| {
            Bool(c.editor.surround_selection)
        }),
        s("Editor", "editor", "auto_pair_brackets", "Schließende Klammer mit einfügen", |c| {
            Bool(c.editor.auto_pair_brackets)
        }),
        s("Editor", "editor", "auto_pair_quotes", "Schließendes Anführungszeichen mit einfügen", |c| {
            Bool(c.editor.auto_pair_quotes)
        }),
        s("Editor", "editor", "smart_home", "Pos1 erst zum ersten Zeichen der Zeile", |c| Bool(c.editor.smart_home)),
        s("Editor", "editor", "completion_auto_popup", "Vorschläge beim Tippen zeigen", |c| {
            Bool(c.editor.completion_auto_popup)
        }),
        Setting {
            range: (1, 60_000),
            ..s("Editor", "editor", "autosave_idle_ms", "Automatisch speichern nach (ms)", |c| {
                Int(c.editor.autosave_idle().as_millis() as u64)
            })
        },
    ];
    v.push(s("Editor", "editor", "control_chars", "Steuerzeichen als ⎋/⍰ (sonst ?)", |c| {
        Bool(c.editor.control_chars)
    }));
    if built(Feature::Vim) {
        v.push(s("Editor", "editor", "vim", "Vim-Modus beim Start", |c| Bool(c.editor.vim)));
    }
    if built(Feature::Lsp) {
        v.push(s("Editor", "editor", "highlight_usages", "Verwendungen hervorheben", |c| {
            Bool(c.editor.highlight_usages)
        }));
        v.push(s("Editor", "editor", "inlay_hints", "Parameternamen im Text", |c| Bool(c.editor.inlay_hints)));
    }
    if built(Feature::Run) {
        v.push(s("Bauen", "build", "cc", "C-Compiler", |c| Text(c.build.cc.clone())));
        if cfg!(feature = "lang-cpp") {
            v.push(s("Bauen", "build", "cxx", "C++-Compiler", |c| Text(c.build.cxx.clone())));
        }
        v.push(s("Bauen", "build", "cflags", "Compiler-Optionen", |c| List(c.build.cflags.clone())));
        v.push(s("Bauen", "build", "ldflags", "Linker-Optionen", |c| List(c.build.ldflags.clone())));
        v.push(s("Bauen", "build", "makefile", "Makefile nutzen (auto, always, never)", |c| {
            Text(c.build.makefile.clone())
        }));
        v.push(s("Bauen", "build", "plain_cflags", "Wie in der Aufgabe: Compiler-Optionen", |c| {
            List(c.build.plain_cflags.clone())
        }));
        v.push(s("Bauen", "build", "upload_tools", "Makefile: Programme, die nur hochladen", |c| {
            List(c.build.upload_tools.clone())
        }));
        v.push(s("Bauen", "build", "plain_optimization", "Wie in der Aufgabe: -O… des Projekts", |c| {
            Bool(c.build.plain_optimization)
        }));
    }
    if built(Feature::Run) && cfg!(feature = "lang-sql") {
        v.push(s("SQL", "sql", "engine", "Datenbank (sqlite oder postgres)", |c| Text(c.sql.engine.clone())));
        v.push(s("SQL", "sql", "database", "Datenbank-Datei / -Name", |c| Text(c.sql.database.clone())));
        v.push(s("SQL", "sql", "postgres_words", "sqlite3-Fehler: Wörter für den psql-Hinweis", |c| {
            List(c.sql.postgres_words.clone())
        }));
    }
    if built(Feature::Format) {
        v.push(s("Formatieren", "format", "command", "Befehl (clang-format)", |c| List(c.format.command.clone())));
        v.push(s("Formatieren", "format", "style", "Stil", |c| Text(c.format.style.clone())));
    }
    if built(Feature::Terminal) {
        v.push(s("Terminal", "terminal", "shell", "Shell (leer: $SHELL)", |c| List(c.terminal.shell.clone())));
    }
    if built(Feature::Lsp) {
        let mut lsp = s("Sprachserver", "lsp", "command", "Befehl für C/C++", |c| List(c.lsp.command.clone()));
        lsp.restart = true;
        v.push(lsp);
    }
    v.push(s("Local History", "history", "max_versions", "Versionen je Datei", |c| Int(c.history.max_versions as u64)));
    v.push(s("Local History", "history", "max_mb", "Größe insgesamt (MB)", |c| Int(c.history.max_mb)));
    if built(Feature::Notes) {
        v.push(s("Notizen", "notes", "pdf_text", "PDF als Text", |c| List(c.notes.pdf_text.clone())));
        v.push(s("Notizen", "notes", "viewer", "Betrachter", |c| List(c.notes.viewer.clone())));
    }
    for &f in Feature::ALL.iter().filter(|f| f.built()) {
        let mut x = s("Funktionen", "features", &f.name().replace('-', "_"), f.name(), move |c| Bool(f.enabled_in(c)));
        x.restart = true;
        v.push(x);
    }
    v
}

const EDIT_FILE: &str = "config.toml direkt bearbeiten";

pub struct SettingsState {
    pub filter: TextField,
    pub selected: usize,
    /// The setting being typed and its input.
    pub editing: Option<(usize, TextField)>,
}

impl SettingsState {
    /// Number of rows the filter leaves.
    pub(crate) fn rows(&self) -> usize {
        visible(&all(), &self.filter.text).len()
    }
}

/// A row of the dialog: a setting (index in `all()`) or the file itself.
#[derive(Clone, Copy, PartialEq)]
enum Row {
    Setting(usize),
    File,
}

fn visible(list: &[Setting], filter: &str) -> Vec<Row> {
    let f = filter.trim().to_lowercase();
    let hit = |t: &str| t.to_lowercase().contains(&f);
    let mut rows: Vec<Row> =
        list.iter().enumerate().filter(|(_, s)| hit(&s.title()) || hit(&s.key)).map(|(i, _)| Row::Setting(i)).collect();
    if hit(EDIT_FILE) {
        rows.push(Row::File);
    }
    rows
}

impl App {
    /// `ShowSettings` (Ctrl+Alt+S).
    pub fn open_settings(&mut self) {
        self.overlay =
            Overlay::Settings(Box::new(SettingsState { filter: TextField::new(""), selected: 0, editing: None }));
    }

    /// Rows for drawing: marker, `Gruppe › Name`, value.
    pub(crate) fn settings_rows(&self, st: &SettingsState) -> Vec<(char, String, String)> {
        let list = all();
        visible(&list, &st.filter.text)
            .into_iter()
            .map(|r| match r {
                Row::Setting(i) => {
                    let s = &list[i];
                    // In front: a long value is cut at the right.
                    let note = if s.restart { "nach Neustart · " } else { "" };
                    (' ', s.title(), format!("{note}{}", s.value(&self.saved_config).show()))
                }
                Row::File => (' ', EDIT_FILE.to_string(), String::new()),
            })
            .collect()
    }

    /// The input field over the list, with its title.
    pub(crate) fn settings_editing<'a>(&self, st: &'a SettingsState) -> Option<(String, &'a TextField)> {
        let (i, f) = st.editing.as_ref()?;
        Some((all().get(*i)?.title(), f))
    }

    pub(crate) fn settings_key(&mut self, k: &KeyEvent) -> bool {
        let Overlay::Settings(st) = &mut self.overlay else { return false };
        let list = all();
        if let Some((i, field)) = &mut st.editing {
            match k.code {
                KeyCode::Esc => st.editing = None,
                KeyCode::Enter => {
                    let (i, input) = (*i, field.text.clone());
                    let val = list[i].value(&self.saved_config).parse(&input, list[i].range);
                    let problem = match &val {
                        Ok(Val::Text(t)) => crate::config::text_problem(&list[i].key, t),
                        _ => None,
                    };
                    match problem.map_or(val, Err) {
                        Ok(v) => {
                            if self.write_setting(&list[i], Some(v)) {
                                if let Overlay::Settings(st) = &mut self.overlay {
                                    st.editing = None;
                                }
                            }
                        }
                        Err(e) => self.set_status(e),
                    }
                }
                _ => {
                    if let Some(fk) = input::field_key(k) {
                        field.apply(fk);
                    }
                }
            }
            return true;
        }
        let rows = visible(&list, &st.filter.text);
        let last = rows.len().saturating_sub(1);
        match k.code {
            KeyCode::Esc => self.overlay = Overlay::None,
            KeyCode::Up => st.selected = st.selected.checked_sub(1).unwrap_or(last),
            KeyCode::Down => st.selected = if st.selected >= last { 0 } else { st.selected + 1 },
            KeyCode::PageUp => st.selected = st.selected.saturating_sub(10),
            KeyCode::PageDown => st.selected = (st.selected + 10).min(last),
            KeyCode::Delete if k.modifiers.contains(KeyModifiers::ALT) => {
                if let Some(Row::Setting(i)) = rows.get(st.selected) {
                    self.write_setting(&list[*i], None);
                }
            }
            KeyCode::Enter => match rows.get(st.selected) {
                Some(Row::File) => {
                    self.overlay = Overlay::None;
                    self.open_config_file();
                }
                Some(Row::Setting(i)) => match list[*i].value(&self.saved_config) {
                    Val::Bool(b) => {
                        self.write_setting(&list[*i], Some(Val::Bool(!b)));
                    }
                    v => st.editing = Some((*i, TextField::selected(&v.edit_text()))),
                },
                None => {}
            },
            _ => {
                if let Some(fk) = input::field_key(k) {
                    if st.filter.apply(fk) {
                        st.selected = 0;
                    }
                }
            }
        }
        true
    }

    fn config_file(&self) -> std::path::PathBuf {
        self.config_dir.join("config.toml")
    }

    /// Opens `config.toml` in a tab (created from nothing if missing).
    fn open_config_file(&mut self) {
        let path = self.config_file();
        if !path.exists() {
            let made = std::fs::create_dir_all(&self.config_dir).and_then(|()| std::fs::write(&path, ""));
            if let Err(e) = made {
                return self.set_error(format!("config.toml: {e}"));
            }
        }
        self.open(&path);
    }

    /// Writes `val` (`None`: the default) into config.toml and applies it; `false` on refusal.
    fn write_setting(&mut self, s: &Setting, val: Option<Val>) -> bool {
        let path = self.config_file();
        let text = match myde_core::fileio::read_text(&path, myde_core::fileio::MAX_EDITABLE) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => {
                self.set_error(format!("config.toml: {e}"));
                return false;
            }
        };
        if toml::from_str::<Config>(&text).is_err() {
            self.set_error("config.toml ist fehlerhaft – erst reparieren („config.toml direkt bearbeiten“)");
            return false;
        }
        let default = s.value(&Config::default());
        let changed = match &val {
            Some(v) => set_line(&text, s.table, &s.key, &v.toml()),
            None => reset_line(&text, s.table, &s.key, &default.toml()),
        };
        let new_text = match changed {
            Ok(t) => t,
            Err(e) => {
                self.set_error(e);
                return false;
            }
        };
        let want = val.unwrap_or(default);
        // Nothing but this key may change (a look-alike line inside a multi-line string would).
        let without = |text: &str| {
            let mut t: toml::Table = toml::from_str(text).ok()?;
            if let Some(toml::Value::Table(tab)) = t.get_mut(s.table) {
                tab.retain(|k, _| !same_key(s.table, k, &s.key));
                if tab.is_empty() {
                    t.remove(s.table);
                }
            }
            Some(t)
        };
        let others_same = without(&text).is_some() && without(&text) == without(&new_text);
        let cfg = match toml::from_str::<Config>(&new_text) {
            Ok(c) if s.value(&c) == want && others_same => c,
            _ => {
                self.set_error(format!("{} steht in config.toml in einer anderen Form – bitte direkt ändern", s.key));
                return false;
            }
        };
        let saved = std::fs::create_dir_all(&self.config_dir)
            .and_then(|()| myde_core::fileio::save_atomic(&path, new_text.as_bytes()).map(|_| ()));
        if let Err(e) = saved {
            self.set_error(format!("config.toml: {e}"));
            return false;
        }
        self.apply_config(cfg);
        let note = if s.restart { " – gilt nach Neustart" } else { "" };
        self.set_status(format!("{}: {}{note}", s.label, want.show()));
        true
    }

    /// `path` (just saved) is the `config.toml` myDE reads, also through a link or another
    /// spelling of the folder.
    pub(crate) fn is_config_file(&self, path: &std::path::Path) -> bool {
        self.is_in_config_dir(path, "config.toml")
    }

    /// `path` is the file `name` of the settings folder.
    fn is_in_config_dir(&self, path: &std::path::Path, name: &str) -> bool {
        use std::os::unix::fs::MetadataExt;
        let config = self.config_dir.join(name);
        match (std::fs::metadata(path), std::fs::metadata(&config)) {
            (Ok(a), Ok(b)) => a.dev() == b.dev() && a.ino() == b.ino(),
            _ => myde_core::paths::clean(path) == myde_core::paths::clean(&config),
        }
    }

    /// `config.toml` was saved in the editor: its settings apply (a broken or unreadable file
    /// changes nothing).
    pub(crate) fn reload_config(&mut self) {
        let keep = "die bisherigen Einstellungen bleiben";
        let text = match myde_core::fileio::read_text(&self.config_file(), myde_core::fileio::MAX_EDITABLE) {
            Ok(t) => t,
            Err(e) => return self.set_error(format!("config.toml: {e} – {keep}")),
        };
        match Config::parse(&text) {
            Ok(c) => {
                // What apply_config keeps as started must not look applied.
                let mut later = Vec::new();
                if c.features != self.config.features {
                    later.push("[features]");
                }
                if c.lsp != self.config.lsp {
                    later.push("[lsp]");
                }
                // Read once at start: the language table of file names, myde-gui's font.
                if c.files != self.config.files {
                    later.push("[files]");
                }
                if c.gui != self.config.gui {
                    later.push("[gui]");
                }
                self.apply_config(c);
                let later = if later.is_empty() {
                    String::new()
                } else {
                    format!(" – {} gilt nach Neustart", later.join(" und "))
                };
                match crate::config::problems(&text) {
                    Some(m) => self.set_error(format!("{m}{later}")),
                    None => self.set_status(format!("Einstellungen übernommen{later}")),
                }
            }
            Err(e) => self.set_error(format!("{e} – {keep}")),
        }
    }

    /// `path` (just saved) is another file of the settings folder: live templates apply now,
    /// keymap.xml is checked (its keys apply after a restart, like JetBrains' import), the
    /// glossary is read on each Shift+F1 anyway.
    pub(crate) fn reload_other_settings(&mut self, path: &std::path::Path) {
        if self.is_in_config_dir(path, "keymap.xml") {
            let (_, err) = myde_keymap::Keymap::load_file(path);
            match err {
                Some(e) => self.set_error(e),
                None => self.set_status("keymap.xml in Ordnung – gilt nach Neustart"),
            }
        } else if self.is_in_config_dir(path, "templates.toml") {
            if !crate::features::on(Feature::Templates, &self.config) {
                return;
            }
            let (t, err) = crate::templates::Templates::load(&self.config_dir);
            self.templates = t;
            match err {
                Some(e) => self.set_error(e),
                None => self.set_status("Live Templates übernommen"),
            }
        } else if self.is_in_config_dir(path, "glossary.toml") {
            if let (_, Some(e)) = crate::glossary::load(&self.config_dir) {
                self.set_error(e);
            }
        }
    }

    /// Takes `cfg` as the configuration; what can change while running changes now.
    fn apply_config(&mut self, mut cfg: Config) {
        self.saved_config = cfg.clone();
        // Functions and the language server stay as started (Spec 14.2: after a restart).
        cfg.features = self.config.features.clone();
        cfg.lsp = self.config.lsp.clone();
        // The language of every path, open tabs and the server's files included, stays as started.
        cfg.files = self.config.files.clone();
        self.clipboard.set_commands(&cfg.clipboard);
        let old = std::mem::replace(&mut self.config, cfg);
        if old.robust.isolate && !self.config.robust.isolate {
            self.isolation_ended();
        }
        self.settings = self.config.settings();
        self.theme = myde_tui::theme::Theme::darcula().with_overrides(&self.config.theme.colors).0;
        let h = &self.config.history;
        self.history.set_limits(h.max_versions, h.max_mb.saturating_mul(1024 * 1024));
        // Own tools: new commands apply at once anyway, their keys change here.
        self.bind_tools();
        // Like the action: an insert session ends, Normal mode starts clean.
        #[cfg(feature = "vim")]
        if old.editor.vim != self.config.editor.vim
            && self.vim.on != (self.config.editor.vim && crate::features::on(Feature::Vim, &self.config))
        {
            self.vim_toggle();
        }
        #[cfg(feature = "lsp")]
        if old.editor.inlay_hints != self.config.editor.inlay_hints
            && self.inlay_hints != self.config.editor.inlay_hints
        {
            self.toggle_inlays();
        }
        // Another `[lint.<id>]`: checked again, findings of a checker switched off go.
        #[cfg(feature = "lsp")]
        if old.lint != self.config.lint {
            for dv in self.docs.iter_mut().filter(|dv| self.lsp.lacks_server(&dv.doc.path)) {
                dv.syntax_version = None;
                dv.diags.clear();
            }
        }
        let _ = old;
    }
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
        // A comment at the end of the line stays.
        let t = set_line(text, "build", "cc", "\"tcc\"").unwrap();
        assert_eq!(t, "[build]\n# cc = \"gcc\"\ncc = \"tcc\"   # mein Compiler\n\n[editor]\ntab_width = 2\n");
        let t = set_line("[x]\ns = \"a # b\" # c\n", "x", "s", "\"d\"").unwrap();
        assert_eq!(t, "[x]\ns = \"d\" # c\n");
        let t = reset_line("[editor]\ntab_width = 2 # mine\n", "editor", "tab_width", "4").unwrap();
        assert_eq!(t, "[editor]\n# tab_width = 4 # mine\n");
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
    fn a_byte_order_mark_and_the_cargo_spelling_of_a_feature_are_found() {
        let t = set_line("\u{feff}[editor]\ntab_width = 2\n", "editor", "tab_width", "8").unwrap();
        assert_eq!(t, "\u{feff}[editor]\ntab_width = 8\n");
        let t = set_line("[features]\nfind-in-path = false # aus\n", "features", "find_in_path", "true").unwrap();
        assert_eq!(t, "[features]\nfind_in_path = true # aus\n");
        let t = reset_line("[features]\nfind-in-path = false\n", "features", "find_in_path", "true").unwrap();
        assert_eq!(t, "[features]\n# find_in_path = true\n");
        // Elsewhere a dash is another (unknown) key.
        let t = set_line("[editor]\ntab-width = 2\n", "editor", "tab_width", "8").unwrap();
        assert_eq!(t, "[editor]\ntab_width = 8\ntab-width = 2\n");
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

#[cfg(test)]
mod qa7_tests {
    use super::*;

    #[test]
    fn the_last_line_of_a_table_before_the_next_one_is_replaced_in_place() {
        let text = "[a]\ny = 1\n[editor]\nz = 1\ntab_width = 8\n[b]\nw = 2\n";
        let want = "[a]\ny = 1\n[editor]\nz = 1\ntab_width = 2\n[b]\nw = 2\n";
        assert_eq!(set_line(text, "editor", "tab_width", "2").unwrap(), want);
        // A key of the same name in the next table is not this one.
        let text = "[editor]\nz = 1\n[b]\ntab_width = 9\n";
        let want = "[editor]\ntab_width = 2\nz = 1\n[b]\ntab_width = 9\n";
        assert_eq!(set_line(text, "editor", "tab_width", "2").unwrap(), want);
    }

    #[test]
    fn only_the_example_of_this_key_is_replaced_and_prose_never() {
        let text = "[editor]\n# use_tabs = false\n# tab_width = 4\n";
        assert_eq!(
            set_line(text, "editor", "tab_width", "2").unwrap(),
            "[editor]\n# use_tabs = false\ntab_width = 2\n"
        );
        // Without an example of its own the key gets a new line.
        assert_eq!(
            set_line("[editor]\n# use_tabs = false\n", "editor", "tab_width", "2").unwrap(),
            "[editor]\ntab_width = 2\n# use_tabs = false\n"
        );
        // Of two examples the first one.
        let text = "[editor]\n# tab_width = 4\n# tab_width = 8\n";
        assert_eq!(set_line(text, "editor", "tab_width", "2").unwrap(), "[editor]\ntab_width = 2\n# tab_width = 8\n");
        let text = "[editor]\n## tab_width = 8 heißt acht Spalten\n";
        let want = "[editor]\ntab_width = 2\n## tab_width = 8 heißt acht Spalten\n";
        assert_eq!(set_line(text, "editor", "tab_width", "2").unwrap(), want);
    }

    #[test]
    fn values_show_as_the_dialog_lists_them() {
        assert_eq!(Val::Bool(true).show(), "ja");
        assert_eq!(Val::Bool(false).show(), "nein");
        assert_eq!(Val::Int(2000).show(), "2000");
        assert_eq!(Val::Text(String::new()).show(), "(leer)");
        assert_eq!(Val::Text("gdb".into()).show(), "gdb");
        assert_eq!(Val::List(vec![]).show(), "(leer)");
        assert_eq!(Val::List(vec!["a b".into(), "c".into()]).show(), "'a b' c");
        assert_eq!(Val::Int(7).edit_text(), "7");
    }

    #[test]
    fn resetting_a_key_that_is_only_an_example_changes_nothing() {
        let text = "[editor]\n# tab_width = 8\n";
        assert_eq!(reset_line(text, "editor", "tab_width", "4").unwrap(), text);
        assert_eq!(
            reset_line("[editor]\ntab_width = 8\n", "editor", "tab_width", "4").unwrap(),
            "[editor]\n# tab_width = 4\n"
        );
    }

    fn app_with(config: &str) -> (std::path::PathBuf, App) {
        app_on(config, "main.c")
    }

    fn app_on(config: &str, file: &str) -> (std::path::PathBuf, App) {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let d = std::env::temp_dir().join(format!("myde-qa7-reload-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(d.join("config")).unwrap();
        std::fs::write(d.join("config/config.toml"), config).unwrap();
        std::fs::write(d.join(file), "int x;\n").unwrap();
        let a = App::new(crate::app::Options {
            files: vec![d.join(file)],
            state_dir: d.join("state"),
            config_dir: d.join("config"),
            system_clipboard: false,
        });
        (d, a)
    }

    #[test]
    fn a_reload_sets_the_history_size_in_mebibytes() {
        let (d, mut a) = app_with("[history]\nmax_mb = 1\n");
        a.reload_config();
        let file = d.join("main.c");
        // Hardly compressible text: 3000 bytes stay about 3000 bytes on disk.
        let noise = |seed: u64| {
            let mut x = seed;
            (0..3000)
                .map(|_| {
                    x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                    char::from(b'!' + (x >> 58) as u8)
                })
                .collect::<String>()
        };
        a.history.snapshot(&file, &noise(1), 1_000).unwrap();
        a.history.snapshot(&file, &noise(2), 2_000).unwrap();
        assert_eq!(a.history.list(&file).unwrap().len(), 2, "6 KB fit into 1 MiB");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[cfg(feature = "vim")]
    #[test]
    fn a_reload_without_a_vim_change_keeps_vim_as_toggled() {
        let (d, mut a) = app_with("[editor]\nvim = false\n");
        a.vim_toggle();
        assert!(a.vim.on);
        a.reload_config();
        assert!(a.vim.on, "the setting did not change: the toggled mode stays");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[cfg(feature = "lsp")]
    #[test]
    fn a_reload_keeps_toggled_inlay_hints_and_applies_a_changed_setting() {
        let (d, mut a) = app_with("[editor]\ninlay_hints = true\n");
        a.toggle_inlays();
        assert!(!a.inlay_hints);
        a.reload_config();
        assert!(!a.inlay_hints, "unchanged setting: the toggled state stays");
        a.toggle_inlays();
        std::fs::write(d.join("config/config.toml"), "[editor]\ninlay_hints = false\n").unwrap();
        a.reload_config();
        assert!(!a.inlay_hints, "a changed setting applies");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[cfg(feature = "lsp")]
    #[test]
    fn findings_stay_when_the_lint_tables_did_not_change() {
        // A file no language server serves: its findings come from [lint] alone.
        let (d, mut a) = app_on("[editor]\ntab_width = 4\n", "notes.txt");
        let diag = || crate::docview::Diag {
            from: 0,
            to: 1,
            severity: 1,
            message: "x".into(),
            lsp: myde_lsp::serde_json::Value::Null,
        };
        a.docs[0].diags.push(diag());
        a.reload_config();
        assert_eq!(a.docs[0].diags.len(), 1, "same [lint]: nothing to check again");
        std::fs::write(d.join("config/config.toml"), "[lint.plaintext]\ncommand = [\"true\"]\n").unwrap();
        a.reload_config();
        assert!(a.docs[0].diags.is_empty(), "another [lint]: findings go");
        let _ = std::fs::remove_dir_all(&d);
    }
}
