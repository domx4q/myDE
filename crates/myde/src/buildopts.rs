//! Compiler options of a project (`.myde/build.toml`): flags added to and left out of the
//! automatic build's `[build] cflags`/`ldflags`, e.g. `-m32` for one exercise. Edited with
//! Alt+Shift+F10 → „Compiler-Optionen …“ or Ctrl+Shift+A „Compiler-Optionen“.

use crate::config::BuildConfig;
use serde::Deserialize;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct BuildOptions {
    /// Compiler flags after the global ones (`-m32`, `-std=c99`, `-O0`).
    pub add: Vec<String>,
    /// Global flags left out: `-O3` exactly, `-fsanitize` every `-fsanitize=…`.
    pub remove: Vec<String>,
    /// Linker flags after the global ones (`-lpthread`).
    pub ldadd: Vec<String>,
}

pub fn path(root: &Path) -> PathBuf {
    root.join(".myde/build.toml")
}

/// The options of the subproject `root`; none without a file, none and a message when broken.
pub fn load(root: &Path) -> (BuildOptions, Option<String>) {
    // At most 64 KB: a planted link to /dev/zero must not eat the memory.
    match myde_core::fileio::read_text(&path(root), 1 << 16) {
        Ok(text) => match toml::from_str::<BuildOptions>(&text) {
            Ok(o) => (o, None),
            Err(e) => {
                let e = crate::config::toml_error(&text, &e);
                (BuildOptions::default(), Some(format!(".myde/build.toml: {e}")))
            }
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (BuildOptions::default(), None),
        Err(e) => (BuildOptions::default(), Some(format!(".myde/build.toml: {e}"))),
    }
}

/// Writes the options (atomic; creates `.myde/`); empty options remove the file.
#[cfg(feature = "run")]
pub fn save(root: &Path, o: &BuildOptions) -> std::io::Result<()> {
    use crate::config::toml_strings as l;
    let p = path(root);
    // The file comes with the project: a link there could point at any file of the user.
    for q in [root.join(".myde"), p.clone()] {
        if std::fs::symlink_metadata(&q).is_ok_and(|m| m.file_type().is_symlink()) {
            let msg = format!("{} ist ein symbolischer Link – nicht geschrieben", q.display());
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, msg));
        }
    }
    if *o == BuildOptions::default() {
        return match std::fs::remove_file(&p) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    let out = format!(
        "# Compiler-Optionen dieses Projekts für den automatischen Bau (Alt+Shift+F10 → Compiler-Optionen).\n\
         # add: nach den globalen cflags · remove: weglassen (-fsanitize = jedes -fsanitize=…) · ldadd: Linker\n\
         add = {}\nremove = {}\nldadd = {}\n",
        l(&o.add),
        l(&o.remove),
        l(&o.ldadd)
    );
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir)?;
    }
    myde_core::fileio::save_atomic(&p, out.as_bytes()).map(|_| ())
}

/// `remove` entry `r` takes flag `f`: the same, or `r` without `=` names its option (`-fsanitize`
/// takes `-fsanitize=address,undefined`).
fn removes(r: &str, f: &str) -> bool {
    f == r || (!r.contains('=') && f.split_once('=').is_some_and(|(opt, _)| opt == r))
}

/// Optimisation flags `myDE.RunPlain` takes from `add` (a task may say e.g. `gcc -Wall -O2 -m32`).
pub const OPTIMISATION: [&str; 7] = ["-O", "-O0", "-O1", "-O2", "-O3", "-Os", "-Og"];

impl BuildOptions {
    /// The flags of `add` that are in `OPTIMISATION`, in their order (the last one counts).
    pub fn optimisation(&self) -> Vec<String> {
        self.add.iter().filter(|f| OPTIMISATION.contains(&f.as_str())).cloned().collect()
    }

