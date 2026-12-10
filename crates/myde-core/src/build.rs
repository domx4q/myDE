//! What Shift+F10 builds and runs (Spec 7.3): make, CMake or the automatic gcc build that
//! follows `#include "x.h"` to the `x.c` next to it.

use crate::symbols::{SymKind, scan};
use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::path::{Component, Path, PathBuf};

/// gcc ≥ 11 counts columns in display cells (a tab up to the next multiple of 8); this makes it
/// count bytes, which myDE can map to chars.
pub const BYTE_COLUMNS: &str = "-fdiagnostics-column-unit=byte";

/// The automatic build `argv` with byte columns when the compiler knows the option.
pub fn with_byte_columns(mut argv: Vec<String>) -> Vec<String> {
    static KNOWN: std::sync::Mutex<Vec<(String, bool)>> = std::sync::Mutex::new(Vec::new());
    let Some(cc) = argv.first().cloned() else { return argv };
    let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    let ok = match known.iter().find(|k| k.0 == cc) {
        Some(k) => k.1,
        None => {
            let ok = std::process::Command::new(&cc)
                .args([BYTE_COLUMNS, "-E", "-x", "c", "/dev/null", "-o", "/dev/null"])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .is_ok_and(|s| s.success());
            known.push((cc, ok));
            ok
        }
    };
    if ok {
        argv.push(BYTE_COLUMNS.into());
    }
    argv
}

/// Safety net against pathological include graphs.
const MAX_FILES: usize = 500;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Make,
    CMake,
    Auto,
    /// Another language (Spec 11.2): its own command (`language_plan`).
    Script,
}

pub fn detect(root: &Path) -> Kind {
    if ["Makefile", "makefile", "GNUmakefile"].iter().any(|f| root.join(f).is_file()) {
        Kind::Make
    } else if root.join("CMakeLists.txt").is_file() {
        Kind::CMake
    } else {
        Kind::Auto
    }
}

/// Files that make a folder its own subproject (besides a `.myde/` folder).
const SUBPROJECT_MARKERS: [&str; 6] =
    ["Makefile", "makefile", "GNUmakefile", "CMakeLists.txt", "compile_flags.txt", "compile_commands.json"];

/// The subproject `file` belongs to: the nearest folder above it, up to `root`, with a build
/// file, `compile_flags.txt`, `compile_commands.json` or `.myde/`; else `root`. Its make/CMake
/// runs there, and `build/` and `.myde/run.toml` live there.
pub fn subproject(file: &Path, root: &Path) -> PathBuf {
    let marked = |d: &Path| SUBPROJECT_MARKERS.iter().any(|m| d.join(m).is_file()) || d.join(".myde").is_dir();
    file.ancestors()
        .skip(1)
        .take_while(|d| d.starts_with(root))
        .find(|d| marked(d))
        .map_or_else(|| root.to_path_buf(), Path::to_path_buf)
}

/// The flags of a `compile_flags.txt` in `dir` that only steer headers, macros, language and
/// warnings (`-I`, `-isystem`, `-iquote`, `-D`, `-U`, `-std=`, `-W…`, `-pthread`); relative
/// include folders become absolute. Anything else is dropped: the file comes with a foreign
/// project, and `-wrapper` or `-fplugin=` would run its programs on opening a file.
pub fn safe_compile_flags(text: &str, dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    for l in text.lines().map(str::trim) {
        if let Some((opt, p)) = ["-isystem", "-iquote", "-I"]
            .iter()
            .find_map(|o| Some((*o, l.strip_prefix(o)?)))
            .filter(|(_, p)| !p.is_empty())
        {
            out.push(format!("{opt}{}", dir.join(p).display()));
        } else if ["-D", "-U", "-std="].iter().any(|o| l.starts_with(o) && l.len() > o.len())
            || ["-pthread", "-m32", "-m64", "-ansi", "-pedantic", "-pedantic-errors"].contains(&l)
            || (l.starts_with("-W") && !l.contains(',') && l.len() > 2)
        {
            out.push(l.to_string());
        }
    }
    out
}

/// True if `text` defines `main` at top level (comments and prototypes do not count).
pub fn has_main(text: &str) -> bool {
    scan(text).iter().any(|s| s.name == "main" && s.kind == SymKind::Function)
}

/// Names of `#include "…"` lines (angle brackets are system headers).
pub fn quoted_includes(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|l| {
            let l = l.trim_start().strip_prefix('#')?.trim_start().strip_prefix("include")?.trim_start();
            let rest = l.strip_prefix('"')?;
            Some(rest[..rest.find('"')?].to_string())
        })
        .collect()
}

