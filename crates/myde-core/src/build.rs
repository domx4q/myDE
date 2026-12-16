//! What Shift+F10 builds and runs (Spec 7.3): make, CMake or the automatic gcc build that
//! follows `#include "x.h"` to the `x.c` next to it.

use crate::symbols::{SymKind, scan};
use regex::Regex;
use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;
use std::time::SystemTime;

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

/// Interpreter named in a shell script's `#!` line with its options (`#!/bin/bash -e`), if it is
/// a shell.
fn shell_of(first_line: &str) -> Option<Vec<String>> {
    let mut words = first_line.strip_prefix("#!")?.split_whitespace().take_while(|w| !w.starts_with('#'));
    let mut prog = words.next()?.rsplit('/').next()?;
    if prog == "env" {
        prog = words.find(|w| !w.starts_with('-'))?;
    }
    let shell = ["sh", "bash", "zsh", "ksh", "dash"].contains(&prog);
    shell.then(|| std::iter::once(prog).chain(words).map(String::from).collect())
}

/// Text of a source beside the started file; `None` for what is no regular file or too large.
fn source_text(p: &Path) -> Option<String> {
    // Below 4 MiB, as before the switch to read_text (whose limit is inclusive).
    crate::fileio::read_text(p, (1 << 22) - 1).ok()
}

/// The other files of `file`'s folder with its extension, sorted, with their text.
fn siblings(file: &Path) -> Vec<(PathBuf, String)> {
    let mut out: Vec<(PathBuf, String)> = file
        .parent()
        .and_then(|d| std::fs::read_dir(d).ok())
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p != file && p.extension() == file.extension())
        .take(MAX_FILES)
        .filter_map(|p| source_text(&p).map(|t| (p, t)))
        .collect();
    out.sort();
    out
}

/// Programs of the Cargo package in `dir`: its name and (option, name, path) of every `[[bin]]`
/// and `[[example]]`.
fn cargo_bins(dir: &Path) -> (Option<String>, Vec<(&'static str, String, String)>) {
    let text = source_text(&dir.join("Cargo.toml")).unwrap_or_default();
    let mut package = None;
    let mut bins: Vec<(&str, String, String)> = Vec::new();
    let mut table = "";
    for l in text.lines().map(str::trim) {
        if l.starts_with('[') {
            table = l.split('#').next().unwrap_or(l).trim();
            match table {
                "[[bin]]" => bins.push(("--bin", String::new(), String::new())),
                "[[example]]" => bins.push(("--example", String::new(), String::new())),
                _ => {}
            }
            continue;
        }
        let Some((key, value)) = l.split_once('=') else { continue };
        let Some(value) = value.split(['"', '\'']).nth(1).map(str::to_string) else { continue };
        match (table, key.trim(), bins.last_mut()) {
            ("[package]", "name", _) => package = Some(value),
            ("[[bin]]" | "[[example]]", "name", Some(b)) => b.1 = value,
            ("[[bin]]" | "[[example]]", "path", Some(b)) => b.2 = value.trim_start_matches("./").to_string(),
            _ => {}
        }
    }
    (package, bins)
}

/// `--bin x` or `--example x` for the program `file` of the package in `dir` belongs to; empty
/// when the package has only one (or Cargo knows better). Cargo refuses `cargo run` for a package
/// with several programs, and an unfinished one must not keep the others from starting.
fn cargo_program(file: &Path, dir: &Path) -> Vec<String> {
    let rel = file.strip_prefix(dir).unwrap_or(file);
    let flag = |f: &str, name: String| vec![f.to_string(), name];
    let (package, bins) = cargo_bins(dir);
    if let Some(b) = bins.iter().find(|b| !b.1.is_empty() && Path::new(&b.2) == rel) {
        return flag(b.0, b.1.clone());
    }
    // `src/bin/x.rs`, or any file below `src/bin/x/` with a `main.rs`.
    for (folder, option) in [("src/bin", "--bin"), ("examples", "--example")] {
        let Some(first) = rel.strip_prefix(folder).ok().and_then(|r| r.components().next()) else { continue };
        let entry = dir.join(folder).join(first);
        if entry.join("main.rs").is_file() || entry == file {
            return entry.file_stem().map(|n| flag(option, n.to_string_lossy().into_owned())).unwrap_or_default();
        }
    }
    let several = bins.iter().any(|b| b.0 == "--bin") || dir.join("src/bin").is_dir();
    match package {
        Some(p) if several && rel == Path::new("src/main.rs") => flag("--bin", p),
        _ => Vec::new(),
    }
}

/// `text` of a Go or Java source without comments and strings.
fn code(text: &str) -> String {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r#"(?s)/\*.*?\*/|//[^\n]*|`[^`]*`|"(?:[^"\\\n]|\\.)*"|'(?:[^'\\\n]|\\.)*'"#).expect("valid regex")
    });
    re.replace_all(text, "").into_owned()
}

/// Whether `code` contains `word` as a whole word.
fn has_word(code: &str, word: &str) -> bool {
    code.split(|c: char| !c.is_alphanumeric() && c != '_').any(|w| w == word)
}

/// Top-level names of a Go source: those it declares, and the types it adds methods to.
fn go_names(code: &str) -> (Vec<&str>, Vec<&str>) {
    fn ident(s: &str) -> &str {
        s.split(|c: char| !c.is_alphanumeric() && c != '_').next().unwrap_or("")
    }
    let (mut names, mut types) = (Vec::new(), Vec::new());
    let mut block = false;
    for l in code.lines() {
        if block {
            block = !l.starts_with(')');
            names.push(ident(l.strip_prefix('\t').unwrap_or("")));
        } else if let Some(r) = l.strip_prefix("func (") {
            let receiver = r.split([')', '[']).next().unwrap_or("");
            types.push(receiver.rsplit([' ', '*']).next().unwrap_or(""));
        } else if let Some(r) = l.strip_prefix("func ") {
            names.push(ident(r));
        } else if let Some(r) = ["type ", "var ", "const "].iter().find_map(|k| l.strip_prefix(k)) {
            block = r.starts_with('(');
            names.push(ident(r));
        }
    }
    names.retain(|n| !["", "_", "main", "init"].contains(n));
    (names, types)
}

/// Whether a Go file's name binds it to another system (`main_windows.go`, `x_darwin_arm64.go`).
fn go_elsewhere(file: &Path) -> bool {
    const OTHER: [&str; 12] = [
        "windows",
        "darwin",
        "freebsd",
        "netbsd",
        "openbsd",
        "dragonfly",
        "solaris",
        "plan9",
        "android",
        "ios",
        "js",
        "wasip1",
    ];
    let arch = [("x86_64", "amd64"), ("aarch64", "arm64"), ("x86", "386"), ("arm", "arm"), ("", "wasm")];
    let stem = file.file_stem().unwrap_or_default().to_string_lossy();
    stem.split('_')
        .skip(1)
        .collect::<Vec<_>>()
        .iter()
        .rev()
        .take(2)
        .any(|p| OTHER.contains(p) || arch.iter().any(|(host, name)| name == p && *host != std::env::consts::ARCH))
}

/// Go files started by name: `file` and the files of its folder it needs (same package, no
/// `main()`). `None`: `go run .` takes the whole folder, as `module` allows while no other file
/// has a `main()` (exercises side by side: `main redeclared`).
fn go_files(file: &Path, module: bool) -> Option<Vec<String>> {
    let has_main = |t: &str| t.lines().any(|l| l.starts_with("func main("));
    let in_main = |t: &str| t.lines().any(|l| l.trim_end() == "package main");
    let own = code(&source_text(file).unwrap_or_default());
    // Tests and files for other systems or tools (`//go:build ignore`) are not part of it.
    let others: Vec<(PathBuf, String)> = siblings(file)
        .into_iter()
        .filter(|(p, t)| !p.to_string_lossy().ends_with("_test.go") && !t.contains("//go:build ") && !go_elsewhere(p))
        .map(|(p, t)| (p, code(&t)))
        .filter(|(_, t)| in_main(t))
        .collect();
    if module && !(has_main(&own) && others.iter().any(|(_, t)| has_main(t))) {
        return None;
    }
    let mut files = vec![file.display().to_string()];
    let mut left: Vec<&(PathBuf, String)> = others.iter().filter(|(_, t)| in_main(&own) && !has_main(t)).collect();
    let mut taken = own.clone();
    // An unfinished exercise beside it must not keep this one from starting: only what is used
    // and does not declare the same again.
    while let Some(i) = left.iter().position(|(_, t)| {
        let ((names, types), (known, _)) = (go_names(t), go_names(&taken));
        !names.iter().any(|n| known.contains(n)) && names.iter().chain(&types).any(|n| has_word(&taken, n))
    }) {
        let (p, t) = left.remove(i);
        files.push(p.display().to_string());
        taken = format!("{taken}\n{t}");
    }
    Some(files)
}

/// A Java program of several files: `javac` follows the classes it uses from the folder its
/// packages start in, `java` runs the result (before Java 22 `java X.java` knows only that file).
/// `None`: a file that needs no other, or whose class is not named like it (javac insists on that).
fn java_plan(file: &Path, root: &Path) -> Option<Plan> {
    let text = code(&source_text(file)?);
    let dir = file.parent()?;
    let class = file.file_stem()?.to_str()?;
    let statement = |l: &str, k: &str| Some(l.trim().strip_prefix(k)?.split(';').next()?.trim().to_string());
    let package = text.lines().find_map(|l| statement(l, "package ")).unwrap_or_default();
    let folders: PathBuf = package.split('.').filter(|p| !p.is_empty()).collect();
    // `java X.java` starts the first class: one without `main` behind it is not the program.
    let named = ["class", "interface", "enum", "record"].iter().any(|k| {
        text.match_indices(&format!("{k} {class}")).any(|(i, m)| {
            let rest = &text[i + m.len()..];
            !rest.starts_with(|c: char| c.is_alphanumeric() || c == '_') && has_word(rest, "main")
        })
    });
    if !named || !dir.ends_with(&folders) {
        return None;
    }
    let depth = folders.components().count();
    let sources = dir.ancestors().nth(depth)?;
    let beside = |p: &Path| p.file_stem().and_then(|s| s.to_str()).is_some_and(|s| has_word(&text, s));
    // `import uni.Liste;`, `import static uni.Liste.neu;`, `import uni.*;`
    let imported = |name: String| {
        let name = name.trim_start_matches("static ").trim().to_string();
        let mut path = sources.to_path_buf();
        name.split('.').any(|part| {
            let all = part == "*" && path != sources && path.is_dir();
            path.push(part);
            all || path.with_extension("java").is_file()
        })
    };
    if !siblings(file).iter().any(|(p, _)| beside(p))
        && !text.lines().filter_map(|l| statement(l, "import ")).any(imported)
    {
        return None;
    }
    let name = file.file_name()?.to_str()?;
    let name = if name.starts_with('-') { format!("./{name}") } else { name.to_string() };
    let up = if depth == 0 { ".".to_string() } else { vec![".."; depth].join("/") };
    let out = root.join("build/java").display().to_string();
    // Files beside the sources (`getResource`) are found as with `java X.java`.
    let classes = format!("{out}:{}", sources.display());
    let main = if package.is_empty() { class.to_string() } else { format!("{package}.{class}") };
    let strings = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<String>>();
    Some(Plan {
        // `-Xprefer:source`: classes compiled by hand beside the sources would not get to `out`.
        steps: vec![strings(&["javac", "-d", &out, "-Xprefer:source", "-sourcepath", &up, &name])],
        launch: Launch::Command(strings(&["java", "-cp", &classes, &main])),
        cwd: dir.to_path_buf(),
    })
}

/// A run configuration's `CLASSPATH` for a command of `java_plan`: `-cp` hides the variable, so it
/// goes behind the classes of `java -cp` and becomes the `-cp` of `javac`.
pub fn add_java_classpath(argv: &mut Vec<String>, classpath: &str) {
    match argv.first().map(String::as_str) {
        Some("java") if argv.get(1).is_some_and(|a| a == "-cp") && argv.len() > 2 => {
            argv[2] = format!("{}:{classpath}", argv[2]);
        }
        Some("javac") if !argv.iter().any(|a| a == "-cp") => {
            argv.splice(1..1, ["-cp".to_string(), classpath.to_string()]);
        }
        _ => {}
    }
}

/// How far the `build/` of a CMake project in `root` is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CMakeState {
    /// `cmake --build` works.
    Ready,
    /// Never configured, or an error stopped it: there is a cache, but nothing to build with.
    Unconfigured,
    /// Configured in another folder (the project was copied or moved): `cmake --build` would
    /// build the original.
    Elsewhere,
}

