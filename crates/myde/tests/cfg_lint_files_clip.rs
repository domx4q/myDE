//! Late overrides in config.toml: `[lint.<id>] command`, `[files] associations`,
//! `[clipboard] copy/paste`.

use myde::app::{App, Options};
use myde::config::Config;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// `[files] associations` live in one table per process (set by `App::new`): the tests of this
/// file take turns.
static TURN: Mutex<()> = Mutex::new(());

fn turn() -> std::sync::MutexGuard<'static, ()> {
    TURN.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-cfg-lfc-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(d.join("config")).unwrap();
    d
}

/// An app on `files` (created with `text`) of folder `d` with `config` as config.toml.
fn app(d: &Path, config: &str, files: &[(&str, &str)], system_clipboard: bool) -> App {
    fs::write(d.join("config/config.toml"), config).unwrap();
    for (f, text) in files {
        fs::write(d.join(f), text).unwrap();
    }
    App::new(Options {
        files: files.iter().map(|(f, _)| d.join(f)).collect(),
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard,
    })
}

/// What config.toml in `d` has without effect.
fn problems(d: &Path, config: &str) -> String {
    fs::write(d.join("config/config.toml"), config).unwrap();
    Config::read(&d.join("config")).map(|(_, p)| p.unwrap_or_default()).unwrap_or_else(|e| e)
}

#[test]
fn associations_decide_the_language_of_a_file() {
    let _t = turn();
    let d = tmp("assoc");
    let config = "[lsp]\ncommand = []\n[files]\nassociations = { \"*.inc\" = \"c\", \"Jenkinsfile\" = \"shellscript\", \
                  \"*.txt\" = \"C\", \"sub/*.md\" = \"c\" }\n";
    let a = app(d.as_path(), config, &[("a.inc", "int x;\n"), ("Jenkinsfile", "echo hi\n"), ("b.txt", "x\n")], false);
    let lang = |i: usize| a.docs[i].doc.lang.id;
    assert_eq!(lang(0), "c");
    #[cfg(feature = "lang-shell")]
    assert_eq!(lang(1), "shellscript");
    // `C` is no exact id: reported, not applied; folders in a pattern never match.
    assert_eq!(lang(2), "plaintext");
    assert_eq!(myde_core::Lang::from_path(Path::new("x/y.inc")).id, "c");
    assert_eq!(myde_core::Lang::from_path(Path::new("y.md")), myde_core::Lang::from_path(Path::new("z.md")));
    assert_ne!(myde_core::Lang::from_path(Path::new("y.md")).id, "c");
    let p = problems(&d, config);
    assert!(p.contains("„*.txt“ = „C“ – gemeint ist „c“"), "{p}");
    assert!(p.contains("„sub/*.md“: nur Dateiname"), "{p}");
    // Without the section everything is as before.
    let a = app(d.as_path(), "[lsp]\ncommand = []\n", &[("a.inc", "int x;\n")], false);
    assert_eq!(a.docs[0].doc.lang.id, "plaintext");
    assert_eq!(myde_core::Lang::from_path(Path::new("a.c")).id, "c");
    let _ = fs::remove_dir_all(d);
}

#[test]
fn odd_associations_change_nothing_and_never_panic() {
    let _t = turn();
    let d = tmp("assoc-odd");
    let long = "*".repeat(3000) + "a";
    let config = format!(
        "[lsp]\ncommand = []\n[files]\nassociations = {{ \"\" = \"c\", \"{long}\" = \"c\", \"*.x\" = \"klingonisch\", \
         \"*.z\" = \"\" }}\n"
    );
    let a = app(d.as_path(), &config, &[("q.x", "x\n"), ("s.z", "z\n"), ("ba", "b\n")], false);
    assert!(a.docs[..2].iter().all(|dv| dv.doc.lang.id == "plaintext"));
    assert_eq!(a.docs[2].doc.lang.id, "c", "the long glob still matches");
    let p = problems(&d, &config);
    assert!(p.contains("„“: nur Dateiname") && p.contains("„*.z“: Sprache „“ gibt es nicht"), "{p}");
    // A number instead of a language: the file cannot be read, the defaults apply.
    let p = problems(&d, "[files]\nassociations = { \"*.y\" = 3 }\n");
    assert!(p.contains("„*.y“: Sprache als Text"), "{p}");
    let a = app(d.as_path(), "[files]\nassociations = { \"*.y\" = 3, \"*.x\" = \"c\" }\n", &[("q.x", "x\n")], false);
    assert_eq!(a.docs[0].doc.lang.id, "plaintext");
    let _ = app(d.as_path(), "[files]\nassociations = 5\n", &[], false);
    let _ = fs::remove_dir_all(d);
}