/// Removes `.` and `..` lexically (the path need not exist).
fn normalize(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Sources {
    /// The main file first, then the others in discovery order.
    pub files: Vec<PathBuf>,
    /// `x.c` next to an included `x.h` that has its own `main()`: not built.
    pub skipped: Vec<PathBuf>,
}

/// Header and source extensions the automatic build follows (C).
pub const C_SOURCES: (&[&str], &[&str]) = (&["h"], &["c"]);
/// Header and source extensions the automatic build follows (C++).
pub const CPP_SOURCES: (&[&str], &[&str]) = (&["h", "hpp", "hh", "hxx"], &["cpp", "cc", "cxx"]);

/// File names of the header/source counterpart of `path`, best first (`list.c` → `list.h`;
/// `util.hpp` → `util.cpp`, `util.cc`, …). Empty for other files.
pub fn counterparts(path: &Path) -> Vec<String> {
    let (Some(stem), Some(ext)) =
        (path.file_stem().and_then(|s| s.to_str()), path.extension().and_then(|e| e.to_str()))
    else {
        return Vec::new();
    };
    let others: &[&str] = match ext {
        "c" => &["h"],
        "h" => &["c", "cpp", "cc", "cxx"],
        "cpp" | "cc" | "cxx" => &["h", "hpp", "hh", "hxx"],
        "hpp" | "hh" | "hxx" => &["cpp", "cc", "cxx"],
        _ => &[],
    };
    others.iter().map(|e| format!("{stem}.{e}")).collect()
}

/// Sources of the automatic build: `main` plus every `x.c` next to an included `x.h`,
/// transitively. Includes resolve relative to the including file, then to `root`.
/// `read` returns a file's text (open buffer or disk).
pub fn auto_sources(main: &Path, root: &Path, read: &dyn Fn(&Path) -> Option<String>) -> Sources {
    auto_sources_ext(main, root, read, C_SOURCES)
}

/// Like `auto_sources` with other extensions: an included header (`headers`) pulls in the first
/// file with its name and one of `sources` next to it.
pub fn auto_sources_ext(
    main: &Path,
    root: &Path,
    read: &dyn Fn(&Path) -> Option<String>,
    (headers, sources): (&[&str], &[&str]),
) -> Sources {
    let main = normalize(main);
    let mut out = Sources { files: vec![main.clone()], skipped: Vec::new() };
    let mut seen = vec![main.clone()];
    let mut queue = vec![main];
    let mut i = 0;
    while i < queue.len() && seen.len() < MAX_FILES {
        let f = queue[i].clone();
        i += 1;
        let Some(text) = read(&f) else { continue };
        let dir = f.parent().unwrap_or(root).to_path_buf();
        for inc in quoted_includes(&text) {
            let Some(h) = [dir.join(&inc), root.join(&inc)].iter().map(|p| normalize(p)).find(|p| p.is_file()) else {
                continue;
            };
            if seen.contains(&h) {
                continue;
            }
            seen.push(h.clone());
            queue.push(h.clone());
            let is_header = h.extension().and_then(|e| e.to_str()).is_some_and(|e| headers.contains(&e));
            let Some(c) = sources.iter().map(|e| h.with_extension(e)).find(|c| c.is_file()) else { continue };
            if is_header && !seen.contains(&c) {
                seen.push(c.clone());
                if read(&c).is_some_and(|t| has_main(&t)) {
                    out.skipped.push(c);
                } else {
                    out.files.push(c.clone());
                    queue.push(c);
                }
            }
        }
    }
    out
}

/// What Shift+F10 starts after the build steps.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Launch {
    /// A built program.
    Program(PathBuf),
    /// A command (interpreter, `cargo run`, `go run`).
    Command(Vec<String>),
}

/// Build steps and start of a file in a language besides C/C++ (Spec 11.2).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    pub steps: Vec<Vec<String>>,
    pub launch: Launch,
    /// Folder the steps and the command run in.
    pub cwd: PathBuf,
}

/// Folder of the nearest `name` above `file`, not leaving `root`.
fn project_dir(file: &Path, root: &Path, name: &str) -> Option<PathBuf> {
    file.ancestors().skip(1).take_while(|d| d.starts_with(root)).find(|d| d.join(name).is_file()).map(Path::to_path_buf)
}

/// Interpreter named in a shell script's `#!` line, if it is a shell.
fn shell_of(first_line: &str) -> Option<&str> {
    let mut words = first_line.strip_prefix("#!")?.split_whitespace();
    let mut prog = words.next()?.rsplit('/').next()?;
    if prog == "env" {
        prog = words.find(|w| !w.starts_with('-'))?;
    }
    ["sh", "bash", "zsh", "ksh", "dash"].contains(&prog).then_some(prog)
}

/// The SQLite database an SQL file runs against: `<name>.db` beside it, else the only database
/// file in its folder (`.db`, `.sqlite`, `.sqlite3`), else a fresh one in memory (a script that
/// creates its tables, fills and queries them).
pub fn sql_database(file: &Path) -> PathBuf {
    let own = file.with_extension("db");
    if own.is_file() {
        return own;
    }
    let is_db =
        |p: &Path| p.extension().and_then(|e| e.to_str()).is_some_and(|e| ["db", "sqlite", "sqlite3"].contains(&e));
    let found: Vec<PathBuf> = file
        .parent()
        .and_then(|d| std::fs::read_dir(d).ok())
        .map(|rd| rd.flatten().map(|e| e.path()).filter(|p| p.is_file() && is_db(p)).take(2).collect())
        .unwrap_or_default();
    match <[PathBuf; 1]>::try_from(found) {
        Ok([one]) => one,
        Err(_) => PathBuf::from(":memory:"),
    }
}