pub fn cmake_state(root: &Path) -> CMakeState {
    let build = root.join("build");
    let Ok(cache) = crate::fileio::read_bytes(&build.join("CMakeCache.txt"), 64 << 20) else {
        return CMakeState::Unconfigured;
    };
    let cache = String::from_utf8_lossy(&cache);
    let made_in = cache.lines().find_map(|l| l.strip_prefix("CMAKE_CACHEFILE_DIR:INTERNAL="));
    let real = |p: &Path| std::fs::canonicalize(p).ok();
    if made_in.is_some_and(|d| real(Path::new(d)) != real(&build)) {
        CMakeState::Elsewhere
    } else if ["Makefile", "build.ninja"].iter().any(|f| build.join(f).is_file()) {
        CMakeState::Ready
    } else {
        CMakeState::Unconfigured
    }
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
    let (name, db) = sql_directive(text).unwrap_or_else(|| (engine.to_ascii_lowercase(), database.to_string()));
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

/// The engine comment in the first five lines of an SQL file: (lowercase name, its argument).
fn sql_directive(text: &str) -> Option<(String, String)> {
    text.lines().take(5).find_map(|l| {
        let c = l.trim().strip_prefix("--")?.trim();
        let (name, arg) = c.split_once(':').map_or((c, ""), |(n, a)| (n.trim(), a.trim()));
        let name = name.to_ascii_lowercase();
        ["postgres", "postgresql", "psql", "sqlite", "sqlite3"]
            .contains(&name.as_str())
            .then(|| (name, arg.to_string()))
    })
}

/// `{file}`, `{dir}`, `{root}` and `{stem}` replaced in every argument, each on its own (no shell:
/// one argument stays one, a path with spaces too). Other braces stay as they are (`{}` of
/// `find -exec`, awk's `{print $1}`), and a replaced path is never searched again.
pub fn expand_placeholders(argv: &[String], file: &Path, root: &Path) -> Vec<String> {
    let dir = file.parent().unwrap_or(root).display().to_string();
    let stem = file.file_stem().map_or_else(String::new, |s| s.to_string_lossy().into_owned());
    let values = [
        ("{file}", file.display().to_string()),
        ("{dir}", dir),
        ("{root}", root.display().to_string()),
        ("{stem}", stem),
    ];
    argv.iter()
        .map(|arg| {
            let mut out = String::with_capacity(arg.len());
            let mut rest = arg.as_str();
            while let Some(at) = rest.find('{') {
                out.push_str(&rest[..at]);
                rest = &rest[at..];
                match values.iter().find(|(name, _)| rest.starts_with(name)) {
                    Some((name, value)) => {
                        out.push_str(value);
                        rest = &rest[name.len()..];
                    }
                    None => {
                        out.push('{');
                        rest = &rest[1..];
                    }
                }
            }
            out.push_str(rest);
            out
        })
        .collect()
}

/// `[run.<id>] command` of config.toml for `file` (`text`: its content): what runs it instead of
/// the automatic choice, in the file's folder, without build steps. `None` (the automatic run)
/// when the command or its program is empty, or the project decides itself: a `Cargo.toml` for
/// Rust (cargo builds and starts), an engine comment (`-- postgres: uni`) in an SQL file.
/// make/CMake projects of C and C++ are left to the caller (they win too).
pub fn own_plan(lang: &str, command: &[String], file: &Path, root: &Path, text: &str) -> Option<Plan> {
    command.first().filter(|p| !p.trim().is_empty())?;
    let project = match lang {
        "rust" => project_dir(file, root, "Cargo.toml").is_some(),
        "sql" => sql_directive(text).is_some(),
        _ => false,
    };
    if project {
        return None;
    }
    let cwd = file.parent().unwrap_or(root).to_path_buf();
    Some(Plan { steps: Vec::new(), launch: Launch::Command(expand_placeholders(command, file, root)), cwd })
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
        "java" => Some(java_plan(file, root).unwrap_or_else(|| script("java"))),
        "shellscript" => {
            let mut argv = shell_of(first_line).unwrap_or_else(|| vec!["bash".into()]);
            argv.push(f);
            Some(Plan { steps: Vec::new(), launch: Launch::Command(argv), cwd: dir })
        }
        // sqlite3 against a database beside it; PostgreSQL: `sql_engine` and `sql_plan`.
        "sql" => Some(sql_plan(file, root, &SqlEngine::Sqlite(sql_database(file)))),
        "go" => {
            let mut run = strings(&["go", "run"]);
            run.extend(go_files(file, project_dir(file, root, "go.mod").is_some()).unwrap_or_else(|| vec![".".into()]));
            Some(Plan { steps: Vec::new(), launch: Launch::Command(run), cwd: dir })
        }
        "rust" => Some(match project_dir(file, root, "Cargo.toml") {
            Some(cargo) => {
                let program = cargo_program(file, &cargo);
                let with = |v: &[&str]| [strings(v), program.clone()].concat();
                Plan {
                    steps: vec![with(&["cargo", "build"])],
                    launch: Launch::Command(with(&["cargo", "run", "-q"])),
                    cwd: cargo,
                }
            }
            None => {
                let rel = file.strip_prefix(root).unwrap_or(file).display().to_string();
                let rel = if rel.starts_with('-') { format!("./{rel}") } else { rel };
                let out = format!("build/{stem}");
                // Without the option rustc takes the 2015 edition (no `try_from`, no `async`).
                let mut step = strings(&["rustc", "--edition", "2021", "-g"]);
                // rustc names the crate after the file and refuses `Aufgabe 1` and `1.2`.
                let allowed = |c: char| c.is_alphanumeric() || c == '_' || c == '-';
                if !stem.chars().all(allowed) {
                    let name = stem.chars().map(|c| if allowed(c) && c != '-' { c } else { '_' }).collect();
                    step.extend(["--crate-name".into(), name]);
                }
                step.extend([rel, "-o".into(), out.clone()]);
                Plan { steps: vec![step], launch: Launch::Program(root.join(out)), cwd: root.to_path_buf() }
            }
        }),
        _ => None,
    }
}

/// Node from 23.6 runs TypeScript itself, from 22.6 with a flag.
const NODE_STRIPS_TYPES: (u32, u32) = (23, 6);
pub const NODE_STRIPS_WITH_FLAG: (u32, u32) = (22, 6);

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
    if let Some(types) = node_types(&dir) {
        step.extend(["--typeRoots".into(), types.display().to_string(), "--types".into(), "node".into()]);
    }
    step.push(name);
    let ext = match file.extension().and_then(|e| e.to_str()) {
        Some("mts") => "mjs",
        Some("cts") => "cjs",
        _ => "js",
    };
    Plan { steps: vec![step], launch: Launch::Command(node_with(&[&format!("build/ts/{stem}.{ext}")])), cwd: dir }
}

/// The `@types` folder with Node's types for a file in `dir`: the project's, else Debian's
/// (package nodejs). Without them tsc refuses `process` and `import … from "fs"`.
fn node_types(dir: &Path) -> Option<PathBuf> {
    dir.ancestors()
        .map(|d| d.join("node_modules/@types"))
        .chain([PathBuf::from("/usr/share/nodejs/@types")])
        .find(|t| t.join("node").is_dir())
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
/// Most programs kept in the list of myDE's own builds (`record_auto_build`).
const AUTO_BUILDS_MAX: usize = 500;

/// The programs myDE's automatic build wrote, from the list `list` (lines `nanos\tlen\tpath`),
/// with the file stamp each had then.
fn auto_builds(list: &Path) -> Vec<(PathBuf, crate::fileio::Stamp)> {
    let text = std::fs::read_to_string(list).unwrap_or_default();
    text.lines()
        .filter_map(|l| {
            let mut f = l.splitn(3, '\t');
            let nanos: u64 = f.next()?.parse().ok()?;
            let len = f.next()?.parse().ok()?;
            let mtime = SystemTime::UNIX_EPOCH + std::time::Duration::from_nanos(nanos);
            Some((PathBuf::from(f.next()?), crate::fileio::Stamp { mtime, len }))
        })
        .collect()
}

/// Notes in `list` that myDE's automatic build (or „wie in der Aufgabe“) just wrote `program`,
/// with its stamp (mtime and size). Best effort: without a writable list nothing is noted.
pub fn record_auto_build(list: &Path, program: &Path) {
    let Ok(stamp) = crate::fileio::stamp(program) else { return };
    let mut all: Vec<_> = auto_builds(list).into_iter().filter(|(p, _)| p != program).collect();
    all.push((program.to_path_buf(), stamp));
    let skip = all.len().saturating_sub(AUTO_BUILDS_MAX);
    let nanos = |s: &crate::fileio::Stamp| s.mtime.duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let text: String = all[skip..].iter().map(|(p, s)| format!("{}\t{}\t{}\n", nanos(s), s.len, p.display())).collect();
    if let Some(dir) = list.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(list, text);
}

/// Of the programs `found` after make or CMake, those not left behind by myDE's own build: a
/// program in `list` whose stamp is unchanged is myDE's, not the tool's. One that make wrote anew
/// (another stamp) is make's again.
/// `owned`: programs that are explicit targets of the tool (`makefile_targets`); such a path is
/// the tool's even when myDE wrote it first (make says „up to date“ and keeps it).
pub fn without_auto_builds(found: Vec<PathBuf>, list: &Path, owned: &[PathBuf]) -> Vec<PathBuf> {
    let mine = auto_builds(list);
    let unchanged =
        |p: &PathBuf| mine.iter().any(|(m, s)| m == p && crate::fileio::stamp(p).is_ok_and(|now| now == *s));
    found.into_iter().filter(|p| owned.contains(p) || !unchanged(p)).collect()
}

/// The explicit targets of the Makefile `text` in `root` (variables expanded; no pattern rules,
/// no special targets like `.PHONY`), as paths below `root`.
pub fn makefile_targets(text: &str, root: &Path) -> Vec<PathBuf> {
    let mk = Makefile::parse(text);
    let special = |t: &str| t.starts_with('.') && t[1..].chars().next().is_some_and(|c| c.is_ascii_uppercase());
    mk.rules
        .iter()
        .flat_map(|r| &r.targets)
        .filter(|t| !t.is_empty() && !t.contains('%') && !t.contains('$') && !special(t))
        .map(|t| root.join(t.trim_start_matches("./")))
        .collect()
}

/// Of the programs `found` after CMake in `root`, those in CMake's folder `build/` that are a
/// target of it (`build/CMakeFiles/<name>.dir`), and all elsewhere
/// (`CMAKE_RUNTIME_OUTPUT_DIRECTORY`).
pub fn cmake_targets(found: Vec<PathBuf>, root: &Path) -> Vec<PathBuf> {
    let out = root.join("build");
    let target = |p: &PathBuf| match p.file_name().and_then(|n| n.to_str()) {
        Some(name) if p.parent() == Some(out.as_path()) => out.join("CMakeFiles").join(format!("{name}.dir")).is_dir(),
        _ => true,
    };
    found.into_iter().filter(target).collect()
}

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
        1 => "Hangup",
        2 => "Interrupt",
        3 => "Quit",
        4 => "Illegal instruction",
        5 => "Trace/breakpoint trap",
        6 => "Aborted",
        7 => "Bus error",
        8 => "Floating point exception",
        9 => "Killed",
        10 => "User defined signal 1",
        11 => "Segmentation fault",
        12 => "User defined signal 2",
        13 => "Broken pipe",
        14 => "Alarm clock",
        15 => "Terminated",
        24 => "CPU time limit exceeded",
        25 => "File size limit exceeded",
        31 => "Bad system call",
        _ => "unbekannt",
    }
}

/// The compiler or build tool a line of make output reports as missing (`make: gcc: No such file
/// or directory`, `/bin/sh: 1: pkg-config: not found`).
pub fn missing_in_make(line: &str) -> Option<&str> {
    const TOOLS: [&str; 10] = ["cc", "gcc", "g++", "c++", "clang", "clang++", "cmake", "pkg-config", "python3", "nasm"];
    let (head, why) = line.rsplit_once(": ")?;
    let tool = head.rsplit_once(": ")?.1;
    let make = head.starts_with("make") && why == "No such file or directory";
    let shell = head.contains("sh: ") && ["not found", "command not found"].contains(&why);
    ((make || shell) && TOOLS.contains(&tool)).then_some(tool)
}

/// Open `Entering directory` lines a `Leaving directory` is matched against (newest first).
const MAKE_DEPTH: usize = 64;

/// Directories of a recursive make (`make -C src`): from which line on which one counts. Its
/// compilers name files relative to it.
pub fn make_dirs<'a>(lines: impl Iterator<Item = (usize, &'a str)>) -> Vec<(usize, Option<PathBuf>)> {
    let mut stack: Vec<PathBuf> = Vec::new();
    let mut out = Vec::new();
    for (i, l) in lines.filter(|(_, l)| l.starts_with("make") || l.starts_with("gmake")) {
        if let Some((_, d)) = l.split_once(": Entering directory '") {
            stack.push(PathBuf::from(d.trim_end().trim_end_matches('\'')));
        } else if let Some((_, d)) = l.split_once(": Leaving directory '") {
            // `make -j` leaves them in any order, but not far from the newest: looking only there
            // keeps lines that match nothing from searching the whole stack each.
            let d = Path::new(d.trim_end().trim_end_matches('\''));
            if let Some(k) = stack.iter().rev().take(MAKE_DEPTH).position(|s| s == d) {
                stack.remove(stack.len() - 1 - k);
            }
        } else {
            continue;
        }
        out.push((i, stack.last().cloned()));
    }
    out
}

/// Message for a build tool that is not installed, with its Debian package.
pub fn missing_tool(cmd: &str) -> String {
    let pkg = match cmd {
        "cc" | "gcc" => "gcc",
        "c++" => "g++",
        "go" => "golang-go",
        "node" => "nodejs",
        "java" | "javac" => "default-jdk",
        "tsc" => "node-typescript",
        "psql" => "postgresql-client",
        other => other,
    };
    format!("{cmd} nicht gefunden (sudo apt install {pkg})")
}

/// The compiler flags that change what the program is (`-m32`, `-m64`, `-std=…`/`--std=…`, `-ansi`,
/// `-D…`, `-U…`, `-I…`, `-isystem …`, and for stack experiments `-fno-stack-protector`, `-no-pie`,
/// `-fno-pie`, `-static`, `-z …`, `-Wl,-z,…`): the build "as in the exercise" keeps them and leaves
/// out the rest (`-O3`, `-g`, sanitizers). `-D X`, `-I dir`, `-isystem dir` and `-z execstack` as
/// two words stay together.
pub fn exercise_flags(add: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut it = add.iter();
    while let Some(f) = it.next() {
        if ["-D", "-U", "-I", "-z", "-isystem"].contains(&f.as_str()) {
            if let Some(v) = it.next() {
                out.extend([f.clone(), v.clone()]);
            }
        } else if ["-m32", "-m64", "-ansi", "-fno-stack-protector", "-no-pie", "-fno-pie", "-static"]
            .contains(&f.as_str())
            || ["-std=", "--std=", "-D", "-U", "-I", "-isystem", "-z", "-Wl,-z,"].iter().any(|p| f.starts_with(p))
        {
            out.push(f.clone());
        }
    }
    out
}

/// `[build] makefile`: whether Shift+F10 (Ctrl+F9, Shift+F9) of a C/C++ file uses the
/// Makefile of its folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MakeMode {
    /// Only when it plausibly builds the file (`makefile_use`).
    Auto,
    /// Always, as myDE up to 0.3.
    Always,
    /// Never: the automatic build (CMake still counts).
    Never,
}

impl MakeMode {
    pub fn parse(s: &str) -> Option<MakeMode> {
        match s.trim().to_ascii_lowercase().as_str() {
            "auto" => Some(MakeMode::Auto),
            "always" => Some(MakeMode::Always),
            "never" => Some(MakeMode::Never),
            _ => None,
        }
    }
}

/// What a Makefile means for the build of one C/C++ file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MakeUse {
    /// `make`: its default goal builds the file's program (or the file is part of it).
    Default,
    /// `make <name>`: the default goal does not, a target named like the file does.
    Target(String),
    /// Not a build of this file: the automatic build, and why.
    Skip(String),
}

/// The Makefile `make` reads in `root` (in make's order).
pub fn makefile_in(root: &Path) -> Option<PathBuf> {
    ["GNUmakefile", "makefile", "Makefile"].iter().map(|f| root.join(f)).find(|p| p.is_file())
}

