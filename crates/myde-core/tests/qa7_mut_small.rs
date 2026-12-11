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

/// A file of package main with its own `main()` is another exercise, never a helper.
#[test]
fn go_exercises_with_their_own_main_are_no_helpers() {
    let d = project(
        "gomain",
        &[
            ("main.go", "package main\n\nfunc main() { helfer() }\n"),
            ("uebung2.go", "package main\n\nfunc main() {}\n\nfunc helfer() {}\n"),
        ],
    );
    assert_eq!(command("go", &d.join("main.go"), &d), "go run main.go");
}

/// `javac` only for a class named like its file that has `main` (not `MainTest` in `Main.java`),
/// and only when an import names a file that is there.
#[test]
fn java_programs_of_several_files_need_their_class_and_imports() {
    let d = project(
        "javanamed",
        &[
            ("a/Main.java", "class MainTest { void main() { new Hilfe(); } }\nclass Main_x { void main() {} }\n"),
            ("a/Hilfe.java", "class Hilfe {}\n"),
            ("src/uni/a/App.java", "package uni.a;\nimport uni.b.Fehlt;\nclass App { void main() {} }\n"),
            ("src/uni/b/Da.java", "package uni.b;\npublic class Da {}\n"),
        ],
    );
    assert_eq!(command("java", &d.join("a/Main.java"), &d), "java a/Main.java");
    assert_eq!(
        command("java", &d.join("src/uni/a/App.java"), &d),
        "java src/uni/a/App.java",
        "uni/b/Fehlt.java is missing"
    );
    std::fs::write(d.join("src/uni/a/App.java"), "package uni.a;\nimport uni.b.Da;\nclass App { void main() {} }\n")
        .unwrap();
    assert_eq!(command("java", &d.join("src/uni/a/App.java"), &d), "java -cp build/java:src uni.a.App");
}

#[test]
fn java_classpath_of_a_run_configuration() {
    let add = |argv: &[&str]| {
        let mut v = strings(argv);
        build::add_java_classpath(&mut v, "lib.jar");
        v
    };
    assert_eq!(add(&["java", "-cp", "build:src", "Main"]), strings(&["java", "-cp", "build:src:lib.jar", "Main"]));
    assert_eq!(add(&["java", "-ea", "Main"]), strings(&["java", "-ea", "Main"]), "no -cp: CLASSPATH works");
    assert_eq!(add(&["java", "-cp"]), strings(&["java", "-cp"]), "nothing behind -cp");
    assert_eq!(add(&["javac", "X.java"]), strings(&["javac", "-cp", "lib.jar", "X.java"]));
    assert_eq!(add(&["javac", "-cp", "a", "X.java"]), strings(&["javac", "-cp", "a", "X.java"]), "one -cp");
    assert_eq!(add(&["python3", "x.py"]), strings(&["python3", "x.py"]));
}

#[test]
fn sql_database_is_the_only_database_file_beside_it() {
    let d = project("sqldb", &[("a.sql", ""), ("notizen.txt", ""), ("daten.db", "")]);
    std::fs::create_dir_all(d.join("ordner.db")).unwrap();
    assert_eq!(build::sql_database(&d.join("a.sql")), d.join("daten.db"));
    std::fs::write(d.join("zwei.sqlite"), "").unwrap();
    assert_eq!(build::sql_database(&d.join("a.sql")), PathBuf::from(":memory:"), "two: which one?");
    std::fs::write(d.join("a.db"), "").unwrap();
    assert_eq!(build::sql_database(&d.join("a.sql")), d.join("a.db"), "its own name wins");
}

#[test]
fn typescript_modules_compiled_by_tsc_keep_their_kind() {
    let plan = |f: &str| match build::typescript_plan(Path::new(f), Some((20, 19)), true).launch {
        build::Launch::Command(c) => c.join(" "),
        other => panic!("{other:?}"),
    };
    assert_eq!(plan("/p/x.ts"), "node build/ts/x.js");
    assert_eq!(plan("/p/x.mts"), "node build/ts/x.mjs");
    assert_eq!(plan("/p/x.cts"), "node build/ts/x.cjs");
}

