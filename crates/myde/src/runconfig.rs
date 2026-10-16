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

/// Configurations of the project; a broken file gives none and a message.
pub fn load(root: &Path) -> (Vec<RunConfig>, Option<String>) {
    match std::fs::read_to_string(path(root)) {
        Ok(s) => match toml::from_str::<RunFile>(&s) {
            Ok(f) => (f.config, None),
            Err(e) => (Vec::new(), Some(format!(".myde/run.toml: {e}"))),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (Vec::new(), None),
        Err(e) => (Vec::new(), Some(format!(".myde/run.toml: {e}"))),
    }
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