/// `detect` for the C/C++ file `file` (`own_main`: it defines `main()`): per `mode`, a Makefile
/// counts only when it plausibly builds the file; else CMake or the automatic build, with the
/// reason. `read` gives the Makefile's text; unreadable (too big, a FIFO) means make as before.
/// `upload`: tools that only upload (`[build] upload_tools`, see `makefile_use_with`).
pub fn detect_for(
    root: &Path,
    file: &Path,
    own_main: bool,
    mode: MakeMode,
    upload: &[String],
    read: &dyn Fn(&Path) -> Option<String>,
) -> (Kind, Option<MakeUse>) {
    let stem = &*file.file_stem().map(|s| s.to_string_lossy()).unwrap_or_default();
    // In `auto`, a CMake project builds the file only if its CMakeLists.txt names it (or a GLOB
    // may); else the automatic build, like a Makefile for other programs.
    let cmake = || {
        let lists = root.join("CMakeLists.txt");
        let skip = mode == MakeMode::Auto && own_main && read(&lists).is_some_and(|t| !cmake_names(&t, root, file));
        match skip {
            true => (Kind::Auto, Some(MakeUse::Skip(format!("CMakeLists.txt baut {stem} nicht – automatischer Bau")))),
            false => (Kind::CMake, None),
        }
    };
    let without_make = || if root.join("CMakeLists.txt").is_file() { cmake() } else { (Kind::Auto, None) };
    match detect(root) {
        Kind::CMake => return cmake(),
        Kind::Make => {}
        k => return (k, None),
    }
    // A pattern rule (`%: %.c`) names files relative to make's folder: only a file there is
    // made by name through it.
    let beside = file.parent().is_some_and(|d| crate::paths::clean(d) == crate::paths::clean(root));
    let name = file.file_name().and_then(|n| n.to_str()).filter(|_| beside);
    let usage = match mode {
        MakeMode::Always => MakeUse::Default,
        MakeMode::Never => return without_make(),
        MakeMode::Auto => makefile_in(root)
            .and_then(|m| read(&m))
            .map_or(MakeUse::Default, |t| makefile_use_in(&t, stem, own_main, upload, name)),
    };
    match usage {
        MakeUse::Skip(_) => match without_make() {
            (Kind::Auto, Some(why)) => (Kind::Auto, Some(why)),
            (k, _) => (k, Some(usage)),
        },
        u => (Kind::Make, Some(u)),
    }
}

/// True if the CMake file `text` in folder `root` names the source `file` (a word that is its
/// path relative to `root`: `main.c`, `./main.c`, `sub/main.c`, `${CMAKE_CURRENT_SOURCE_DIR}/main.c`)
/// or may take it from a folder (`file(GLOB …)`, `aux_source_directory`). A word with another
/// variable (`${SRC_DIR}/main.c`) cannot be resolved and names nothing: the automatic build is
/// the safe side.
fn cmake_names(text: &str, root: &Path, file: &Path) -> bool {
    let lower = text.to_ascii_lowercase();
    if lower.contains("glob") || lower.contains("aux_source_directory") {
        return true;
    }
    let file = crate::paths::clean(file);
    let dirs = ["${CMAKE_CURRENT_SOURCE_DIR}/", "${CMAKE_SOURCE_DIR}/", "${PROJECT_SOURCE_DIR}/"];
    text.split(|c: char| c.is_whitespace() || "()\"';".contains(c)).any(|w| {
        let w = dirs.iter().find_map(|d| w.strip_prefix(d)).unwrap_or(w);
        !w.is_empty() && !w.contains('$') && crate::paths::clean(&root.join(w)) == file
    })
}

/// Whether `make` in a folder with the Makefile `text` builds the C/C++ file `stem`; read
/// statically (never `make -n`: it runs the `$(shell …)` of a foreign Makefile). Make is used when
/// its default goal compiles for this computer and the file has no `main()` (a helper file) or the
/// Makefile names it, or when the default goal is `all` or the file's name; a target named like
/// the file is made by name when the default goal does not reach it. A default goal that compiles nothing (`flash`, `clean`) or only with a cross
/// compiler (`avr-gcc`, `-mmcu=`), and a Makefile for other programs while the file has its own
/// `main()`, give the automatic build.
pub fn makefile_use(text: &str, stem: &str, own_main: bool) -> MakeUse {
    makefile_use_with(text, stem, own_main, &UPLOAD_TOOLS.map(String::from))
}

/// Programs that only load a built program onto a board (`[build] upload_tools`): `all:` or a
/// goal named like the file whose recipe runs one of them builds nothing here.
pub const UPLOAD_TOOLS: [&str; 10] = [
    "avrdude",
    "dfu-util",
    "st-flash",
    "openocd",
    "esptool",
    "esptool.py",
    "picotool",
    "download.sh",
    "flash.sh",
    "upload.sh",
];

/// `makefile_use` with the upload tools `upload` (the words of a recipe, by file name).
pub fn makefile_use_with(text: &str, stem: &str, own_main: bool, upload: &[String]) -> MakeUse {
    makefile_use_in(text, stem, own_main, upload, None)
}

/// `makefile_use_with` for the file `name` (`aufgabe1.c`) when it lies in the Makefile's own
/// folder: there a pattern rule that makes a program from exactly this source (`%: %.c`, one
/// program per file) also makes the file's program by name - only when the Makefile shows for
/// sure that the file is no part of another program (`pattern_builds_file`).
pub fn makefile_use_in(text: &str, stem: &str, own_main: bool, upload: &[String], name: Option<&str>) -> MakeUse {
    let mk = Makefile::parse(text);
    // Reading and deciding have a budget each; a Makefile too big for either is unknown, so make
    // as before (like an unreadable one).
    if mk.budget.get() == 0 {
        return MakeUse::Default;
    }
    mk.budget.set(MAKE_EXPAND_BUDGET);
    let usage = decide(&mk, stem, name.filter(|_| own_main), upload, own_main);
    if mk.budget.get() == 0 { MakeUse::Default } else { usage }
}

fn decide(mk: &Makefile, stem: &str, by_pattern: Option<&str>, upload: &[String], own_main: bool) -> MakeUse {
    let Some(goal) = mk.default_goal() else {
        // The rules may all come from an included file: unknown, so make as before.
        if mk.includes {
            return MakeUse::Default;
        }
        return MakeUse::Skip("Makefile hat kein Ziel – automatischer Bau".into());
    };
    let mut seen = std::collections::HashSet::new();
    let built = mk.builds(&goal, 0, &mut seen);
    let own = || {
        !stem.is_empty()
            && !seen.contains(stem)
            && (mk.builds_file(stem) || by_pattern.is_some_and(|f| mk.pattern_builds_file(stem, f, &goal, &seen)))
            && mk.builds(stem, 0, &mut std::collections::HashSet::new()) == Builds::Native
    };
    if own() {
        return MakeUse::Target(stem.into());
    }
    let skip = format!("Makefile baut {stem} nicht (Standardziel „{goal}“) – automatischer Bau");
    match built {
        Builds::Native if own_main && !seen.contains(stem) && !mk.names(stem) => MakeUse::Skip(skip),
        Builds::Native => MakeUse::Default,
        Builds::Cross(cc) => {
            MakeUse::Skip(format!("Makefile baut nur mit {cc} (anderer Prozessor) – automatischer Bau"))
        }
        // `all` and the program's name say "build" whatever the recipe runs; `all: skript.pdf`
        // with a rule for the PDF builds a document.
        Builds::Nothing if goal == "all" && !mk.makes_prereqs(&goal) || goal == stem => match mk.uploads(&goal, upload)
        {
            Some(tool) => MakeUse::Skip(format!("Makefile-Ziel „{goal}“ lädt nur hoch ({tool}) – automatischer Bau")),
            None => MakeUse::Default,
        },
        // A prerequisite left unexpanded (`$(SRCS:.c=)`): make's built-in rules may compile it.
        Builds::Nothing if seen.iter().any(|t| t.contains('$')) => MakeUse::Default,
        Builds::Nothing => MakeUse::Skip(skip),
    }
}

/// Bounds for foreign Makefiles: one expansion, all expansions of reading (and again of deciding),
/// depth of a variable, depth of a chain of prerequisites, targets looked at.
const MAKE_EXPAND_MAX: usize = 4096;
const MAKE_EXPAND_BUDGET: usize = 4 << 20;
const MAKE_VAR_DEPTH: usize = 8;
const MAKE_CHAIN_DEPTH: usize = 32;
const MAKE_VISIT_MAX: usize = 500;
const MAKE_PATTERNS_MAX: usize = 64;

/// What building a target compiles with; a cross compiler anywhere in the chain wins (the
/// project is for another processor, whatever else its recipes run).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Builds {
    Nothing,
    Native,
    /// A compiler for another processor (its name).
    Cross(String),
}

struct MakeRule {
    targets: Vec<String>,
    prereqs: Vec<String>,
    recipe: Vec<String>,
}

/// The parts of a Makefile the decision needs: rules (variables in targets and prerequisites
/// expanded) and variables; no includes, both branches of conditionals.
struct Makefile {
    rules: Vec<MakeRule>,
    vars: std::collections::HashMap<String, String>,
    /// A target or prerequisite list is computed (`$(wildcard …)`, `$(shell …)`, `$(SRCS:.c=)`):
    /// any file may belong to it.
    open_list: bool,
    /// `include`: rules may come from elsewhere.
    includes: bool,
    /// Values assigned inside conditionals: they name files, but set nothing that is already set.
    cond_values: Vec<String>,
    /// Steps left for all the work on the text (expanding, matching patterns).
    budget: std::cell::Cell<usize>,
    /// Rules by target, and the first pattern rules (`%.o: %.c`) with a recipe.
    index: std::collections::HashMap<String, Vec<usize>>,
    patterns: Vec<usize>,
}

impl Makefile {
    fn parse(text: &str) -> Makefile {
        let mut vars = std::collections::HashMap::new();
        // make's built-in rules compile with these.
        for (k, v) in [("CC", "cc"), ("CXX", "g++"), ("MAKE", "make"), ("LINK.o", "$(CC)")]
            .into_iter()
            .chain(["LINK.c", "COMPILE.c"].map(|k| (k, "$(CC)")))
            .chain(["LINK.cc", "COMPILE.cc", "LINK.cpp", "COMPILE.cpp"].map(|k| (k, "$(CXX)")))
        {
            vars.insert(k.to_string(), v.to_string());
        }
        let mut mk = Makefile {
            rules: Vec::new(),
            vars,
            open_list: false,
            includes: false,
            cond_values: Vec::new(),
            budget: MAKE_EXPAND_BUDGET.into(),
            index: Default::default(),
            patterns: Vec::new(),
        };
        let mut lines = text.lines().map(|l| l.strip_suffix('\r').unwrap_or(l));
        let (mut current, mut define, mut cond): (Option<usize>, bool, usize) = (None, false, 0);
        while let Some(first) = lines.next() {
            let mut line = first.to_string();
            // An odd number of backslashes at the end continues the line.
            while line.bytes().rev().take_while(|b| *b == b'\\').count() % 2 == 1 {
                line.pop();
                line.push(' ');
                match lines.next() {
                    Some(next) => line.push_str(next.trim_start()),
                    None => break,
                }
            }
            if define {
                define = !line.trim_start().starts_with("endef");
                continue;
            }
            // A tab line belongs to the open rule; with none, make reads it like any other line
            // (`\tTARGET = prog` inside an `ifeq` before the first rule).
            if let (Some(cmd), Some(r)) = (line.strip_prefix('\t'), current) {
                mk.rules[r].recipe.push(cmd.to_string());
                continue;
            }
            let code = match line.find('#') {
                Some(i) if !line[..i].ends_with('\\') => &line[..i],
                _ => line.as_str(),
            };
            let mut code = code.trim();
            let word = code.split_whitespace().next().unwrap_or("");
            match word {
                "ifeq" | "ifneq" | "ifdef" | "ifndef" => {
                    cond += 1;
                    continue;
                }
                "endif" => {
                    cond = cond.saturating_sub(1);
                    continue;
                }
                "" | "else" => continue,
                "define" => {
                    (define, current) = (true, None);
                    continue;
                }
                "include" | "-include" | "sinclude" | "vpath" | "unexport" | "undefine" | "endef" => {
                    mk.includes |= word.ends_with("include");
                    current = None;
                    continue;
                }
                "export" | "override" | "private" => code = code[word.len()..].trim_start(),
                _ => {}
            }
            current = mk.add_line(code, cond > 0);
        }
        for (i, r) in mk.rules.iter().enumerate() {
            for t in r.targets.iter().filter(|t| !t.contains('%')) {
                mk.index.entry(t.clone()).or_default().push(i);
            }
            if r.targets.iter().any(|t| t.contains('%'))
                && !r.recipe.is_empty()
                && mk.patterns.len() < MAKE_PATTERNS_MAX
            {
                mk.patterns.push(i);
            }
        }
        // Only where it reaches a target or prerequisite list: `$(shell pkg-config …)` in the
        // flags computes no file names. Substitutions (`$(SRC:.c=.o)`, `patsubst`) are read.
        let computed = |w: &String| ["$(wildcard", "${wildcard", "$(shell", "${shell"].iter().any(|f| w.contains(f));
        mk.open_list = mk.rules.iter().any(|r| r.targets.iter().chain(&r.prereqs).any(computed));
        mk
    }

    fn rules_of(&self, name: &str) -> impl Iterator<Item = &MakeRule> {
        self.index.get(name).into_iter().flatten().map(|&i| &self.rules[i])
    }