#[test]
fn signal_names_of_the_end_line() {
    for (s, name) in [
        (1, "Hangup"),
        (2, "Interrupt"),
        (3, "Quit"),
        (4, "Illegal instruction"),
        (5, "Trace/breakpoint trap"),
        (6, "Aborted"),
        (7, "Bus error"),
        (8, "Floating point exception"),
        (9, "Killed"),
        (10, "User defined signal 1"),
        (11, "Segmentation fault"),
        (12, "User defined signal 2"),
        (13, "Broken pipe"),
        (14, "Alarm clock"),
        (15, "Terminated"),
        (24, "CPU time limit exceeded"),
        (25, "File size limit exceeded"),
        (31, "Bad system call"),
        (40, "unbekannt"),
    ] {
        assert_eq!(build::signal_name(s), name, "{s}");
    }
    assert_eq!(build::exit_text(None, Some(11)), ("Prozess beendet durch Signal 11 (Segmentation fault)".into(), true));
}

#[test]
fn missing_build_tools_only_for_not_found() {
    assert_eq!(build::missing_in_make("make: gcc: No such file or directory"), Some("gcc"));
    assert_eq!(build::missing_in_make("/bin/sh: 1: pkg-config: not found"), Some("pkg-config"));
    assert_eq!(build::missing_in_make("make: gcc: Permission denied"), None);
    assert_eq!(build::missing_in_make("/bin/sh: 1: gcc: Permission denied"), None);
    assert_eq!(build::missing_in_make("cc1: gcc: No such file or directory"), None, "not make's own line");
}

#[test]
fn languages_compare_by_their_entry() {
    use myde_core::lang::Lang;
    assert!(Lang::C != Lang::PLAIN);
    assert!(Lang::from_path(Path::new("a.c")) == Lang::C);
}

#[test]
fn language_debug_names_and_builtin_features() {
    use myde_core::lang::{self, Lang};
    assert_eq!(format!("{:?}", Lang::C), "Lang(c)");
    assert_eq!(format!("{:?}", Lang::PLAIN), "Lang(plaintext)");
    assert!(!lang::built("lang-gibt-es-nicht"));
    for (feature, on) in [
        ("lang-cpp", cfg!(feature = "lang-cpp")),
        ("lang-rust", cfg!(feature = "lang-rust")),
        ("lang-python", cfg!(feature = "lang-python")),
        ("lang-shell", cfg!(feature = "lang-shell")),
        ("lang-go", cfg!(feature = "lang-go")),
        ("lang-js", cfg!(feature = "lang-js")),
        ("lang-java", cfg!(feature = "lang-java")),
        ("lang-data", cfg!(feature = "lang-data")),
        ("lang-sql", cfg!(feature = "lang-sql")),
    ] {
        assert_eq!(lang::built(feature), on, "{feature}");
    }
}

/// `[files] associations`: the only test of this binary that sets the process-wide table; its
/// patterns name no file the other tests ask for.
#[test]
fn file_associations_steer_the_language_of_a_path() {
    use myde_core::lang::{self, Lang};
    let of = |p: &str| Lang::from_path(Path::new(p));
    lang::set_associations([("*.inc", "c"), ("dir/x.y", "c"), ("", "c"), ("*.q", "gibt-es-nicht"), ("Rezept", "c")]);
    assert_eq!(of("a/b.inc").id, "c");
    assert_eq!(of("Rezept").id, "c", "an exact name");
    assert_eq!(of("dir/x.y").id, "plaintext", "patterns with a folder are left out");
    assert_eq!(of("a.q").id, "plaintext", "unknown language ids are left out");
    // A new table replaces the old one.
    lang::set_associations([("*.inc2", "c")]);
    assert_eq!((of("a.inc").id, of("a.inc2").id), ("plaintext", "c"));
    lang::set_associations([]);
    assert_eq!(of("a.inc2").id, "plaintext");
}

#[test]
fn globs_backtrack_and_always_end() {
    use myde_core::lang::glob_match;
    let cases = within_5s(|| {
        [
            ("a*b*c", "aXbYbZc"),
            ("*.test.c", "a.test.test.c"),
            ("*x", "xxxxy"),
            ("?*?", "ab"),
            ("*a*a*", "bab"),
            ("a*", "b"),
        ]
        .map(|(p, n)| glob_match(p, n))
    });
    assert_eq!(cases, [true, true, false, true, false, false]);
}

