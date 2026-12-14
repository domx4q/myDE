//! M6b1: languages besides C in the app (Spec 11.2). Each test needs its language built in.

#![allow(dead_code)]

use myde::app::{App, Options};
use myde::goto::GotoTab;
use myde::overlay::Overlay;
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers as M};
use std::fs;
use std::path::PathBuf;

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-lang-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(d.join("config")).unwrap();
    fs::write(d.join("config/config.toml"), "[lsp]\ncommand = []\n").unwrap();
    d
}

fn app(d: &std::path::Path, file: &str, text: &str) -> App {
    fs::write(d.join(file), text).unwrap();
    App::new(Options {
        files: vec![d.join(file)],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    })
}

fn key(a: &mut App, code: KeyCode, mods: M) {
    a.handle_event(Event::Key(KeyEvent::new(code, mods)));
    a.after_event();
}

fn popup_names(a: &App) -> Vec<String> {
    let Overlay::Goto(st) = &a.overlay else { panic!("no popup: {:?}", a.status()) };
    st.items.iter().map(|i| i.name.trim().to_string()).collect()
}

#[cfg(feature = "lang-python")]
#[test]
fn structure_of_a_python_file_without_a_server() {
    let d = tmp("py-structure");
    let mut a = app(&d, "main.py", "class A:\n    def f(self):\n        pass\n\ndef main():\n    pass\n");
    key(&mut a, KeyCode::F(12), M::CONTROL);
    assert_eq!(popup_names(&a), ["A", "f", "main"]);
}

/// Java has no server on Debian: Ctrl+Space still offers the file's words and the keywords;
/// typing alone opens nothing.
#[cfg(all(feature = "lang-java", feature = "lsp"))]
#[test]
fn ctrl_space_without_a_server_offers_words_in_every_language() {
    let d = tmp("java-words");
    let text = "class Main {\n    static int quadrat(int z) { return z * z; }\n    void f() {\n        \n    }\n}\n";
    let mut a = app(&d, "Main.java", text);
    let at = text.find("        \n").unwrap() + 8;
    a.docs[0].doc.set_sels(myde_core::Selections::caret(at));
    for c in "quad".chars() {
        key(&mut a, KeyCode::Char(c), M::NONE);
    }
    assert!(a.completion.is_none(), "no popup while typing");
    key(&mut a, KeyCode::Char(' '), M::CONTROL);
    let c = a.completion.as_ref().expect("popup on Ctrl+Space");
    let shown: Vec<&str> = c.shown.iter().map(|&i| c.items[i].label.as_str()).collect();
    assert_eq!(shown.first(), Some(&"quadrat"), "{shown:?}");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(a.docs[0].doc.rope().to_string().contains("        quadrat\n"));
    // Keywords of the language too.
    key(&mut a, KeyCode::Enter, M::NONE);
    for c in "retu".chars() {
        key(&mut a, KeyCode::Char(c), M::NONE);
    }
    key(&mut a, KeyCode::Char(' '), M::CONTROL);
    let c = a.completion.as_ref().expect("popup on Ctrl+Space");
    assert!(c.shown.iter().any(|&i| c.items[i].label == "return"));
}

#[cfg(feature = "lang-rust")]
#[test]
fn goto_symbol_finds_rust_functions_in_the_project() {
    let d = tmp("rs-symbols");
    fs::create_dir_all(d.join("src")).unwrap();
    fs::write(d.join("Cargo.toml"), "[package]\nname = \"x\"\n").unwrap();
    fs::write(d.join("src/util.rs"), "pub fn helper_one() {}\n").unwrap();
    let mut a = app(&d, "src/main.rs", "fn main() {}\n");
    a.open_goto(GotoTab::Symbols);
    let names = popup_names(&a);
    assert!(names.iter().any(|n| n == "helper_one"), "{names:?}");
}

// ---- Shift+F10 per language ----

fn has(tool: &str) -> bool {
    std::process::Command::new(tool).arg("--version").output().is_ok_and(|o| o.status.success())
}

