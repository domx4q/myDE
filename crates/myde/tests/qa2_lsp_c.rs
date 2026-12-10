//! QA round 2: C and C++ with clangd (a scripted server, and the real one where installed) and
//! without it.
#![cfg(feature = "lsp")]

use myde::app::{App, Options};
use myde_core::{Selection, Selections};
use myde_lsp::protocol::path_to_uri;
use myde_lsp::serde_json::{self, Value, json};
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers as M};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const OFFLINE: &str = "[lsp]\ncommand = []\n";

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-qa2-lsp-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(d.join("config")).unwrap();
    fs::create_dir_all(d.join("p")).unwrap();
    d
}

/// The files of project `d/p`, the first one open; `config` is the config.toml.
fn app(d: &Path, root: &Path, files: &[(&str, &str)], config: &str) -> App {
    for (f, text) in files {
        fs::write(d.join("p").join(f), text).unwrap();
    }
    fs::write(d.join("config/config.toml"), config).unwrap();
    App::new(Options {
        files: vec![root.join(files[0].0)],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    })
}

fn offline(name: &str, files: &[(&str, &str)]) -> App {
    let d = tmp(name);
    app(&d, &d.join("p"), files, OFFLINE)
}

/// `examples/fake_lsp` answering with `script` (`$DIR`: the project's URI).
fn scripted(name: &str, files: &[(&str, &str)], script: Value) -> (PathBuf, App) {
    let d = tmp(name);
    // Under clangd's name: some steps are only taken for it.
    let bin = d.join("clangd");
    let fake = Path::new(env!("CARGO_BIN_EXE_myde")).with_file_name("examples/fake_lsp");
    std::os::unix::fs::symlink(fake, &bin).unwrap();
    let mut script: Value =
        serde_json::from_str(&script.to_string().replace("$DIR", &path_to_uri(&d.join("p")))).unwrap();
    script["record"] = json!(d.join("record.txt").display().to_string());
    fs::write(d.join("script.json"), script.to_string()).unwrap();
    let config = format!(
        "[lsp]\ncommand = [{:?}, {:?}]\n",
        bin.display().to_string(),
        d.join("script.json").display().to_string()
    );
    let mut a = app(&d, &d.join("p"), files, &config);
    assert!(pump(&mut a, |a| a.lsp.is_ready()));
    (d, a)
}

/// Real clangd on the project, opened as `root`; `None` where it is not installed.
fn clangd(name: &str, files: &[(&str, &str)], link: bool) -> Option<(PathBuf, App)> {
    if !std::process::Command::new("clangd").arg("--version").output().is_ok_and(|o| o.status.success()) {
        eprintln!("clangd fehlt – Test übersprungen");
        return None;
    }
    let d = tmp(name);
    let root = if link { d.join("link") } else { d.join("p") };
    if link {
        std::os::unix::fs::symlink(d.join("p"), &root).unwrap();
    }
    let mut a = app(&d, &root, files, "");
    assert!(pump(&mut a, |a| a.lsp.is_ready()));
    Some((root, a))
}

