//! Run configurations (Spec 14.1): arguments, standard input, environment and working folder
//! per main file, kept in `.myde/run.toml` of the project.

use serde::Deserialize;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct RunConfig {
    pub name: String,
    /// Main file, relative to the project root.
    pub file: String,
    pub args: Vec<String>,
    /// Standard input from this file (relative to the working folder); empty: the keyboard.
    pub input: String,
    /// `NAME=value`.
    pub env: Vec<String>,
    /// Working folder relative to the project root; empty: as without a configuration.
    pub cwd: String,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct RunFile {
    config: Vec<RunConfig>,
}

pub fn path(root: &Path) -> PathBuf {
    root.join(".myde/run.toml")
}

/// Configurations of the project; a broken file gives none and a message, two with one name
/// a message too (the list stays usable for starting, never for writing).
pub fn load(root: &Path) -> (Vec<RunConfig>, Option<String>) {
    match myde_core::fileio::read_text(&path(root), 1 << 20) {
        Ok(s) => match toml::from_str::<RunFile>(&s) {
            Ok(mut f) => {
                for c in &mut f.config {
                    if let Ok(file) = normalize(root, &c.file) {
                        c.file = file;
                    }
                }
                let twice = f.config.iter().enumerate().find(|(i, c)| f.config[..*i].iter().any(|o| o.name == c.name));
                let err = twice.map(|(_, c)| format!(".myde/run.toml: Name „{}“ doppelt", c.name));
                (f.config, err)
            }
            Err(e) => (Vec::new(), Some(format!(".myde/run.toml: {}", crate::config::toml_error(&s, &e)))),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (Vec::new(), None),
        Err(e) => (Vec::new(), Some(format!(".myde/run.toml: {e}"))),
    }
}

/// `file` relative to the project without `./`; absolute paths inside the project are shortened.
pub fn normalize(root: &Path, file: &str) -> Result<String, String> {
    use std::path::Component;
    let p = Path::new(file);
    let rel = if p.is_absolute() {
        p.strip_prefix(root).map_err(|_| format!("Datei {file} liegt nicht im Projekt"))?
    } else {
        p
    };
    let mut parts = Vec::new();
    for c in rel.components() {
        match c {
            Component::Normal(s) => parts.push(s.to_string_lossy().into_owned()),
            Component::CurDir => {}
            _ => return Err(format!("Datei {file} liegt nicht im Projekt")),
        }
    }
    Ok(parts.join("/"))
}

/// Writes all configurations (atomic; creates `.myde/`).
pub fn save(root: &Path, list: &[RunConfig]) -> std::io::Result<()> {
    use crate::config::{toml_string as s, toml_strings as l};
    let mut out = String::from("# Run-Konfigurationen von myDE (Alt+Shift+F10).\n");
    for c in list {
        out.push_str(&format!(
            "\n[[config]]\nname = {}\nfile = {}\nargs = {}\ninput = {}\nenv = {}\ncwd = {}\n",
            s(&c.name),
            s(&c.file),
            l(&c.args),
            s(&c.input),
            l(&c.env),
            s(&c.cwd)
        ));
    }
    let p = path(root);
    // The file comes with the project: a link there (`.myde` or `run.toml`) could point at any
    // file of the user, which saving would overwrite.
    for q in [root.join(".myde"), p.clone()] {
        if std::fs::symlink_metadata(&q).is_ok_and(|m| m.file_type().is_symlink()) {
            let msg = format!("{} ist ein symbolischer Link – nicht geschrieben", q.display());
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, msg));
        }
    }
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir)?;
    }
    myde_core::fileio::save_atomic(&p, out.as_bytes()).map(|_| ())
}

