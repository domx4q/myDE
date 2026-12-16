//! Built-in SQL glossary entries and templates marked `runs = ["sqlite"]` run with sqlite3 as they
//! are (templates with the start values of their fields), so a contribution that breaks one is
//! caught; skipped without sqlite3. `runs = ["postgres"]` run with psql in the database named by
//! `MYDE_TEST_PG` (connection from the usual `PGHOST`, `PGUSER` … variables), each in a fresh
//! schema; skipped without that variable.

use std::path::{Path, PathBuf};
use std::process::Command;

/// The tables the start values of runnable templates name (`trig` watches konto, `proc` and
/// `trigpg` use account).
const TEMPLATE_TABLE: &str = "CREATE TABLE konto (id INTEGER PRIMARY KEY, saldo NUMERIC);\n\
                              CREATE TABLE account (id INTEGER PRIMARY KEY, number TEXT, balance INTEGER);\n";

struct Snippet {
    label: String,
    script: String,
    runs: Vec<String>,
}

fn runs(v: &toml::Value) -> Vec<String> {
    v.get("runs")
        .and_then(|r| r.as_array())
        .map(|a| a.iter().map(|x| x.as_str().expect("runs: texts").to_string()).collect())
        .unwrap_or_default()
}

fn entries(file: &str, key: &str) -> Vec<toml::Value> {
    let t: toml::Table = file.parse().unwrap();
    t[key].as_array().unwrap().clone()
}

fn snippets() -> Vec<Snippet> {
    let mut out = Vec::new();
    for e in entries(include_str!("../glossary.toml"), "entry") {
        let runs = runs(&e);
        if !runs.is_empty() {
            assert_eq!(e["topic"].as_str(), Some("SQL"), "{}: runs only for SQL", e["name"]);
            let script = e["text"].as_str().unwrap().to_string();
            out.push(Snippet { label: format!("Glossar „{}“", e["name"].as_str().unwrap()), script, runs });
        }
    }
    for t in entries(include_str!("../templates.toml"), "template") {
        let runs = runs(&t);
        if !runs.is_empty() {
            assert_eq!(t.get("lang").and_then(|l| l.as_str()), Some("sql"), "{}: runs only for SQL", t["abbr"]);
            let body = myde_core::template::parse(t["text"].as_str().unwrap().trim_start_matches('\n')).unwrap().text;
            out.push(Snippet {
                label: format!("Vorlage {}", t["abbr"].as_str().unwrap()),
                script: format!("{TEMPLATE_TABLE}{body}\n"),
                runs,
            });
        }
    }
    for s in &out {
        assert!(s.runs.iter().all(|r| r == "sqlite" || r == "postgres"), "{}: runs {:?}", s.label, s.runs);
    }
    out
}

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-sql-{name}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn on_path(cmd: &str) -> bool {
    Command::new(cmd).arg("--version").output().is_ok_and(|o| o.status.success())
}

fn failed(label: &str, out: std::process::Output) -> Option<String> {
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    (!out.status.success()).then(|| format!("{label}:\n{text}"))
}

fn script_file(dir: &Path, i: usize, script: &str) -> PathBuf {
    let f = dir.join(format!("{i}.sql"));
    std::fs::write(&f, script).unwrap();
    f
}

#[test]
fn marked_snippets_run_with_sqlite3() {
    let list: Vec<Snippet> = snippets().into_iter().filter(|s| s.runs.iter().any(|r| r == "sqlite")).collect();
    assert!(list.len() >= 4, "{} snippets", list.len());
    if !on_path("sqlite3") {
        return eprintln!("sqlite3 fehlt – übersprungen");
    }
    let d = tmp("sqlite");
    let mut errors = Vec::new();
    for (i, s) in list.iter().enumerate() {
        let f = script_file(&d, i, &s.script);
        // As Shift+F10 runs it: stop at the first error, a fresh database.
        let out =
            Command::new("sqlite3").args(["-bail", ":memory:"]).arg(format!(".read \"{}\"", f.display())).output();
        errors.extend(failed(&s.label, out.unwrap()));
    }
    assert!(errors.is_empty(), "{}", errors.join("\n\n"));
}

#[test]
fn marked_snippets_run_with_psql() {
    let list: Vec<Snippet> = snippets().into_iter().filter(|s| s.runs.iter().any(|r| r == "postgres")).collect();
    assert!(list.len() >= 6, "{} snippets", list.len());
    let Ok(db) = std::env::var("MYDE_TEST_PG") else {
        return eprintln!("MYDE_TEST_PG nicht gesetzt – übersprungen");
    };
    let d = tmp("psql");
    let psql = |args: &[&str]| {
        let mut c = Command::new("psql");
        c.args(["-X", "-q", "-v", "ON_ERROR_STOP=1", "-d", &db])
            .args(args)
            .env("PGOPTIONS", "-c search_path=myde_snippets");
        c.output().unwrap()
    };
    let fresh = ["-c", "DROP SCHEMA IF EXISTS myde_snippets CASCADE", "-c", "CREATE SCHEMA myde_snippets"];
    let mut errors = Vec::new();
    for (i, s) in list.iter().enumerate() {
        assert!(psql(&fresh).status.success(), "no schema in {db}");
        let f = script_file(&d, i, &s.script);
        errors.extend(failed(&s.label, psql(&["-f", &f.display().to_string()])));
    }
    psql(&["-c", "DROP SCHEMA IF EXISTS myde_snippets CASCADE"]);
    assert!(errors.is_empty(), "{}", errors.join("\n\n"));
}