    /// The global build settings with these options applied.
    pub fn apply(&self, b: &BuildConfig) -> BuildConfig {
        let keep = |list: &[String]| -> Vec<String> {
            list.iter().filter(|f| !self.remove.iter().any(|r| removes(r, f))).cloned().collect()
        };
        let mut out = b.clone();
        out.cflags = keep(&b.cflags);
        out.cflags.extend(self.add.iter().cloned());
        out.ldflags = keep(&b.ldflags);
        out.ldflags.extend(self.ldadd.iter().cloned());
        out
    }
}

#[cfg(any(feature = "run", feature = "debugger"))]
impl crate::app::App {
    /// `[build]` for `file`: the global settings with its subproject's `.myde/build.toml`; a
    /// broken file is reported and ignored.
    pub fn build_config_for(&mut self, file: &Path) -> BuildConfig {
        self.build_options_for(file).apply(&self.config.build)
    }

    /// `file`'s subproject's `.myde/build.toml`; a broken file is reported and ignored.
    pub fn build_options_for(&mut self, file: &Path) -> BuildOptions {
        let root = myde_core::build::subproject(file, &self.root);
        let (o, err) = load(&root);
        if let Some(e) = err {
            self.set_error(e);
        }
        o
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "run")]
    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("myde-buildopts-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn v(s: &[&str]) -> Vec<String> {
        s.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn add_remove_and_link() {
        let b = BuildConfig::default();
        let o = BuildOptions { add: v(&["-m32", "-O0"]), remove: v(&["-O3", "-fsanitize"]), ldadd: v(&["-lpthread"]) };
        let r = o.apply(&b);
        assert_eq!(r.cflags, v(&["-Wall", "-Wextra", "-g", "-m32", "-O0"]));
        assert_eq!(r.ldflags, v(&["-lm", "-lpthread"]));
        assert_eq!(r.cc, b.cc);
        assert_eq!(BuildOptions::default().apply(&b), b);
        assert!(!removes("-fsanitize=address", "-fsanitize=address,undefined"), "exact with =");
        assert!(removes("-fsanitize=address,undefined", "-fsanitize=address,undefined"));
    }

    #[test]
    fn optimisation_flags_of_add_in_their_order() {
        let add = v(&["-O2", "-O", "-Ofast", "-O4", "-Oz", "-O0", "-Os", "-Og", "-O1", "-O3", "-o", "-DO=1", "-Wall"]);
        let o = BuildOptions { add, remove: v(&["-O3"]), ldadd: v(&["-O1"]) };
        assert_eq!(o.optimisation(), v(&["-O2", "-O", "-O0", "-Os", "-Og", "-O1", "-O3"]));
        assert!(BuildOptions::default().optimisation().is_empty());
    }

    #[cfg(feature = "run")]
    #[test]
    fn save_load_and_remove() {
        let d = tmp("round");
        assert_eq!(load(&d), (BuildOptions::default(), None));
        let o = BuildOptions { add: v(&["-m32", "-DNAME=\"a b\""]), remove: v(&["-O3"]), ldadd: Vec::new() };
        save(&d, &o).unwrap();
        assert_eq!(load(&d), (o, None));
        save(&d, &BuildOptions::default()).unwrap();
        assert!(!path(&d).exists(), "empty options: no file");
        std::fs::create_dir_all(d.join(".myde")).unwrap();
        std::fs::write(path(&d), "add = [\n").unwrap();
        assert!(load(&d).1.unwrap().starts_with(".myde/build.toml"));
        // Never written through a link.
        let other = d.join("other.toml");
        std::fs::write(&other, "x = 1\n").unwrap();
        std::fs::remove_file(path(&d)).unwrap();
        std::os::unix::fs::symlink(&other, path(&d)).unwrap();
        assert!(save(&d, &BuildOptions { add: v(&["-m32"]), ..Default::default() }).is_err());
        assert_eq!(std::fs::read_to_string(&other).unwrap(), "x = 1\n");
    }
}