/// Checks a configuration before saving; `others` are the remaining ones of the project.
pub fn check(c: &RunConfig, root: &Path, others: &[RunConfig]) -> Result<(), String> {
    let name = c.name.trim();
    if name.is_empty() {
        return Err("Name fehlt".into());
    }
    if others.iter().any(|o| o.name.trim() == name) {
        return Err(format!("Name „{name}“ gibt es schon"));
    }
    if c.file.is_empty() || !root.join(&c.file).is_file() {
        return Err(format!("Datei {} gibt es nicht", c.file));
    }
    let var = |k: &str| {
        k.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    };
    if let Some(e) = c.env.iter().find(|e| !e.split_once('=').is_some_and(|(k, _)| var(k))) {
        return Err(format!("Umgebung: „{e}“ ist nicht NAME=wert"));
    }
    if !c.cwd.is_empty() && !root.join(&c.cwd).is_dir() {
        return Err(format!("Ordner {} gibt es nicht", c.cwd));
    }
    Ok(())
}

impl RunConfig {
    /// Working folder: the configured one, else `default`.
    pub fn cwd_in(&self, root: &Path, default: &Path) -> PathBuf {
        if self.cwd.is_empty() { default.to_path_buf() } else { root.join(&self.cwd) }
    }

    /// `NAME=value` split at the first `=`.
    pub fn env_pairs(&self) -> Vec<(String, String)> {
        self.env.iter().filter_map(|e| e.split_once('=')).map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("myde-runcfg-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn sample() -> RunConfig {
        RunConfig {
            name: "mit \"Daten\"".into(),
            file: "aufgabe1.c".into(),
            args: vec!["10".into(), "zwei Wörter".into(), "back\\slash".into(), "".into()],
            input: "eingabe.txt".into(),
            env: vec!["LANG=C".into(), "X=a=b".into()],
            cwd: "".into(),
        }
    }

    #[test]
    fn save_and_load_round_trip() {
        let d = tmp("round");
        assert_eq!(load(&d), (Vec::new(), None), "no file: nothing");
        let list = vec![sample(), RunConfig { name: "b\n\t".into(), file: "b.c".into(), ..Default::default() }];
        save(&d, &list).unwrap();
        assert_eq!(load(&d), (list, None));
        save(&d, &[]).unwrap();
        assert_eq!(load(&d), (Vec::new(), None));
    }

    #[test]
    fn never_writes_through_a_link() {
        // A project can bring `.myde/run.toml` (or `.myde`) as a link to any TOML file.
        let d = tmp("link");
        let other = d.join("other.toml");
        std::fs::write(&other, "x = 1\n").unwrap();
        std::fs::create_dir_all(d.join("p/.myde")).unwrap();
        std::os::unix::fs::symlink(&other, path(&d.join("p"))).unwrap();
        assert!(save(&d.join("p"), &[sample()]).is_err());
        assert_eq!(std::fs::read_to_string(&other).unwrap(), "x = 1\n");
        std::fs::create_dir_all(d.join("dir")).unwrap();
        std::fs::create_dir_all(d.join("q")).unwrap();
        std::os::unix::fs::symlink(d.join("dir"), d.join("q/.myde")).unwrap();
        assert!(save(&d.join("q"), &[sample()]).is_err());
        assert!(!d.join("dir/run.toml").exists());
    }

    #[test]
    fn broken_file_gives_a_message() {
        let d = tmp("broken");
        std::fs::create_dir_all(d.join(".myde")).unwrap();
        std::fs::write(path(&d), "[[config]\n").unwrap();
        let (list, err) = load(&d);
        assert!(list.is_empty());
        assert!(err.unwrap().starts_with(".myde/run.toml"));
    }

    #[test]
    fn check_names_files_env_and_folder() {
        let d = tmp("check");
        std::fs::write(d.join("aufgabe1.c"), "int main(void) { return 0; }\n").unwrap();
        let others = vec![RunConfig { name: "andere".into(), ..Default::default() }];
        let ok = RunConfig { name: "a".into(), file: "aufgabe1.c".into(), ..Default::default() };
        assert_eq!(check(&ok, &d, &others), Ok(()));
        let bad = |c: RunConfig| check(&c, &d, &others).unwrap_err();
        assert_eq!(bad(RunConfig { name: " ".into(), ..ok.clone() }), "Name fehlt");
        assert_eq!(bad(RunConfig { name: "andere".into(), ..ok.clone() }), "Name „andere“ gibt es schon");
        assert_eq!(bad(RunConfig { file: "fehlt.c".into(), ..ok.clone() }), "Datei fehlt.c gibt es nicht");
        assert_eq!(bad(RunConfig { env: vec!["1X=2".into()], ..ok.clone() }), "Umgebung: „1X=2“ ist nicht NAME=wert");
        assert_eq!(bad(RunConfig { env: vec!["X".into()], ..ok.clone() }), "Umgebung: „X“ ist nicht NAME=wert");
        assert_eq!(bad(RunConfig { cwd: "nein".into(), ..ok.clone() }), "Ordner nein gibt es nicht");
        std::fs::create_dir_all(d.join("daten")).unwrap();
        assert_eq!(check(&RunConfig { cwd: "daten".into(), ..ok }, &d, &others), Ok(()));
    }

    #[test]
    fn folder_and_environment() {
        let root = Path::new("/p");
        let c = sample();
        assert_eq!(c.cwd_in(root, Path::new("/p/sub")), PathBuf::from("/p/sub"));
        let c = RunConfig { cwd: "daten".into(), ..c };
        assert_eq!(c.cwd_in(root, Path::new("/p/sub")), PathBuf::from("/p/daten"));
        assert_eq!(c.env_pairs(), [("LANG".into(), "C".into()), ("X".into(), "a=b".into())]);
    }
}

// ---- Alt+Shift+F10: list and form ----

use crate::app::App;
use crate::overlay::{ConfirmKind, ConfirmState, Overlay, PickKind, PickState};
use crate::run::choice_key;
use myde_core::shellwords;
use myde_tui::field::TextField;
use myde_tui::input;
use ratatui::crossterm::event::{KeyCode, KeyEvent};

/// A row of the Alt+Shift+F10 list.
#[derive(Clone, Debug)]
pub enum Entry {
    Config(RunConfig),
    /// The active file without a configuration.
    Plain,
    /// New configuration for this file (relative; empty: none open).
    New(String),
    /// Compiler options of the subproject (`.myde/build.toml`).
    BuildOptions,
}

pub const LABELS: [&str; 6] = ["Name", "Datei", "Argumente", "Eingabedatei", "Umgebung", "Arbeitsordner"];

/// Fields of the compiler-options form.
pub const BUILD_LABELS: [&str; 3] = ["Zusätzlich", "Weglassen", "Linker dazu"];

/// The form of one configuration, or of the compiler options (`build`).
pub struct Form {
    pub fields: Vec<TextField>,
    pub selected: usize,
    /// Name of the configuration being edited; `None`: a new one.
    pub editing: Option<String>,
    /// The compiler options of the subproject instead of a run configuration.
    pub build: bool,
    /// make/CMake builds the active file (decided once on opening, not per frame).
    pub make: bool,
}

impl Form {
    fn new(c: &RunConfig, editing: Option<String>) -> Form {
        let fields = vec![
            TextField::selected(&c.name),
            TextField::new(&c.file),
            TextField::new(&shellwords::join(&c.args)),
            TextField::new(&c.input),
            TextField::new(&shellwords::join(&c.env)),
            TextField::new(&c.cwd),
        ];
        Form { fields, selected: 0, editing, build: false, make: false }
    }

