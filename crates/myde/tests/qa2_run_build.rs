//! QA round 2 of build and run: places in the output of every language, CMake and Cargo
//! projects, what is left of a program's screen, copying long lines.

#![cfg(feature = "run")]

use myde::app::{App, Options};
use myde::run::Phase;
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers as M};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// A repository (`.git`) with `files` (name, text), opened on its root; the first file is active.
fn repo(name: &str, files: &[(&str, &str)]) -> (PathBuf, App) {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let root = std::env::temp_dir().join(format!("myde-qa2-run-{name}-{}-{nanos}", std::process::id()));
    write(&root, "config/config.toml", "[lsp]\ncommand = []\n[build]\ncflags = [\"-Wall\"]\n");
    fs::create_dir_all(root.join(".git")).unwrap();
    for (f, text) in files {
        write(&root, f, text);
    }
    let mut a = App::new(Options {
        files: vec![root.clone()],
        state_dir: root.join("state"),
        config_dir: root.join("config"),
        system_clipboard: false,
    });
    assert_eq!(a.root, root);
    a.open(&root.join(files[0].0));
    (root, a)
}

fn write(root: &Path, file: &str, text: &str) {
    let p = root.join(file);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}

fn key(a: &mut App, code: KeyCode, mods: M) {
    a.handle_event(Event::Key(KeyEvent::new(code, mods)));
    a.after_event();
}

fn has(cmd: &str) -> bool {
    let arg = if cmd == "go" { "version" } else { "--version" };
    std::process::Command::new(cmd).arg(arg).output().is_ok_and(|o| o.status.success())
}

fn wait_end(a: &mut App) -> String {
    let end = Instant::now() + Duration::from_secs(60);
    while a.run.phase != Phase::Idle || a.run.console.running() {
        if Instant::now() >= end {
            let t = a.run.console.text();
            panic!("timeout, status {:?}\n{t}", a.status());
        }
        std::thread::sleep(Duration::from_millis(5));
        a.tick(Instant::now());
        a.after_event();
    }
    a.run.console.text()
}

fn run(a: &mut App) -> String {
    key(a, KeyCode::F(10), M::SHIFT);
    wait_end(a)
}

fn active(a: &App) -> (PathBuf, usize) {
    let d = a.active_doc().unwrap();
    let at = d.doc.sels().primary().head;
    (d.doc.path.clone(), d.doc.rope().char_to_line(at))
}

// ---- places ----

#[test]
fn an_error_opens_the_file_of_the_subproject_not_its_namesake_in_the_root() {
    let bad = "int main(void)\n{\n    return x;\n}\n";
    let (root, mut a) =
        repo("namesake", &[("sub/main.c", bad), ("sub/compile_flags.txt", "-Wall\n"), ("main.c", "int y;\n\n\n\n")]);
    let t = run(&mut a);
    assert!(t.contains("main.c:3:12: error"), "{t}");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(active(&a), (root.join("sub/main.c"), 2));
}

#[test]
fn an_error_in_a_file_with_a_blank_in_its_name_is_a_place() {
    let bad = "int main(void)\n{\n    return x;\n}\n";
    for name in ["Aufgabe 1.c", "main (Kopie).c", "a&b, c.c"] {
        let (root, mut a) = repo("blank", &[(name, bad), ("compile_flags.txt", "-Wall\n")]);
        let t = run(&mut a);
        assert!(t.contains("Bauen fehlgeschlagen: 1 Fehler"), "{name}: {t}");
        assert!(a.run.selected.is_some(), "{name}: {t}");
        key(&mut a, KeyCode::Enter, M::NONE);
        assert_eq!(active(&a), (root.join(name), 2), "{name}: {t}");
        assert!(!a.run.focused, "{name}: the editor has the focus");
    }
}

#[test]
fn f4_opens_the_selected_place_like_enter() {
    let bad = "int main(void)\n{\n    return x;\n}\n";
    let (_, mut a) = repo("f4", &[("main.c", bad), ("compile_flags.txt", "-Wall\n")]);
    run(&mut a);
    assert!(a.run.focused);
    key(&mut a, KeyCode::F(4), M::NONE);
    assert!(!a.run.focused);
    assert_eq!(active(&a).1, 2);
}