    /// The first pattern rule that makes `name`, and what its `%` stands for.
    fn pattern_for<'a>(&self, name: &'a str) -> Option<(&MakeRule, &'a str)> {
        self.patterns.iter().map(|&i| &self.rules[i]).find_map(|r| {
            if !self.spend(r.targets.len()) {
                return None;
            }
            r.targets.iter().find_map(|t| pattern_stem(t, name)).map(|s| (r, s))
        })
    }

    /// True if a prerequisite of `name` has a rule of its own or a pattern rule.
    fn makes_prereqs(&self, name: &str) -> bool {
        self.rules_of(name)
            .flat_map(|r| &r.prereqs)
            .any(|p| self.index.contains_key(p) || self.pattern_for(p).is_some())
    }

    /// The first upload tool (`upload`, by file name) a recipe of `name` runs, also in a shell
    /// comment (`touch x # avrdude …`): read statically, never run.
    fn uploads(&self, name: &str, upload: &[String]) -> Option<String> {
        self.rules_of(name).flat_map(|r| &r.recipe).find_map(|l| {
            let line = self.expand(l);
            let tool = line
                .split(|c: char| c.is_whitespace() || "=;|&()<>'\"`#".contains(c))
                .map(|w| w.trim_start_matches(['@', '-', '+']))
                .map(|w| w.rsplit('/').next().unwrap_or(w))
                .find(|w| upload.iter().any(|u| u == w));
            tool.map(String::from)
        })
    }

    /// Takes `n` steps from the budget; false (and none left) when it does not reach.
    fn spend(&self, n: usize) -> bool {
        let left = self.budget.get();
        self.budget.set(left.saturating_sub(n));
        left >= n
    }

    /// True if a rule for `stem` names its source or object, or its recipe names `stem` (`gcc -o
    /// prog`, CMake's `$(MAKE) … prog`): `test: prog` that runs another program does not count.
    fn builds_file(&self, stem: &str) -> bool {
        self.rules_of(stem).any(|r| {
            r.prereqs.iter().any(|p| source_of(p, stem))
                || r.recipe.iter().any(|l| {
                    self.expand(l)
                        .split(|c: char| c.is_whitespace() || "=;|&()<>'\"`".contains(c))
                        .any(|w| source_of(w, stem) || w.rsplit('/').next() == Some(stem))
                })
        })
    }

    /// True if make builds the program `stem` from exactly the file `file` through a pattern rule
    /// (`%: %.c`) and the Makefile shows for sure that the file is no part of another program.
    /// Any doubt answers false (plain `make` or the automatic build, as before):
    /// - the stem is no plain make word (space, `=`, `$`, `%`, `:`, leading `-`), is the Makefile,
    ///   a target with a recipe of its own or `.PHONY`; or the Makefile has an `include`;
    /// - the source or object is named by the default goal's targets (`seen`), any explicit
    ///   prerequisite, a recipe or a variable (`prog: main.o`, `gcc -o prog main.c liste.c`);
    /// - an explicit rule other than the recipe-less default goal (`all: $(PROGS)`) has a list
    ///   myDE cannot compute (`prog: $(OBJS)` from `$(wildcard …)`, `$(foreach …)`);
    /// - make would take another pattern: it uses the one with the SHORTEST stem (`run-%: %` beats
    ///   `%: %.c` for `run-x`), so every rule matching with that stem must make it from `file`
    ///   (`x.cpp` beside `%: %.c` is not made by it).
    fn pattern_builds_file(
        &self,
        stem: &str,
        file: &str,
        goal: &str,
        seen: &std::collections::HashSet<String>,
    ) -> bool {
        let odd = stem.starts_with('-') || stem.contains(|c: char| c.is_whitespace() || "=$%:#;|&<>'\"`\\".contains(c));
        let makefile = ["Makefile", "makefile", "GNUmakefile"].contains(&stem);
        let phony = self.rules_of(".PHONY").flat_map(|r| &r.prereqs).any(|p| p == stem);
        let own_recipe = self.rules_of(stem).any(|r| !r.recipe.is_empty());
        if odd || makefile || phony || own_recipe || self.includes || self.patterns.len() >= MAKE_PATTERNS_MAX {
            return false;
        }
        fn words(l: &str) -> impl Iterator<Item = &str> {
            l.split(|c: char| c.is_whitespace() || "=;|&()<>'\"`,".contains(c))
        }
        let part = |w: &str| source_of(w, stem) || w.rsplit('/').next() == Some(file);
        let explicit: Vec<&MakeRule> =
            self.rules.iter().filter(|r| !r.targets.iter().chain(&r.prereqs).any(|t| t.contains('%'))).collect();
        let named = seen.iter().any(|t| part(t))
            || explicit.iter().flat_map(|r| &r.prereqs).any(|p| part(p))
            || explicit.iter().flat_map(|r| &r.recipe).any(|l| words(&self.expand(l)).any(part))
            || self.vars.values().chain(&self.cond_values).any(|v| words(v).any(part));
        // `$` left after expanding: a list make computes and myDE cannot.
        let open = explicit.iter().any(|r| {
            let default = r.recipe.is_empty() && r.targets.len() == 1 && r.targets[0] == goal;
            r.targets.iter().any(|t| t.contains('$')) || !default && r.prereqs.iter().any(|p| p.contains('$'))
        });
        if named || open {
            return false;
        }
        // Static pattern rules (`a b: %: %.c`) have `%` in their prerequisites and were left out
        // above; one naming the stem as a target decides instead of the general pattern.
        if self.rules.iter().any(|r| r.prereqs.iter().any(|p| p.contains('%')) && r.targets.iter().any(|t| t == stem)) {
            return false;
        }
        let matches: Vec<(&MakeRule, &str)> = self
            .patterns
            .iter()
            .map(|&i| &self.rules[i])
            .filter_map(|r| r.targets.iter().find_map(|t| pattern_stem(t, stem)).map(|s| (r, s)))
            .collect();
        let Some(shortest) = matches.iter().map(|(_, s)| s.len()).min() else { return false };
        matches
            .iter()
            .filter(|(_, s)| s.len() == shortest)
            .all(|(r, s)| r.prereqs.iter().any(|p| p.replacen('%', s, 1) == file))
    }

    /// Adds an assignment or a rule; the index of a rule its recipe lines belong to. Inside a
    /// conditional (`in_cond`) an assignment only sets an unset variable: `ifdef MCU` / `CC =
    /// avr-gcc` is a branch the plain `make` usually does not take.
    fn add_line(&mut self, code: &str, in_cond: bool) -> Option<usize> {
        let at = top_level(code, b":=")?;
        let (head, rest) = (&code[..at], &code[at + 1..]);
        let assign = if code.as_bytes()[at] == b'=' {
            Some((head, rest))
        } else {
            // `:=`, `::=`, `:::=`
            let r = rest.trim_start_matches(':');
            r.strip_prefix('=').map(|v| (head, v))
        };
        if let Some((name, value)) = assign {
            let op = name.chars().last().filter(|c| "+?!".contains(*c));
            let name = name[..name.len() - op.map_or(0, char::len_utf8)].trim();
            if name.is_empty() || name.contains(char::is_whitespace) {
                return None;
            }
            let value = value.trim().to_string();
            if in_cond {
                self.cond_values.push(value.clone());
                // `+=` adds to a value the plain `make` may not have; `!=` runs a shell command.
                if matches!(op, None | Some('?')) {
                    self.vars.entry(name.to_string()).or_insert(value);
                }
                return None;
            }
            match op {
                Some('+') => {
                    let v = self.vars.entry(name.to_string()).or_default();
                    v.push(' ');
                    v.push_str(&value);
                }
                Some('?') => {
                    self.vars.entry(name.to_string()).or_insert(value);
                }
                // `!=` runs a shell command: its value is unknown.
                Some(_) => {}
                None => {
                    self.vars.insert(name.to_string(), value);
                }
            }
            return None;
        }
        let rest = rest.strip_prefix(':').unwrap_or(rest);
        let (deps, cmd) = rest.split_once(';').map_or((rest, None), |(d, c)| (d, Some(c)));
        // `target: VAR = value` sets a variable for the target only.
        if top_level(deps, b"=").is_some() {
            return None;
        }
        // Static pattern rule `objs: %.o: %.c`: the prerequisites are the last part.
        let deps = top_level(deps, b":").map_or(deps, |i| &deps[i + 1..]);
        let targets = self.words(head);
        if targets.is_empty() {
            return None;
        }
        let prereqs = self.words(deps).into_iter().filter(|w| w != "|").collect();
        let recipe = cmd.map(|c| vec![c.trim().to_string()]).unwrap_or_default();
        self.rules.push(MakeRule { targets, prereqs, recipe });
        Some(self.rules.len() - 1)
    }

    fn words(&self, s: &str) -> Vec<String> {
        self.expand(s).split_whitespace().map(String::from).collect()
    }

    /// `s` with its variables replaced (`$(X)`, `${X}`; unknown ones empty), automatic variables
    /// (`$@`) left out, substitutions of file lists done (`$(SRC:.c=.o)`, `patsubst`,
    /// `addprefix`, `addsuffix`, `basename`, `notdir`), other function calls kept as written.
    fn expand(&self, s: &str) -> String {
        let mut out = String::new();
        self.expand_into(s, 0, &mut out);
        out
    }

    fn expand_into(&self, s: &str, depth: usize, out: &mut String) {
        let b = s.as_bytes();
        let mut i = 0;
        while i < b.len() {
            // Each step costs: variables that expand to nothing must not multiply for free.
            if out.len() >= MAKE_EXPAND_MAX || !self.spend(1) {
                return;
            }
            let Some(d) = s[i..].find('$').map(|d| i + d) else {
                self.push(out, &s[i..]);
                return;
            };
            self.push(out, &s[i..d]);
            let open = b.get(d + 1).copied();
            let close = match open {
                Some(b'(') => b')',
                Some(b'{') => b'}',
                Some(b'$') => {
                    self.push(out, "$");
                    i = d + 2;
                    continue;
                }
                // `$@`, `$<`: an automatic variable (one char, maybe not ASCII).
                Some(_) => {
                    i = d + 1 + s[d + 1..].chars().next().map_or(1, char::len_utf8);
                    continue;
                }
                None => return,
            };
            let mut nest = 0usize;
            let end = b[d + 2..].iter().position(|&c| {
                if c == open.unwrap_or(b'(') {
                    nest += 1;
                } else if c == close {
                    if nest == 0 {
                        return true;
                    }
                    nest -= 1;
                }
                false
            });
            let Some(end) = end.map(|e| d + 2 + e) else {
                self.push(out, &s[d..]);
                return;
            };
            let inner = &s[d + 2..end];
            if let Some(v) = self.substitute(inner, depth) {
                self.push(out, &v);
            } else if inner.contains(|c: char| c.is_whitespace() || c == ':' || c == '$' || c == ',') {
                self.push(out, &s[d..=end]);
            } else if let Some(v) = self.vars.get(inner).filter(|_| depth < MAKE_VAR_DEPTH) {
                self.expand_into(v, depth + 1, out);
            }
            i = end + 1;
        }
    }

    /// The value of the substitution `$(inner)`, else `None` (another function). A word left
    /// unexpanded (`$(wildcard *.c)`) stays as it is: the list stays open.
    fn substitute(&self, inner: &str, depth: usize) -> Option<String> {
        if depth >= MAKE_VAR_DEPTH {
            return None;
        }
        let sub = |s: &str| {
            let mut o = String::new();
            self.expand_into(s, depth + 1, &mut o);
            o
        };
        let each = |list: &str, f: &dyn Fn(&str) -> String| {
            list.split_whitespace().map(|w| if w.contains('$') { w.into() } else { f(w) }).collect::<Vec<_>>().join(" ")
        };
        // `$(VAR:a=b)`, `$(VAR:%.c=%.o)`.
        let var = inner
            .split_once(':')
            .filter(|(v, _)| !v.is_empty() && !v.contains(|c: char| c.is_whitespace() || c == '$'));
        if let Some((var, rule)) = var {
            let (from, to) = rule.split_once('=')?;
            let (from, to) =
                if from.contains('%') { (from.into(), to.into()) } else { (format!("%{from}"), format!("%{to}")) };
            return Some(each(&sub(&format!("$({var})")), &|w| patsubst(&from, &to, w)));
        }
        let (f, args) = inner.split_once(char::is_whitespace)?;
        let args = sub(args.trim_start());
        let file = |w: &str| w.rsplit('/').next().unwrap_or(w).len();
        match f {
            "patsubst" => {
                let mut a = args.splitn(3, ',');
                let (p, r, list) = (a.next()?.trim(), a.next()?.trim(), a.next()?);
                Some(each(list, &|w| patsubst(p, r, w)))
            }
            "addprefix" => args.split_once(',').map(|(p, list)| each(list, &|w| format!("{}{w}", p.trim()))),
            "addsuffix" => args.split_once(',').map(|(x, list)| each(list, &|w| format!("{w}{}", x.trim()))),
            "basename" => Some(each(&args, &|w| match w.rfind('.').filter(|&i| i >= w.len() - file(w)) {
                Some(i) => w[..i].into(),
                None => w.into(),
            })),
            "notdir" => Some(each(&args, &|w| w[w.len() - file(w)..].into())),
            _ => None,
        }
    }

    fn push(&self, out: &mut String, s: &str) {
        let n = s.len().min(MAKE_EXPAND_MAX.saturating_sub(out.len())).min(self.budget.get());
        let n = (0..=n).rev().find(|n| s.is_char_boundary(*n)).unwrap_or(0);
        out.push_str(&s[..n]);
        self.budget.set(self.budget.get() - n);
    }

    /// The goal of a plain `make`: `.DEFAULT_GOAL`, else the first target that is no pattern and
    /// does not start with `.` (`.PHONY`, `.SUFFIXES`).
    fn default_goal(&self) -> Option<String> {
        let set = self.vars.get(".DEFAULT_GOAL").and_then(|g| self.words(g).into_iter().next());
        set.or_else(|| {
            self.rules
                .iter()
                .flat_map(|r| &r.targets)
                .find(|t| !t.contains('%') && (!t.starts_with('.') || t.contains('/')))
                .cloned()
        })
    }

    /// What building `name` compiles, its prerequisites included; `seen` collects the targets.
    fn builds(&self, name: &str, depth: usize, seen: &mut std::collections::HashSet<String>) -> Builds {
        if depth > MAKE_CHAIN_DEPTH || seen.len() >= MAKE_VISIT_MAX || !seen.insert(name.to_string()) {
            return Builds::Nothing;
        }
        let mut recipe: Vec<&String> = Vec::new();
        let mut prereqs: Vec<String> = Vec::new();
        for r in self.rules_of(name) {
            recipe.extend(&r.recipe);
            prereqs.extend(r.prereqs.iter().cloned());
        }
        // Without a recipe of its own, a pattern rule with one makes it (`%.o: %.c`).
        if recipe.is_empty() {
            if let Some((r, s)) = self.pattern_for(name) {
                recipe.extend(&r.recipe);
                prereqs.extend(r.prereqs.iter().map(|p| p.replacen('%', s, 1)));
            }
        }
        let mut best = recipe.iter().map(|l| recipe_builds(&self.expand(l))).max().unwrap_or(Builds::Nothing);
        for p in prereqs {
            if matches!(best, Builds::Cross(_)) || !self.spend(1) {
                break;
            }
            let ruled = self.index.contains_key(&p) || self.pattern_for(&p).is_some();
            // No rule: make's built-in ones compile a source or object, or link a program, with
            // `$(CC) $(CFLAGS)` (`CC = avr-gcc` is no build for this computer).
            let b = if !ruled && recipe.is_empty() && implicit(&p) {
                recipe_builds(&self.expand("$(CC) $(CFLAGS)"))
            } else {
                self.builds(&p, depth + 1, seen)
            };
            best = best.max(b);
        }
        best
    }

    /// True if a prerequisite or variable names `stem` (`stem`, `stem.c`, `dir/stem.o` …), a recipe
    /// compiles, links or makes it (`stem.c`, `stem.o`, `-o stem`, `$(MAKE) stem`), or a file list
    /// is computed. A target of that name alone does not (`test: prog`), nor a word of a recipe
    /// (`./prog --run test`).
    fn names(&self, stem: &str) -> bool {
        let named = |w: &str| !stem.is_empty() && (w.rsplit('/').next() == Some(stem) || source_of(w, stem));
        fn words(l: &str) -> Vec<&str> {
            l.split(|c: char| c.is_whitespace() || "=;|&()<>'\"`".contains(c)).collect()
        }
        let split = |l: &str| words(l).into_iter().any(named);
        let in_recipe = |l: &str| {
            let w = words(l);
            // `$(MAKE) -C src prog` names its targets.
            if w.iter().any(|x| ["make", "gmake"].contains(&x.rsplit('/').next().unwrap_or(x))) {
                return w.into_iter().any(named);
            }
            w.iter().enumerate().any(|(i, x)| {
                let out = if *x == "-o" { w.get(i + 1).copied() } else { x.strip_prefix("-o") };
                source_of(x, stem) || out.is_some_and(named)
            })
        };
        self.open_list
            || self
                .rules
                .iter()
                .any(|r| r.prereqs.iter().any(|t| named(t)) || r.recipe.iter().any(|l| in_recipe(&self.expand(l))))
            || self.vars.values().chain(&self.cond_values).any(|v| split(v))
    }
}