#[cfg(feature = "run")]
fn run_output(a: &mut App, want: &str) -> String {
    key(a, KeyCode::F(10), M::SHIFT);
    let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
    loop {
        a.tick(std::time::Instant::now());
        a.after_event();
        let text = a.run.console.text();
        if text.contains(want) && a.run.phase == myde::run::Phase::Idle {
            return text;
        }
        assert!(std::time::Instant::now() < end, "timeout, Run:\n{text}\nStatus: {:?}", a.status());
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

#[cfg(all(feature = "run", feature = "lang-python"))]
#[test]
fn python_runs_with_python3() {
    if !has("python3") {
        return eprintln!("python3 fehlt – übersprungen");
    }
    let d = tmp("py-run");
    let mut a = app(&d, "hallo.py", "import sys\nprint('hallo von', sys.argv[0].rsplit('/', 1)[-1])\n");
    let out = run_output(&mut a, "hallo von hallo.py");
    assert!(out.contains("python3"), "the command is shown: {out}");
}

#[cfg(all(feature = "run", feature = "lang-shell"))]
#[test]
fn shell_script_runs_with_its_shebang() {
    let d = tmp("sh-run");
    let mut a = app(&d, "t.sh", "#!/bin/sh\necho \"shell: $0\"\n");
    let out = run_output(&mut a, "shell: ");
    assert!(out.contains("$ sh "), "{out}");
}

/// An SQL exercise in one file (tables, data, query) runs in a fresh in-memory database; with a
/// database file beside it, against that.
#[cfg(all(feature = "run", feature = "lang-sql"))]
#[test]
fn sql_runs_with_sqlite3() {
    if !has("sqlite3") {
        return eprintln!("sqlite3 fehlt – übersprungen");
    }
    let d = tmp("sql-run");
    let script = "create table kunde (id integer primary key, name text);\n\
                  insert into kunde (name) values ('Ada'), ('Linus');\n\
                  select name from kunde order by name desc;\n";
    let mut a = app(&d, "uebung.sql", script);
    let out = run_output(&mut a, "Linus");
    assert!(out.contains("sqlite3") && out.contains(":memory:"), "{out}");
    assert!(out.find("Linus") < out.find("Ada"), "{out}");
    // Against a database beside the file: the data stays between runs.
    let mut b = app(&d, "abfrage.sql", "select count(*) as anzahl from t;\n");
    std::process::Command::new("sqlite3")
        .arg(d.join("abfrage.db"))
        .arg("create table t(x); insert into t values (1), (2), (3);")
        .status()
        .unwrap();
    let out = run_output(&mut b, "anzahl");
    assert!(out.contains('3'), "{out}");
}

/// sqlite3 stopping at PostgreSQL-only syntax gets one line on how to run the file with psql; an
/// ordinary typo does not, and `[sql] postgres_words = []` switches the line off.
#[cfg(all(feature = "run", feature = "lang-sql"))]
#[test]
fn sqlite_failing_on_postgres_syntax_names_the_postgres_line() {
    if !has("sqlite3") {
        return eprintln!("sqlite3 fehlt – übersprungen");
    }
    const HINT: &str = "PostgreSQL-Syntax – für psql „-- postgres: <datenbank>“ in die ersten Zeilen schreiben";
    let function = "create table konto (id integer primary key);\n\
                    create function plus(x integer) returns integer as $$\n  select x + 1;\n$$ language sql;\n";
    let d = tmp("sql-pg-hint");
    let out = run_output(&mut app(&d, "funktion.sql", function), "Code 1");
    assert!(out.contains(HINT), "{out}");
    let out = run_output(&mut app(&d, "dump.sql", "\\restrict abc123\nSET statement_timeout = 0;\n"), "Code 1");
    assert!(out.contains(HINT), "a pg_dump file: {out}");
    let out = run_output(
        &mut app(&d, "tippfehler.sql", "create table t (id integer);\nselect id\nfrom t whre id = 1;\n"),
        "Code 1",
    );
    assert!(!out.contains("postgres:"), "a typo: {out}");
    let off = tmp("sql-pg-hint-off");
    fs::write(off.join("config/config.toml"), "[lsp]\ncommand = []\n[sql]\npostgres_words = []\n").unwrap();
    let out = run_output(&mut app(&off, "funktion.sql", function), "Code 1");
    assert!(!out.contains("postgres:"), "switched off: {out}");
}

/// Thousands of rows, then a syntax error: looking for the hint adds no noticeable time when the
/// run ends; a PostgreSQL word in a string literal of a broken statement gets no hint.
#[cfg(all(feature = "run", feature = "lang-sql"))]
#[test]
fn sqlite_hint_after_long_output_is_fast_and_ignores_strings() {
    if !has("sqlite3") {
        return eprintln!("sqlite3 fehlt – übersprungen");
    }
    let rows = "WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c WHERE x < 6000)\n\
                SELECT printf('%070d', x) FROM c;\n";
    let mut times = Vec::new();
    for (name, tail) in [("ok", "SELECT 1;\n"), ("parse", "SELEC 1;\n")] {
        let d = tmp(&format!("sql-long-{name}"));
        let mut a = app(&d, "t.sql", &format!("{rows}{tail}"));
        let start = std::time::Instant::now();
        run_output(&mut a, "Prozess beendet");
        times.push(start.elapsed());
    }
    let extra = times[1].saturating_sub(times[0]);
    assert!(extra < std::time::Duration::from_millis(500), "hint search took {extra:?} more than a clean run");
    let d = tmp("sql-hint-string");
    let text = "CREATE TABLE log (t TEXT);\nINSERT INTO log VALUES ('create function failed') x;\n";
    let out = run_output(&mut app(&d, "t.sql", text), "Code 1");
    assert!(!out.contains("PostgreSQL-Syntax"), "false hint for a typo:\n{out}");
}

/// `-- postgres: <db>` in the first lines runs the file with psql (stops at the first error, no
/// pager); a server that is not there gets a hint. With a PostgreSQL server for the user
/// (`MYDE_TEST_PG=<db>`) the query really runs.
#[cfg(all(feature = "run", feature = "lang-sql"))]
#[test]
fn sql_runs_with_psql_when_the_file_says_postgres() {
    let d = tmp("sql-pg");
    let db = std::env::var("MYDE_TEST_PG").unwrap_or_else(|_| "myde_test_gibt_es_nicht".into());
    let script = format!("-- postgres: {db}\nselect 40 + 2 as antwort;\n");
    let mut a = app(&d, "pg.sql", &script);
    let out = run_output(&mut a, "$ psql");
    let cmd = out.lines().find(|l| l.starts_with("$ psql")).unwrap_or_else(|| panic!("{out}"));
    assert!(cmd.contains("ON_ERROR_STOP=1") && cmd.contains("pager=off") && cmd.contains(&format!("-d {db}")), "{cmd}");
    if !has("psql") {
        assert!(out.contains("postgresql-client"), "{out}");
    } else if std::env::var("MYDE_TEST_PG").is_ok() {
        assert!(out.contains("42") && out.contains("Code 0"), "{out}");
    } else {
        assert!(out.contains("PostgreSQL") || out.contains("createdb") || out.contains("createuser"), "hint: {out}");
    }
}

#[cfg(all(feature = "run", feature = "lang-rust"))]
#[test]
fn single_rust_file_is_compiled_with_rustc() {
    if !has("rustc") {
        return eprintln!("rustc fehlt – übersprungen");
    }
    let d = tmp("rs-run");
    let mut a = app(&d, "hello.rs", "fn main() {\n    println!(\"hi aus rust\");\n}\n");
    run_output(&mut a, "hi aus rust");
    assert!(d.join("build/hello").is_file());
}

#[cfg(all(feature = "run", feature = "lang-cpp"))]
#[test]
fn cpp_file_is_compiled_with_gpp() {
    if !has("g++") {
        return eprintln!("g++ fehlt – übersprungen");
    }
    let d = tmp("cpp-run");
    fs::write(d.join("greet.hpp"), "void greet();\n").unwrap();
    fs::write(
        d.join("greet.cpp"),
        "#include <cstdio>\n#include \"greet.hpp\"\nvoid greet() { std::puts(\"hallo c++\"); }\n",
    )
    .unwrap();
    let mut a = app(&d, "main.cpp", "#include \"greet.hpp\"\nint main() { greet(); }\n");
    let out = run_output(&mut a, "hallo c++");
    assert!(out.contains("g++"), "{out}");
}

#[cfg(all(feature = "run", feature = "lang-data"))]
#[test]
fn markdown_has_nothing_to_run() {
    let d = tmp("md-run");
    let mut a = app(&d, "a.md", "# x\n");
    key(&mut a, KeyCode::F(10), M::SHIFT);
    assert!(a.status().is_some_and(|s| s.contains("Markdown")), "{:?}", a.status());
}

#[cfg(all(feature = "templates", feature = "lang-rust"))]
#[test]
fn own_templates_per_language() {
    let d = tmp("tpl-lang");
    fs::write(
        d.join("config/templates.toml"),
        "[[template]]\nabbr = \"pfn\"\nlang = \"rust\"\ntext = \"pub fn $NAME$() {\\n    $END$\\n}\"\n",
    )
    .unwrap();
    let mut a = app(&d, "lib.rs", "");
    for c in "pfn".chars() {
        key(&mut a, KeyCode::Char(c), M::NONE);
    }
    key(&mut a, KeyCode::Tab, M::NONE);
    assert_eq!(a.docs[a.active].doc.rope().to_string(), "pub fn NAME() {\n    \n}");
    // C templates stay in C files: `mal` (malloc) is C only, Rust's `fori` is its own.
    let mut b = app(&d, "main.rs", "");
    for c in "mal".chars() {
        key(&mut b, KeyCode::Char(c), M::NONE);
    }
    key(&mut b, KeyCode::Tab, M::NONE);
    assert_eq!(b.docs[b.active].doc.rope().to_string(), "mal ", "Tab indents to the next stop");
    let mut c = app(&d, "zwei.rs", "");
    for ch in "fori".chars() {
        key(&mut c, KeyCode::Char(ch), M::NONE);
    }
    key(&mut c, KeyCode::Tab, M::NONE);
    assert_eq!(c.docs[c.active].doc.rope().to_string(), "for i in 0..n {\n    \n}");
}

/// make runs only recipe lines that start with a tab: Tab, Enter after a rule head, indenting and
/// templates write tabs in a Makefile even with `use_tabs = false`.
#[cfg(feature = "lang-data")]
#[test]
fn makefile_gets_tabs_not_spaces() {
    let d = tmp("make-tabs");
    let mut a = app(&d, "Makefile", "");
    for c in "all: main.o".chars() {
        key(&mut a, KeyCode::Char(c), M::NONE);
    }
    key(&mut a, KeyCode::Enter, M::NONE);
    for c in "gcc -o all main.o".chars() {
        key(&mut a, KeyCode::Char(c), M::NONE);
    }
    key(&mut a, KeyCode::Enter, M::NONE);
    for c in "echo ok".chars() {
        key(&mut a, KeyCode::Char(c), M::NONE);
    }
    let text = a.docs[a.active].doc.rope().to_string();
    assert_eq!(text, "all: main.o\n\tgcc -o all main.o\n\techo ok");
    // The Tab key writes a tab too; in a C file it stays spaces.
    key(&mut a, KeyCode::Enter, M::NONE);
    key(&mut a, KeyCode::Tab, M::NONE);
    let text = a.docs[a.active].doc.rope().to_string();
    assert!(text.ends_with("ok\n\t\t") && !text.contains("  "), "{text:?}");
    let mut c = app(&d, "x.c", "");
    key(&mut c, KeyCode::Tab, M::NONE);
    assert_eq!(c.docs[c.active].doc.rope().to_string(), "    ");
}

/// Recipe lines with spaces (pasted or from another editor) are named when saving.
#[cfg(feature = "lang-data")]
#[test]
fn saving_a_makefile_names_recipes_with_spaces() {
    let d = tmp("make-spaces");
    let mut a = app(&d, "Makefile", "CC := gcc\nall: x\n    $(CC) -o x x.c\n\nclean:\n\trm -f x\n");
    key(&mut a, KeyCode::End, M::NONE);
    key(&mut a, KeyCode::Char(' '), M::NONE);
    key(&mut a, KeyCode::Char('s'), M::CONTROL);
    let status = a.status().unwrap_or_default();
    assert!(status.contains("Zeile 3 beginnt mit Leerzeichen statt Tab"), "{status}");
}

/// Shell scripts get their syntax errors as diagnostics without a language server (shellcheck,
/// else `bash -n`), and the script itself never runs.
#[cfg(feature = "lang-shell")]
#[test]
fn shell_syntax_errors_without_a_server() {
    let d = tmp("sh-syntax");
    let mut a = app(&d, "t.sh", "#!/bin/bash\ntouch ran.txt\nif true; then\n  echo x\n");
    let end = std::time::Instant::now() + std::time::Duration::from_secs(15);
    while a.docs[a.active].diags.is_empty() {
        assert!(std::time::Instant::now() < end, "no diagnostics: {:?}", a.status());
        a.tick(std::time::Instant::now() + std::time::Duration::from_secs(1));
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(a.docs[a.active].diags.iter().any(|g| g.severity == 1), "{:?}", a.docs[a.active].diags);
    assert!(!d.join("ran.txt").exists(), "the check must not run the script");
}

/// Every built-in template expands by its abbreviation + Tab in a file of its language, leaves no
/// field marker behind, and indents with the file's unit (tabs in a Makefile).
#[cfg(feature = "templates")]
#[test]
fn every_builtin_template_expands_in_its_language() {
    let d = tmp("all-templates");
    let (tpls, err) = myde::templates::Templates::load(&d.join("config"));
    assert_eq!(err, None);
    let file = |lang: &str| match lang {
        "c" => Some("x.c"),
        "cpp" => Some("x.cpp"),
        "python" => Some("x.py"),
        "java" => Some("Main.java"),
        "go" => Some("x.go"),
        "rust" => Some("x.rs"),
        "javascript" => Some("x.js"),
        "shellscript" => Some("x.sh"),
        "sql" => Some("x.sql"),
        "makefile" => Some("Makefile"),
        "markdown" => Some("x.md"),
        _ => None,
    };
    let mut tried = 0;
    for t in tpls.all() {
        let name = file(&t.lang).unwrap_or_else(|| panic!("no test file for {}", t.lang));
        // A folder each: no session or journal of an earlier file comes back.
        let d = tmp(&format!("tpl-{}-{}", t.lang, t.abbr));
        let mut a = app(&d, name, "");
        if a.docs[a.active].doc.lang.id != t.lang {
            continue; // language not built into this program
        }
        for c in t.abbr.chars() {
            key(&mut a, KeyCode::Char(c), M::NONE);
        }
        key(&mut a, KeyCode::Tab, M::NONE);
        let text = a.docs[a.active].doc.rope().to_string();
        assert_ne!(text, t.abbr, "{}/{} did not expand", t.lang, t.abbr);
        let fields = t.text.replace("$END$", "").replace("$$", "").contains('$');
        assert!(a.in_template() || !fields, "{}/{}: no field session:\n{text}", t.lang, t.abbr);
        if t.lang == "makefile" {
            assert!(!text.lines().any(|l| l.starts_with(' ')), "{}: spaces in a Makefile:\n{text}", t.abbr);
        }
        if !["shellscript", "makefile"].contains(&t.lang.as_str()) {
            // PostgreSQL quotes function bodies with `$$`.
            let rest = if t.lang == "sql" { text.replace("$$", "") } else { text.clone() };
            assert!(!rest.contains('$'), "{}/{} left a marker:\n{text}", t.lang, t.abbr);
        }
        tried += 1;
    }
    assert!(tried >= 36, "C at least: {tried}");
}

// ---- review fixes ----

#[cfg(feature = "run")]
#[test]
fn make_runs_from_the_makefile_tab_too() {
    if !has("make") {
        return eprintln!("make fehlt – übersprungen");
    }
    let d = tmp("make-tab");
    let mut a = app(&d, "Makefile", "all:\n\t@echo gebaut-mit-make\n");
    key(&mut a, KeyCode::F(9), M::CONTROL);
    let end = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !a.run.console.text().contains("gebaut-mit-make") {
        assert!(std::time::Instant::now() < end, "Run:\n{}\nStatus: {:?}", a.run.console.text(), a.status());
        std::thread::sleep(std::time::Duration::from_millis(10));
        a.tick(std::time::Instant::now());
        a.after_event();
    }
}

/// A built program that cannot start (its ELF loader is missing) is no tool to install.
#[cfg(feature = "run")]
#[test]
fn a_program_that_cannot_start_is_not_an_apt_package() {
    if !has("make") {
        return eprintln!("make fehlt – übersprungen");
    }
    let Ok(mut elf) = fs::read("/bin/true") else { return };
    let old = b"/lib64/ld-linux-x86-64.so.2";
    let Some(at) = elf.windows(old.len()).position(|w| w == old) else { return };
    elf[at..at + old.len()].copy_from_slice(b"/nonexist/ld-linux-gone.so2");
    let d = tmp("no-loader");
    fs::write(d.join("prog"), &elf).unwrap();
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(d.join("prog"), fs::Permissions::from_mode(0o755)).unwrap();
    let mut a = app(&d, "Makefile", "all:\n\t@true\n");
    key(&mut a, KeyCode::F(10), M::SHIFT);
    let end = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !a.run.console.text().contains("prog:") {
        assert!(std::time::Instant::now() < end, "Run:\n{}\nStatus: {:?}", a.run.console.text(), a.status());
        std::thread::sleep(std::time::Duration::from_millis(10));
        a.tick(std::time::Instant::now());
        a.after_event();
    }
    assert!(!a.run.console.text().contains("apt install"), "{}", a.run.console.text());
}

// ---- language servers (M6b2) ----

#[cfg(all(feature = "lsp", feature = "lang-python"))]
mod servers {
    use super::*;
    use myde_lsp::serde_json::{Value, json};
    use std::path::Path;

    /// `examples/fake_lsp` with `script`, recording into `<dir>/<name>.txt`; returns the command.
    pub fn fake(d: &Path, name: &str, script: &Value) -> (String, PathBuf) {
        // Beside the built myde, not beside the test: with `build.build-dir` the tests run elsewhere.
        let bin = std::path::Path::new(env!("CARGO_BIN_EXE_myde")).with_file_name("examples/fake_lsp");
        let record = d.join(format!("{name}.txt"));
        let mut script = script.clone();
        script["record"] = json!(record.display().to_string());
        let path = d.join(format!("{name}.json"));
        fs::write(&path, script.to_string()).unwrap();
        (format!("[{:?}, {:?}]", bin.display().to_string(), path.display().to_string()), record)
    }

    pub fn pump(a: &mut App, cond: impl Fn(&App) -> bool) -> bool {
        for _ in 0..500 {
            a.tick(std::time::Instant::now());
            a.poll_lsp();
            a.after_event();
            if cond(a) {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        false
    }

    pub fn recorded(p: &Path) -> String {
        fs::read_to_string(p).unwrap_or_default()
    }

    /// C and Python files open, each language with its own fake server.
    pub fn two_servers(name: &str, py_script: Value) -> (PathBuf, App, PathBuf, PathBuf) {
        let d = tmp(name);
        let (c_cmd, c_rec) = fake(&d, "c", &json!({}));
        let (py_cmd, py_rec) = fake(&d, "py", &py_script);
        fs::write(
            d.join("config/config.toml"),
            format!("[lsp]\ncommand = {c_cmd}\n\n[lsp.python]\ncommand = {py_cmd}\n"),
        )
        .unwrap();
        fs::write(d.join("main.c"), "int main(void) { return 0; }\n").unwrap();
        fs::write(d.join("t.py"), "s = '😀'; x = 1\n").unwrap();
        let mut a = App::new(Options {
            files: vec![d.join("main.c"), d.join("t.py")],
            state_dir: d.join("state"),
            config_dir: d.join("config"),
            system_clipboard: false,
        });
        assert!(pump(&mut a, |_| recorded(&c_rec).contains("didOpen") && recorded(&py_rec).contains("didOpen")));
        (d, a, c_rec, py_rec)
    }

    #[test]
    fn each_language_gets_its_own_server() {
        let (_, _, c_rec, py_rec) = two_servers("two", json!({}));
        let (c, py) = (recorded(&c_rec), recorded(&py_rec));
        assert!(c.contains("languageId\tc") && !c.contains("languageId\tpython"), "{c}");
        assert!(py.contains("languageId\tpython") && !py.contains("main.c"), "{py}");
        assert!(py.contains("utf-32") && py.contains("utf-16"), "both encodings offered: {py}");
    }

    #[test]
    fn requests_go_to_the_server_of_the_file() {
        let (_, mut a, c_rec, py_rec) = two_servers("route", json!({"textDocument/hover": {"contents": "py-doc"}}));
        a.activate(a.docs.iter().position(|d| d.doc.path.ends_with("t.py")).unwrap());
        key(&mut a, KeyCode::Char('q'), M::CONTROL);
        assert!(pump(&mut a, |_| recorded(&py_rec).contains("textDocument/hover")));
        assert!(!recorded(&c_rec).contains("textDocument/hover"));
        assert!(pump(
            &mut a,
            |a| matches!(&a.overlay, Overlay::Doc(d) if d.lines.iter().any(|l| l.contains("py-doc")))
        ));
    }

    #[test]
    fn utf16_servers_count_an_emoji_twice() {
        // No positionEncoding in the answer: UTF-16, the LSP default. `x` is char 9, UTF-16 unit 10.
        let diag = json!([{"range": {"start": {"line": 0, "character": 10}, "end": {"line": 0, "character": 11}},
                            "severity": 1, "message": "x unbekannt"}]);
        let (_, mut a, _, _) = two_servers("utf16", json!({"capabilities": {}, "diagnostics": diag}));
        let py = a.docs.iter().position(|d| d.doc.path.ends_with("t.py")).unwrap();
        assert!(pump(&mut a, |a| !a.docs[py].diags.is_empty()));
        assert_eq!((a.docs[py].diags[0].from, a.docs[py].diags[0].to), (9, 10));
    }

    #[test]
    fn a_language_without_a_server_starts_none() {
        let d = tmp("no-server");
        let (cmd, rec) = fake(&d, "py", &json!({}));
        fs::write(d.join("config/config.toml"), format!("[lsp]\ncommand = []\n\n[lsp.python]\ncommand = {cmd}\n"))
            .unwrap();
        let mut a = app(&d, "notes.txt", "hallo\n");
        pump(&mut a, |_| false);
        assert!(recorded(&rec).is_empty(), "a text file needs no server");
    }

    #[test]
    fn a_file_without_a_server_asks_no_other_server() {
        let d = tmp("no-fallback");
        let (c_cmd, c_rec) = fake(&d, "c", &json!({}));
        fs::write(d.join("config/config.toml"), format!("[lsp]\ncommand = {c_cmd}\n")).unwrap();
        fs::write(d.join("main.c"), "int main(void) { return 0; }\n").unwrap();
        fs::write(d.join("t.py"), "x = 1\n").unwrap();
        let mut a = App::new(Options {
            files: vec![d.join("main.c"), d.join("t.py")],
            state_dir: d.join("state"),
            config_dir: d.join("config"),
            system_clipboard: false,
        });
        assert!(pump(&mut a, |_| recorded(&c_rec).contains("didOpen")));
        a.activate(1);
        key(&mut a, KeyCode::Char('q'), M::CONTROL);
        key(&mut a, KeyCode::Esc, M::NONE);
        key(&mut a, KeyCode::F(6), M::SHIFT);
        pump(&mut a, |_| false);
        let c = recorded(&c_rec);
        assert!(!c.contains("hover") && !c.contains("prepareRename"), "{c}");
    }

    #[test]
    fn a_chosen_code_action_runs_on_the_server_that_offered_it() {
        let action = json!([{"title": "Tweak", "command": {"command": "c.tweak", "arguments": []}}]);
        let diag = json!([{"range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 1}},
                            "severity": 1, "message": "py"}]);
        let d = tmp("command-route");
        let (c_cmd, c_rec) = fake(&d, "c", &json!({"textDocument/codeAction": action}));
        let (py_cmd, py_rec) = fake(&d, "py", &json!({"diagnostics": diag}));
        fs::write(
            d.join("config/config.toml"),
            format!("[lsp]\ncommand = {c_cmd}\n\n[lsp.python]\ncommand = {py_cmd}\n"),
        )
        .unwrap();
        fs::write(d.join("main.c"), "int main(void) { return 0; }\n").unwrap();
        fs::write(d.join("t.py"), "x = 1\n").unwrap();
        let mut a = App::new(Options {
            files: vec![d.join("t.py"), d.join("main.c")],
            state_dir: d.join("state"),
            config_dir: d.join("config"),
            system_clipboard: false,
        });
        assert!(pump(&mut a, |_| recorded(&c_rec).contains("didOpen") && recorded(&py_rec).contains("didOpen")));
        let c = a.docs.iter().position(|d| d.doc.path.ends_with("main.c")).unwrap();
        a.activate(c);
        key(&mut a, KeyCode::Enter, M::ALT);
        assert!(pump(&mut a, |a| matches!(a.overlay, Overlay::Pick(_))));
        // Meanwhile the Python server speaks last (diagnostics after a change).
        let py = a.docs.iter().position(|d| d.doc.path.ends_with("t.py")).unwrap();
        let e = myde_core::edit::insert_text(&a.docs[py].doc, "y");
        a.docs[py].doc.apply(e).unwrap();
        a.after_event();
        assert!(pump(&mut a, |_| recorded(&py_rec).contains("didChange")));
        // Its diagnostics for the change are the last event handled.
        std::thread::sleep(std::time::Duration::from_millis(200));
        a.poll_lsp();
        key(&mut a, KeyCode::Enter, M::NONE);
        assert!(pump(&mut a, |_| recorded(&c_rec).contains("workspace/executeCommand")), "C:\n{}", recorded(&c_rec));
        assert!(!recorded(&py_rec).contains("workspace/executeCommand"));
    }

    /// Servers that may run project code (build.rs, node_modules, Gradle) start only when the
    /// settings name them; until then the status bar says how.
    #[cfg(feature = "lang-rust")]
    #[test]
    fn code_running_servers_wait_for_the_settings() {
        let d = tmp("trust");
        fs::write(d.join("config/config.toml"), "[lsp]\ncommand = []\n").unwrap();
        let mut a = app(&d, "main.rs", "fn main() {}\n");
        pump(&mut a, |_| false);
        let label = a.lsp.label_for(&a.docs[0]).unwrap_or_default();
        assert!(label.contains("[lsp.rust]"), "{label}");
        // Only clangd starts on its own: Python's server could run project plugins too.
        let py = app(&d, "t.py", "x = 1\n");
        assert!(py.lsp.label_for(&py.docs[0]).unwrap_or_default().contains("[lsp.python]"));
        assert!(!a.lsp.is_ready());
        let (cmd, rec) = fake(&d, "rs", &json!({}));
        fs::write(d.join("config/config.toml"), format!("[lsp.rust]\ncommand = {cmd}\n")).unwrap();
        let mut b = app(&d, "lib.rs", "pub fn f() {}\n");
        assert!(pump(&mut b, |_| recorded(&rec).contains("languageId\trust")));
    }

    /// rustup puts a `rust-analyzer` link in PATH even without the component; it only prints an
    /// error. That is a missing server with the way to install it, not a crash loop.
    #[cfg(feature = "lang-rust")]
    #[test]
    fn rustup_proxy_without_the_component_is_a_missing_server() {
        let d = tmp("rustup-proxy");
        let bin = d.join("bin");
        fs::create_dir_all(&bin).unwrap();
        let ra = bin.join("rust-analyzer");
        fs::write(
            &ra,
            "#!/bin/sh\necho \"error: Unknown binary 'rust-analyzer' in official toolchain 'stable-x86_64-unknown-linux-gnu'.\" >&2\nexit 1\n",
        )
        .unwrap();
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&ra, fs::Permissions::from_mode(0o755)).unwrap();
        fs::write(d.join("config/config.toml"), format!("[lsp.rust]\ncommand = [{:?}]\n", ra.to_str().unwrap()))
            .unwrap();
        let mut a = app(&d, "main.rs", "fn main() {}\n");
        let label = |a: &App| a.lsp.label_for(&a.docs[0]).unwrap_or_default();
        assert!(pump(&mut a, |a| label(a).contains("fehlt")), "{}", label(&a));
        assert_eq!(label(&a), "rust-analyzer fehlt (rustup component add rust-analyzer)");
        a.tick(std::time::Instant::now() + std::time::Duration::from_secs(120));
        a.after_event();
        assert!(label(&a).contains("fehlt"), "not started again: {}", label(&a));
    }

    /// A server that keeps dying shows its last error line once it is given up.
    #[cfg(feature = "lang-rust")]
    #[test]
    fn a_given_up_server_names_its_last_error() {
        let d = tmp("ra-crash");
        fs::write(
            d.join("config/config.toml"),
            "[lsp.rust]\ncommand = [\"sh\", \"-c\", \"echo 'kaputt: keine Lust' >&2; exit 3\"]\n",
        )
        .unwrap();
        let mut a = app(&d, "main.rs", "fn main() {}\n");
        let label = |a: &App| a.lsp.label_for(&a.docs[0]).unwrap_or_default();
        for _ in 0..10 {
            if label(&a).contains("abgestürzt") {
                break;
            }
            pump(&mut a, |a| label(a).ends_with("neu…") || label(a).contains("abgestürzt"));
            a.tick(std::time::Instant::now() + std::time::Duration::from_secs(31));
        }
        assert_eq!(label(&a), "sh abgestürzt (Sprachserver neu starten): kaputt: keine Lust");
    }
}

// ---- Ctrl+Alt+L per language ----

#[cfg(all(feature = "format", feature = "lang-python"))]
mod formatters {
    use super::*;

    fn with_formatter(name: &str, cmd: &str, text: &str) -> App {
        let d = tmp(name);
        fs::write(d.join("config/config.toml"), format!("[lsp]\ncommand = []\n\n[format.python]\ncommand = {cmd}\n"))
            .unwrap();
        app(&d, "t.py", text)
    }

    fn text(a: &App) -> String {
        a.docs[a.active].doc.rope().to_string()
    }

    #[test]
    fn the_formatter_gets_the_text_on_stdin_and_one_undo_reverts_it() {
        let mut a = with_formatter("fmt-ok", r#"["sh", "-c", "tr a-z A-Z"]"#, "x = 1\nprint(x)\n");
        key(&mut a, KeyCode::Char('l'), M::CONTROL | M::ALT);
        assert_eq!(text(&a), "X = 1\nPRINT(X)\n", "{:?}", a.status());
        key(&mut a, KeyCode::Char('z'), M::CONTROL);
        assert_eq!(text(&a), "x = 1\nprint(x)\n");
    }

    #[test]
    fn a_failing_formatter_changes_nothing_and_says_why() {
        let mut a = with_formatter("fmt-fail", r#"["sh", "-c", "echo kaputt >&2; exit 1"]"#, "x = 1\n");
        key(&mut a, KeyCode::Char('l'), M::CONTROL | M::ALT);
        assert_eq!(text(&a), "x = 1\n");
        assert!(a.status().is_some_and(|s| s.contains("kaputt")), "{:?}", a.status());
        let mut b = with_formatter("fmt-missing", r#"["myde-no-such-formatter"]"#, "x = 1\n");
        key(&mut b, KeyCode::Char('l'), M::CONTROL | M::ALT);
        assert!(b.status().is_some_and(|s| s.contains("myde-no-such-formatter")), "{:?}", b.status());
    }

    #[test]
    fn a_formatter_without_output_leaves_the_text_alone() {
        let mut a = with_formatter("fmt-silent", r#"["sh", "-c", "cat > /dev/null"]"#, "x = 1\n");
        key(&mut a, KeyCode::Char('l'), M::CONTROL | M::ALT);
        assert_eq!(text(&a), "x = 1\n");
        assert!(a.status().is_some_and(|s| s.contains("keine Ausgabe")), "{:?}", a.status());
    }

    #[test]
    fn the_file_name_is_passed_where_asked() {
        let mut a = with_formatter("fmt-file", r#"["sh", "-c", "echo \"$1\"", "sh", "{file}"]"#, "x\n");
        key(&mut a, KeyCode::Char('l'), M::CONTROL | M::ALT);
        assert!(text(&a).trim_end().ends_with("t.py"), "{}", text(&a));
    }
}
