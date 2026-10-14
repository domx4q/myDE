//! What Shift+F10 builds and runs (Spec 7.3): make, CMake or the automatic gcc build that
//! follows `#include "x.h"` to the `x.c` next to it.

use crate::symbols::{SymKind, scan};
use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::path::{Component, Path, PathBuf};

/// Safety net against pathological include graphs.
const MAX_FILES: usize = 500;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Make,
    CMake,
    Auto,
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

/// Sources of the automatic build: `main` plus every `x.c` next to an included `x.h`,
/// transitively. Includes resolve relative to the including file, then to `root`.
/// `read` returns a file's text (open buffer or disk).
pub fn auto_sources(main: &Path, root: &Path, read: &dyn Fn(&Path) -> Option<String>) -> Sources {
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
            let c = h.with_extension("c");
            if h.extension().is_some_and(|e| e == "h") && c.is_file() && !seen.contains(&c) {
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
    if let Some(stem) = stem
        && let Some(p) = cands.iter().find(|p| p.file_name().and_then(|n| n.to_str()) == Some(stem))
    {
        return Choice::One(p.clone());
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

fn signal_name(s: i32) -> &'static str {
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
        other => other,
    };
    format!("{cmd} nicht gefunden (sudo apt install {pkg})")
}

#[cfg(test)]
mod tests {
    use super::*;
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