    fn build(o: &crate::buildopts::BuildOptions, make: bool) -> Form {
        let fields = [&o.add, &o.remove, &o.ldadd].map(|l| TextField::new(&shellwords::join(l))).to_vec();
        Form { fields, selected: 0, editing: None, build: true, make }
    }

    /// The compiler options the fields describe.
    pub fn build_options(&self) -> Result<crate::buildopts::BuildOptions, String> {
        let f = |i: usize| shellwords::split(&self.fields[i].text).map_err(|e| format!("{}: {e}", BUILD_LABELS[i]));
        Ok(crate::buildopts::BuildOptions { add: f(0)?, remove: f(1)?, ldadd: f(2)? })
    }

    /// The configuration the fields describe.
    fn config(&self) -> Result<RunConfig, String> {
        let f = |i: usize| self.fields[i].text.trim().to_string();
        let args = shellwords::split(&self.fields[2].text).map_err(|e| format!("Argumente: {e}"))?;
        let env = shellwords::split(&self.fields[4].text).map_err(|e| format!("Umgebung: {e}"))?;
        Ok(RunConfig { name: f(0), file: f(1), args, input: f(3), env, cwd: f(5) })
    }
}

impl App {
    /// The active file, if any.
    fn active_path(&self) -> Option<PathBuf> {
        self.active_doc().map(|d| d.doc.path.clone())
    }

