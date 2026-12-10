//! QA round 3: the owner's decisions on open questions of round 2.

use myde::app::{App, Options};
#[allow(unused_imports)]
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers as M};
use std::fs;
use std::path::{Path, PathBuf};
#[allow(unused_imports)]
use std::time::{Duration, Instant};

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-qa3-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(d.join("config")).unwrap();
    fs::write(d.join("config/config.toml"), "[lsp]\ncommand = []\n").unwrap();
    d
}

fn app(d: &Path, file: &str, text: &str) -> App {
    let path = d.join(file);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, text).unwrap();
    App::new(Options {
        files: vec![path],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    })
}

#[allow(dead_code)]
fn key(a: &mut App, code: KeyCode, mods: M) {
    a.handle_event(Event::Key(KeyEvent::new(code, mods)));
    a.after_event();
}

#[allow(dead_code)]
fn until(a: &mut App, what: &str, done: impl Fn(&mut App) -> bool) {
    let end = Instant::now() + Duration::from_secs(20);
    while !done(a) {
        assert!(Instant::now() < end, "timeout: {what}; status {:?}", a.status());
        a.tick(Instant::now());
        std::thread::sleep(Duration::from_millis(20));
    }
}

// ---- 1. A sanitizer error stops the debugger at the faulty line ----

#[cfg(feature = "debugger")]
#[test]
fn an_asan_error_stops_the_debugger_at_the_line_and_says_so() {
    if myde::debug::gdb_check().is_err() {
        return eprintln!("übersprungen: kein gdb ab 14");
    }
    let d = tmp("asan");
    fs::write(d.join("compile_flags.txt"), "-Wall\n").unwrap();
    let prog = "#include <stdlib.h>\nint main(void) {\n    int *p = malloc(4 * sizeof *p);\n    p[4] = 1;\n    \
                free(p);\n    return 0;\n}\n";
    let mut a = app(&d, "main.c", prog);
    key(&mut a, KeyCode::F(9), M::SHIFT);
    until(&mut a, "stop at the overflow", |a| {
        a.debug.phase == myde::debug::Phase::Stopped && !a.debug.frames.is_empty()
    });
    assert_eq!(a.exec_line(&d.join("main.c")), Some(3), "main's line is the selected frame");
    let status = a.status().unwrap_or_default().to_string();
    assert!(status.contains("Sanitizer") && status.contains("heap-buffer-overflow"), "{status}");
    a.stop_debug();
}

// ---- 2. The Run window while a program runs: Alt+5, mouse wheel, Shift+PgUp/PgDn ----

#[cfg(all(feature = "run", feature = "lang-shell"))]
mod running {
    use super::*;
    use myde::run::Phase;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::crossterm::event::{MouseEvent, MouseEventKind as Mouse};

    /// The Run window with `script` running until it printed `bereit`.
    fn running(name: &str, script: &str) -> App {
        let d = tmp(name);
        let mut a = app(&d, "s.sh", script);
        key(&mut a, KeyCode::F(10), M::SHIFT);
        until(&mut a, "bereit", |a| a.run.console.text().contains("bereit"));
        assert!(a.run.phase == Phase::Running && a.run_focused());
        a
    }

    fn screen(a: &mut App) -> Vec<String> {
        let mut t = Terminal::new(TestBackend::new(110, 32)).unwrap();
        t.draw(|f| a.render(f)).unwrap();
        let b = t.backend().buffer().clone();
        (0..b.area.height).map(|y| (0..b.area.width).map(|x| b[(x, y)].symbol()).collect()).collect()
    }

    fn wheel(a: &mut App, down: bool) {
        let title = screen(a).iter().position(|l| l.starts_with(" Run: ")).unwrap() as u16;
        let kind = if down { Mouse::ScrollDown } else { Mouse::ScrollUp };
        a.handle_event(Event::Mouse(MouseEvent { kind, column: 3, row: title + 2, modifiers: M::NONE }));
    }