#[test]
fn clipboard_programs_are_tried_first() {
    let _t = turn();
    let d = tmp("clip");
    let store = d.join("ablage");
    let config =
        format!("[clipboard]\ncopy = [\"sh\", \"-c\", \"cat > '{0}'\"]\npaste = [\"cat\", \"{0}\"]\n", store.display());
    let mut a = app(d.as_path(), &config, &[("a.txt", "x\n")], true);
    a.clipboard.set("hallo ä\n".into(), false);
    assert_eq!(fs::read_to_string(&store).unwrap(), "hallo ä\n");
    fs::write(&store, "von außen").unwrap();
    assert_eq!(a.clipboard.get().0, "von außen");
    // Default: no programs of its own (the test does not touch the desktop's clipboard).
    assert_eq!(Config::default().clipboard.copy, Vec::<String>::new());
    let _ = fs::remove_dir_all(d);
}

#[cfg(feature = "lsp")]
mod lint {
    use super::*;

    /// Ticks until `done` or 20 s.
    fn wait(a: &mut App, what: &str, done: impl Fn(&App) -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while !done(a) {
            assert!(Instant::now() < end, "timeout: {what}");
            std::thread::sleep(Duration::from_millis(20));
            a.tick(Instant::now());
            a.after_event();
        }
    }

    /// The document `i` was checked (or never will be: then after a while).
    fn checked(a: &mut App, i: usize) {
        wait(a, "checked", |a| a.docs[i].syntax_version == Some(a.docs[i].doc.version()) && a.syntax_job_idle());
    }

    fn diags(a: &App, i: usize) -> Vec<(usize, u8, String)> {
        let dv = &a.docs[i];
        dv.diags.iter().map(|d| (dv.doc.rope().char_to_line(d.from), d.severity, d.message.clone())).collect()
    }

    /// Ticks for a while: what has not started by then does not start.
    fn idle(a: &mut App) {
        for _ in 0..30 {
            a.tick(Instant::now());
            std::thread::sleep(Duration::from_millis(10));
        }
        wait(a, "idle", |a| a.syntax_job_idle());
    }

    const ECHO: &str = "cat >/dev/null; echo '<stdin>:2:3: warning: eigene Warnung'; echo 'x:1: ohne Art' >&2";