const SOURCE_OR_OBJECT: [&str; 6] = [".c", ".cc", ".cpp", ".cxx", ".C", ".o"];

/// `word` replaced by `rep` if it matches the pattern `pat` (`%.c` → `%.o`), as `$(patsubst)`.
fn patsubst(pat: &str, rep: &str, word: &str) -> String {
    match pat.split_once('%') {
        Some((pre, suf)) if word.len() >= pre.len() + suf.len() && word.starts_with(pre) && word.ends_with(suf) => {
            rep.replacen('%', &word[pre.len()..word.len() - suf.len()], 1)
        }
        None if word == pat => rep.into(),
        _ => word.into(),
    }
}

/// True if `word` is `stem`'s source or object (`stem.c`, `dir/stem.o`).
fn source_of(word: &str, stem: &str) -> bool {
    let base = word.rsplit('/').next().unwrap_or(word);
    !stem.is_empty() && SOURCE_OR_OBJECT.iter().any(|e| base.strip_suffix(e) == Some(stem))
}

/// Index of the first of `chars` outside `$(…)`/`${…}`.
fn top_level(s: &str, chars: &[u8]) -> Option<usize> {
    let b = s.as_bytes();
    let mut depth = 0usize;
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'$' if matches!(b.get(i + 1), Some(b'(' | b'{')) => {
                depth += 1;
                i += 1;
            }
            b'(' | b'{' if depth > 0 => depth += 1,
            b')' | b'}' if depth > 0 => depth -= 1,
            c if depth == 0 && chars.contains(&c) => return Some(i),
            _ => {}
        }
        i += 1;
    }
    None
}

/// What `%` stands for when pattern target `pattern` matches `name`.
fn pattern_stem<'a>(pattern: &str, name: &'a str) -> Option<&'a str> {
    let (pre, post) = pattern.split_once('%')?;
    name.strip_prefix(pre)?.strip_suffix(post).filter(|s| !s.is_empty())
}

/// A name make's built-in rules build or compile from: a source, an object or a program.
fn implicit(name: &str) -> bool {
    let base = name.rsplit('/').next().unwrap_or(name);
    !name.contains(['%', '$']) && (!base.contains('.') || SOURCE_OR_OBJECT.iter().any(|e| base.ends_with(e)))
}

/// What the (expanded) recipe line `line` compiles with.
fn recipe_builds(line: &str) -> Builds {
    // `@echo "mit make hochladen"` compiles nothing.
    let first = line.split_whitespace().next().unwrap_or("").trim_start_matches(['@', '-', '+']);
    if ["echo", "printf", "true", ":"].contains(&first) {
        return Builds::Nothing;
    }
    let words = line.split(|c: char| c.is_whitespace() || ";|&()<>'\"`".contains(c));
    let found = words.filter_map(compiler).max().unwrap_or(Builds::Nothing);
    let mcu = line.split_whitespace().find(|w| w.starts_with("-mmcu="));
    match (found, mcu) {
        (Builds::Native, Some(m)) => {
            let cc = line.split_whitespace().find(|w| compiler(w).is_some()).unwrap_or("gcc");
            Builds::Cross(format!("{} {m}", cc.trim_start_matches(['@', '-', '+'])))
        }
        (b, _) => b,
    }
}

