//! QA round 7 (mutation testing): what Shift+F10 runs (build.rs) and how a file's language is
//! found (lang.rs), where the earlier tests left mutants alive.

use myde_core::build::{self, BYTE_COLUMNS};
use std::path::{Path, PathBuf};

fn strings(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

/// A fresh folder with `files` (path, text) in it.
fn project(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let d = std::env::temp_dir().join(format!("myde-qa7-core-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    for (f, text) in files {
        let p = d.join(f);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// What Shift+F10 starts for `file`, paths relative to `root`.
fn command(lang: &str, file: &Path, root: &Path) -> String {
    let plan = build::language_plan(lang, file, root, "").unwrap();
    let build::Launch::Command(argv) = plan.launch else { panic!("{:?}", plan.launch) };
    let prefix = format!("{}/", root.display());
    argv.iter().map(|a| a.replace(&prefix, "")).collect::<Vec<_>>().join(" ")
}

/// Runs `f` on its own thread; an endless loop fails the test instead of hanging it.
fn within_5s<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(f());
    });
    rx.recv_timeout(std::time::Duration::from_secs(5)).expect("hung or panicked")
}

/// The byte-column option is added only for a compiler that accepts it, remembered per compiler.
#[test]
fn byte_columns_only_for_a_compiler_that_knows_them() {
    assert!(build::with_byte_columns(Vec::new()).is_empty());
    // `true` accepts any option, `false` none: the answer of one must not stick to the other.
    assert_eq!(build::with_byte_columns(strings(&["true", "a.c"])), strings(&["true", "a.c", BYTE_COLUMNS]));
    assert_eq!(build::with_byte_columns(strings(&["false", "a.c"])), strings(&["false", "a.c"]));
    assert_eq!(build::with_byte_columns(strings(&["true"])), strings(&["true", BYTE_COLUMNS]), "asked again");
    let none = strings(&["myde-gibt-es-nicht-cc", "-o", "x"]);
    assert_eq!(build::with_byte_columns(none.clone()), none);
}

#[test]
fn compile_flags_keep_only_complete_warning_options() {
    let flags =
        build::safe_compile_flags("-W\n-Wall\n-Wl,-rpath,x\n-D\n-DX=1\n-std=\n-std=c11\n-I\n-Iinc", Path::new("/p"));
    assert_eq!(flags, strings(&["-Wall", "-DX=1", "-std=c11", "-I/p/inc"]));
}

/// `main.c` that includes `main.h`, or a C++ source pulled in by two headers: each file is built
/// once, and the started file never counts as a skipped second `main()`.
#[test]
fn every_source_is_built_once() {
    let d = project(
        "once",
        &[
            ("main.c", "#include \"main.h\"\nint main(void) { return 0; }\n"),
            ("main.h", "int f(void);\n"),
            ("app.cpp", "#include \"a.h\"\n#include \"a.hpp\"\nint main() {}\n"),
            ("a.h", ""),
            ("a.hpp", ""),
            ("a.cpp", "int a() { return 1; }\n"),
        ],
    );
    let read = |p: &Path| std::fs::read_to_string(p).ok();
    let main = d.join("main.c");
    let root = d.clone();
    let s = within_5s(move || build::auto_sources(&main, &root, &read));
    assert_eq!((s.files, s.skipped), (vec![d.join("main.c")], Vec::new()));
    let s = build::auto_sources_ext(&d.join("app.cpp"), &d, &read, build::CPP_SOURCES);
    assert_eq!(s.files, [d.join("app.cpp"), d.join("a.cpp")]);
}

/// Sources of 4 MiB and more beside the started file are not read (`go run` gets no such helper).
#[test]
fn huge_helper_sources_are_left_out() {
    let main = "package main\n\nfunc main() { helfer() }\n";
    let mut big = String::from("package main\n\nfunc helfer() {}\n//");
    big.push_str(&"x".repeat((1 << 22) - big.len()));
    assert_eq!(big.len(), 1 << 22);
    let d = project("big", &[("main.go", main), ("helfer.go", &big)]);
    assert_eq!(command("go", &d.join("main.go"), &d), "go run main.go");
    big.pop();
    std::fs::write(d.join("helfer.go"), &big).unwrap();
    assert_eq!(command("go", &d.join("main.go"), &d), "go run main.go helfer.go", "just below the limit");
}

/// Cargo packages: `[[example]]` and `[[bin]]` tables, and when `cargo run` needs `--bin`.
#[test]
fn cargo_programs_of_bin_and_example_tables() {
    let toml = "[package]\nname = \"paket\"\n\n[[bin]]\nname = \"werkzeug\"\npath = \"src/werkzeug.rs\"\n\n[[example]]\nname = \"probe\"\npath = \"tools/probe.rs\"\n";
    let d = project(
        "cargo",
        &[("Cargo.toml", toml), ("src/main.rs", "fn main() {}"), ("src/werkzeug.rs", ""), ("tools/probe.rs", "")],
    );
    assert_eq!(command("rust", &d.join("tools/probe.rs"), &d), "cargo run -q --example probe");
    assert_eq!(command("rust", &d.join("src/werkzeug.rs"), &d), "cargo run -q --bin werkzeug");
    assert_eq!(command("rust", &d.join("src/main.rs"), &d), "cargo run -q --bin paket", "several programs");
    // Only examples beside it: `cargo run` knows the one program.
    let only_examples = "[package]\nname = \"paket\"\n\n[[example]]\nname = \"probe\"\npath = \"tools/probe.rs\"\n";
    std::fs::write(d.join("Cargo.toml"), only_examples).unwrap();
    assert_eq!(command("rust", &d.join("src/main.rs"), &d), "cargo run -q");
    // `src/bin/` alone makes several programs too.
    std::fs::write(d.join("Cargo.toml"), "[package]\nname = \"paket\"\n").unwrap();
    std::fs::create_dir_all(d.join("src/bin")).unwrap();
    assert_eq!(command("rust", &d.join("src/main.rs"), &d), "cargo run -q --bin paket");
}

/// Go helpers: names of a `type ( … )` block count as declared, another package is no helper.
#[test]
fn go_helpers_by_declared_names_and_package() {
    let d = project(
        "gonames",
        &[
            ("main.go", "package main\n\nfunc main() { p := Punkt{}; _ = p }\n"),
            ("typen.go", "package main\n\ntype (\n\tPunkt struct{}\n\tLinie struct{}\n)\n"),
            ("zweite.go", "package main\n\nfunc Linie() int { return 1 }\n"),
            ("geo.go", "package geometrie\n\nfunc Flaeche() {}\n"),
        ],
    );
    assert_eq!(command("go", &d.join("main.go"), &d), "go run main.go typen.go", "Linie twice: not zweite.go");
    std::fs::write(d.join("main.go"), "package main\n\nfunc main() { Flaeche() }\n").unwrap();
    assert_eq!(command("go", &d.join("main.go"), &d), "go run main.go", "package geometrie is no helper");
}

/// Go files for another system or processor are no helpers; those for this one are.
#[test]
fn go_helpers_for_other_systems_are_left_out() {
    let (here, there) = match std::env::consts::ARCH {
        "x86_64" => ("amd64", "arm64"),
        "aarch64" => ("arm64", "amd64"),
        _ => return,
    };
    let main = "package main\n\nfunc main() { helfer() }\n";
    let helper = "package main\n\nfunc helfer() {}\n";
    for (name, taken) in [
        ("helfer_windows.go", false),
        ("helfer_darwin_arm64.go", false),
        (&format!("helfer_{there}.go")[..], false),
        (&format!("helfer_{here}.go")[..], true),
        (&format!("helfer_linux_{here}.go")[..], true),
        ("helfer_linux.go", true),
    ] {
        let d = project("goos", &[("main.go", main), (name, helper)]);
        let want = if taken { format!("go run main.go {name}") } else { "go run main.go".to_string() };
        assert_eq!(command("go", &d.join("main.go"), &d), want, "{name}");
    }
}