    #[test]
    fn an_own_checker_adds_a_language_and_reads_stdout_and_stderr() {
        let _t = turn();
        let d = tmp("own");
        let py = ("a.py", "import os\nx = 1\n");
        // Default: Python has no check without a server.
        let mut a = app(d.as_path(), "[lsp]\ncommand = []\n", &[py], false);
        idle(&mut a);
        assert_eq!(a.docs[0].syntax_version, None);
        let config = format!("[lsp]\ncommand = []\n[lint.python]\ncommand = [\"sh\", \"-c\", \"{ECHO}\"]\n");
        let mut a = app(d.as_path(), &config, &[py], false);
        checked(&mut a, 0);
        let mut got = diags(&a, 0);
        got.sort();
        assert_eq!(got, [(0, 1, "ohne Art".to_string()), (1, 2, "eigene Warnung".to_string())]);
        assert!(problems(&d, &config).is_empty());
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn placeholders_and_folder_of_the_file() {
        let _t = turn();
        let d = tmp("place");
        fs::create_dir_all(d.join("sub")).unwrap();
        let config = "[lsp]\ncommand = []\n[lint.python]\ncommand = [\"sh\", \"-c\", \
                      \"cat >/dev/null; echo \\\"-:1: $0 $(basename \\\"$PWD\\\") $1\\\"\", \"{stem}\", \"{file}\"]\n";
        let mut a = app(d.as_path(), config, &[("sub/prog.py", "pass\n")], false);
        checked(&mut a, 0);
        let want = format!("prog sub {}", d.join("sub/prog.py").display());
        assert_eq!(diags(&a, 0), [(0, 1, want)]);
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn own_c_checker_replaces_gcc_and_an_empty_list_switches_it_off() {
        let _t = turn();
        let d = tmp("c");
        let broken = ("a.c", "int main(void) { return x }\n");
        let own = format!("[lsp]\ncommand = []\n[lint.c]\ncommand = [\"sh\", \"-c\", \"{ECHO}\"]\n");
        let mut a = app(d.as_path(), &own, &[broken], false);
        checked(&mut a, 0);
        assert!(diags(&a, 0).iter().all(|g| g.2 == "eigene Warnung" || g.2 == "ohne Art"), "{:?}", diags(&a, 0));
        let mut a = app(d.as_path(), "[lsp]\ncommand = []\n[lint.c]\ncommand = []\n", &[broken], false);
        idle(&mut a);
        assert_eq!((a.docs[0].syntax_version, diags(&a, 0)), (None, vec![]));
        // `[""]` is no program either.
        let mut a = app(d.as_path(), "[lsp]\ncommand = []\n[lint.c]\ncommand = [\"\"]\n", &[broken], false);
        idle(&mut a);
        assert_eq!(a.docs[0].syntax_version, None);
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn a_missing_checker_says_so_once() {
        let _t = turn();
        let d = tmp("missing");
        let config = "[lsp]\ncommand = []\n[lint.python]\ncommand = [\"myde-kein-pruefer\", \"{file}\"]\n";
        let mut a = app(d.as_path(), config, &[("a.py", "x = 1\n")], false);
        checked(&mut a, 0);
        assert_eq!(a.status(), Some("[lint.python]: myde-kein-pruefer startet nicht"));
        a.set_status("anderes");
        a.docs[0].syntax_version = None;
        checked(&mut a, 0);
        assert_eq!(a.status(), Some("anderes"), "only once");
        assert!(diags(&a, 0).is_empty());
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn associated_files_get_the_checker_of_their_language() {
        let _t = turn();
        let d = tmp("assoc-lint");
        let config = format!(
            "[lsp]\ncommand = []\n[files]\nassociations = {{ \"*.inc\" = \"c\" }}\n[lint.c]\ncommand = [\"sh\", \"-c\", \"{ECHO}\"]\n"
        );
        let mut a = app(d.as_path(), &config, &[("teil.inc", "int x;\nint y;\n")], false);
        assert_eq!(a.docs[0].doc.lang.id, "c");
        checked(&mut a, 0);
        assert_eq!(diags(&a, 0).len(), 2);
        let _ = fs::remove_dir_all(d);
    }

    /// config.toml saved in myDE: a new checker applies at once, `[files]` after a restart.
    #[test]
    fn saving_config_toml_rechecks_and_keeps_the_languages() {
        let _t = turn();
        let d = tmp("reload");
        let mut a = app(d.as_path(), "[lsp]\ncommand = []\n", &[("a.py", "x = 1\n"), ("b.inc", "x\n")], false);
        a.open(&d.join("config/config.toml"));
        let cfg = a.active;
        let text = format!(
            "[lsp]\ncommand = []\n[lint.python]\ncommand = [\"sh\", \"-c\", \"{ECHO}\"]\n\
             [files]\nassociations = {{ \"*.inc\" = \"c\" }}\n"
        );
        a.docs[cfg].doc.replace_all(&text).unwrap();
        assert!(a.save_doc(cfg));
        assert_eq!(a.status(), Some("Einstellungen übernommen – [files] gilt nach Neustart"));
        assert_eq!(a.docs[1].doc.lang.id, "plaintext");
        assert_ne!(myde_core::Lang::from_path(Path::new("c.inc")).id, "c");
        checked(&mut a, 0);
        assert_eq!(diags(&a, 0).len(), 2);
        // Switched off again: the findings go.
        a.docs[cfg].doc.replace_all("[lsp]\ncommand = []\n[lint.python]\ncommand = []\n").unwrap();
        assert!(a.save_doc(cfg));
        assert_eq!(a.status(), Some("Einstellungen übernommen"));
        assert!(diags(&a, 0).is_empty());
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn wrong_lint_tables_are_reported() {
        let _t = turn();
        let d = tmp("wrong");
        let p = problems(&d, "[lint.pyhton]\ncommand = [\"x\"]\n[lint.python]\nbefehl = [\"x\"]\n");
        assert!(p.contains("[lint.pyhton]") && p.contains("[lint.python] befehl"), "{p}");
        // Not a list: the whole file falls back to the defaults, with the reason.
        let p = problems(&d, "[lint.python]\ncommand = \"pyflakes\"\n");
        assert!(p.starts_with("config.toml"), "{p}");
        let (c, e) = Config::load(&d.join("config"));
        assert!(e.is_some() && c.lint == Config::default().lint);
        let _ = fs::remove_dir_all(d);
    }
}