/// Database system an SQL file runs on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SqlEngine {
    /// sqlite3 with this database file (or `:memory:`).
    Sqlite(PathBuf),
    /// psql with this database (empty: psql's default, the user's name).
    Postgres(String),
}

/// The engine for `file`: a comment in its first five lines picks it (`-- postgres`,
/// `-- postgres: uni`, `-- psql: uni`, `-- sqlite`, `-- sqlite: daten.db`), else `engine` of the
/// settings (`postgres`/`postgresql`/`psql`, anything else SQLite) with its `database`.
pub fn sql_engine(file: &Path, text: &str, engine: &str, database: &str) -> SqlEngine {
    let directive = text.lines().take(5).find_map(|l| {
        let c = l.trim().strip_prefix("--")?.trim();
        let (name, arg) = c.split_once(':').map_or((c, ""), |(n, a)| (n.trim(), a.trim()));
        let name = name.to_ascii_lowercase();
        ["postgres", "postgresql", "psql", "sqlite", "sqlite3"]
            .contains(&name.as_str())
            .then(|| (name, arg.to_string()))
    });
    let (name, db) = directive.unwrap_or_else(|| (engine.to_ascii_lowercase(), database.to_string()));
    if ["postgres", "postgresql", "psql"].contains(&name.as_str()) {
        return SqlEngine::Postgres(db);
    }
    let dir = file.parent().unwrap_or(Path::new("."));
    match db.as_str() {
        "" => SqlEngine::Sqlite(sql_database(file)),
        ":memory:" => SqlEngine::Sqlite(PathBuf::from(":memory:")),
        d => SqlEngine::Sqlite(dir.join(d)),
    }
}

/// `file` run by `engine`: sqlite3 stops at the first error, psql too (`ON_ERROR_STOP`), without
/// `~/.psqlrc` and pager (the Run window is a terminal).
pub fn sql_plan(file: &Path, root: &Path, engine: &SqlEngine) -> Plan {
    let f = file.display().to_string();
    let argv = match engine {
        SqlEngine::Sqlite(db) => vec![
            "sqlite3".into(),
            "-bail".into(),
            "-header".into(),
            "-column".into(),
            db.display().to_string(),
            // Double quotes: sqlite3 takes `\` escapes only there, a `'` in the path (Peter's
            // Übung.sql) would end a single-quoted argument.
            format!(".read \"{}\"", f.replace('\\', "\\\\").replace('"', "\\\"")),
        ],
        SqlEngine::Postgres(db) => {
            let mut v: Vec<String> =
                ["psql", "-X", "-v", "ON_ERROR_STOP=1", "-P", "pager=off"].map(String::from).to_vec();
            if !db.is_empty() {
                v.extend(["-d".into(), db.clone()]);
            }
            v.extend(["-f".into(), f]);
            v
        }
    };
    Plan { steps: Vec::new(), launch: Launch::Command(argv), cwd: file.parent().unwrap_or(root).to_path_buf() }
}

/// How to run `file` of language `lang` (its id); `None` for C, C++ and languages without a run.
pub fn language_plan(lang: &str, file: &Path, root: &Path, first_line: &str) -> Option<Plan> {
    let dir = file.parent().unwrap_or(root).to_path_buf();
    let f = file.display().to_string();
    let strings = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<String>>();
    let script = |interpreter: &str| Plan {
        steps: Vec::new(),
        launch: Launch::Command(vec![interpreter.into(), f.clone()]),
        cwd: dir.clone(),
    };
    let stem = file.file_stem().map_or_else(|| "main".into(), |s| s.to_string_lossy().into_owned());
    match lang {
        "python" => Some(script("python3")),
        "javascript" | "typescript" => Some(script("node")),
        "java" => Some(script("java")),
        "shellscript" => Some(script(shell_of(first_line).unwrap_or("bash"))),
        // sqlite3 against a database beside it; PostgreSQL: `sql_engine` and `sql_plan`.
        "sql" => Some(sql_plan(file, root, &SqlEngine::Sqlite(sql_database(file)))),
        "go" => Some(match project_dir(file, root, "go.mod") {
            Some(_) => Plan { steps: Vec::new(), launch: Launch::Command(strings(&["go", "run", "."])), cwd: dir },
            None => Plan { steps: Vec::new(), launch: Launch::Command(vec!["go".into(), "run".into(), f]), cwd: dir },
        }),
        "rust" => Some(match project_dir(file, root, "Cargo.toml") {
            Some(cargo) => {
                let mut run = strings(&["cargo", "run", "-q"]);
                if dir.ends_with("src/bin") {
                    run.extend(["--bin".into(), stem]);
                }
                Plan { steps: vec![strings(&["cargo", "build"])], launch: Launch::Command(run), cwd: cargo }
            }
            None => {
                let rel = file.strip_prefix(root).unwrap_or(file).display().to_string();
                let rel = if rel.starts_with('-') { format!("./{rel}") } else { rel };
                let out = format!("build/{stem}");
                Plan {
                    steps: vec![vec!["rustc".into(), "-g".into(), rel, "-o".into(), out.clone()]],
                    launch: Launch::Program(root.join(out)),
                    cwd: root.to_path_buf(),
                }
            }
        }),
        _ => None,
    }
}