#[test]
fn rust_errors_and_warnings_are_counted_and_selected() {
    if !has("rustc") {
        return;
    }
    let (root, mut a) =
        repo("rust-err", &[("a.rs", "fn main() {\n    let unused = 1;\n    let x: i32 = \"a\";\n    y();\n}\n")]);
    let t = run(&mut a);
    assert!(t.contains("Bauen fehlgeschlagen: 2 Fehler"), "{t}");
    key(&mut a, KeyCode::Enter, M::NONE);
    let (p, line) = active(&a);
    assert_eq!(p, root.join("a.rs"));
    assert!(line == 2 || line == 3, "an error, not the top of the file: {line}");
}

#[test]
fn errors_of_a_cargo_workspace_below_the_root_are_places() {
    if !has("cargo") {
        return;
    }
    let (root, mut a) = repo(
        "ws",
        &[
            ("rust/a/src/main.rs", "fn main() {\n    let _x: i32 = \"a\";\n}\n"),
            ("rust/Cargo.toml", "[workspace]\nmembers = [\"a\"]\nresolver = \"2\"\n"),
            ("rust/a/Cargo.toml", "[package]\nname = \"a\"\nversion = \"0.1.0\"\nedition = \"2021\"\n"),
        ],
    );
    let t = run(&mut a);
    assert!(t.contains("--> a/src/main.rs:2"), "{t}");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(active(&a), (root.join("rust/a/src/main.rs"), 1), "{t}");
}

#[test]
fn places_of_scripts_in_a_folder_with_blank_and_umlaut() {
    let cases = [
        ("bash", "Ü 1/s.sh", "echo los\n\ngibtsnicht_xy\n", 2),
        ("dash", "Ü 1/d.sh", "#!/bin/dash\n\ngibtsnicht_xy\n", 2),
        ("node", "Ü 1/a.js", "\nthrow new Error('x');\n", 1),
        ("node", "Ü 1/a.mjs", "\nthrow new Error('x');\n", 1),
        ("python3", "Ü 1/a.py", "\nraise ValueError('x')\n", 1),
        ("sqlite3", "Ü 1/q.sql", "select 1;\nselct 2;\n", 1),
    ];
    for (tool, file, text, line) in cases {
        if !myde_core::paths::on_path(tool) {
            continue;
        }
        let (root, mut a) = repo("script", &[(file, text)]);
        let t = run(&mut a);
        assert!(a.run.selected.is_some(), "{file}: no place in\n{t}");
        key(&mut a, KeyCode::Enter, M::NONE);
        assert_eq!(active(&a), (root.join(file), line), "{file}:\n{t}");
    }
}

// ---- CMake ----

const CMAKE: &str = "cmake_minimum_required(VERSION 3.10)\nproject(x C)\nadd_executable(x main.c)\n";
const HALLO: &str = "#include <stdio.h>\nint main(void)\n{\n    puts(\"eins\");\n    return 0;\n}\n";

#[test]
fn a_cmake_project_builds_once_its_first_error_is_fixed() {
    if !has("cmake") {
        return;
    }
    let broken = CMAKE.replace("add_executable", "add_executabel");
    let (root, mut a) = repo("cmake-fix", &[("main.c", HALLO), ("CMakeLists.txt", &broken)]);
    let t = run(&mut a);
    assert!(t.contains("Bauen fehlgeschlagen: 1 Fehler"), "{t}");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(active(&a), (root.join("CMakeLists.txt"), 2), "{t}");
    write(&root, "CMakeLists.txt", CMAKE);
    a.open(&root.join("main.c"));
    let t = run(&mut a);
    assert!(t.contains("eins") && t.contains("Code 0"), "{t}");
}