    /// The folder Alt+Shift+F10 works in: the subproject of the active file, else the project.
    fn configs_root(&self) -> PathBuf {
        self.active_path().map_or_else(|| self.root.clone(), |p| self.config_root(&p))
    }

    /// The active file relative to its subproject.
    fn active_rel(&self) -> Option<String> {
        let p = self.active_path()?;
        p.strip_prefix(self.configs_root()).ok().map(|r| r.display().to_string())
    }

    /// `ChooseRunConfiguration` (Alt+Shift+F10).
    pub fn choose_run_configuration(&mut self) {
        let root = self.configs_root();
        let list = self.run_configs_in(&root);
        let rel = self.active_rel();
        let chosen = self.active_path().and_then(|p| self.run.config_choice.get(&choice_key(&p)).cloned());
        let mut entries = Vec::new();
        let mut rows = Vec::new();
        for c in list {
            let mut row = format!("{} – {}", c.name, c.file);
            if !c.args.is_empty() {
                row = format!("{row} {}", shellwords::join(&c.args));
            }
            if !c.input.is_empty() {
                row = format!("{row} < {}", c.input);
            }
            rows.push(row);
            entries.push(Entry::Config(c));
        }
        // Starts on the configuration Shift+F10 would use.
        let mine = |c: &RunConfig, name: Option<&str>| {
            Some(c.file.as_str()) == rel.as_deref() && name.is_none_or(|n| n == c.name)
        };
        let find = |name: Option<&str>| entries.iter().position(|e| matches!(e, Entry::Config(c) if mine(c, name)));
        let selected = match chosen.as_deref() {
            Some("") => entries.len(),
            Some(n) => find(Some(n)).or_else(|| find(None)).unwrap_or(0),
            None => find(None).unwrap_or(0),
        };
        rows.push("Aktuelle Datei (ohne Konfiguration)".into());
        entries.push(Entry::Plain);
        let file = rel.unwrap_or_default();
        rows.push(if file.is_empty() {
            "Neue Konfiguration …".into()
        } else {
            format!("Neue Konfiguration für {file} …")
        });
        entries.push(Entry::New(file));
        // Last: the rows above keep their places.
        let (opts, _) = crate::buildopts::load(&root);
        let mut row = "Compiler-Optionen …".to_string();
        if !opts.add.is_empty() || !opts.ldadd.is_empty() {
            row = format!("{row} ({})", shellwords::join(&[opts.add.clone(), opts.ldadd.clone()].concat()));
        }
        if !opts.remove.is_empty() {
            row = format!("{row} (ohne {})", shellwords::join(&opts.remove));
        }
        rows.push(row);
        entries.push(Entry::BuildOptions);
        self.overlay = Overlay::Pick(PickState {
            title: "Run-Konfiguration".into(),
            rows,
            selected,
            kind: PickKind::RunConfig(entries),
        });
    }