/// Node from 23.6 runs TypeScript itself, from 22.6 with a flag.
const NODE_STRIPS_TYPES: (u32, u32) = (23, 6);
const NODE_STRIPS_WITH_FLAG: (u32, u32) = (22, 6);

/// How to run TypeScript `file` with Node `node` (major, minor; `None`: unknown) and `tsc` there
/// or not: Node itself when it can, else `tsc` into `build/ts/` first (Debian 13 has Node 20;
/// apt: node-typescript), else plain `node` (its error says what is wrong).
pub fn typescript_plan(file: &Path, node: Option<(u32, u32)>, tsc: bool) -> Plan {
    let dir = file.parent().unwrap_or(Path::new(".")).to_path_buf();
    let f = file.display().to_string();
    let node_with = |args: &[&str]| {
        let mut v: Vec<String> = vec!["node".into()];
        v.extend(args.iter().map(|a| a.to_string()));
        v
    };
    let new_node = node.is_some_and(|v| v >= NODE_STRIPS_TYPES);
    let flag_node = node.is_some_and(|v| v >= NODE_STRIPS_WITH_FLAG);
    if new_node || (!tsc && !flag_node) {
        return Plan { steps: Vec::new(), launch: Launch::Command(node_with(&[&f])), cwd: dir };
    }
    if flag_node {
        return Plan {
            steps: Vec::new(),
            launch: Launch::Command(node_with(&["--experimental-strip-types", &f])),
            cwd: dir,
        };
    }
    let name = file.file_name().map_or_else(|| f.clone(), |n| n.to_string_lossy().into_owned());
    // A file named `-x.ts` must stay a file name for tsc.
    let name = if name.starts_with('-') { format!("./{name}") } else { name };
    let stem = file.file_stem().map_or_else(|| "main".into(), |s| s.to_string_lossy().into_owned());
    let step = [
        "tsc",
        "--outDir",
        "build/ts",
        "--rootDir",
        ".",
        "--module",
        "nodenext",
        "--target",
        "es2022",
        "--skipLibCheck",
        "--pretty",
        "false",
    ];
    let mut step: Vec<String> = step.iter().map(|s| s.to_string()).collect();
    step.push(name);
    Plan { steps: vec![step], launch: Launch::Command(node_with(&[&format!("build/ts/{stem}.js")])), cwd: dir }
}

/// `node --version` output ("v20.19.2") as (major, minor).
pub fn node_version(text: &str) -> Option<(u32, u32)> {
    let mut it = text.trim().trim_start_matches('v').split('.');
    Some((it.next()?.parse().ok()?, it.next()?.parse().ok()?))
}

/// `cc cflags… files… -o build/<main> ldflags…` with paths relative to `root`; also returns the
/// absolute program path.
pub fn auto_command(
    cc: &str,
    cflags: &[String],
    ldflags: &[String],
    files: &[PathBuf],
    root: &Path,
) -> (Vec<String>, PathBuf) {
    // A file named `-fplugin=….c` must stay a file name, not become a compiler option.
    let rel = |p: &Path| {
        let r = p.strip_prefix(root).unwrap_or(p).display().to_string();
        if r.starts_with('-') { format!("./{r}") } else { r }
    };
    let stem =
        files.first().and_then(|f| f.file_stem()).map_or_else(|| "a.out".into(), |s| s.to_string_lossy().into_owned());
    let out = root.join("build").join(stem);
    let mut argv = vec![cc.to_string()];
    argv.extend(cflags.iter().cloned());
    argv.extend(files.iter().map(|f| rel(f)));
    argv.push("-o".into());
    argv.push(rel(&out));
    argv.extend(ldflags.iter().cloned());
    (argv, out)
}

/// Executable ELF files below `dir` (at most `depth` folders deep, no hidden folders, no
/// `CMakeFiles`, no symlinks), newest first.
pub fn programs(dir: &Path, depth: usize) -> Vec<PathBuf> {
    let mut out = Vec::new();
    collect_programs(dir, depth, &mut out);
    out.sort_by_key(|p| (std::cmp::Reverse(p.metadata().and_then(|m| m.modified()).ok()), p.clone()));
    out
}

fn collect_programs(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let Ok(ft) = e.file_type() else { continue };
        let name = e.file_name();
        let name = name.to_string_lossy();
        let p = e.path();
        if ft.is_dir() {
            if depth > 0 && !name.starts_with('.') && name != "CMakeFiles" {
                collect_programs(&p, depth - 1, out);
            }
        } else if ft.is_file() && is_program(&p) {
            out.push(p);
        }
    }
}

fn is_program(p: &Path) -> bool {
    let exec = p.metadata().is_ok_and(|m| m.permissions().mode() & 0o111 != 0);
    let mut magic = [0u8; 4];
    exec && std::fs::File::open(p).and_then(|mut f| f.read_exact(&mut magic)).is_ok() && magic == *b"\x7fELF"
}

#[derive(Debug, PartialEq, Eq)]
pub enum Choice {
    One(PathBuf),
    Ask(Vec<PathBuf>),
    Nothing,
}