/// C and C++ indent as configured; make and Go need tabs. JSON allows comments only in tool files.
#[test]
fn tabs_and_comments_per_language() {
    use myde_core::lang::Lang;
    assert!(!Lang::C.needs_tabs() && !Lang::PLAIN.needs_tabs());
    assert!(Lang::C.comments_in(Path::new("a.json")), "C itself always");
    #[cfg(feature = "lang-go")]
    assert!(Lang::from_path(Path::new("a.go")).needs_tabs());
    #[cfg(feature = "lang-data")]
    {
        assert!(Lang::from_path(Path::new("Makefile")).needs_tabs());
        assert!(!Lang::from_path(Path::new("a.toml")).needs_tabs());
        let json = Lang::from_path(Path::new("a.json"));
        assert_eq!(json.id, "json");
        for (path, ok) in [
            ("p/a.json", false),
            ("p/tsconfig.json", true),
            ("p/tsconfig.build.json", true),
            ("p/jsconfig.json", true),
            ("p/.vscode/settings.json", true),
            ("p/vscode/settings.json", false),
            ("p/a.jsonc", true),
            ("p/.vscode/sub/x.json", false),
        ] {
            assert_eq!(json.comments_in(Path::new(path)), ok, "{path}");
        }
    }
}

/// A `#!` line names the language of a file without known name or extension, never of one with.
#[cfg(all(feature = "lang-shell", feature = "lang-python"))]
#[test]
fn shebang_lines_for_files_without_a_known_name() {
    use myde_core::lang::Lang;
    let detect = |p: &str, first: &str| Lang::detect(Path::new(p), first).id;
    assert_eq!(detect("tool", "#!/bin/sh"), "shellscript");
    assert_eq!(detect("tool", "#!/usr/bin/env -S python3 -u"), "python");
    assert_eq!(detect("tool", "#!/usr/bin/env bash"), "shellscript");
    assert_eq!(detect("tool", "#!/usr/bin/python3.12"), "python");
    assert_eq!(detect("tool", "#!/usr/bin/env"), "plaintext");
    assert_eq!(detect("tool", "#!/usr/bin/perl"), "plaintext");
    assert_eq!(detect("a.c", "#!/bin/sh"), "c", "the extension wins");
    assert_eq!(detect("tool", "echo"), "plaintext");
}

/// Each language's lexer rules show in its highlighting: none but C and C++ knows the
/// preprocessor, and each rule of the language table has its visible effect.
#[cfg(all(
    feature = "lang-cpp",
    feature = "lang-rust",
    feature = "lang-python",
    feature = "lang-shell",
    feature = "lang-go",
    feature = "lang-js",
    feature = "lang-java",
    feature = "lang-data",
    feature = "lang-sql"
))]
mod language_rules {
    use myde_core::lang::Lang;
    use myde_core::lexer::{LexState, StrEnd, Tok, lex_line};

    fn lang(id: &str) -> Lang {
        Lang::from_name(id).unwrap_or_else(|| panic!("{id}"))
    }

    /// The token that starts where `needle` starts in `line` (ASCII lines only).
    fn tok(id: &str, line: &str, needle: &str) -> Option<Tok> {
        let at = line.find(needle).unwrap();
        lex_line(lang(id), line, LexState::Normal).0.into_iter().find(|s| s.start == at).map(|s| s.tok)
    }

    fn state(id: &str, line: &str) -> LexState {
        lex_line(lang(id), line, LexState::Normal).1
    }

    #[test]
    fn only_c_and_cpp_have_a_preprocessor() {
        for id in [
            "rust",
            "python",
            "shellscript",
            "go",
            "javascript",
            "typescript",
            "java",
            "toml",
            "json",
            "yaml",
            "makefile",
            "cmake",
            "sql",
        ] {
            let (spans, _) = lex_line(lang(id), "#include <a.h>", LexState::Normal);
            assert!(!spans.iter().any(|s| s.tok == Tok::Preproc), "{id}: {spans:?}");
            if let Some(lc) = lang(id).line_comment() {
                assert_eq!(state(id, &format!("{lc} x \\")), LexState::Normal, "{id}: a comment ends with its line");
            }
        }
        for id in ["c", "cpp"] {
            assert_eq!(tok(id, "#include <a.h>", "#"), Some(Tok::Preproc), "{id}");
            assert_eq!(state(id, "// x \\"), LexState::LineComment, "{id}");
        }
    }