#[test]
fn a_copied_cmake_project_builds_itself_not_the_original() {
    if !has("cmake") {
        return;
    }
    let (root, mut a) = repo("cmake-copy", &[("alt/main.c", HALLO), ("alt/CMakeLists.txt", CMAKE)]);
    assert!(run(&mut a).contains("eins"));
    let ok = std::process::Command::new("cp").arg("-r").args([root.join("alt"), root.join("neu")]).status();
    assert!(ok.unwrap().success());
    write(&root, "neu/main.c", &HALLO.replace("eins", "zwei"));
    a.open(&root.join("neu/main.c"));
    let t = run(&mut a);
    assert!(t.contains("zwei") && !t.contains("eins"), "{t}");
}

#[test]
fn a_cmake_program_outside_the_build_folder_is_found() {
    if !has("cmake") {
        return;
    }
    let lists = CMAKE.replace("add_exe", "set(CMAKE_RUNTIME_OUTPUT_DIRECTORY ${CMAKE_SOURCE_DIR}/bin)\nadd_exe");
    let (_, mut a) = repo("cmake-bin", &[("main.c", HALLO), ("CMakeLists.txt", &lists)]);
    let t = run(&mut a);
    assert!(t.contains("eins"), "{t}");
}

// ---- Cargo, rustc, Go, Java ----

#[test]
fn every_program_of_a_cargo_package_starts_from_its_file() {
    if !has("cargo") {
        return;
    }
    let (root, mut a) = repo(
        "bins",
        &[
            ("src/main.rs", "fn main() {\n    println!(\"haupt\");\n}\n"),
            ("src/bin/tool.rs", "fn main() {\n    println!(\"werkzeug\");\n}\n"),
            ("src/bin/gross/main.rs", "mod teil;\nfn main() {\n    println!(\"gross{}\", teil::N);\n}\n"),
            ("src/bin/gross/teil.rs", "pub const N: i32 = 7;\n"),
            ("examples/bsp.rs", "fn main() {\n    println!(\"beispiel\");\n}\n"),
            ("Cargo.toml", "[package]\nname = \"viele\"\nversion = \"0.1.0\"\nedition = \"2021\"\n"),
        ],
    );
    for (file, want) in [
        ("src/main.rs", "haupt"),
        ("src/bin/tool.rs", "werkzeug"),
        ("src/bin/gross/main.rs", "gross7"),
        ("src/bin/gross/teil.rs", "gross7"),
        ("examples/bsp.rs", "beispiel"),
    ] {
        a.open(&root.join(file));
        let t = run(&mut a);
        assert!(t.contains(&format!("\n{want}\n")), "{file}: {t}");
    }
}

#[test]
fn a_single_rust_file_uses_the_2021_edition_and_any_name() {
    if !has("rustc") {
        return;
    }
    let text = "fn main() {\n    let x = u8::try_from(300i32).unwrap_or(1);\n    println!(\"x={x}\");\n}\n";
    for name in ["a.rs", "Aufgabe 1.rs", "1.2.rs"] {
        let (_, mut a) = repo("rs-name", &[(name, text)]);
        let t = run(&mut a);
        assert!(t.contains("x=1"), "{name}: {t}");
    }
}

#[test]
fn go_exercises_side_by_side_run_one_by_one() {
    if !has("go") {
        return;
    }
    let main = |s: &str| format!("package main\n\nfunc main() {{ println(\"{s}\") }}\n");
    let (root, mut a) =
        repo("go-two", &[("a1.go", &main("eins")), ("a2.go", &main("zwei")), ("go.mod", "module m\n\ngo 1.21\n")]);
    assert!(run(&mut a).contains("\neins\n"), "{}", a.run.console.text());
    a.open(&root.join("a2.go"));
    assert!(run(&mut a).contains("\nzwei\n"), "{}", a.run.console.text());
}