/// The program named like the current file, the only one, or a question.
pub fn choose(mut cands: Vec<PathBuf>, stem: Option<&str>) -> Choice {
    if let Some(stem) = stem {
        if let Some(p) = cands.iter().find(|p| p.file_name().and_then(|n| n.to_str()) == Some(stem)) {
            return Choice::One(p.clone());
        }
    }
    match cands.len() {
        0 => Choice::Nothing,
        1 => Choice::One(cands.remove(0)),
        _ => Choice::Ask(cands),
    }
}

/// Result line of a finished program and whether it is an error.
pub fn exit_text(code: Option<i32>, signal: Option<i32>) -> (String, bool) {
    match (code, signal) {
        (Some(0), _) => ("Prozess beendet mit Code 0".into(), false),
        (Some(c), _) => (format!("Prozess beendet mit Code {c}"), true),
        (None, Some(s)) => (format!("Prozess beendet durch Signal {s} ({})", signal_name(s)), true),
        (None, None) => ("Prozess beendet".into(), true),
    }
}

pub fn signal_name(s: i32) -> &'static str {
    match s {
        2 => "Interrupt",
        4 => "Illegal instruction",
        6 => "Aborted",
        8 => "Floating point exception",
        9 => "Killed",
        11 => "Segmentation fault",
        13 => "Broken pipe",
        15 => "Terminated",
        _ => "unbekannt",
    }
}