/// Native (make and CMake count: they build) or cross compiler `word` (`avr-gcc`,
/// `arm-none-eabi-gcc`; `x86_64-linux-gnu-gcc` and the host's wrappers `musl-gcc`, `colorgcc` are
/// native; `ccache`/`distcc` run the next word).
fn compiler(word: &str) -> Option<Builds> {
    let w = word.trim_start_matches(['@', '-', '+']);
    let base = w.rsplit('/').next().unwrap_or(w);
    // gcc-14, clang-18
    let name = base.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.').trim_end_matches('-');
    let native = ["cc", "gcc", "g++", "c++", "clang", "clang++", "tcc", "make", "gmake", "cmake"];
    if native.contains(&name) || ["musl-gcc", "musl-clang", "colorgcc"].contains(&name) {
        return Some(Builds::Native);
    }
    let cross =
        ["-gcc", "-g++", "-cc", "-c++", "-clang", "-clang++"].iter().any(|s| name.len() > s.len() && name.ends_with(s));
    if !cross {
        None
    } else if name.starts_with(std::env::consts::ARCH) && name.contains("-linux-") {
        Some(Builds::Native)
    } else {
        Some(Builds::Cross(base.to_string()))
    }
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
        assert_eq!(single.steps, vec![s(&["rustc", "--edition", "2021", "-g", "hello.rs", "-o", "build/hello"])]);
        assert_eq!(single.launch, Launch::Program(d.join("build/hello")));
    }

    #[test]
    fn a_configured_classpath_joins_the_java_commands() {
        let mut run = s(&["java", "-cp", "/p/build/java:/p", "Main"]);
        add_java_classpath(&mut run, "/lib/a.jar");
        assert_eq!(run, s(&["java", "-cp", "/p/build/java:/p:/lib/a.jar", "Main"]));
        let mut compile = s(&["javac", "-d", "out", "Main.java"]);
        add_java_classpath(&mut compile, "/lib/a.jar");
        assert_eq!(compile, s(&["javac", "-cp", "/lib/a.jar", "-d", "out", "Main.java"]));
        let mut single = s(&["java", "Main.java"]);
        add_java_classpath(&mut single, "/lib/a.jar");
        assert_eq!(single, s(&["java", "Main.java"]), "the variable itself works there");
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

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn placeholders_fill_whole_arguments_and_leave_other_braces() {
        let f = Path::new("/p/sub dir/Aufgabe 1.py");
        let argv =
            s(&["python3", "-X", "dev", "{file}", "--in={dir}/x", "{root}{stem}", "{}", "{print $1}", "{foo}", "{"]);
        assert_eq!(
            expand_placeholders(&argv, f, Path::new("/p")),
            s(&[
                "python3",
                "-X",
                "dev",
                "/p/sub dir/Aufgabe 1.py",
                "--in=/p/sub dir/x",
                "/pAufgabe 1",
                "{}",
                "{print $1}",
                "{foo}",
                "{"
            ])
        );
        // A path that itself contains a placeholder is not expanded again.
        let odd = Path::new("/p/{stem}.py");
        assert_eq!(expand_placeholders(&s(&["{file}"]), odd, Path::new("/p")), s(&["/p/{stem}.py"]));
        assert_eq!(expand_placeholders(&[], f, Path::new("/p")), Vec::<String>::new());
        let wide = format!("ä{}{{file}}", "{".repeat(10_000));
        assert!(expand_placeholders(&[wide], f, Path::new("/p"))[0].ends_with("Aufgabe 1.py"));
    }

    #[test]
    fn own_commands_replace_the_automatic_run_unless_the_project_decides() {
        let d = std::env::temp_dir().join(format!("myde-own-plan-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("crate/src")).unwrap();
        std::fs::write(d.join("crate/Cargo.toml"), "[package]\nname = \"x\"\n").unwrap();
        let py = d.join("a.py");
        let plan = own_plan("python", &s(&["python3", "-X", "dev", "{file}"]), &py, &d, "").unwrap();
        assert!(plan.steps.is_empty());
        assert_eq!(plan.cwd, d);
        assert_eq!(plan.launch, Launch::Command(s(&["python3", "-X", "dev", &py.display().to_string()])));
        // Empty: the automatic run.
        assert_eq!(own_plan("python", &[], &py, &d, ""), None);
        assert_eq!(own_plan("python", &s(&["", "x"]), &py, &d, ""), None);
        // Cargo builds a crate; a single file takes the own command.
        let rustc = s(&["rustc", "{file}"]);
        assert_eq!(own_plan("rust", &rustc, &d.join("crate/src/main.rs"), &d, ""), None);
        assert!(own_plan("rust", &rustc, &d.join("einzeln.rs"), &d, "").is_some());
        // The engine comment of an SQL file wins.
        let sql = d.join("q.sql");
        let psql = s(&["psql", "-f", "{file}"]);
        assert_eq!(own_plan("sql", &psql, &sql, &d, "-- sqlite: x.db\nselect 1;"), None);
        assert!(own_plan("sql", &psql, &sql, &d, "select 1;").is_some());
        let _ = std::fs::remove_dir_all(&d);
    }
}

#[cfg(test)]
mod qa2_tests {
    use super::*;
    use std::fs;

    fn tmp(name: &str, files: &[(&str, &str)]) -> PathBuf {
        let d = std::env::temp_dir().join(format!("myde-qa2-build-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        for (f, t) in files {
            fs::create_dir_all(d.join(f).parent().unwrap()).unwrap();
            fs::write(d.join(f), t).unwrap();
        }
        d
    }

    fn command(lang: &str, file: &Path, root: &Path, first: &str) -> String {
        match language_plan(lang, file, root, first).unwrap().launch {
            Launch::Command(c) => c.join(" ").replace(&format!("{}/", root.display()), ""),
            Launch::Program(p) => p.display().to_string(),
        }
    }

    #[test]
    fn cargo_starts_the_program_of_the_file() {
        let toml = "[package]\nname = \"paket\" # x\n[dependencies]\nname = \"nein\"\n\
                    [[bin]]\nname = 'eigen'\npath = 'src/e.rs'\n";
        let d = tmp(
            "cargo",
            &[
                ("Cargo.toml", toml),
                ("src/main.rs", ""),
                ("src/lib.rs", ""),
                ("src/e.rs", ""),
                ("src/bin/t.rs", ""),
                ("src/bin/g/main.rs", ""),
                ("src/bin/g/mod1/x.rs", ""),
                ("examples/b.rs", ""),
                ("examples/daten/nur_daten.rs", ""),
            ],
        );
        for (file, want) in [
            ("src/main.rs", " --bin paket"),
            ("src/lib.rs", ""),
            ("src/e.rs", " --bin eigen"),
            ("src/bin/t.rs", " --bin t"),
            ("src/bin/g/mod1/x.rs", " --bin g"),
            ("examples/b.rs", " --example b"),
            ("examples/daten/nur_daten.rs", ""),
        ] {
            assert_eq!(command("rust", &d.join(file), &d, ""), format!("cargo run -q{want}"), "{file}");
        }
        fs::write(d.join("Cargo.toml"), "[package]\nname = \"paket\"\n").unwrap();
        fs::remove_dir_all(d.join("src/bin")).unwrap();
        assert_eq!(command("rust", &d.join("src/main.rs"), &d, ""), "cargo run -q", "the only program");
    }

    #[test]
    fn go_takes_the_folder_or_the_file_with_its_helpers() {
        let main = "package main\n\nfunc main() { var l Liste; l.add(grenze) }\n";
        let d = tmp(
            "go",
            &[
                ("a.go", main),
                ("h.go", "package main\n\ntype Liste struct{}\n\nconst (\n\tgrenze = 3\n)\n"),
                ("methoden.go", "package main\n\nfunc (l *Liste) add(n int) {}\n"),
                ("fremd.go", "package main\n\nfunc fremd() { // Liste\n"),
                ("h_test.go", "package main\n"),
                ("gen.go", "//go:build ignore\n\npackage main\n\nfunc main() {}\n"),
            ],
        );
        assert_eq!(command("go", &d.join("a.go"), &d, ""), "go run a.go h.go methoden.go");
        fs::write(d.join("go.mod"), "module m\n").unwrap();
        assert_eq!(command("go", &d.join("a.go"), &d, ""), "go run .", "one main()");
        fs::write(d.join("b.go"), main).unwrap();
        assert_eq!(command("go", &d.join("a.go"), &d, ""), "go run a.go h.go methoden.go", "exercises side by side");
        assert_eq!(command("go", &d.join("h.go"), &d, ""), "go run .", "a helper belongs to the folder");
    }

    #[test]
    fn java_compiles_programs_of_several_files() {
        let d = tmp(
            "java",
            &[
                ("allein/Main.java", "class Main {}"),
                ("zwei/Main.java", "public class Main { void main() { new Hilfe(); } }"),
                ("zwei/Hilfe.java", "class Hilfe {}"),
                ("zwei/Fremd.java", "class Fremd { void main() {} } // Hilfe"),
                ("zwei/scratch_1.java", "public class Anders { void main() { new Hilfe(); } }"),
                ("src/uni/a/App.java", "// x\npackage uni.a;\nimport uni.b.*;\nrecord App(int x) { void main() {} }"),
                ("src/uni/a/Solo.java", "package uni.a;\nimport java.util.*;\nclass Solo { void main() {} }"),
                ("src/uni/b/T.java", "package uni.b;\npublic class T {}"),
                ("falsch/B.java", "package uni.a;\nclass B { void main() {} }"),
            ],
        );
        assert_eq!(command("java", &d.join("allein/Main.java"), &d, ""), "java allein/Main.java");
        assert_eq!(command("java", &d.join("zwei/Main.java"), &d, ""), "java -cp build/java:zwei Main");
        assert_eq!(command("java", &d.join("zwei/Fremd.java"), &d, ""), "java zwei/Fremd.java");
        assert_eq!(command("java", &d.join("zwei/scratch_1.java"), &d, ""), "java zwei/scratch_1.java");
        assert_eq!(command("java", &d.join("src/uni/a/App.java"), &d, ""), "java -cp build/java:src uni.a.App");
        assert_eq!(command("java", &d.join("src/uni/a/Solo.java"), &d, ""), "java src/uni/a/Solo.java");
        assert_eq!(command("java", &d.join("falsch/B.java"), &d, ""), "java falsch/B.java");
        let p = language_plan("java", &d.join("src/uni/a/App.java"), &d, "").unwrap();
        assert_eq!(
            (p.cwd, &p.steps[0][4..]),
            (d.join("src/uni/a"), &["-sourcepath", "../..", "App.java"].map(String::from)[..])
        );
    }

    #[test]
    fn shebang_options_and_crate_names() {
        let d = Path::new("/p");
        let sh = |first: &str| command("shellscript", &d.join("s.sh"), d, first);
        assert_eq!(sh("#!/bin/bash -eu"), "bash -eu s.sh");
        assert_eq!(sh("#!/usr/bin/env -S bash -e\r"), "bash -e s.sh");
        assert_eq!(sh("#!/usr/bin/perl -w"), "bash s.sh");
        let step = |f: &str| language_plan("rust", &d.join(f), d, "").unwrap().steps[0].join(" ");
        assert_eq!(step("a-b.rs"), "rustc --edition 2021 -g a-b.rs -o build/a-b");
        assert_eq!(step("a 1-b.rs"), "rustc --edition 2021 -g --crate-name a_1_b a 1-b.rs -o build/a 1-b");
    }

    #[test]
    fn typescript_modules_and_node_types() {
        let d = tmp("ts", &[("node_modules/@types/node/index.d.ts", ""), ("src/a.mts", "")]);
        let p = typescript_plan(&d.join("src/a.mts"), Some((20, 19)), true);
        assert_eq!(p.launch, Launch::Command(vec!["node".into(), "build/ts/a.mjs".into()]));
        let roots = d.join("node_modules/@types").display().to_string();
        assert!(p.steps[0].join(" ").ends_with(&format!("--typeRoots {roots} --types node a.mts")), "{:?}", p.steps);
    }

    #[test]
    fn cmake_folders_that_need_configuring() {
        let d = tmp("cmake", &[("CMakeLists.txt", "")]);
        assert_eq!(cmake_state(&d), CMakeState::Unconfigured);
        fs::create_dir_all(d.join("build")).unwrap();
        let cache = |dir: &Path| {
            let text = format!("# x\nCMAKE_CACHEFILE_DIR:INTERNAL={}\n", dir.display());
            fs::write(d.join("build/CMakeCache.txt"), text).unwrap();
        };
        cache(&d.join("build"));
        assert_eq!(cmake_state(&d), CMakeState::Unconfigured, "stopped by an error");
        fs::write(d.join("build/build.ninja"), "").unwrap();
        assert_eq!(cmake_state(&d), CMakeState::Ready);
        cache(Path::new("/gibt/es/nicht/build"));
        assert_eq!(cmake_state(&d), CMakeState::Elsewhere);
        cache(&std::env::temp_dir());
        assert_eq!(cmake_state(&d), CMakeState::Elsewhere);
    }

    #[test]
    fn make_output_names_missing_tools_and_folders() {
        assert_eq!(missing_in_make("make: gcc: No such file or directory"), Some("gcc"));
        assert_eq!(missing_in_make("make[1]: g++: No such file or directory"), Some("g++"));
        assert_eq!(missing_in_make("/bin/sh: 1: pkg-config: not found"), Some("pkg-config"));
        assert_eq!(missing_in_make("/bin/sh: line 1: cmake: command not found"), Some("cmake"));
        assert_eq!(missing_in_make("gcc: error: x.c: No such file or directory"), None);
        assert_eq!(missing_in_make("make: ./prog: No such file or directory"), None);
        let out = [
            "make -C a",
            "make[1]: Entering directory '/p/a'",
            "make[2]: Entering directory '/p/a/b c'",
            "make[2]: Leaving directory '/p/a/b c'",
            "make[1]: Leaving directory '/p/a'",
        ];
        let p = |s: &str| Some(PathBuf::from(s));
        let want = [(1, p("/p/a")), (2, p("/p/a/b c")), (3, p("/p/a")), (4, None)];
        assert_eq!(make_dirs(out.into_iter().enumerate()), want);
    }

    #[test]
    fn a_parallel_make_leaves_folders_in_any_order() {
        let out = [
            "make[1]: Entering directory '/p/a'",
            "make[1]: Entering directory '/p/b'",
            "make[1]: Leaving directory '/p/a'",
        ];
        let dirs = make_dirs(out.into_iter().enumerate());
        assert_eq!(dirs.last().unwrap(), &(2, Some(PathBuf::from("/p/b"))));
    }

    #[test]
    fn a_comment_in_the_shebang_is_no_argument() {
        assert_eq!(shell_of("#!/bin/bash -ex # strikt").unwrap(), ["bash", "-ex"]);
    }
}

#[cfg(test)]
mod make_tests {
    use super::*;

    const AVR: &str = "%.elf: %.c\n\tavr-gcc -mmcu=attiny85 -O2 -DF_CPU=8000000UL -o $@ $<\n\n%.hex: %.elf\n\tavr-objcopy -j .text -j .data -O ihex $< $@\n\nflash:\n\tavrdude -p t85 -c usbasp -U flash:w:prog.hex:i\n";

    fn skipped(u: MakeUse) -> String {
        match u {
            MakeUse::Skip(why) => why,
            u => panic!("make used: {u:?}"),
        }
    }

    #[test]
    fn the_avr_makefile_does_not_build_an_ordinary_example() {
        let why = skipped(makefile_use(AVR, "zaehler", true));
        assert_eq!(why, "Makefile baut zaehler nicht (Standardziel „flash“) – automatischer Bau");
        // A helper file without main() does not go to make either: avrdude would run.
        assert!(matches!(makefile_use(AVR, "lcd", false), MakeUse::Skip(_)));
        // CRLF and spaces before the recipe change nothing.
        let crlf = AVR.replace('\n', "\r\n").replace('\t', "    ");
        assert!(matches!(makefile_use(&crlf, "zaehler", true), MakeUse::Skip(_)));
    }

    #[test]
    fn a_cross_compiler_build_is_no_build_for_this_computer() {
        let all = format!("all: blink.hex\n{AVR}");
        let why = skipped(makefile_use(&all, "blink", true));
        assert!(why.contains("avr-gcc"), "{why}");
        let arm = "CC = arm-none-eabi-gcc\nfw.elf: fw.c\n\t$(CC) -o $@ $<\n";
        assert!(skipped(makefile_use(arm, "fw", true)).contains("arm-none-eabi-gcc"));
        let mmcu = "prog: prog.c\n\tgcc -mmcu=atmega8 -o prog prog.c\n";
        assert!(matches!(makefile_use(mmcu, "prog", true), MakeUse::Skip(_)));
        // The host's own triple is native.
        let host = format!("p: p.c\n\t{}-linux-gnu-gcc -o p p.c\n", std::env::consts::ARCH);
        assert_eq!(makefile_use(&host, "p", true), MakeUse::Default);
    }

    #[test]
    fn student_makefiles_still_build_with_make() {
        let shapes = [
            "all: prog\n\nprog: prog.o util.o\n\tgcc -o prog prog.o util.o\n",
            "prog: prog.o util.o\n\t$(CC) $^ -o $@\n",
            "CC=gcc\nCFLAGS=-Wall\nprog: prog.c\n",
            "CC=gcc\nall: prog\n",
            "TARGET = prog\nOBJECTS = prog.o util.o\n$(TARGET): $(OBJECTS)\n\tgcc $(OBJECTS) -o $(TARGET)\n%.o: %.c\n\tgcc -c $<\nclean:\n\trm -f *.o\n",
            ".PHONY: all clean\nall: prog\nprog: prog.c\n\t${CC} -o $@ $<\n",
            "# Kommentar\n\nprog : prog.c \\\n   util.c\n\tg++ -o prog prog.c util.c\n",
            "prog: prog.c\n\tclang-18 -o prog prog.c\n",
            "prog: prog.c ; gcc -o prog prog.c\n",
            "all: sub\nsub:\n\t$(MAKE) -C src prog\n",
        ];
        for m in shapes {
            assert_eq!(makefile_use(m, "prog", true), MakeUse::Default, "{m}");
            // A helper file of the project builds the project as before.
            assert_eq!(makefile_use(m, "util", false), MakeUse::Default, "{m}");
        }
    }

    #[test]
    fn the_gtk_example_builds_with_make() {
        let gtk = include_str!("../../../docs/beispiele/gtk/Makefile");
        assert_eq!(makefile_use(gtk, "main", true), MakeUse::Default);
        assert_eq!(makefile_use(gtk, "fenster", false), MakeUse::Default);
        // `$(wildcard *.c)`: any file of the folder may belong to it.
        assert_eq!(makefile_use(gtk, "noch-ein-main", true), MakeUse::Default);
    }

    #[test]
    fn a_makefile_for_other_programs_leaves_a_file_with_its_own_main_alone() {
        let m = "rechner: rechner.o hilfe.o\n\tgcc rechner.o hilfe.o -o rechner\n\nhilfe.o: hilfe.c hilfe.h\n\tgcc -Wall -O hilfe.c -c\n";
        let why = skipped(makefile_use(m, "uebung1", true));
        assert_eq!(why, "Makefile baut uebung1 nicht (Standardziel „rechner“) – automatischer Bau");
        assert_eq!(makefile_use(m, "rechner", true), MakeUse::Default);
        // hilfe.c has no main(): part of the project.
        assert_eq!(makefile_use(m, "hilfe", false), MakeUse::Default);
    }

    #[test]
    fn a_target_named_like_the_file_is_made_by_name() {
        let m = "flash:\n\t./upload.sh\n\nprog: prog.c\n\tgcc -o prog prog.c\n";
        assert_eq!(makefile_use(m, "prog", true), MakeUse::Target("prog".into()));
        let two = "all: eins\neins: eins.c\n\tgcc -o eins eins.c\nzwei: zwei.c\n\tgcc -o zwei zwei.c\n";
        assert_eq!(makefile_use(two, "zwei", true), MakeUse::Target("zwei".into()));
        assert_eq!(makefile_use(two, "eins", true), MakeUse::Default);
        // A target of the same name that builds nothing (or for another processor) is not made.
        let m = "flash:\n\t./upload.sh\nprog:\n\t./flash prog\n";
        assert!(matches!(makefile_use(m, "prog", true), MakeUse::Skip(_)));
    }

    #[test]
    fn default_goal_rules() {
        // Pattern rules, special targets and assignments are no default goal; .DEFAULT_GOAL is.
        let m = ".PHONY: clean\n%.o: %.c\n\tgcc -c $<\nX := 1\nclean:\n\trm -f *.o\nprog: prog.o\n\tgcc -o $@ $^\n";
        assert_eq!(
            skipped(makefile_use(m, "aufgabe", true)),
            "Makefile baut aufgabe nicht (Standardziel „clean“) – automatischer Bau"
        );
        let m = format!("{m}.DEFAULT_GOAL := prog\n");
        assert_eq!(makefile_use(&m, "prog", true), MakeUse::Default);
        // Target-specific variables, define blocks and conditionals are skipped.
        let m = "define HELP\nhelp:\n\techo hi\nendef\nifeq ($(X),1)\nprog: CFLAGS += -g\nendif\nprog: prog.c\n\tgcc -o prog prog.c\n";
        assert_eq!(makefile_use(m, "prog", true), MakeUse::Default);
        // `all` and the program's name are builds by name, whatever their recipe does.
        assert_eq!(makefile_use("all:\n\t@echo vom-makefile\n", "main", true), MakeUse::Default);
        assert_eq!(makefile_use("prog:\n\t./mach-es prog\n", "prog", true), MakeUse::Default);
        assert_eq!(skipped(makefile_use("", "p", true)), "Makefile hat kein Ziel – automatischer Bau");
        assert_eq!(
            skipped(makefile_use("X = 1\n# nur Kommentar\n", "p", true)),
            "Makefile hat kein Ziel – automatischer Bau"
        );
    }

    #[test]
    fn a_cmake_generated_makefile_builds() {
        let m = "# CMAKE generated file: DO NOT EDIT!\ndefault_target: all\n.PHONY : default_target\nall: cmake_check_build_system\n\t$(MAKE) $(MAKESILENT) -f CMakeFiles/Makefile2 all\nprog: cmake_check_build_system\n\t$(MAKE) $(MAKESILENT) -f CMakeFiles/Makefile2 prog\n";
        assert_eq!(makefile_use(m, "all", true), MakeUse::Default);
        // `make prog` builds just that program.
        assert_eq!(makefile_use(m, "prog", true), MakeUse::Target("prog".into()));
    }

    #[test]
    fn garbage_and_huge_makefiles_never_panic() {
        let junk = [
            "\0\u{1}\u{fffd}::::====\\",
            ":\n\t\n=\n$(\n${\n$(((((\n",
            "a: $(b\n\t$(\n",
            "\\\n\\\n\\",
            "a b c: : : ;;;\n\tgcc",
            "%:\n\tgcc\n",
            "X = $(X)$(X)\nY = $(X)$(X)$(X)$(X)\n$(Y): \n\tgcc\n",
            "a: a\n\ta\n",
            "a: b\nb: a\n",
        ];
        for j in junk {
            let _ = makefile_use(j, "a", true);
            let _ = makefile_use(j, "", false);
        }
        // Variables that double on every level stay bounded.
        let mut bomb = String::from("A0 = xxxxxxxxxxxxxxxx\n");
        for i in 1..40 {
            bomb.push_str(&format!("A{i} = $(A{0}) $(A{0})\n", i - 1));
        }
        bomb.push_str("$(A39): p.c\n\tgcc -o p p.c\n");
        let t = std::time::Instant::now();
        let _ = makefile_use(&bomb, "p", true);
        // A deep chain of prerequisites and a long file.
        let mut chain = String::new();
        for i in 0..20_000 {
            chain.push_str(&format!("t{i}: t{}\n", i + 1));
        }
        chain.push_str(&"x".repeat(1 << 20));
        assert!(matches!(makefile_use(&chain, "p", true), MakeUse::Skip(_)));
        assert!(t.elapsed() < std::time::Duration::from_secs(10));
    }

    #[test]
    fn exercise_flags_keep_what_changes_the_target() {
        let add: Vec<String> = [
            "-m32",
            "-O3",
            "-std=c99",
            "-DN=10",
            "-D",
            "M",
            "-Iinc",
            "-I",
            "lib",
            "-fsanitize=address",
            "-g",
            "-m64",
            "-UX",
            "-D",
        ]
        .map(String::from)
        .to_vec();
        assert_eq!(
            exercise_flags(&add),
            ["-m32", "-std=c99", "-DN=10", "-D", "M", "-Iinc", "-I", "lib", "-m64", "-UX"]
        );
        assert!(exercise_flags(&[]).is_empty());
        // Flags old exam tasks name for stack and address experiments stay too.
        let add: Vec<String> =
            ["-fno-stack-protector", "-no-pie", "-fno-pie", "-z", "execstack", "-static", "-Wall", "-O3"]
                .map(String::from)
                .to_vec();
        assert_eq!(exercise_flags(&add), ["-fno-stack-protector", "-no-pie", "-fno-pie", "-z", "execstack", "-static"]);
    }

    #[test]
    fn review_cases() {
        // A target named like the file that only uses another program is no build of it.
        let m = "CC=gcc\nall: prog\nprog: prog.c\n\t$(CC) -o prog prog.c\ntest: prog\n\t./prog < eingabe.txt\n";
        assert!(matches!(makefile_use(m, "test", true), MakeUse::Skip(_)));
        assert_eq!(makefile_use(m, "prog", true), MakeUse::Default);
        // make's built-in rules compile with $(CC): avr-gcc is no build for this computer.
        let m = "CC = avr-gcc\nCFLAGS = -mmcu=atmega328p\nflash: blink.hex\n\tavrdude -U flash:w:blink.hex\nblink.hex: blink\n\tavr-objcopy -O ihex blink blink.hex\nblink: blink.o\n";
        assert!(matches!(makefile_use(m, "util", false), MakeUse::Skip(_)));
        // A cross build stays one when a recipe also says "make" or "gcc".
        let m = "SRC = $(wildcard *.c)\nflash: main.hex\n\t./upload.sh\nmain.hex: main.elf\n\tavr-objcopy -O ihex $< $@\n\t@echo \"Auf den Chip: make flash\"\nmain.elf: $(SRC)\n\tavr-gcc -mmcu=atmega2560 -o $@ $^\n\t$(MAKE) size\n";
        assert!(matches!(makefile_use(m, "main", true), MakeUse::Skip(_)));
        // An echo line compiles nothing.
        assert!(matches!(makefile_use("info:\n\t@echo \"gcc fehlt\"\n", "x", true), MakeUse::Skip(_)));
        // Rules only in an included file: unknown, so make as before.
        let m = "PROG = blatt3\nSRCS = blatt3.c liste.c\ninclude ../common.mk\n";
        assert_eq!(makefile_use(m, "blatt3", true), MakeUse::Default);
    }

    #[test]
    fn wide_empty_expansions_and_many_prerequisites_stay_bounded() {
        let t = std::time::Instant::now();
        let mut m = String::from("A =\nB =");
        m.push_str(&" $(A)".repeat(64));
        m.push_str("\nC =");
        for _ in 0..64 {
            m.push_str(" $(B)");
        }
        for v in ["D", "E", "F", "G", "H", "I"] {
            m.push_str(&format!("\n{v} ={}", " $(C)".repeat(64)));
        }
        m.push_str("\nall: $(I) $(H)\n\tgcc -o all all.c\n");
        let _ = makefile_use(&m, "p", true);
        let mut m = String::new();
        for i in 0..64 {
            m.push_str(&format!("{}: ; true\n", (0..200).map(|j| format!("%.y{i}_{j}")).collect::<Vec<_>>().join(" ")));
        }
        m.push_str("all: ; true\n");
        for _ in 0..200 {
            m.push_str(&format!("all: {}\n", "a.x ".repeat(500)));
        }
        let _ = makefile_use(&m, "p", true);
        assert!(t.elapsed() < std::time::Duration::from_secs(10), "{:?}", t.elapsed());
    }

    #[test]
    fn make_mode_texts() {
        assert_eq!(MakeMode::parse("auto"), Some(MakeMode::Auto));
        assert_eq!(MakeMode::parse("Always"), Some(MakeMode::Always));
        assert_eq!(MakeMode::parse(" never "), Some(MakeMode::Never));
        assert_eq!(MakeMode::parse("ja"), None);
    }

    #[test]
    fn detect_for_follows_the_mode() {
        let d = std::env::temp_dir().join(format!("myde-make-mode-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("Makefile"), AVR).unwrap();
        let read = |p: &Path| std::fs::read_to_string(p).ok();
        let (k, u) = detect_for(&d, &d.join("zaehler.c"), true, MakeMode::Auto, &[], &read);
        assert_eq!(k, Kind::Auto);
        assert!(matches!(u, Some(MakeUse::Skip(_))));
        assert_eq!(
            detect_for(&d, &d.join("zaehler.c"), true, MakeMode::Always, &[], &read),
            (Kind::Make, Some(MakeUse::Default))
        );
        assert_eq!(detect_for(&d, &d.join("zaehler.c"), true, MakeMode::Never, &[], &read), (Kind::Auto, None));
        // A skipped Makefile of an in-source CMake build leaves CMake (if it names the file).
        std::fs::write(d.join("CMakeLists.txt"), "project(x)\nadd_executable(a zaehler.c)\n").unwrap();
        assert_eq!(detect_for(&d, &d.join("zaehler.c"), true, MakeMode::Auto, &[], &read).0, Kind::CMake);
        // Unreadable (too big, a FIFO): make as before.
        let none = |_: &Path| None;
        assert_eq!(
            detect_for(&d, &d.join("zaehler.c"), true, MakeMode::Auto, &[], &none),
            (Kind::Make, Some(MakeUse::Default))
        );
        std::fs::remove_dir_all(&d).unwrap();
        assert_eq!(detect_for(&d, &d.join("x.c"), true, MakeMode::Auto, &[], &read), (Kind::Auto, None));
    }
}

#[cfg(test)]
mod review_fix_tests {
    use super::*;

    fn skips(m: &str, stem: &str, own_main: bool) -> bool {
        matches!(makefile_use(m, stem, own_main), MakeUse::Skip(_))
    }

    #[test]
    fn a_shell_call_in_the_flags_does_not_claim_every_file() {
        // A GTK Makefile: pkg-config only in the recipe.
        let m = "fenster: fenster.c\n\tgcc -Wall -O $(shell pkg-config --cflags gtk4) fenster.c $(shell pkg-config --libs gtk4) -lm -o fenster\n";
        assert!(skips(m, "zahlen", true));
        assert_eq!(makefile_use(m, "fenster", true), MakeUse::Default);
        let m = "CFLAGS = -Wall $(shell pkg-config --cflags gtk4)\nLDLIBS = $(shell pkg-config --libs gtk4)\nfenster: fenster.c\n";
        assert!(skips(m, "zahlen", true));
        assert_eq!(makefile_use(m, "fenster", true), MakeUse::Default);
        // In the prerequisites a computed list still takes in every file.
        let m = "SRCS = $(wildcard *.c)\nprog: $(SRCS)\n\tgcc -o prog $(SRCS)\n";
        assert_eq!(makefile_use(m, "aufgabe", true), MakeUse::Default);
    }

    #[test]
    fn all_for_a_document_is_no_build() {
        let m = "all: skript.pdf\n\n%.pdf: %.tex\n\tpdflatex $<\n\nclean:\n\trm -f *.aux *.log\n";
        assert!(skips(m, "aufgabe", true));
        assert!(skips(m, "util", false));
        // `all` without prerequisites that make knows still says "build".
        assert_eq!(makefile_use("all:\n\t@echo vom-makefile\n", "main", true), MakeUse::Default);
    }

    #[test]
    fn tab_indented_assignments_before_the_first_rule_count() {
        let m = "ifeq ($(OS),Windows_NT)\n\tTARGET = prog.exe\nelse\n\tTARGET = prog\nendif\n\n$(TARGET): prog.c\n\t$(CC) -o $@ $<\n\nclean:\n\trm -f $(TARGET)\n";
        assert_eq!(makefile_use(m, "prog", true), MakeUse::Default);
    }

    #[test]
    fn an_exhausted_budget_means_make_as_before() {
        let objs = "a.o ".repeat(1000);
        let mut m = format!("build: prog\nprog: prog.c\n\tgcc -o prog prog.c\nO = {objs}\n");
        for i in 0..2500 {
            m.push_str(&format!("x{i}: $(O)\n"));
        }
        assert_eq!(makefile_use(&m, "prog", true), MakeUse::Default);
        assert_eq!(makefile_use(&m, "aufgabe", true), MakeUse::Default);
    }

    #[test]
    fn host_compiler_wrappers_are_native() {
        for cc in ["musl-gcc", "musl-clang", "colorgcc", "ccache gcc", "distcc gcc"] {
            let m = format!("CC = {cc}\nprog: prog.c\n\t$(CC) -static -o $@ $<\n");
            assert_eq!(makefile_use(&m, "prog", true), MakeUse::Default, "{cc}");
        }
        assert!(skips("CC = ccache avr-gcc\nprog: prog.c\n\t$(CC) -o $@ $<\n", "prog", true));
    }

    #[test]
    fn a_cross_compiler_only_in_a_conditional_is_no_cross_build() {
        let m =
            "CC = gcc\nCFLAGS = -Wall\nifdef MCU\nCC = avr-gcc\nCFLAGS += -mmcu=$(MCU)\nendif\n\nprog: prog.o util.o\n";
        assert_eq!(makefile_use(m, "prog", true), MakeUse::Default);
        assert_eq!(makefile_use(m, "util", false), MakeUse::Default);
        // Unconditional, it is.
        let m = "CC = avr-gcc\nCFLAGS = -mmcu=atmega328p\nprog: prog.o util.o\n";
        assert!(skips(m, "prog", true));
        // A file named only in a conditional still belongs to the project.
        let m = "SRCS = main.c\nifdef EXTRA\nSRCS += extra.c\nendif\nprog: $(SRCS)\n\t$(CC) -o $@ $^\n";
        assert_eq!(makefile_use(m, "extra", true), MakeUse::Default);
        assert!(skips(m, "fremd", true));
    }

    #[test]
    fn a_word_in_a_recipe_does_not_name_a_file() {
        let m = "prog: prog.c\n\tgcc -o prog prog.c\ncheck: prog\n\t./prog --run test\n";
        assert!(skips(m, "test", true));
        assert_eq!(makefile_use(m, "prog", true), MakeUse::Default);
        // `-o name`, `name.c` and `name.o` in a recipe do.
        let m = "all: x\nx:\n\tgcc -c util.c\n\tgcc -o aufgabe aufgabe.c util.o\n";
        assert_eq!(makefile_use(m, "aufgabe", true), MakeUse::Default);
    }

    #[test]
    fn an_unresolved_prerequisite_list_means_make() {
        let m = "SRCS := $(wildcard *.c)\nPROGS := $(SRCS:.c=)\nCFLAGS = -Wall -g\n\nprograms: $(PROGS)\n\nclean:\n\trm -f $(PROGS)\n";
        assert_eq!(makefile_use(m, "uebung1", true), MakeUse::Default);
        assert_eq!(makefile_use(m, "util", false), MakeUse::Default);
    }

    #[test]
    fn exercise_flags_keep_the_dialect_and_the_stack_flags() {
        let add: Vec<String> =
            ["-ansi", "--std=c89", "-isystem", "inc", "-zexecstack", "-Wl,-z,execstack", "-O2", "-g", "-isystem"]
                .map(String::from)
                .to_vec();
        assert_eq!(exercise_flags(&add), ["-ansi", "--std=c89", "-isystem", "inc", "-zexecstack", "-Wl,-z,execstack"]);
    }
}

#[cfg(test)]
mod round2_tests {
    use super::*;

    fn skips(m: &str, stem: &str, own_main: bool) -> bool {
        matches!(makefile_use(m, stem, own_main), MakeUse::Skip(_))
    }

    const SUBST: &str = "SRCS = main.c list.c\nOBJS = $(SRCS:.c=.o)\nprog: $(OBJS)\n\t$(CC) -o $@ $^\n";
    const PATSUBST: &str =
        "SRCS = main.c list.c\nOBJS = $(patsubst %.c,%.o,$(SRCS))\nprog: $(OBJS)\n\t$(CC) -o $@ $^\n";
    const ADDPREFIX: &str =
        "OBJS = main.o list.o\nprog: $(addprefix obj/,$(OBJS))\n\t$(CC) -o $@ $^\nobj/%.o: %.c\n\t$(CC) -c $< -o $@\n";
    const BASENAME: &str = "PROGS = $(basename $(wildcard blatt*.c))\nall: $(PROGS)\n";

    #[test]
    fn computed_lists_of_the_sources_are_read_not_open() {
        for m in [SUBST, PATSUBST, ADDPREFIX] {
            assert!(skips(m, "other", true), "{m}");
            assert!(!skips(m, "main", true), "{m}");
            assert!(!skips(m, "list", false), "{m}");
        }
        // `$(wildcard …)` stays open: every file may be one of them.
        assert!(!skips(BASENAME, "blatt3", true));
        let mk = Makefile::parse("A = src/x.c y.c\nB = $(notdir $(A:.c=.o))\nC = $(basename src/a.b/c d.tar.gz)\n");
        assert_eq!(mk.expand("$(B) $(addsuffix .h,$(basename $(A)))"), "x.o y.o src/x.h y.h");
        assert_eq!(
            mk.expand("$(C) $(patsubst %.o,obj/%.o,$(B)) $(A:x.c=z.c)"),
            "src/a.b/c d.tar obj/x.o obj/y.o src/z.c y.c"
        );
        assert_eq!(mk.expand("$(patsubst %.c,%.o,$(wildcard *.c))"), "$(wildcard *.c)");
    }

    #[test]
    fn all_that_only_uploads_is_no_build() {
        // Review round 2: the upload stand-in of the reviewer (the tool only in a shell comment).
        assert!(skips("all:\n\ttouch MARKER # avrdude -p m328p -U flash:w:main.hex\n", "main", true));
        for tool in [
            "avrdude -p m328p",
            "dfu-util -D x.bin",
            "st-flash write x.bin 0x8000000",
            "openocd -f board.cfg",
            "esptool.py write_flash 0 x.bin",
            "picotool load x.uf2",
            "./upload.sh main.hex",
            "sh download.sh",
            "sh flash.sh",
        ] {
            assert!(skips(&format!("all:\n\t{tool}\n"), "main", true), "{tool}");
            assert!(skips(&format!("main:\n\t@{tool}\n"), "main", true), "{tool}");
        }
        // `all` that builds, or only echoes, stays make.
        assert_eq!(makefile_use("all:\n\t@echo vom-makefile\n", "main", true), MakeUse::Default);
        assert_eq!(
            makefile_use("all:\n\tgcc -o main main.c\n\tavrdude -U flash:w:main\n", "main", true),
            MakeUse::Default
        );
        // `[build] upload_tools` replaces the list.
        let own = ["my-flasher".to_string()];
        assert!(matches!(makefile_use_with("all:\n\tmy-flasher x\n", "main", true, &own), MakeUse::Skip(_)));
        assert_eq!(makefile_use_with("all:\n\tavrdude x\n", "main", true, &own), MakeUse::Default);
    }
}

#[cfg(test)]
mod round3_tests {
    use super::*;

    #[test]
    fn only_an_unchanged_program_of_myde_s_own_build_is_left_out() {
        let d = std::env::temp_dir().join(format!("myde-round4-auto-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("build/CMakeFiles/app.dir")).unwrap();
        for f in ["build/main", "build/app", "prog"] {
            std::fs::write(d.join(f), "x").unwrap();
        }
        let list = d.join("state/autobuilds.txt");
        let found = || ["build/main", "build/app", "prog"].map(|f| d.join(f)).to_vec();
        let names =
            |v: Vec<PathBuf>| v.iter().map(|p| p.strip_prefix(&d).unwrap().display().to_string()).collect::<Vec<_>>();
        // Nothing noted (no list yet): all count.
        assert_eq!(names(without_auto_builds(found(), &list, &[])), ["build/main", "build/app", "prog"]);
        record_auto_build(&list, &d.join("build/main"));
        assert_eq!(names(without_auto_builds(found(), &list, &[])), ["build/app", "prog"]);
        // Written anew by make (another size): make's again.
        std::fs::write(d.join("build/main"), "make's").unwrap();
        assert_eq!(names(without_auto_builds(found(), &list, &[])), ["build/main", "build/app", "prog"]);
        // An explicit Makefile target is make's, even unchanged from myDE's build.
        record_auto_build(&list, &d.join("build/main"));
        assert_eq!(
            names(without_auto_builds(found(), &list, &[d.join("build/main")])),
            ["build/main", "build/app", "prog"]
        );
        let mk = "BUILD = build\n$(BUILD)/main: main.c\n\tcc -o $@ $<\n.PHONY: clean\nclean:\n\trm -f x\n%.o: %.c\n\tcc -c $<\n";
        assert_eq!(makefile_targets(mk, &d), [d.join("build/main"), d.join("clean")]);
        assert_eq!(makefile_targets("./prog: a.o\n", &d), [d.join("prog")]);
        // CMake: only its targets in build/.
        assert_eq!(names(cmake_targets(found(), &d)), ["build/app", "prog"]);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_cmake_project_that_does_not_name_the_file_leaves_it_to_the_automatic_build() {
        let d = std::env::temp_dir().join(format!("myde-round3-cmake-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let read = |p: &Path| std::fs::read_to_string(p).ok();
        let cmake = |text: &str| {
            std::fs::write(d.join("CMakeLists.txt"), text).unwrap();
            (
                detect_for(&d, &d.join("zaehler.c"), true, MakeMode::Auto, &[], &read),
                detect_for(&d, &d.join("main.c"), true, MakeMode::Auto, &[], &read).0,
                detect_for(&d, &d.join("util.c"), false, MakeMode::Auto, &[], &read).0,
                detect_for(&d, &d.join("zaehler.c"), true, MakeMode::Always, &[], &read).0,
            )
        };
        let (other, main, helper, always) =
            cmake("cmake_minimum_required(VERSION 3.10)\nproject(p C)\nadd_executable(app main.c util.c)\n");
        assert_eq!(other.0, Kind::Auto);
        assert!(matches!(other.1, Some(MakeUse::Skip(_))));
        assert_eq!((main, helper, always), (Kind::CMake, Kind::CMake, Kind::CMake));
        // Its path relative to the CMakeLists.txt, in any list, or a GLOB: CMake as before.
        for text in [
            "set(SRC zaehler.c)\nadd_executable(a ${SRC})\n",
            "add_executable(a \"./zaehler.c\")\n",
            "add_executable(a ${CMAKE_CURRENT_SOURCE_DIR}/zaehler.c)\n",
            "add_executable(a sub/../zaehler.c)\n",
            "file(GLOB SRC *.c)\nadd_executable(a ${SRC})\n",
            "file(GLOB_RECURSE S src/*.c)\n",
            "aux_source_directory(. SRC)\n",
        ] {
            assert_eq!(cmake(text).0.0, Kind::CMake, "{text}");
        }
        // Another file of the same name (review round 4 C), another language, or a path with a
        // variable it cannot resolve: the automatic build (the safe side).
        for text in [
            "add_executable(a src/zaehler.c)\n",
            "add_executable(a zaehler.cpp)\n",
            "add_executable(a ${SRC_DIR}/zaehler.c)\n",
        ] {
            assert_eq!(cmake(text).0.0, Kind::Auto, "{text}");
        }
        // A file in a subfolder, named with it.
        std::fs::write(d.join("CMakeLists.txt"), "add_executable(a src/zaehler.c)\n").unwrap();
        assert_eq!(detect_for(&d, &d.join("src/zaehler.c"), true, MakeMode::Auto, &[], &read).0, Kind::CMake);
        std::fs::remove_dir_all(&d).unwrap();
    }
}

#[cfg(test)]
mod pattern_tests {
    use super::*;

    /// The shape of the general Makefile templates: one program per `.c` file through `%: %.c`,
    /// the program list computed, helper objects in a variable.
    const PER_FILE: &str = "CC = gcc\nCFLAGS = -Wall -O $(shell pkg-config --cflags gtk4)\nCOMMON =\n\
        SRCS := $(filter-out $(COMMON),$(wildcard *.c))\nPROGS := $(basename $(shell grep -l main $(SRCS)))\n\
        OBJS := $(COMMON:.c=.o)\nHDRS := $(wildcard *.h)\n\nall: $(PROGS)\n\n\
        %: %.c $(OBJS) $(HDRS)\n\t$(CC) $(CFLAGS) -o $@ $(filter %.c %.o,$^) $(LDLIBS)\n\n\
        %.o: %.c $(HDRS)\n\t$(CC) $(CFLAGS) -c -o $@ $<\n\n$(OBJS):\n\nMakefile makefile GNUmakefile: ;\n\n\
        run-%: %\n\t./$<\n\nclean:\n\trm -f $(PROGS)\n\n.PHONY: all clean\n";

    fn beside(m: &str, stem: &str, own_main: bool) -> MakeUse {
        let file = format!("{stem}.c");
        makefile_use_in(m, stem, own_main, &UPLOAD_TOOLS.map(String::from), Some(&file))
    }

    fn not_by_name(m: &str, stem: &str) {
        let got = beside(m, stem, true);
        assert!(!matches!(got, MakeUse::Target(_)), "{stem}: {got:?}\n{m}");
    }

    #[test]
    fn a_program_per_file_is_made_by_name() {
        assert_eq!(beside(PER_FILE, "aufgabe3", true), MakeUse::Target("aufgabe3".into()));
        // Not in the Makefile's folder, or through the old entry point: make as before.
        assert_eq!(makefile_use_in(PER_FILE, "aufgabe3", true, &[], None), MakeUse::Default);
        assert_eq!(makefile_use(PER_FILE, "aufgabe3", true), MakeUse::Default);
        // A helper file without main() has no program of its own.
        assert_eq!(beside(PER_FILE, "liste", false), MakeUse::Default);
        // A prerequisite line without a recipe (`aufgabe3: liste.o`) leaves the recipe to the pattern.
        let m = format!("{PER_FILE}aufgabe3: liste.o\n");
        assert_eq!(beside(&m, "aufgabe3", true), MakeUse::Target("aufgabe3".into()));
        // The template with helpers set (`liste.o:` names the object only).
        let m = PER_FILE.replace("COMMON =\n", "COMMON = liste.c\n").replace("$(OBJS):\n", "liste.o:\n");
        assert_eq!(beside(&m, "aufgabe3", true), MakeUse::Target("aufgabe3".into()));
    }

    #[test]
    fn a_file_that_belongs_to_another_program_keeps_plain_make() {
        // main.c is part of prog: `make main` would link it alone.
        not_by_name("prog: main.o liste.o\n\tgcc -o prog main.o liste.o\n%: %.c\n\tgcc -o $@ $<\n", "main");
        // Only through a variable, and without a recipe of its own (make's built-in link rule).
        not_by_name("OBJS = main.o liste.o\nprog: $(OBJS)\n%: %.c\n\tgcc -o $@ $<\n", "main");
        // Review: named only in the link recipe, or in a variable the recipe uses.
        not_by_name("all: prog\nprog: liste.h\n\tgcc -Wall -o prog main.c liste.c\n%: %.c\n\tgcc -o $@ $<\n", "main");
        not_by_name(
            "SRC = main.c liste.c\nall: prog\nprog: $(HDRS)\n\t$(CC) -o prog $(SRC)\n%: %.c\n\t$(CC) -o $@ $<\n",
            "main",
        );
        // Review: lists myDE cannot compute.
        for m in [
            "SRCS = $(wildcard *.c)\nOBJS = $(SRCS:.c=.o)\nprog: $(OBJS)\n\tgcc -o $@ $^\n%: %.c\n\tgcc -o $@ $<\n",
            "OBJS := $(patsubst %.c,%.o,$(wildcard *.c))\nprog: $(OBJS)\n\t$(CC) -o $@ $^\n%: %.c\n\t$(CC) -o $@ $<\n",
            ".DEFAULT_GOAL := prog\nprog: $(wildcard *.c)\n\tgcc -o $@ $^\n%: %.c\n\tgcc -o $@ $<\n",
            "SRCS = a.c b.c\nOBJS = $(foreach f,$(SRCS),$(f:.c=.o))\nprog: $(OBJS)\n\tgcc -o $@ $^\n%: %.c\n\tgcc -o $@ $<\n",
            "SRCS = a.c b.c\nOBJS = $(sort $(SRCS:.c=.o))\nprog: $(OBJS)\n\tgcc -o $@ $^\n%: %.c\n\tgcc -o $@ $<\n",
            "ifeq ($(MODE),multi)\nprog: main.o liste.o\n\tgcc -o $@ $^\nendif\nall: $(PROGS)\n%: %.c\n\tgcc -o $@ $<\n",
        ] {
            not_by_name(m, "main");
        }
        // Part of a program the default goal does not reach, named only as its prerequisite.
        not_by_name("all: $(PROGS)\nextra: main.o liste.o\n\t$(CC) -o $@ $^\n%: %.c\n\tgcc -o $@ $<\n", "main");
        // Review: rules from an include are unknown.
        not_by_name("include common.mk\nall: $(PROGS)\n%: %.c\n\tgcc -o $@ $<\n", "main");
        not_by_name("-include deps.mk\nPROGS = a b\nall: $(PROGS)\n%: %.c\n\tgcc -o $@ $<\n", "main");
        // A rule of its own with a recipe decides as before (here: by name, it builds the file).
        let m = "all: $(PROGS)\nzaehler: zaehler.c\n\tgcc -o zaehler zaehler.c\n%: %.c\n\tgcc -o $@ $<\n";
        assert_eq!(beside(m, "zaehler", true), MakeUse::Target("zaehler".into()));
    }

    #[test]
    fn make_s_own_choice_of_pattern_and_odd_names_count() {
        // make takes the pattern with the shortest stem: `run-%: %` makes run-x from x.
        not_by_name(PER_FILE, "run-x");
        not_by_name("all: $(PROGS)\n%: %.c\n\tgcc -o $@ $<\nbench-%: %\n\t./$< --bench\n", "bench-sort");
        // Targets of the Makefile itself and names make reads otherwise.
        for stem in ["clean", "all", "Makefile", "makefile", "-v", "a b", "x=1", "a$b"] {
            not_by_name(PER_FILE, stem);
        }
        // A phony name without a recipe.
        not_by_name("all: $(PROGS)\n%: %.c\n\tgcc -o $@ $<\n.PHONY: test\n", "test");
        // A C++ file beside `%: %.c` is not made by it (`make x` would build x.c).
        let m = "all: $(PROGS)\n%: %.c\n\tgcc -o $@ $<\n";
        let got = makefile_use_in(m, "x", true, &[], Some("x.cpp"));
        assert!(!matches!(got, MakeUse::Target(_)), "{got:?}");
        // `%: %.o` makes it from an object, not from this file: no guess.
        not_by_name("all: $(PROGS)\n%: %.o\n\tgcc -o $@ $^\n", "zaehler");
        // Names with a hyphen or a dot are fine.
        assert_eq!(beside(PER_FILE, "teil-2b", true), MakeUse::Target("teil-2b".into()));
    }

    /// `detect_for` names the program only for a file in the Makefile's own folder: the pattern
    /// rule takes `%.c` relative to it, so `sub/aufgabe.c` is not what `make aufgabe` builds.
    #[test]
    fn only_a_file_beside_the_makefile_is_made_by_name() {
        let d = std::env::temp_dir().join(format!("myde-pattern-beside-{}", std::process::id()));
        std::fs::create_dir_all(d.join("sub")).unwrap();
        std::fs::write(d.join("Makefile"), PER_FILE).unwrap();
        let read = |p: &Path| std::fs::read_to_string(p).ok();
        let here = detect_for(&d, &d.join("aufgabe.c"), true, MakeMode::Auto, &[], &read);
        assert_eq!(here, (Kind::Make, Some(MakeUse::Target("aufgabe".into()))));
        let below = detect_for(&d, &d.join("sub/aufgabe.c"), true, MakeMode::Auto, &[], &read);
        assert!(!matches!(below.1, Some(MakeUse::Target(_))), "{below:?}");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn patterns_that_do_not_make_the_program_change_nothing() {
        // `%.o: %.c` and `%.elf: %.c` do not make `stem`; AVR stays the automatic build.
        let avr = "%.elf: %.c\n\tavr-gcc -mmcu=atmega328p $< -o $@\n\n%.hex: %.elf\n\t\
            avr-objcopy -O ihex $< $@\n\ndownload:\n\t./download.sh\n";
        assert!(matches!(beside(avr, "blink", true), MakeUse::Skip(_)));
        let m = "SRCS = $(wildcard *.c)\nprog: $(SRCS:.c=.o)\n\tgcc -o $@ $^\n%.o: %.c\n\tgcc -c $<\n";
        assert_eq!(beside(m, "aufgabe", true), MakeUse::Default);
        // A pattern rule with a cross compiler builds no program for this computer.
        not_by_name("all: $(PROGS)\n%: %.c\n\tavr-gcc -mmcu=attiny85 -o $@ $<\n", "blink");
        not_by_name(
            "CC = avr-gcc\nCFLAGS = -mmcu=atmega328p\nall: $(PROGS)\n%: %.c\n\t$(CC) $(CFLAGS) -o $@ $<\n",
            "blink",
        );
        // A pattern from another source (`%: %.S`) does not name the C file.
        not_by_name("all: $(PROGS)\n%: %.S\n\tgcc -o $@ $<\n", "aufgabe");
        // Static pattern rules decide as before.
        not_by_name("PROGS = $(basename $(wildcard *.c))\nall: $(PROGS)\n$(PROGS): %: %.c\n\tgcc -o $@ $<\n", "a");
    }
}