fn pump(a: &mut App, cond: impl Fn(&App) -> bool) -> bool {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(20) {
        a.poll_lsp();
        a.tick(Instant::now());
        a.after_event();
        if cond(a) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    false
}

fn key(a: &mut App, code: KeyCode, mods: M) {
    a.handle_event(Event::Key(KeyEvent::new(code, mods)));
    a.after_event();
}

fn typ(a: &mut App, s: &str) {
    for c in s.chars() {
        key(a, KeyCode::Char(c), M::NONE);
    }
}

fn text(a: &App) -> String {
    a.docs[a.active].doc.rope().to_string()
}

fn line(a: &App, n: usize) -> String {
    text(a).lines().nth(n).unwrap_or("").to_string()
}

/// Puts the caret `off` chars after the start of the first `needle`.
fn caret(a: &mut App, needle: &str, off: usize) {
    let t = text(a);
    let at = t[..t.find(needle).expect(needle)].chars().count() + off;
    let i = a.active;
    a.docs[i].doc.set_sels(Selections::caret(at));
    a.after_event();
}

/// `file:line:column` of the caret (1-based).
fn place(a: &App) -> String {
    let d = &a.docs[a.active].doc;
    let head = d.sels().primary().head;
    let l = d.rope().char_to_line(head);
    let name = d.path.file_name().unwrap().to_string_lossy().into_owned();
    format!("{name}:{}:{}", l + 1, head - d.rope().line_to_char(l) + 1)
}

fn shown(a: &App) -> Vec<String> {
    a.completion.as_ref().map_or_else(Vec::new, |c| c.shown.iter().map(|&i| c.items[i].label.clone()).collect())
}

fn answered(a: &App) -> bool {
    a.completion.as_ref().is_some_and(|c| c.waiting.is_none())
}

fn range(l: u32, a: u32, b: u32) -> Value {
    json!({"start": {"line": l, "character": a}, "end": {"line": l, "character": b}})
}

// ---- Completion ----

fn entry(text: &str, r: Value) -> Value {
    json!({"label": text, "filterText": text, "kind": 17, "textEdit": {"newText": text, "range": r}})
}

#[test]
fn an_include_entry_brings_its_closing_sign_only_once() {
    let script = json!({"textDocument/completion": [entry("k.h\"", range(0, 10, 12))]});
    let (_, mut a) = scripted("include", &[("a.c", "\nint x;\n")], script);
    typ(&mut a, "#include \"k");
    assert_eq!(line(&a, 0), "#include \"k\"", "the closing quote was typed along");
    assert!(pump(&mut a, answered));
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(line(&a, 0), "#include \"k.h\"");
    assert_eq!(place(&a), "a.c:1:15", "behind the quote");
}

#[test]
fn choosing_an_include_folder_asks_for_its_files() {
    let script = json!({"textDocument/completion": [entry("sys/", range(0, 10, 10))]});
    let (d, mut a) = scripted("include-dir", &[("a.c", "\nint x;\n")], script);
    typ(&mut a, "#include <");
    assert!(pump(&mut a, answered));
    let asked = || fs::read_to_string(d.join("record.txt")).unwrap().matches("textDocument/completion\t").count();
    let before = asked();
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(line(&a, 0), "#include <sys/");
    assert!(pump(&mut a, |_| asked() > before));
}

#[test]
fn real_clangd_completes_include_paths_behind_a_slash() {
    let Some((_, mut a)) = clangd("include-real", &[("a.c", "\nint x;\n")], false) else { return };
    assert!(pump(&mut a, |a| !a.docs[0].sem.is_empty()));
    typ(&mut a, "#include <sys/");
    assert!(pump(&mut a, |a| shown(a).len() > 3), "{:?}", shown(&a));
    typ(&mut a, "typ");
    assert!(pump(&mut a, |a| shown(a) == ["types.h>"]), "{:?}", shown(&a));
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(line(&a, 0), "#include <sys/types.h>");
    typ(&mut a, " // whi");
    assert_eq!(shown(&a), [""; 0], "nothing in the comment behind it");
}

#[test]
fn templates_are_no_members() {
    let src = "struct s { int wert; } x;\nint f(void) {\n    \n}\n";
    let mut a = offline("members", &[("a.c", src)]);
    for member in ["x.w", "y->f"] {
        caret(&mut a, "    \n", 4);
        typ(&mut a, member);
        assert_eq!(shown(&a), [""; 0], "{member}");
        for _ in 0..member.len() {
            key(&mut a, KeyCode::Backspace, M::NONE);
        }
    }
    typ(&mut a, "whil");
    assert!(shown(&a).contains(&"while".to_string()), "elsewhere they are offered: {:?}", shown(&a));
}

#[test]
fn completing_a_name_before_its_parentheses_adds_none() {
    let src = "int addiere(int a, int b);\nint f(void) {\n    return (1, 2);\n}\n";
    let mut a = offline("parens", &[("a.c", src)]);
    caret(&mut a, "(1, 2)", 0);
    typ(&mut a, "addi");
    assert_eq!(shown(&a), ["addiere"]);
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(line(&a, 2), "    return addiere(1, 2);");
}

#[test]
fn completion_reaches_every_caret_behind_the_same_word() {
    let mut a = offline("carets", &[("a.c", "int zaehler;\nint f(void) {\n    \n    \n}\n")]);
    let at = text(&a).find("    \n").unwrap();
    a.docs[0].doc.set_sels(Selections::new(vec![Selection::caret(at + 4), Selection::caret(at + 9)], 0));
    typ(&mut a, "zaeh");
    assert_eq!(shown(&a), ["zaehler"]);
    key(&mut a, KeyCode::Enter, M::NONE);
    typ(&mut a, "++;");
    assert_eq!((line(&a, 2), line(&a, 3)), ("    zaehler++;".into(), "    zaehler++;".into()));
}

#[test]
fn real_clangd_turns_a_dot_on_a_pointer_into_an_arrow() {
    let src = "struct s { int wert; };\nint f(struct s *p) {\n    \n    return 0;\n}\n";
    let Some((_, mut a)) = clangd("arrow", &[("a.c", src)], false) else { return };
    // Before the file is parsed clangd only knows its words.
    assert!(pump(&mut a, |a| !a.docs[0].sem.is_empty()));
    caret(&mut a, "    \n", 4);
    typ(&mut a, "p.");
    assert!(pump(&mut a, |a| shown(a) == ["wert"]), "{:?}", shown(&a));
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(line(&a, 2), "    p->wert");
}

// ---- Parameter info ----

fn parameter(a: &App) -> Option<(String, String)> {
    let s = a.signature.as_ref()?.sig.as_ref()?;
    let (from, to) = s.active.unwrap_or((0, 0));
    let name = s.label.split('(').next().unwrap_or("").to_string();
    Some((name, s.label.chars().skip(from).take(to - from).collect()))
}

#[test]
fn parameter_info_follows_the_caret() {
    let src = "int plus(int a, int b);\nint f(void) {\n    \n}\n";
    let mut a = offline("sig", &[("a.c", src)]);
    let at = |f: &str, p: &str| Some((f.to_string(), p.to_string()));
    caret(&mut a, "    \n", 4);
    typ(&mut a, "pow(plus(1, 2");
    assert_eq!(parameter(&a), at("int plus", "int b"));
    typ(&mut a, ")");
    assert_eq!(parameter(&a), at("double pow", "double x"), "the call around the finished one");
    typ(&mut a, ", 3");
    assert_eq!(parameter(&a), at("double pow", "double y"));
    for _ in 0..4 {
        key(&mut a, KeyCode::Left, M::NONE);
    }
    assert_eq!(parameter(&a), at("int plus", "int b"), "{}", place(&a));
    key(&mut a, KeyCode::End, M::NONE);
    assert_eq!(parameter(&a), None, "behind every call: {}", place(&a));
}

// ---- Questions about the whole project ----

/// Shift+F6 at `needle`, the new name, Enter; waits for the result and saves every tab.
fn rename(a: &mut App, needle: &str, new: &str) -> String {
    assert!(pump(a, |a| !a.docs[0].sem.is_empty()), "parsed");
    caret(a, needle, 0);
    key(a, KeyCode::F(6), M::SHIFT);
    assert!(pump(a, |a| a.in_inplace_rename() || !status(a).contains("warte")), "{}", status(a));
    assert!(a.in_inplace_rename(), "{}", status(a));
    typ(a, new);
    key(a, KeyCode::Enter, M::NONE);
    status(a)
}

fn status(a: &App) -> String {
    a.status().unwrap_or("").to_string()
}

/// The text of a project file: its tab, else the disk.
fn now(a: &App, path: &Path) -> String {
    let open: Vec<_> = a.docs.iter().filter(|d| d.doc.path.file_name() == path.file_name()).collect();
    assert!(open.len() < 2, "{} is open twice", path.display());
    open.first().map_or_else(|| fs::read_to_string(path).unwrap(), |d| d.doc.rope().to_string())
}

const MAIN: &str = "#include \"sum.h\"\nint main(void) {\n    return summe(1, 2);\n}\n";
const SUM_H: &str = "int summe(int a, int b);\n";
const SUM_C: &str = "#include \"sum.h\"\nint summe(int a, int b) {\n    return a + b;\n}\n";

#[test]
fn behind_a_symlink_no_file_opens_twice() {
    let files = [("sum.c", SUM_C), ("sum.h", SUM_H), ("main.c", MAIN)];
    let Some((root, mut a)) = clangd("symlink", &files, true) else { return };
    a.open(&root.join("main.c"));
    assert!(pump(&mut a, |a| a.docs.iter().all(|d| !d.doc.path.ends_with("main.c") || !d.sem.is_empty())));
    caret(&mut a, "summe", 0);
    a.goto_declaration();
    assert!(pump(&mut a, |a| place(a).starts_with("sum.")), "{}", place(&a));
    a.open(&root.join("main.c"));
    // clangd knows the open files under both paths: each place is listed once.
    a.find_usages();
    assert!(pump(&mut a, |a| matches!(a.overlay, myde::overlay::Overlay::Pick(_))));
    let myde::overlay::Overlay::Pick(p) = &a.overlay else { unreachable!() };
    let mut once = p.rows.clone();
    once.dedup();
    assert_eq!(p.rows, once);
    key(&mut a, KeyCode::Esc, M::NONE);
    rename(&mut a, "summe", "plus");
    assert_eq!(now(&a, &root.join("main.c")), MAIN.replace("summe", "plus"));
    assert_eq!(now(&a, &root.join("sum.c")), SUM_C.replace("summe", "plus"));
}

#[test]
fn rename_reaches_closed_files_and_the_header() {
    for link in [false, true] {
        let files = [("sum.c", SUM_C), ("sum.h", SUM_H), ("main.c", MAIN)];
        let Some((root, mut a)) = clangd("rename-closed", &files, link) else { return };
        let msg = rename(&mut a, "summe", "plus");
        for (f, old) in files {
            assert_eq!(now(&a, &root.join(f)), old.replace("summe", "plus"), "{f} (symlink: {link}), {msg}");
        }
        assert!(a.docs.iter().all(|d| d.doc.path.starts_with(&root)), "tabs keep the project's path");
    }
}

#[test]
fn usages_and_callers_come_from_closed_files_too() {
    let files = [("sum.c", SUM_C), ("sum.h", SUM_H), ("main.c", MAIN)];
    let Some((root, mut a)) = clangd("usages-closed", &files, false) else { return };
    assert!(pump(&mut a, |a| !a.docs[0].sem.is_empty()));
    let rows = |a: &App| match &a.overlay {
        myde::overlay::Overlay::Pick(p) => p.rows.clone(),
        _ => Vec::new(),
    };
    caret(&mut a, "summe", 0);
    a.find_usages();
    assert!(pump(&mut a, |a| !rows(a).is_empty()));
    assert!(rows(&a).iter().any(|r| r.starts_with("main.c:3")), "{:?}", rows(&a));
    key(&mut a, KeyCode::Esc, M::NONE);
    // Changed on disk meanwhile: what clangd knew of it is out of date.
    fs::write(root.join("main.c"), format!("\n\n{MAIN}")).unwrap();
    a.find_usages();
    assert!(pump(&mut a, |a| !rows(a).is_empty()));
    assert!(rows(&a).iter().any(|r| r.starts_with("main.c:5")), "{:?}", rows(&a));
    key(&mut a, KeyCode::Esc, M::NONE);
    a.call_hierarchy();
    assert!(pump(&mut a, |a| rows(a).iter().any(|r| r.contains("main"))), "{:?} {}", rows(&a), status(&a));
}

#[test]
fn the_question_waits_until_closed_files_are_read_and_only_once() {
    let uses = json!([{"uri": "$DIR/main.c", "range": range(2, 11, 16)}]);
    let files = [("sum.c", SUM_C), ("main.c", MAIN), ("fremd.c", "int fremd;\n")];
    let (d, mut a) = scripted("order", &files, json!({"textDocument/references": uses}));
    let log = || fs::read_to_string(d.join("record.txt")).unwrap();
    for n in 1..3 {
        caret(&mut a, "summe", 0);
        a.find_usages();
        let open = |a: &App| matches!(a.overlay, myde::overlay::Overlay::Pick(_));
        assert!(pump(&mut a, open), "{}", log());
        key(&mut a, KeyCode::Esc, M::NONE);
        assert_eq!(log().matches("textDocument/references\t").count(), n);
    }
    let l = log();
    let at = |s: &str| l.find(s).unwrap_or_else(|| panic!("{s}: {l}"));
    let shown = at(&format!("textDocument/didOpen\t{}", MAIN.escape_default()));
    assert!(shown < at("textDocument/didClose") && at("textDocument/didClose") < at("textDocument/references"), "{l}");
    assert_eq!(l.matches("textDocument/didOpen").count(), 2, "sum.c and main.c, each once: {l}");
}

#[test]
fn a_crash_while_closed_files_are_read_ends_the_rename_with_a_message() {
    let script = json!({"exit_on": "textDocument/documentSymbol",
                        "textDocument/prepareRename": range(1, 4, 9)});
    let (_, mut a) = scripted("crash", &[("sum.c", SUM_C), ("main.c", MAIN)], script);
    caret(&mut a, "summe", 0);
    key(&mut a, KeyCode::F(6), M::SHIFT);
    typ(&mut a, "neu");
    assert!(pump(&mut a, |a| status(a).contains("Umbenennen abgebrochen")), "{}", status(&a));
    assert_eq!(text(&a), SUM_C);
    typ(&mut a, "x");
    assert!(text(&a).contains("xsumme"), "the editor takes keys again");
}

#[test]
fn rename_follows_names_into_macro_bodies() {
    let h =
        "int summe(int a, int b);\n#define DREI(x) summe(x, 3)\n#define SECHS DREI(3)\n#define FREMD(summe) (summe)\n";
    let main = "#include \"sum.h\"\nint main(void) {\n    return SECHS + FREMD(1);\n}\n";
    let files = [("sum.c", SUM_C), ("sum.h", h), ("main.c", main)];
    let Some((root, mut a)) = clangd("rename-macro-body", &files, false) else { return };
    let msg = rename(&mut a, "summe", "plus");
    let want = h.replace("int summe", "int plus").replace(" summe(x", " plus(x");
    assert_eq!(now(&a, &root.join("sum.h")), want, "{msg}");
    assert_eq!(now(&a, &root.join("main.c")), main);
}

#[test]
fn renaming_a_virtual_method_reaches_the_calls_of_its_overrides() {
    let h = "struct A {\n    virtual int stand() const;\n};\nstruct G : A {\n    int stand() const override;\n};\n#define STAND(x) (x).stand()\n";
    let c =
        "#include \"k.hpp\"\nint main() {\n    G g;\n    A &a = g;\n    return a.stand() + g.stand() + STAND(a);\n}\n";
    let Some((root, mut a)) = clangd("virtual", &[("k.hpp", h), ("m.cpp", c)], false) else { return };
    let msg = rename(&mut a, "stand", "saldo");
    assert_eq!(now(&a, &root.join("k.hpp")), h.replace("stand", "saldo"), "{msg}");
    assert_eq!(now(&a, &root.join("m.cpp")), c.replace("stand", "saldo"));
}

#[test]
fn macros_of_the_project_can_be_renamed() {
    let h = "#define MAX 3\n#ifdef MAX\n#define DOPPELT (MAX * 2)\n#endif\n";
    let c =
        "#include \"m.h\"\n#include <limits.h>\n#if defined(MAX) && MAX > 2\nint a[MAX];\n#endif\nint b = INT_MAX;\n";
    let Some((root, mut a)) = clangd("rename-macro", &[("m.c", c), ("m.h", h)], false) else { return };
    let msg = rename(&mut a, "MAX]", "GRENZE");
    assert_eq!(now(&a, &root.join("m.h")), h.replace("MAX", "GRENZE"), "{msg}");
    assert_eq!(now(&a, &root.join("m.c")), c.replace("MAX", "GRENZE").replace("INT_GRENZE", "INT_MAX"));
    caret(&mut a, "INT_MAX", 1);
    key(&mut a, KeyCode::F(6), M::SHIFT);
    assert!(pump(&mut a, |a| status(a).contains("lässt sich nicht umbenennen")), "{}", status(&a));
}

#[test]
fn a_c_header_is_no_objective_cpp() {
    let h = "#include <stdlib.h>\nstatic inline int *neu(int class) {\n    int *p = malloc(class);\n    return p;\n}\nint fehler = nix;\n";
    let Some((_, mut a)) = clangd("header", &[("k.h", h), ("k.c", "#include \"k.h\"\n")], false) else { return };
    assert!(pump(&mut a, |a| !a.docs[0].diags.is_empty()));
    let d: Vec<_> = a.docs[0].diags.iter().map(|d| d.message.clone()).collect();
    assert!(d.len() == 1 && d[0].contains("nix"), "{d:?}");
}

// ---- Navigation and refactorings ----

#[test]
fn without_a_server_a_local_hides_a_global_namesake() {
    let a_c = "int f(char *name, int n) {\n    int wert = n * 2;\n    wert++;\n    return wert + name[0] + frei;\n}\n";
    let b_c = "int wert;\nint n;\nchar *name;\nint frei;\n";
    let mut a = offline("locals", &[("a.c", a_c), ("b.c", b_c)]);
    for (at, want) in [("wert +", "a.c:2:9"), ("n * 2", "a.c:1:23"), ("name[0]", "a.c:1:13"), ("frei", "b.c:4:5")] {
        caret(&mut a, at, 0);
        a.goto_declaration();
        a.after_event();
        assert_eq!(place(&a), want, "{at}");
    }
}

#[test]
fn go_to_definition_finds_it_in_a_closed_file() {
    let files = [("main.c", MAIN), ("sum.h", SUM_H), ("sum.c", SUM_C)];
    let Some((_, mut a)) = clangd("definition", &files, false) else { return };
    assert!(pump(&mut a, |a| !a.docs[0].sem.is_empty()));
    caret(&mut a, "summe", 0);
    a.goto_declaration();
    assert!(pump(&mut a, |a| place(a).starts_with("sum.")));
    assert_eq!(place(&a), "sum.c:2:5");
    // On the definition itself it goes to the prototype, not in a circle.
    assert!(pump(&mut a, |a| !a.docs[a.active].sem.is_empty()));
    a.goto_declaration();
    assert!(pump(&mut a, |a| place(a).starts_with("sum.h")), "{}", place(&a));
}

#[test]
fn extract_function_passes_cpp_references_on() {
    let src = "int f(int &r) {\n    int s = 0;\n    int t = 0;\n    r += 1;\n    s += r;\n    t += s;\n    return r + s + t;\n}\n";
    let Some((_, mut a)) = clangd("extract-ref", &[("a.cpp", src)], false) else { return };
    assert!(pump(&mut a, |a| !a.docs[0].sem.is_empty()));
    let (from, to) = (src.find("    r += 1").unwrap(), src.find("    return").unwrap());
    a.docs[0].doc.set_sels(Selections::single(Selection::new(from, to)));
    assert!(myde::actions::dispatch(&mut a, "ExtractMethod"));
    assert!(pump(&mut a, |a| text(a) != src), "{}", status(&a));
    let t = text(&a);
    assert!(t.contains("(int & r, int *s, int *t)") && t.contains("(r, &s, &t);"), "{t}");
}

#[test]
fn change_signature_refuses_default_values() {
    let src = "int f(int a, int b = 5);\nint f(int a, int b) { return a + b; }\nint g() { return f(1, 2); }\n";
    let Some((_, mut a)) = clangd("defaults", &[("a.cpp", src)], false) else { return };
    assert!(pump(&mut a, |a| !a.docs[0].sem.is_empty()));
    caret(&mut a, "f(1, 2)", 0);
    a.change_signature();
    assert!(pump(&mut a, |a| status(a).contains("Vorgabewerten")), "{}", status(&a));
}