    const CAT: &str = "stty -echo -icanon; printf '\\033[?1049hbereit '; exec cat -v\n";

    #[cfg(feature = "debugger")]
    #[test]
    fn alt_5_leaves_a_running_program_for_the_debug_window() {
        let mut a = running("alt5", "stty -echo -icanon; echo bereit; exec cat -v\n");
        key(&mut a, KeyCode::Char('5'), M::ALT);
        assert!(a.debug.open && a.debug.focused && !a.run.open);
        std::thread::sleep(Duration::from_millis(200));
        a.tick(Instant::now());
        assert!(!a.run.console.text().contains("^[5"), "{}", a.run.console.text());
    }

    #[test]
    fn the_wheel_scrolls_a_full_screen_program_in_the_run_window() {
        let mut a = running("wheel", CAT);
        wheel(&mut a, true);
        until(&mut a, "down", |a| a.run.console.text().contains("^[[B^[[B^[[B"));
        wheel(&mut a, false);
        until(&mut a, "up", |a| a.run.console.text().contains("^[[A^[[A^[[A"));
    }

    #[test]
    fn shift_page_up_scrolls_the_run_window_of_a_running_program() {
        let mut a = running("pgup", "stty -echo -icanon; seq 80; echo bereit; exec cat -v\n");
        screen(&mut a);
        let end = a.run.console.top_row();
        key(&mut a, KeyCode::PageUp, M::SHIFT);
        assert!(a.run.console.top_row() < end);
        key(&mut a, KeyCode::PageDown, M::SHIFT);
        assert_eq!(a.run.console.top_row(), end);
        std::thread::sleep(Duration::from_millis(200));
        a.tick(Instant::now());
        assert!(!a.run.console.text().contains("~"), "the program got nothing: {}", a.run.console.text());
        // A full-screen program gets the key itself.
        let mut a = running("pgup2", CAT);
        key(&mut a, KeyCode::PageUp, M::SHIFT);
        until(&mut a, "key", |a| a.run.console.text().contains("^[[5;2~"));
    }
}

// ---- 3. A language server given up after its crashes can be started again ----