    /// Enter in the list.
    pub(crate) fn run_entry_chosen(&mut self, e: Entry) {
        match e {
            Entry::Config(c) => {
                let path = self.configs_root().join(&c.file);
                self.run.config_choice.insert(choice_key(&path), c.name.clone());
                if !path.is_file() {
                    return self.set_error(format!("Datei {} gibt es nicht", c.file));
                }
                let missing = format!("Keine main()-Funktion in {}", c.file);
                self.run_planned(missing, |app| {
                    let t = app.plan_for(&path)?;
                    Some(app.with_config(t, Some(c)))
                });
            }
            Entry::Plain => {
                // Also from a helper file (the last program then runs): without configuration.
                self.run_planned("Keine main()-Funktion in dieser Datei".into(), |app| {
                    let path = app.active_doc()?.doc.path.clone();
                    let t = app.plan_for(&path).or_else(|| app.replan_last())?;
                    app.run.config_choice.insert(choice_key(&t.file), String::new());
                    Some(app.with_config(t, None))
                });
            }
            Entry::BuildOptions => self.open_build_options(),
            Entry::New(file) => {
                let name = std::path::Path::new(&file).file_stem().map(|s| s.to_string_lossy().into_owned());
                let c = RunConfig { name: name.unwrap_or_default(), file, ..Default::default() };
                self.overlay = Overlay::RunConfig(Box::new(Form::new(&c, None)));
            }
        }
    }

    /// F4 in the list.
    pub(crate) fn run_entry_edit(&mut self, e: &Entry) {
        if let Entry::Config(c) = e {
            self.overlay = Overlay::RunConfig(Box::new(Form::new(c, Some(c.name.clone()))));
        }
    }

    /// Delete in the list: asks first.
    pub(crate) fn run_entry_delete(&mut self, e: &Entry) {
        if let Entry::Config(c) = e {
            self.overlay = Overlay::Confirm(ConfirmState {
                text: format!("Run-Konfiguration „{}“ löschen?\n\nEnter: löschen · Esc: behalten", c.name),
                kind: ConfirmKind::DeleteRunConfig(c.name.clone()),
            });
        }
    }

    /// The configurations for changing them; `None` (with a message) while the file is broken.
    fn run_configs_for_write(&mut self) -> Option<Vec<RunConfig>> {
        let (list, err) = load(&self.configs_root());
        match err {
            Some(e) => {
                self.set_error(format!("{e} – erst reparieren"));
                None
            }
            None => Some(list),
        }
    }

    pub(crate) fn delete_run_config(&mut self, name: &str) {
        let Some(mut list) = self.run_configs_for_write() else { return };
        list.retain(|c| c.name != name);
        match save(&self.configs_root(), &list) {
            Ok(()) => self.set_status(format!("Run-Konfiguration „{name}“ gelöscht")),
            Err(e) => self.set_error(format!(".myde/run.toml: {e}")),
        }
    }

    pub(crate) fn run_config_key(&mut self, k: &KeyEvent) -> bool {
        let Overlay::RunConfig(f) = &mut self.overlay else { return false };
        let last = f.fields.len() - 1;
        match k.code {
            KeyCode::Esc => self.overlay = Overlay::None,
            KeyCode::Enter if f.build => self.save_build_options(),
            KeyCode::Enter => self.save_run_config(),
            KeyCode::Up | KeyCode::BackTab => f.selected = f.selected.checked_sub(1).unwrap_or(last),
            KeyCode::Down | KeyCode::Tab => f.selected = if f.selected >= last { 0 } else { f.selected + 1 },
            _ => {
                if let Some(fk) = input::field_key(k) {
                    f.fields[f.selected].apply(fk);
                }
            }
        }
        true
    }