/// Message for a build tool that is not installed, with its Debian package.
pub fn missing_tool(cmd: &str) -> String {
    let pkg = match cmd {
        "cc" | "gcc" => "gcc",
        "c++" => "g++",
        "go" => "golang-go",
        "node" => "nodejs",
        "java" | "javac" => "default-jdk",
        "psql" => "postgresql-client",
        other => other,
    };
    format!("{cmd} nicht gefunden (sudo apt install {pkg})")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sql_engine_from_a_comment_or_the_settings() {
        let f = Path::new("/p/a.sql");
        assert_eq!(sql_engine(f, "select 1;", "sqlite", ""), SqlEngine::Sqlite(sql_database(f)));
        assert_eq!(sql_engine(f, "select 1;", "postgres", "uni"), SqlEngine::Postgres("uni".into()));
        assert_eq!(
            sql_engine(f, "-- Aufgabe 3\n-- PostgreSQL: kurs\nselect 1;", "sqlite", ""),
            SqlEngine::Postgres("kurs".into())
        );
        assert_eq!(sql_engine(f, "-- psql\n", "sqlite", "x"), SqlEngine::Postgres(String::new()));
        assert_eq!(sql_engine(f, "-- sqlite: daten.db\n", "postgres", "uni"), SqlEngine::Sqlite("/p/daten.db".into()));
        assert_eq!(sql_engine(f, "-- sqlite: :memory:", "postgres", ""), SqlEngine::Sqlite(":memory:".into()));
        assert_eq!(
            sql_engine(f, "-- sqlite ist schön\n", "postgres", "u"),
            SqlEngine::Postgres("u".into()),
            "only a bare name"
        );
        let Launch::Command(c) = sql_plan(f, Path::new("/p"), &SqlEngine::Postgres("uni".into())).launch else {
            panic!()
        };
        assert_eq!(c, ["psql", "-X", "-v", "ON_ERROR_STOP=1", "-P", "pager=off", "-d", "uni", "-f", "/p/a.sql"]);
        assert_eq!(missing_tool("psql"), "psql nicht gefunden (sudo apt install postgresql-client)");
    }

    #[test]
    fn counterparts_of_headers_and_sources() {
        assert_eq!(counterparts(Path::new("src/list.c")), vec!["list.h"]);
        assert_eq!(counterparts(Path::new("list.h")), vec!["list.c", "list.cpp", "list.cc", "list.cxx"]);
        assert_eq!(counterparts(Path::new("a/util.cc")), vec!["util.h", "util.hpp", "util.hh", "util.hxx"]);
        assert_eq!(counterparts(Path::new("util.hpp")), vec!["util.cpp", "util.cc", "util.cxx"]);
        assert!(counterparts(Path::new("notes.md")).is_empty());
        assert!(counterparts(Path::new("Makefile")).is_empty());
    }
    use std::fs;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("myde-build-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn disk(p: &Path) -> Option<String> {
        fs::read_to_string(p).ok()
    }

    fn elf(p: &Path, exec: bool) {
        fs::write(p, b"\x7fELF rest").unwrap();
        fs::set_permissions(p, fs::Permissions::from_mode(if exec { 0o755 } else { 0o644 })).unwrap();
    }

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn sql_runs_with_sqlite3_against_the_database_beside_it() {
        let d = tmp("sql");
        let f = d.join("abfrage.sql");
        let run = |f: &Path| match language_plan("sql", f, &d, "").unwrap().launch {
            Launch::Command(c) => c,
            other => panic!("{other:?}"),
        };
        let c = run(&f);
        assert_eq!(c[0], "sqlite3");
        assert_eq!(c[4], ":memory:", "no database: a fresh one");
        assert_eq!(c[5], format!(".read \"{}\"", f.display()));
        fs::write(d.join("uni.db"), "").unwrap();
        assert_eq!(run(&f)[4], d.join("uni.db").display().to_string(), "the only database in the folder");
        fs::write(d.join("zweite.sqlite"), "").unwrap();
        assert_eq!(run(&f)[4], ":memory:", "two databases: none guessed");
        fs::write(d.join("abfrage.db"), "").unwrap();
        assert_eq!(run(&f)[4], d.join("abfrage.db").display().to_string(), "the one named like the file");
    }

    #[test]
    fn typescript_runs_with_node_itself_or_tsc_first() {
        let f = Path::new("/p/src/a.ts");
        let cmd = |p: &Plan| match &p.launch {
            Launch::Command(c) => c.clone(),
            Launch::Program(_) => panic!("command expected"),
        };
        let new = typescript_plan(f, Some((23, 6)), true);
        assert_eq!((cmd(&new), new.steps.len()), (s(&["node", "/p/src/a.ts"]), 0));
        let flag = typescript_plan(f, Some((22, 18)), true);
        assert_eq!(cmd(&flag), s(&["node", "--experimental-strip-types", "/p/src/a.ts"]));
        let old = typescript_plan(f, Some((20, 19)), true);
        assert_eq!(old.cwd, Path::new("/p/src"));
        assert_eq!(old.steps[0].first().map(String::as_str), Some("tsc"));
        assert_eq!(old.steps[0].last().map(String::as_str), Some("a.ts"));
        assert_eq!(cmd(&old), s(&["node", "build/ts/a.js"]));
        // Without tsc: node, whose error names the problem.
        assert_eq!(cmd(&typescript_plan(f, Some((20, 19)), false)), s(&["node", "/p/src/a.ts"]));
        assert_eq!(cmd(&typescript_plan(f, None, false)), s(&["node", "/p/src/a.ts"]));
        assert_eq!(typescript_plan(Path::new("/p/-x.ts"), Some((20, 1)), true).steps[0].last().unwrap(), "./-x.ts");
        assert_eq!(node_version("v20.19.2\n"), Some((20, 19)));
        assert_eq!(node_version("garbage"), None);
    }

    #[test]
    fn scripts_run_with_their_interpreter() {
        let d = tmp("plans");
        let f = d.join("x.py");
        let p = language_plan("python", &f, &d, "").unwrap();
        assert_eq!(
            (p.steps.len(), &p.launch, &p.cwd),
            (0, &Launch::Command(s(&["python3", &f.display().to_string()])), &d)
        );
        let sh = d.join("t.sh");
        assert_eq!(
            language_plan("shellscript", &sh, &d, "#!/bin/sh").unwrap().launch,
            Launch::Command(s(&["sh", &sh.display().to_string()]))
        );
        assert_eq!(
            language_plan("shellscript", &sh, &d, "echo").unwrap().launch,
            Launch::Command(s(&["bash", &sh.display().to_string()]))
        );
        let js = d.join("a.ts");
        assert_eq!(
            language_plan("typescript", &js, &d, "").unwrap().launch,
            Launch::Command(s(&["node", &js.display().to_string()]))
        );
        let java = d.join("Main.java");
        assert_eq!(
            language_plan("java", &java, &d, "").unwrap().launch,
            Launch::Command(s(&["java", &java.display().to_string()]))
        );
        assert_eq!(language_plan("markdown", &d.join("a.md"), &d, ""), None);
    }

    #[test]
    fn rust_with_and_without_cargo() {
        let d = tmp("rust-plans");
        fs::create_dir_all(d.join("crate/src/bin")).unwrap();
        fs::write(d.join("crate/Cargo.toml"), "[package]\n").unwrap();
        let p = language_plan("rust", &d.join("crate/src/main.rs"), &d, "").unwrap();
        assert_eq!(
            (p.steps, p.launch, p.cwd),
            (vec![s(&["cargo", "build"])], Launch::Command(s(&["cargo", "run", "-q"])), d.join("crate"))
        );
        let b = language_plan("rust", &d.join("crate/src/bin/tool.rs"), &d, "").unwrap();
        assert_eq!(b.launch, Launch::Command(s(&["cargo", "run", "-q", "--bin", "tool"])));
        let single = language_plan("rust", &d.join("hello.rs"), &d, "").unwrap();
        assert_eq!(single.steps, vec![s(&["rustc", "-g", "hello.rs", "-o", "build/hello"])]);
        assert_eq!(single.launch, Launch::Program(d.join("build/hello")));
    }

    #[test]
    fn go_module_or_single_file() {
        let d = tmp("go-plans");
        fs::create_dir_all(d.join("m/cmd")).unwrap();
        fs::write(d.join("m/go.mod"), "module m\n").unwrap();
        let p = language_plan("go", &d.join("m/cmd/main.go"), &d, "").unwrap();
        assert_eq!((p.launch, p.cwd), (Launch::Command(s(&["go", "run", "."])), d.join("m/cmd")));
        let f = d.join("x.go");
        assert_eq!(
            language_plan("go", &f, &d, "").unwrap().launch,
            Launch::Command(s(&["go", "run", &f.display().to_string()]))
        );
    }

    #[test]
    fn cpp_sources_follow_headers_to_cpp_files() {
        let d = tmp("cpp-sources");
        fs::write(d.join("main.cpp"), "#include \"list.hpp\"\nint main() {}\n").unwrap();
        fs::write(d.join("list.hpp"), "").unwrap();
        fs::write(d.join("list.cpp"), "int f() { return 1; }\n").unwrap();
        let src = auto_sources_ext(&d.join("main.cpp"), &d, &disk, CPP_SOURCES);
        assert_eq!(src.files, vec![d.join("main.cpp"), d.join("list.cpp")]);
    }

    #[test]
    fn missing_tools_name_their_debian_package() {
        assert!(missing_tool("python3").contains("apt install python3"));
        assert!(missing_tool("go").contains("apt install golang-go"));
        assert!(missing_tool("node").contains("apt install nodejs"));
        assert!(missing_tool("java").contains("apt install default-jdk"));
        assert!(missing_tool("cargo").contains("apt install cargo"));
    }

    #[test]
    fn safe_compile_flags_keep_headers_and_macros_only() {
        let text = "-Wall\n-I.\n-Iinclude\n-I/usr/include/gtk-4.0\n-isystem/opt/x\n-DDEBUG=1\n-std=c11\n\
                    -pthread\n-wrapper\nevil\n-fplugin=./x.so\n-Wp,-x\n-Wl,-rpath\n-I\n-D\n-o\n/tmp/x\n";
        assert_eq!(
            safe_compile_flags(text, Path::new("/p/gtk")),
            [
                "-Wall",
                "-I/p/gtk/.",
                "-I/p/gtk/include",
                "-I/usr/include/gtk-4.0",
                "-isystem/opt/x",
                "-DDEBUG=1",
                "-std=c11",
                "-pthread"
            ]
        );
    }

    #[test]
    fn subproject_is_the_nearest_marked_folder_inside_root() {
        let d = tmp("subproject");
        fs::create_dir_all(d.join("gtk/src")).unwrap();
        fs::create_dir_all(d.join("plain/deep")).unwrap();
        fs::create_dir_all(d.join("conf/.myde")).unwrap();
        fs::write(d.join("gtk/Makefile"), "").unwrap();
        assert_eq!(subproject(&d.join("gtk/src/main.c"), &d), d.join("gtk"));
        assert_eq!(subproject(&d.join("gtk/main.c"), &d), d.join("gtk"));
        assert_eq!(subproject(&d.join("plain/deep/main.c"), &d), d, "no marker: the root");
        assert_eq!(subproject(&d.join("conf/main.c"), &d), d.join("conf"), ".myde/ marks one");
        fs::write(d.join("plain/compile_flags.txt"), "").unwrap();
        assert_eq!(subproject(&d.join("plain/deep/main.c"), &d), d.join("plain"));
        // Never above the root, even when a folder there has a Makefile.
        fs::write(d.join("Makefile"), "").unwrap();
        assert_eq!(subproject(&d.join("conf/main.c"), &d.join("conf")), d.join("conf"));
        assert_eq!(subproject(Path::new("/elsewhere/x.c"), &d), d, "outside: the root");
    }

    #[test]
    fn detect_prefers_make_then_cmake() {
        let d = tmp("detect");
        assert_eq!(detect(&d), Kind::Auto);
        fs::write(d.join("CMakeLists.txt"), "").unwrap();
        assert_eq!(detect(&d), Kind::CMake);
        fs::write(d.join("GNUmakefile"), "").unwrap();
        assert_eq!(detect(&d), Kind::Make);
    }

    #[test]
    fn main_and_quoted_includes() {
        assert!(has_main("int main(int argc, char **argv)\n{\n    return 0;\n}\n"));
        assert!(!has_main("int main(void);\n// int main(void) {}\n"));
        let t = "#include \"a.h\"\n  #  include \"sub/b.h\"\n#include <stdio.h>\n#include \"kaputt\n";
        assert_eq!(quoted_includes(t), vec!["a.h".to_string(), "sub/b.h".to_string()]);
    }

    #[test]
    fn auto_sources_follow_headers_and_skip_other_mains() {
        let d = tmp("auto");
        fs::create_dir_all(d.join("util")).unwrap();
        let w = |p: &str, t: &str| fs::write(d.join(p), t).unwrap();
        w(
            "main.c",
            "#include \"liste.h\"\n#include \"util/u.h\"\n#include \"aufgabe2.h\"\n#include \"fehlt.h\"\nint main(void) { return 0; }\n",
        );
        w("liste.h", "#include \"knoten.h\"\nint laenge(void);\n");
        w("liste.c", "#include \"liste.h\"\nint laenge(void) { return 0; }\n");
        w("knoten.h", "#include \"liste.h\"\n");
        w("knoten.c", "int k;\n");
        w("util/u.h", "#include \"../liste.h\"\n");
        w("util/u.c", "int u;\n");
        w("aufgabe2.h", "");
        w("aufgabe2.c", "int main(void) { return 2; }\n");
        w("frei.c", "int frei;\n");
        let s = auto_sources(&d.join("main.c"), &d, &disk);
        let names: Vec<String> = s.files.iter().map(|p| p.strip_prefix(&d).unwrap().display().to_string()).collect();
        assert_eq!(names, ["main.c", "liste.c", "util/u.c", "knoten.c"]);
        assert_eq!(s.skipped, vec![d.join("aufgabe2.c")]);
    }

    #[test]
    fn includes_resolve_relative_to_the_root_too() {
        let d = tmp("rootinc");
        fs::create_dir_all(d.join("sub")).unwrap();
        fs::write(d.join("sub/x.c"), "#include \"common.h\"\nint main(void) { return 0; }\n").unwrap();
        fs::write(d.join("common.h"), "").unwrap();
        fs::write(d.join("common.c"), "int c;\n").unwrap();
        let s = auto_sources(&d.join("sub/x.c"), &d, &disk);
        assert_eq!(s.files, vec![d.join("sub/x.c"), d.join("common.c")]);
    }

    #[test]
    fn programs_are_executable_elf_files_newest_first() {
        let d = tmp("programs");
        fs::create_dir_all(d.join("bin/deep/deeper/deepest")).unwrap();
        fs::create_dir_all(d.join(".git")).unwrap();
        fs::create_dir_all(d.join("CMakeFiles")).unwrap();
        elf(&d.join("alt"), true);
        elf(&d.join("bin/neu"), true);
        elf(&d.join("x.o"), false);
        elf(&d.join(".git/versteckt"), true);
        elf(&d.join("CMakeFiles/probe"), true);
        elf(&d.join("bin/deep/deeper/deepest/zu_tief"), true);
        fs::write(d.join("skript.sh"), "#!/bin/sh\n").unwrap();
        fs::set_permissions(d.join("skript.sh"), fs::Permissions::from_mode(0o755)).unwrap();
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
        fs::File::options().write(true).open(d.join("alt")).unwrap().set_modified(old).unwrap();
        assert_eq!(programs(&d, 3), vec![d.join("bin/neu"), d.join("alt")]);
    }

    #[test]
    fn choose_by_name_single_or_ask() {
        let a = PathBuf::from("/p/aufgabe1");
        let b = PathBuf::from("/p/aufgabe2");
        assert_eq!(choose(vec![a.clone(), b.clone()], Some("aufgabe2")), Choice::One(b.clone()));
        assert_eq!(choose(vec![a.clone()], Some("main")), Choice::One(a.clone()));
        assert_eq!(choose(vec![a.clone(), b.clone()], None), Choice::Ask(vec![a, b]));
        assert_eq!(choose(Vec::new(), Some("x")), Choice::Nothing);
    }

    #[test]
    fn auto_command_and_texts() {
        let root = Path::new("/p");
        let files = [root.join("aufgabe1.c"), root.join("lib/liste.c")];
        let (argv, out) = auto_command("gcc", &["-Wall".into(), "-O3".into()], &["-lm".into()], &files, root);
        assert_eq!(argv.join(" "), "gcc -Wall -O3 aufgabe1.c lib/liste.c -o build/aufgabe1 -lm");
        assert_eq!(out, root.join("build/aufgabe1"));
        let odd = [root.join("-fplugin=x.c"), root.join("-wrapper/y.c")];
        let (argv, out) = auto_command("gcc", &[], &[], &odd, root);
        assert_eq!(argv.join(" "), "gcc ./-fplugin=x.c ./-wrapper/y.c -o build/-fplugin=x", "no option injection");
        assert_eq!(out, root.join("build/-fplugin=x"));
        assert_eq!(exit_text(Some(0), None), ("Prozess beendet mit Code 0".into(), false));
        assert_eq!(exit_text(Some(3), None), ("Prozess beendet mit Code 3".into(), true));
        assert_eq!(exit_text(None, Some(11)), ("Prozess beendet durch Signal 11 (Segmentation fault)".into(), true));
        assert_eq!(missing_tool("gcc"), "gcc nicht gefunden (sudo apt install gcc)");
        assert_eq!(missing_tool("cc"), "cc nicht gefunden (sudo apt install gcc)");
    }
}