#[cfg(feature = "lsp")]
#[test]
fn a_given_up_language_server_names_the_action_that_restarts_it() {
    let d = tmp("lsp-restart");
    fs::write(d.join("config/config.toml"), "[lsp]\ncommand = [\"sh\", \"-c\", \"echo kaputt >&2; exit 3\"]\n")
        .unwrap();
    let mut a = app(&d, "a.c", "int x;\n");
    let label = |a: &App| a.lsp.label_for(&a.docs[0]).unwrap_or_default();
    let pump = |a: &mut App, done: &dyn Fn(&App) -> bool| {
        let end = Instant::now() + Duration::from_secs(10);
        while !done(a) && Instant::now() < end {
            a.tick(Instant::now());
            a.after_event();
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    for _ in 0..10 {
        pump(&mut a, &|a| label(a).ends_with("neu…") || label(a).contains("abgestürzt"));
        if label(&a).contains("abgestürzt") {
            break;
        }
        a.tick(Instant::now() + Duration::from_secs(31));
    }
    assert!(label(&a).contains("abgestürzt") && label(&a).contains("Sprachserver neu starten"), "{}", label(&a));
    assert!(myde::actions::IMPLEMENTED.contains(&"myDE.RestartLanguageServer"));
    assert_eq!(myde::goto::action_name("myDE.RestartLanguageServer"), "Sprachserver neu starten");
    myde::actions::dispatch(&mut a, "myDE.RestartLanguageServer");
    a.after_event();
    assert_eq!(a.status(), Some("sh startet neu"));
    // The crash count starts again: the next crash is followed by another start.
    pump(&mut a, &|a| label(a).ends_with("neu…") || label(a).contains("abgestürzt"));
    assert!(label(&a).ends_with("startet neu…"), "{}", label(&a));
}

// ---- 4. Build files of other languages mark the project root ----

#[cfg(all(feature = "run", any(feature = "lang-rust", feature = "lang-go", feature = "lang-java")))]
fn run_to_end(a: &mut App) -> String {
    key(a, KeyCode::F(10), M::SHIFT);
    let end = Instant::now() + Duration::from_secs(120);
    while a.run.phase != myde::run::Phase::Idle || a.run.console.running() {
        assert!(Instant::now() < end, "timeout: {}", a.run.console.text());
        std::thread::sleep(Duration::from_millis(10));
        a.tick(Instant::now());
        a.after_event();
    }
    a.run.console.text()
}

#[cfg(all(feature = "run", any(feature = "lang-rust", feature = "lang-go", feature = "lang-java")))]
fn has(cmd: &str) -> bool {
    let arg = if cmd == "go" { "version" } else { "--version" };
    std::process::Command::new(cmd).arg(arg).output().is_ok_and(|o| o.status.success())
}

#[cfg(all(feature = "run", feature = "lang-rust"))]
#[test]
fn a_file_of_a_cargo_project_without_git_builds_with_cargo() {
    let d = tmp("cargo");
    fs::write(d.join("Cargo.toml"), "[package]\nname = \"paket\"\nversion = \"0.1.0\"\nedition = \"2021\"\n").unwrap();
    let mut a = app(&d, "src/main.rs", "mod hilfe;\nfn main() {\n    println!(\"{}\", hilfe::gruss());\n}\n");
    fs::write(d.join("src/hilfe.rs"), "pub fn gruss() -> &'static str {\n    \"servus aus cargo\"\n}\n").unwrap();
    assert_eq!(a.root, d);
    if !has("cargo") {
        return;
    }
    let out = run_to_end(&mut a);
    assert!(out.contains("cargo build") && out.contains("servus aus cargo"), "{out}");
}

#[cfg(all(feature = "run", feature = "lang-go"))]
#[test]
fn a_go_file_in_a_subfolder_of_a_module_runs_as_the_module() {
    let d = tmp("gomod");
    fs::write(d.join("go.mod"), "module beispiel\n\ngo 1.21\n").unwrap();
    fs::create_dir_all(d.join("lib")).unwrap();
    fs::write(d.join("lib/lib.go"), "package lib\n\nfunc Gruss() string { return \"servus aus dem modul\" }\n")
        .unwrap();
    let main =
        "package main\n\nimport (\n\t\"fmt\"\n\t\"beispiel/lib\"\n)\n\nfunc main() { fmt.Println(lib.Gruss()) }\n";
    let mut a = app(&d, "cmd/hallo/main.go", main);
    assert_eq!(a.root, d);
    if !has("go") {
        return;
    }
    let out = run_to_end(&mut a);
    assert!(out.contains("servus aus dem modul"), "{out}");
}

#[test]
fn python_and_javascript_projects_are_rooted_at_their_build_file() {
    for (marker, file) in [("pyproject.toml", "pkg/sub/m.py"), ("package.json", "src/lib/a.js")] {
        let d = tmp("manifest");
        fs::write(d.join(marker), "").unwrap();
        let a = app(&d, file, "\n");
        assert_eq!(a.root, d, "{marker}");
    }
    // A C project keeps its root; a package.json in a folder beneath does not change it.
    let d = tmp("cweb");
    fs::write(d.join("Makefile"), "").unwrap();
    fs::create_dir_all(d.join("web")).unwrap();
    fs::write(d.join("web/package.json"), "{}").unwrap();
    assert_eq!(app(&d, "main.c", "int main(void) { return 0; }\n").root, d);
}

// ---- 5. JSON has no comments; JSONC, JSON5 and tool configs do ----

#[cfg(feature = "lang-data")]
#[test]
fn ctrl_slash_in_plain_json_says_json_has_no_comments() {
    let text = |a: &App| a.docs[a.active].doc.rope().to_string();
    for action in ["CommentByLineComment", "CommentByBlockComment"] {
        let mut a = app(&tmp("json"), "daten.json", "{\"a\": 1}\n");
        if action == "CommentByLineComment" {
            key(&mut a, KeyCode::Char('/'), M::CONTROL);
        } else {
            myde::actions::dispatch(&mut a, action);
        }
        assert_eq!(text(&a), "{\"a\": 1}\n", "{action}");
        assert_eq!(a.status(), Some("JSON kennt keine Kommentare"), "{action}");
    }
    for file in ["a.jsonc", "b.json5", "tsconfig.json", "tsconfig.build.json", "jsconfig.json", ".vscode/settings.json"]
    {
        // A folder of its own: the journal of the last one would ask to recover first.
        let mut a = app(&tmp("jsonc"), file, "{\"a\": 1}\n");
        key(&mut a, KeyCode::Char('/'), M::CONTROL);
        assert_eq!(text(&a), "//{\"a\": 1}\n", "{file}");
    }
}

// ---- 6. Ctrl+Shift+B asks for the type; Safe Delete's second press while the uses are listed ----

#[cfg(feature = "lsp")]
mod with_server {
    use super::*;
    use myde::overlay::Overlay;
    use myde_core::Selections;
    use myde_lsp::protocol::path_to_uri;
    use myde_lsp::serde_json::{Value, json};

    /// App on `d/a.c` with `text`, served by `examples/fake_lsp` with `script`; and the record file.
    fn served(name: &str, text: &str, script: impl Fn(&Path) -> Value) -> (PathBuf, PathBuf, App) {
        let d = tmp(name);
        let mut script = script(&d);
        let bin = Path::new(env!("CARGO_BIN_EXE_myde")).with_file_name("examples/fake_lsp");
        let record = d.join("record.txt");
        script["record"] = json!(record.display().to_string());
        fs::write(d.join("script.json"), script.to_string()).unwrap();
        let cmd = format!(
            "[lsp]\ncommand = [{:?}, {:?}]\n",
            bin.display().to_string(),
            d.join("script.json").display().to_string()
        );
        fs::write(d.join("config/config.toml"), cmd).unwrap();
        let mut a = app(&d, "a.c", text);
        assert!(pump(&mut a, |a| a.lsp.is_ready()));
        (d, record, a)
    }

    fn pump(a: &mut App, cond: impl Fn(&App) -> bool) -> bool {
        for _ in 0..500 {
            a.poll_lsp();
            a.tick(Instant::now());
            a.after_event();
            if cond(a) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        false
    }

    fn loc(d: &Path, file: &str, line: u32, a: u32, b: u32) -> Value {
        let range = json!({"start": {"line": line, "character": a}, "end": {"line": line, "character": b}});
        json!({"uri": path_to_uri(&d.join(file)), "range": range})
    }

    fn caret(a: &mut App, line: usize, col: usize) {
        let d = &mut a.docs[a.active].doc;
        let p = d.rope().line_to_char(line) + col;
        d.set_sels(Selections::caret(p));
    }

    fn line_col(a: &App) -> (usize, usize) {
        let d = &a.docs[a.active].doc;
        let head = d.sels().primary().head;
        let line = d.rope().char_to_line(head);
        (line, head - d.rope().line_to_char(line))
    }

    const POINT: &str = "struct P { int x; };\nint main(void) {\n    struct P p;\n    return p.x;\n}\n";

    fn typed(caps: Value) -> impl Fn(&Path) -> Value {
        move |d| {
            json!({"capabilities": caps, "textDocument/typeDefinition": [loc(d, "a.c", 0, 7, 8)],
                   "textDocument/definition": [loc(d, "a.c", 2, 13, 14)]})
        }
    }

    #[test]
    fn ctrl_shift_b_goes_to_the_type_of_the_variable() {
        let caps = json!({"positionEncoding": "utf-32", "typeDefinitionProvider": true});
        let (_, rec, mut a) = served("typedef", POINT, typed(caps));
        caret(&mut a, 3, 11);
        myde::actions::dispatch(&mut a, "GotoTypeDeclaration");
        assert!(pump(&mut a, |a| line_col(a) != (3, 11)), "{:?}", a.status());
        assert_eq!(line_col(&a), (0, 7), "struct P, not the variable p");
        assert!(fs::read_to_string(rec).unwrap().contains("textDocument/typeDefinition"));
    }

    #[test]
    fn ctrl_shift_b_says_when_the_server_knows_no_type_declaration() {
        let (_, rec, mut a) = served("typedef-none", POINT, typed(json!({"positionEncoding": "utf-32"})));
        caret(&mut a, 3, 11);
        myde::actions::dispatch(&mut a, "GotoTypeDeclaration");
        for _ in 0..20 {
            a.poll_lsp();
            a.after_event();
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(line_col(&a), (3, 11));
        assert!(a.status().unwrap_or_default().contains("fake_lsp kennt keine Typdeklaration"), "{:?}", a.status());
        assert!(!fs::read_to_string(rec).unwrap().contains("textDocument/definition"));
        // Without a server.
        let mut a = app(&tmp("typedef-off"), "a.c", POINT);
        myde::actions::dispatch(&mut a, "GotoTypeDeclaration");
        assert!(a.status().unwrap_or_default().contains("nicht bereit"), "{:?}", a.status());
    }

    #[test]
    fn the_second_alt_delete_deletes_while_the_uses_are_listed() {
        let with_call = "#include \"b.h\"\n\nint twice(int n) {\n    return 2 * n;\n}\n\nint main(void) {\n    return twice(1);\n}\n";
        let (d, _, mut a) = served("sdel", with_call, |d| {
            fs::write(d.join("b.h"), "int twice(int n);\n").unwrap();
            let uses = json!([loc(d, "a.c", 7, 11, 16)]);
            let all = json!([loc(d, "a.c", 2, 4, 9), loc(d, "a.c", 7, 11, 16)]);
            json!({"textDocument/references": {"__seq": [uses, all]}, "textDocument/declaration": [loc(d, "b.h", 0, 4, 9)]})
        });
        caret(&mut a, 2, 5);
        key(&mut a, KeyCode::Delete, M::ALT);
        assert!(pump(&mut a, |a| matches!(a.overlay, Overlay::Pick(_))), "{:?}", a.status());
        assert!(a.status().unwrap_or_default().contains("Alt+Entf nochmals"), "{:?}", a.status());
        // As the message says: Alt+Entf again, the list still open.
        key(&mut a, KeyCode::Delete, M::ALT);
        let text = |a: &App| a.docs.iter().find(|x| x.doc.path == d.join("a.c")).unwrap().doc.rope().to_string();
        assert!(pump(&mut a, |a| !text(a).contains("int twice")), "{} {:?}", text(&a), a.status());
        assert!(matches!(a.overlay, Overlay::None));
    }
}

// ---- 7. Command line: `a.c:12:5`, a missing folder, `--` ----

#[test]
fn a_file_with_line_and_column_opens_there_unless_a_file_has_that_name() {
    let d = tmp("place");
    fs::write(d.join("a.c"), "eins\nzwei\ndrei\n").unwrap();
    let open = |arg: &str| {
        let a = App::new(Options {
            files: vec![d.join(arg)],
            state_dir: d.join(format!("state-{}", arg.len())),
            config_dir: d.join("config"),
            system_clipboard: false,
        });
        let doc = &a.docs[a.active].doc;
        let head = doc.sels().primary().head;
        let line = doc.rope().char_to_line(head);
        (doc.path.file_name().unwrap().to_string_lossy().into_owned(), line, head - doc.rope().line_to_char(line))
    };
    assert_eq!(open("a.c:2"), ("a.c".to_string(), 1, 0));
    assert_eq!(open("a.c:3:4"), ("a.c".to_string(), 2, 3));
    assert_eq!(open("a.c:99"), ("a.c".to_string(), 3, 0), "past the end: the last line");
    fs::write(d.join("a.c:2"), "eigene Datei\n").unwrap();
    assert_eq!(open("a.c:2"), ("a.c:2".to_string(), 0, 0), "a file of that very name");
}

fn myde_cli(d: &Path, args: &[&str]) -> (Option<i32>, String) {
    use std::os::unix::process::CommandExt;
    let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_myde"));
    cmd.args(args)
        .current_dir(d)
        .env("MYDE_STATE_DIR", d.join("state"))
        .env("MYDE_CONFIG_DIR", d.join("config"))
        .stdin(std::process::Stdio::null());
    // Without a terminal (own session) the editor itself cannot start.
    // SAFETY: setsid is async-signal-safe.
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    let out = cmd.output().unwrap();
    (out.status.code(), String::from_utf8_lossy(&out.stderr).into_owned())
}

#[test]
fn a_missing_folder_is_an_error_and_double_dash_ends_the_options() {
    let d = tmp("cli");
    let (code, err) = myde_cli(&d, &["gibtsnicht/"]);
    assert_eq!(code, Some(1), "{err}");
    assert!(err.contains("gibtsnicht/: Ordner gibt es nicht"), "{err}");
    assert!(!d.join("gibtsnicht").exists());
    // `--`: what follows is a file, also `-v` or `--check`.
    for name in ["-v", "--check"] {
        let (_, err) = myde_cli(&d, &["--", name]);
        assert!(!err.contains("Unbekannte Option") && !err.contains("Fehlende Pakete"), "{name}: {err}");
    }
    let help = std::process::Command::new(env!("CARGO_BIN_EXE_myde")).arg("--help").output().unwrap();
    let help = String::from_utf8_lossy(&help.stdout);
    assert!(help.contains("datei.c:12") && help.contains("myde -- "), "{help}");
}

// ---- 10. Java: the run configuration's CLASSPATH reaches a program of several files ----

#[cfg(all(feature = "run", feature = "lang-java"))]
#[test]
fn the_configured_classpath_reaches_a_java_program_of_several_files() {
    if !has("javac") {
        return;
    }
    let d = tmp("java-cp");
    // A library compiled elsewhere, only on the configured CLASSPATH.
    fs::create_dir_all(d.join("bib/fremd")).unwrap();
    fs::write(
        d.join("bib/fremd/Gruss.java"),
        "package fremd;\npublic class Gruss {\n    public static String text() { return \"aus der Bibliothek\"; }\n}\n",
    )
    .unwrap();
    let built =
        std::process::Command::new("javac").arg("fremd/Gruss.java").current_dir(d.join("bib")).status().unwrap();
    assert!(built.success());
    fs::remove_file(d.join("bib/fremd/Gruss.java")).unwrap();
    fs::create_dir_all(d.join("p/.myde")).unwrap();
    let cp = d.join("bib").display().to_string();
    fs::write(
        d.join("p/.myde/run.toml"),
        format!("[[config]]\nname = \"a\"\nfile = \"Main.java\"\nenv = [\"CLASSPATH={cp}\"]\n"),
    )
    .unwrap();
    fs::write(d.join("p/Hilfe.java"), "class Hilfe {\n    static String x() { return fremd.Gruss.text(); }\n}\n")
        .unwrap();
    let main = "public class Main {\n    public static void main(String[] a) {\n        System.out.println(Hilfe.x());\n    }\n}\n";
    let mut a = app(&d, "p/Main.java", main);
    let out = run_to_end(&mut a);
    assert!(out.contains("\naus der Bibliothek\n"), "{out}");
}