#[test]
fn a_java_program_of_several_files_runs() {
    if !has("javac") {
        return;
    }
    let (root, mut a) = repo(
        "java",
        &[
            (
                "Main.java",
                "public class Main {\n    public static void main(String[] a) {\n        \
                 System.out.println(\"x\" + Hilfe.x());\n    }\n}\n",
            ),
            ("Hilfe.java", "class Hilfe {\n    static int x() { return 5; }\n}\n"),
            (
                "src/uni/App.java",
                "package uni;\npublic class App {\n    public static void main(String[] a) {\n        \
                 System.out.println(\"y\" + Teil.y());\n    }\n}\n",
            ),
            ("src/uni/Teil.java", "package uni;\nclass Teil {\n    static int y() { return 6; }\n}\n"),
        ],
    );
    assert!(run(&mut a).contains("\nx5\n"), "{}", a.run.console.text());
    a.open(&root.join("src/uni/App.java"));
    assert!(run(&mut a).contains("\ny6\n"), "{}", a.run.console.text());
}

#[test]
fn options_in_the_shebang_count() {
    let (_, mut a) = repo("shebang", &[("s.sh", "#!/bin/bash -e\nfalse\necho weiter\n")]);
    let t = run(&mut a);
    assert!(!t.contains("weiter") && t.contains("Code 1"), "{t}");
}

#[test]
fn building_a_script_does_not_claim_to_have_built_it() {
    let (_, mut a) = repo("nobuild", &[("a.py", "def f(:\n")]);
    key(&mut a, KeyCode::F(9), M::CONTROL);
    wait_end(&mut a);
    assert!(!a.run.console.text().contains("Gebaut"), "{}", a.run.console.text());
    assert!(a.status().unwrap_or_default().contains("Shift+F10"), "{:?}", a.status());
}

// ---- the program's screen ----

#[test]
fn a_program_killed_on_the_alternate_screen_leaves_a_readable_window() {
    let (_, mut a) = repo("alt", &[("s.sh", "echo vorher\nprintf '\\033[?1049h\\033[2J\\033[1;7mVOLL'\nkill -9 $$\n")]);
    let t = run(&mut a);
    assert!(t.contains("vorher") && t.contains("Signal 9"), "{t}");
    assert!(!a.run.console.screen().alternate_screen());
}

#[test]
fn copying_the_output_keeps_long_lines_whole() {
    let long: String = (0..60).map(|i| format!("wort{i} ")).collect::<String>().trim_end().to_string();
    let (_, mut a) = repo("long", &[("s.sh", &format!("echo '{long}'\necho kurz\n"))]);
    run(&mut a);
    key(&mut a, KeyCode::Char('c'), M::CONTROL);
    let copied = a.clipboard.get().0;
    assert!(copied.contains(&format!("\n{long}\nkurz\n")), "{copied}");
    key(&mut a, KeyCode::Char('a'), M::CONTROL);
    key(&mut a, KeyCode::Char('c'), M::CONTROL);
    let marked = a.clipboard.get().0;
    assert!(marked.contains(&format!("\n{long}\nkurz\n")), "{marked}");
}

#[test]
fn a_place_wrapped_at_the_window_edge_still_opens() {
    // The default window is 200 columns wide: the path alone is longer.
    let dir = format!("{}/{}", "ordner_mit_langem_namen_".repeat(5), "noch_ein_ordner_".repeat(6));
    let file = format!("{dir}/main.c");
    let (root, mut a) =
        repo("wrap", &[(&file, "int main(void)\n{\n    return x;\n}\n"), ("compile_flags.txt", "-Wall\n")]);
    let t = run(&mut a);
    assert!(a.run.selected.is_some(), "{t}");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(active(&a), (root.join(&file), 2), "{t}");
}

#[test]
fn the_shown_command_can_be_pasted_into_a_shell() {
    let (_, mut a) = repo("shown", &[("Aufgabe 1.c", HALLO), ("compile_flags.txt", "-Wall\n")]);
    let t = run(&mut a);
    assert!(t.contains("'Aufgabe 1.c' -o 'build/Aufgabe 1'") && t.contains("$ 'build/Aufgabe 1'"), "{t}");
}

#[test]
fn bus_errors_and_other_signals_have_a_name() {
    for (sig, name) in [(7, "Bus error"), (14, "Alarm clock"), (5, "Trace/breakpoint trap")] {
        let (_, mut a) = repo("sig", &[("s.sh", &format!("kill -{sig} $$\n"))]);
        let t = run(&mut a);
        assert!(t.contains(&format!("Signal {sig} ({name})")), "{t}");
    }
}