    #[test]
    fn rust_strings_lifetimes_attributes_and_macros() {
        assert!(matches!(state("rust", "let s = \"abc"), LexState::Str(_)), "strings go on");
        assert_eq!(tok("rust", r#"let s = r"a\" + 1;"#, "1"), Some(Tok::Number), "raw: \\ is no escape");
        assert_eq!(tok("rust", "let c = 'x';", "'x'"), Some(Tok::String));
        assert_eq!(tok("rust", "fn f<'a>() {}", "'a"), Some(Tok::Type), "a lifetime");
        assert_eq!(tok("rust", "#[derive(Debug)]", "#"), Some(Tok::Preproc));
        assert_eq!(tok("rust", "println!(\"x\");", "println"), Some(Tok::Function));
    }

    #[test]
    fn python_triple_quotes_and_decorators() {
        assert_eq!(state("python", "x = \"\"\"Doku"), LexState::Str(StrEnd::Triple('"')));
        assert_eq!(tok("python", "@property", "@"), Some(Tok::Preproc));
    }

    #[test]
    fn shell_strings_comments_variables_and_heredocs() {
        assert!(matches!(state("shellscript", "echo \"abc"), LexState::Str(_)), "strings go on");
        let (spans, _) = lex_line(lang("shellscript"), "echo a#b", LexState::Normal);
        assert!(!spans.iter().any(|s| s.tok == Tok::Comment), "a#b is no comment: {spans:?}");
        assert_eq!(tok("shellscript", "echo $HOME", "$HOME"), Some(Tok::Type));
        assert!(matches!(state("shellscript", "cat <<EOF"), LexState::Str(StrEnd::Heredoc { .. })));
    }

    #[test]
    fn go_and_js_backticks_and_regular_expressions() {
        assert_eq!(state("go", "s := `abc"), LexState::Str(StrEnd::Backtick));
        for id in ["javascript", "typescript"] {
            assert_eq!(state(id, "s = `abc"), LexState::Str(StrEnd::Template), "{id}");
            assert_eq!(tok(id, "x = /a\"b/;", "/a"), Some(Tok::String), "{id}: a regular expression");
        }
        assert_eq!(tok("typescript", "@Component()", "@"), Some(Tok::Preproc));
    }

    #[test]
    fn typescript_is_its_own_language() {
        let ts = Lang::from_path(std::path::Path::new("a.cts"));
        assert_eq!((ts.id, ts.name, ts.feature), ("typescript", "TypeScript", Some("lang-js")));
        assert_eq!(Lang::from_name("tsx").map(|l| l.id), Some("typescript"));
        assert_eq!(tok("typescript", "interface P {}", "interface"), Some(Tok::Keyword));
        assert_eq!(tok("typescript", "let n: number = 1;", "number"), Some(Tok::Type));
        assert_eq!(tok("javascript", "let n = number;", "number"), Some(Tok::Ident));
        let names: Vec<String> = myde_core::symbols::scan_lang(ts, "interface Punkt {\n  x: number;\n}\n")
            .into_iter()
            .map(|s| s.name)
            .collect();
        assert!(names.contains(&"Punkt".to_string()), "{names:?}");
    }

    #[test]
    fn java_text_blocks_and_annotations() {
        assert_eq!(state("java", "String s = \"\"\""), LexState::Str(StrEnd::Triple('"')));
        assert_eq!(tok("java", "@Override", "@"), Some(Tok::Preproc));
    }

    #[test]
    fn data_files_quotes_and_comments() {
        assert_eq!(state("toml", "a = \"\"\"x"), LexState::Str(StrEnd::Triple('"')));
        assert_eq!(tok("toml", r"p = 'C:\' # 1", "#"), Some(Tok::Comment), "TOML: '…' has no escapes");
        assert_eq!(tok("yaml", r"p: 'C:\' # 1", "#"), Some(Tok::Comment), "YAML: '…' has no escapes");
        let (spans, _) = lex_line(lang("yaml"), "a: b#c", LexState::Normal);
        assert!(!spans.iter().any(|s| s.tok == Tok::Comment), "b#c is no comment: {spans:?}");
        for id in ["json", "makefile", "cmake"] {
            assert_ne!(tok(id, "x 'a b' y", "'a"), Some(Tok::String), "{id}: ' is no quote");
        }
        assert_eq!(tok("makefile", "\t$(CC) -o x", "$(CC)"), Some(Tok::Type));
    }

    #[test]
    fn sql_words_in_any_case_and_raw_strings() {
        assert_eq!(tok("sql", "SeLeCt 1", "SeLeCt"), Some(Tok::Keyword));
        assert_eq!(tok("sql", r"select 'a\' -- 1", "--"), Some(Tok::Comment), "'…' has no escapes");
    }
}