    /// Compiler options of the active file's subproject (Alt+Shift+F10 → „Compiler-Optionen …“).
    pub fn open_build_options(&mut self) {
        let (o, err) = crate::buildopts::load(&self.configs_root());
        if let Some(e) = err {
            return self.set_error(format!("{e} – erst reparieren"));
        }
        let root = self.configs_root();
        let kind =
            self.active_path().map_or_else(|| myde_core::build::detect(&root), |p| self.project_kind(&p, &root).0);
        self.overlay = Overlay::RunConfig(Box::new(Form::build(&o, kind != myde_core::build::Kind::Auto)));
    }

    /// Grey lines below the compiler-options form: the resulting command, where it applies.
    pub(crate) fn build_options_info(&self, f: &Form) -> Vec<String> {
        let root = self.configs_root();
        let mut out = Vec::new();
        match f.build_options() {
            Ok(o) => {
                let b = o.apply(&self.config.build);
                let stem = self
                    .active_path()
                    .and_then(|p| p.file_stem().map(|s| s.to_string_lossy().into_owned()))
                    .unwrap_or_else(|| "main".into());
                out.push(format!(
                    "Ergebnis: {} {} {stem}.c … -o build/{stem} {}",
                    b.cc,
                    shellwords::join(&b.cflags),
                    shellwords::join(&b.ldflags)
                ));
            }
            Err(e) => out.push(e),
        }
        let at = root.strip_prefix(&self.root).ok().filter(|r| !r.as_os_str().is_empty());
        out.push(format!(
            "Gilt für {} (.myde/build.toml); global: Ctrl+Alt+S › Bauen",
            at.map_or_else(|| "das Projekt".to_string(), |r| format!("{}/", r.display()))
        ));
        if f.make {
            out.push("Achtung: hier baut make/CMake – Flags dort setzen (z. B. CFLAGS im Makefile)".into());
        }
        out.push("Beispiele: -m32 (braucht gcc-multilib) · -std=c99 · -O0 · Weglassen: -fsanitize -O3".into());
        out.push("Ohne Sanitizer wie in der Aufgabe: Ctrl+Shift+A „Ausführen wie in der Aufgabe“".into());
        out
    }

    fn save_build_options(&mut self) {
        let Overlay::RunConfig(f) = &self.overlay else { return };
        let o = match f.build_options() {
            Ok(o) => o,
            Err(e) => return self.set_status(e),
        };
        if let Err(e) = crate::buildopts::save(&self.configs_root(), &o) {
            return self.set_error(format!(".myde/build.toml: {e}"));
        }
        self.overlay = Overlay::None;
        let b = o.apply(&self.config.build);
        self.set_status(format!("Compiler-Optionen gespeichert: {}", shellwords::join(&b.cflags)));
    }

    /// Enter in the form: checks, then saves; the configuration becomes its file's choice.
    fn save_run_config(&mut self) {
        let Overlay::RunConfig(f) = &self.overlay else { return };
        let editing = f.editing.clone();
        let mut c = match f.config() {
            Ok(c) => c,
            Err(e) => return self.set_status(e),
        };
        let root = self.configs_root();
        match normalize(&root, &c.file) {
            Ok(file) => c.file = file,
            Err(e) => return self.set_status(e),
        }
        let Some(mut list) = self.run_configs_for_write() else { return };
        let at = editing.as_ref().and_then(|n| list.iter().position(|o| &o.name == n));
        let others: Vec<RunConfig> =
            list.iter().enumerate().filter(|(i, _)| Some(*i) != at).map(|(_, o)| o.clone()).collect();
        if let Err(e) = check(&c, &root, &others) {
            return self.set_status(e);
        }
        match at {
            Some(i) => list[i] = c.clone(),
            None => list.push(c.clone()),
        }
        if let Err(e) = save(&root, &list) {
            return self.set_error(format!(".myde/run.toml: {e}"));
        }
        self.run.config_choice.insert(choice_key(&root.join(&c.file)), c.name.clone());
        self.overlay = Overlay::None;
        self.set_status(format!("Run-Konfiguration „{}“ gespeichert", c.name));
    }
}