#[cfg(test)]
mod qa_tests {
    use super::*;

    fn read_arg(file: &Path) -> String {
        match sql_plan(file, Path::new("/"), &SqlEngine::Sqlite(PathBuf::from(":memory:"))).launch {
            Launch::Command(c) => c[5].clone(),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn sql_files_with_quotes_or_backslashes_in_the_path_run() {
        let d = std::env::temp_dir().join(format!("myde-qa-sql-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        for (i, name) in ["it's.sql", "a\\b\"c.sql", "plain.sql"].iter().enumerate() {
            let f = d.join(name);
            std::fs::write(&f, format!("select {i} + 40;\n")).unwrap();
            let arg = read_arg(&f);
            assert!(arg.starts_with(".read \""), "{arg}");
            if !crate::paths::on_path("sqlite3") {
                continue;
            }
            let out = std::process::Command::new("sqlite3").args(["-bail", ":memory:", &arg]).output().unwrap();
            assert!(out.status.success(), "{name}: {}", String::from_utf8_lossy(&out.stderr));
            assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), (i + 40).to_string(), "{name}");
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn sqlite_reads_files_with_quotes_and_backslashes_in_their_name() {
        // sqlite3 ends a '…' argument at the next quote; in "…" it resolves \\ and \".
        let f = Path::new("/p/it's \"x\" a\\b.sql");
        let Launch::Command(c) = sql_plan(f, Path::new("/p"), &SqlEngine::Sqlite(":memory:".into())).launch else {
            panic!()
        };
        assert_eq!(c[5], r#".read "/p/it's \"x\" a\\b.sql""#);
    }
}