#[test]
fn marked_text_behind_wide_characters_is_copied_exactly() {
    use ratatui::crossterm::event::{MouseButton::Left, MouseEvent, MouseEventKind as K};
    let (_, mut a) = repo("wide", &[("s.sh", "echo '你好 wort ende'\n")]);
    run(&mut a);
    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(100, 30)).unwrap();
    term.draw(|f| a.render(f)).unwrap();
    let buf = term.backend().buffer();
    let cell = |x: u16, y: u16| buf[(x, y)].symbol();
    // The last row with the text is the output; the script itself is above.
    let (x, y) = (0..30)
        .rev()
        .flat_map(|y| (0..95).map(move |x| (x, y)))
        .find(|&(x, y)| (0..4).map(|i| cell(x + i, y)).collect::<String>() == "wort")
        .unwrap();
    let copied = |a: &mut App, mouse: &[(K, u16)]| {
        for &(kind, column) in mouse {
            a.handle_event(Event::Mouse(MouseEvent { kind, column, row: y, modifiers: M::NONE }));
            a.after_event();
        }
        key(a, KeyCode::Char('c'), M::CONTROL);
        a.clipboard.get().0
    };
    assert_eq!(copied(&mut a, &[(K::Down(Left), x), (K::Drag(Left), x + 4), (K::Up(Left), x + 4)]), "wort");
    let click = [(K::Down(Left), x + 6), (K::Up(Left), x + 6)];
    assert_eq!(copied(&mut a, &[click, click].concat()), "ende", "double click");
    key(&mut a, KeyCode::Esc, M::NONE);
    key(&mut a, KeyCode::Char('a'), M::CONTROL);
    assert!(copied(&mut a, &[]).contains("\n你好 wort ende\nProzess"));
}

#[test]
fn the_configured_environment_wins() {
    let (_, mut a) = repo(
        "env",
        &[
            ("s.sh", "echo \"T=$TERM\"\n"),
            (".myde/run.toml", "[[config]]\nname = \"a\"\nfile = \"s.sh\"\nenv = [\"TERM=dumb\"]\n"),
        ],
    );
    let t = run(&mut a);
    assert!(t.contains("T=dumb"), "{t}");
}

#[test]
fn errors_of_a_recursive_make_are_places() {
    if !has("make") {
        return;
    }
    let (root, mut a) = repo(
        "rec",
        &[
            ("Makefile", "all:\n\t$(MAKE) -C src\n"),
            ("src/teil/x.c", "int f(void)\n{\n    return y;\n}\n"),
            ("src/sub.mk", ""),
            ("src/Makefile", "all:\n\tgcc -c teil/x.c -o x.o\n"),
        ],
    );
    let t = run(&mut a);
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(active(&a), (root.join("src/teil/x.c"), 2), "{t}");
}

#[test]
fn a_narrower_window_does_not_cut_the_output() {
    let long = format!("anfang {} ende", "x".repeat(100));
    let (_, mut a) = repo("narrow", &[("s.sh", &format!("printf '\\033[31m%s\\033[0m\\n' '{long}'\necho kurz\n"))]);
    let draw = |a: &mut App, w: u16| {
        let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(w, 40)).unwrap();
        term.draw(|f| a.render(f)).unwrap();
    };
    draw(&mut a, 160);
    run(&mut a);
    for w in [160, 90, 60, 160] {
        draw(&mut a, w);
        let t = a.run.console.text();
        assert!(t.contains(&format!("\n{long}\nkurz\nProzess beendet mit Code 0")), "width {w}: {t}");
    }
}

const READ: &str = "System.out.println(java.nio.file.Files.readString(java.nio.file.Path.of(\"daten.txt\")).trim());";

#[test]
fn java_programs_that_ran_as_one_file_still_do() {
    if !has("javac") {
        return;
    }
    let app = format!(
        "package uni;\npublic class App {{\n    public static void main(String[] a) throws Exception {{\n        \
         {READ}\n        System.out.println(\"t\" + Teil.y());\n    }}\n}}\n"
    );
    let resource = "public class Main {\n    public static void main(String[] a) throws Exception {\n        \
                    var in = Main.class.getResourceAsStream(\"daten.txt\");\n        \
                    System.out.println(new String(in.readAllBytes()).trim() + Liste.n());\n    }\n}\n";
    let (root, mut a) = repo(
        "java-one",
        &[
            ("src/uni/App.java", app.as_str()),
            ("src/uni/Teil.java", "package uni;\nclass Teil {\n    static int y() { return 6; }\n}\n"),
            ("src/uni/daten.txt", "neben der Quelle\n"),
            ("r/Main.java", resource),
            ("r/Liste.java", "class Liste {\n    static int n() { return 5; }\n}\n"),
            ("r/daten.txt", "ressource\n"),
            (
                "s/Aufgabe.java",
                "class Start {\n    public static void main(String[] a) {\n        System.out.println(\"start\");\n    \
                 }\n}\nclass Aufgabe {}\n",
            ),
            ("s/B.java", "class B {}\n"),
        ],
    );
    // Compiled by hand before: classes beside the sources.
    let by_hand = std::process::Command::new("javac").arg("Liste.java").current_dir(root.join("r")).status();
    assert!(by_hand.unwrap().success());
    let t = run(&mut a);
    assert!(t.contains("\nneben der Quelle\nt6\n"), "{t}");
    for (file, want) in [("r/Main.java", "\nressource5\n"), ("s/Aufgabe.java", "\nstart\n")] {
        a.open(&root.join(file));
        let t = run(&mut a);
        assert!(t.contains(want), "{file}: {t}");
    }
}

#[test]
fn go_takes_only_the_files_a_program_needs() {
    if !has("go") {
        return;
    }
    let module = ("go.mod", "module m\n\ngo 1.21\n");
    let cases: [&[(&str, &str)]; 3] = [
        &[
            ("main.go", "package main\n\nfunc main() { println(\"ok\", hilfe()) }\n"),
            ("hilfe.go", "package main\n\n/*\nfunc main() {\n}\n*/\nfunc hilfe() int { return 1 }\n"),
            module,
        ],
        &[
            ("main_linux.go", "package main\n\nfunc main() { println(\"ok\", name) }\n"),
            ("main_windows.go", "package main\n\nfunc main() { println(name) }\n"),
            ("name_linux.go", "package main\n\nconst name = 1\n"),
            ("name_windows.go", "package main\n\nconst name = 2\n"),
            module,
        ],
        // Loose exercises; `a2.go` is unfinished.
        &[
            ("a1.go", "package main\n\nfunc add() int { return 1 }\n\nfunc main() { println(\"ok\", add()) }\n"),
            ("a2.go", "package main\n\nfunc add() int { return 2 }\n\nfunc neu() int { return }\n"),
        ],
    ];
    for files in cases {
        let (_, mut a) = repo("go-need", files);
        let t = run(&mut a);
        assert!(t.contains("\nok 1\n"), "{}: {t}", files[0].0);
    }
}

#[test]
fn cargo_programs_with_their_own_names_and_paths() {
    let bin = "[[bin]]\nname = \"werkzeug\"\npath = \"./src/main.rs\"\n[[example]]\nname = \"demo\"\npath = \"examples/d.rs\"\n";
    let toml = format!("[package]\nname = \"pk\"\nversion = \"0.1.0\"\nedition = \"2021\"\n{bin}");
    let (root, mut a) = repo(
        "cargo-names",
        &[
            ("src/main.rs", "fn main() {\n    println!(\"haupt\");\n}\n"),
            ("examples/d.rs", "fn main() {\n    println!(\"beispiel\");\n}\n"),
            ("Cargo.toml", toml.as_str()),
        ],
    );
    let t = run(&mut a);
    assert!(t.contains("\nhaupt\n"), "{t}");
    a.open(&root.join("examples/d.rs"));
    let t = run(&mut a);
    assert!(t.contains("\nbeispiel\n"), "{t}");
}
