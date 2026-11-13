//! M8b: Surround With, Unwrap and Introduce Constant work without a language server (Spec 13.2).

use myde::app::{App, Options};
use myde::overlay::Overlay;
use myde_core::Selections;
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers as M};
use std::fs;
use std::path::PathBuf;

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-surround-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(d.join("config")).unwrap();
    fs::write(d.join("config/config.toml"), "[lsp]\ncommand = []\n").unwrap();
    d
}

fn app(name: &str, file: &str, text: &str) -> App {
    let d = tmp(name);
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

fn typ(a: &mut App, s: &str) {
    for c in s.chars() {
        key(a, KeyCode::Char(c), M::NONE);
    }
}

fn text(a: &App) -> String {
    a.docs[a.active].doc.rope().to_string()
}

fn status(a: &App) -> String {
    a.status().unwrap_or_default().to_string()
}

fn rows(a: &App) -> Vec<String> {
    match &a.overlay {
        Overlay::Pick(p) => p.rows.clone(),
        _ => Vec::new(),
    }
}

fn select_lines(a: &mut App, first: usize, last: usize) {
    let d = &mut a.docs[a.active].doc;
    let (from, to) = (d.rope().line_to_char(first), d.rope().line_to_char(last + 1));
    d.set_sels(Selections::single(myde_core::Selection::new(from, to)));
}

fn caret(a: &mut App, line: usize, col: usize) {
    let d = &mut a.docs[a.active].doc;
    let p = d.rope().line_to_char(line) + col;
    d.set_sels(Selections::caret(p));
}

const F: &str = "int f(void) {\n    a();\n\n    b();\n}\n";

#[test]
fn surround_with_menu_digit_and_condition_field() {
    let mut a = app("surround", "main.c", F);
    select_lines(&mut a, 1, 3);
    key(&mut a, KeyCode::Char('t'), M::CONTROL | M::ALT);
    let r = rows(&a);
    assert_eq!(r.len(), 9);
    assert!(r[0].starts_with("1") && r[0].ends_with("if"), "{r:?}");
    key(&mut a, KeyCode::Char('3'), M::NONE);
    assert!(matches!(a.overlay, Overlay::None));
    typ(&mut a, "n > 0");
    assert_eq!(text(&a), "int f(void) {\n    while (n > 0) {\n        a();\n\n        b();\n    }\n}\n");
    key(&mut a, KeyCode::Esc, M::NONE);
    // Undo the typing (word by word), then the surrounding is a single step.
    for _ in 0..10 {
        if text(&a).contains("while (bedingung)") {
            break;
        }
        key(&mut a, KeyCode::Char('z'), M::CONTROL);
    }
    assert!(text(&a).contains("while (bedingung)"), "{}", text(&a));
    key(&mut a, KeyCode::Char('z'), M::CONTROL);
    assert_eq!(text(&a), F);
}

#[test]
fn surround_without_selection_takes_the_caret_line() {
    let mut a = app("surround-line", "main.c", F);
    caret(&mut a, 1, 2);
    key(&mut a, KeyCode::Char('t'), M::CONTROL | M::ALT);
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(text(&a), "int f(void) {\n    if (bedingung) {\n        a();\n    }\n\n    b();\n}\n");
    let d = &a.docs[a.active].doc;
    let s = d.sels().primary();
    assert_eq!(d.rope().slice(s.from()..s.to()).to_string(), "bedingung", "the field is selected");
}

#[test]
fn surround_is_for_c_only() {
    let mut a = app("surround-txt", "notes.txt", "a\nb\n");
    key(&mut a, KeyCode::Char('t'), M::CONTROL | M::ALT);
    assert!(status(&a).contains("nur für C"), "{}", status(&a));
    assert!(matches!(a.overlay, Overlay::None));
}

// ---- Unwrap ----

const ELSE: &str = "void f(void) {\n    if (x) {\n        a();\n    } else {\n        b();\n    }\n}\n";

#[test]
fn unwrap_menu_offers_the_choices_and_applies_one() {
    let mut a = app("unwrap", "main.c", ELSE);
    caret(&mut a, 4, 9);
    key(&mut a, KeyCode::Delete, M::CONTROL | M::SHIFT);
    assert_eq!(rows(&a), ["else entfernen", "else auspacken"]);
    key(&mut a, KeyCode::Down, M::NONE);
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(text(&a), "void f(void) {\n    b();\n}\n");
    key(&mut a, KeyCode::Char('z'), M::CONTROL);
    assert_eq!(text(&a), ELSE, "one undo step");
}

#[test]
fn unwrap_with_nothing_around_says_so() {
    let mut a = app("unwrap-none", "main.c", ELSE);
    caret(&mut a, 0, 2);
    key(&mut a, KeyCode::Delete, M::CONTROL | M::SHIFT);
    assert!(status(&a).contains("nichts auszupacken"), "{}", status(&a));
    assert!(matches!(a.overlay, Overlay::None));
}

// ---- Introduce Constant ----

const TEN: &str = "#include <stdio.h>\n\nint main(void) {\n    int a = 10;\n    return a + 10;\n}\n";

#[test]
fn introduce_constant_replaces_all_and_names_them_together() {
    let mut a = app("const", "main.c", TEN);
    caret(&mut a, 4, 16);
    key(&mut a, KeyCode::Char('c'), M::CONTROL | M::ALT);
    assert_eq!(rows(&a), ["Nur dieses ersetzen", "Alle 2 ersetzen"]);
    key(&mut a, KeyCode::Down, M::NONE);
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(
        text(&a),
        "#include <stdio.h>\n#define WERT 10\n\nint main(void) {\n    int a = WERT;\n    return a + WERT;\n}\n"
    );
    let d = &a.docs[a.active].doc;
    assert_eq!(d.rope().char_to_line(d.sels().primary().head), 5, "the caret stays at its literal");
    typ(&mut a, "MAX");
    assert_eq!(
        text(&a),
        "#include <stdio.h>\n#define MAX 10\n\nint main(void) {\n    int a = MAX;\n    return a + MAX;\n}\n"
    );
}

#[test]
fn introduce_constant_only_this_and_refusal() {
    let mut a = app("const-one", "main.c", TEN);
    caret(&mut a, 3, 13);
    key(&mut a, KeyCode::Char('c'), M::CONTROL | M::ALT);
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(
        text(&a),
        "#include <stdio.h>\n#define WERT 10\n\nint main(void) {\n    int a = WERT;\n    return a + 10;\n}\n"
    );
    caret(&mut a, 2, 6);
    key(&mut a, KeyCode::Esc, M::NONE);
    caret(&mut a, 2, 6);
    key(&mut a, KeyCode::Char('c'), M::CONTROL | M::ALT);
    assert!(status(&a).contains("Zahl"), "{}", status(&a));
}

#[test]
fn introduce_constant_names_the_right_places_when_the_define_lands_below_the_literal() {
    // The line with the literal starts with a comment: the define goes below it.
    let src = "#include <stdio.h>\n/* Grenze */ int max = 10;\n#define LIMIT 5\nint main(void){return 0;}\n";
    let mut a = app("const-below", "main.c", src);
    caret(&mut a, 1, 23);
    key(&mut a, KeyCode::Char('c'), M::CONTROL | M::ALT);
    typ(&mut a, "MAX");
    let t = text(&a);
    assert!(t.contains("#define MAX 10\n"), "{t:?}");
    assert_eq!(t.replace("#define MAX 10\n", ""), src.replace("= 10;", "= MAX;"), "nothing else typed over");
}

// ---- Review findings ----

#[test]
fn review_negative_constant_gets_parentheses() {
    let mut a = app("const-neg", "main.c", "int f(int a) {\n    return a * -10;\n}\n");
    let d = &mut a.docs[a.active].doc;
    let p = d.rope().line_to_char(1) + 15;
    d.set_sels(Selections::single(myde_core::Selection::new(p, p + 3)));
    key(&mut a, KeyCode::Char('c'), M::CONTROL | M::ALT);
    assert_eq!(text(&a), "#define WERT (-10)\nint f(int a) {\n    return a * WERT;\n}\n");
}

#[test]
fn review_comment_surround_refuses_lines_with_comment_ends() {
    let mut a = app("surround-cmt", "main.c", "int f(void) {\n    a(); /* x */\n}\n");
    caret(&mut a, 1, 2);
    key(&mut a, KeyCode::Char('t'), M::CONTROL | M::ALT);
    key(&mut a, KeyCode::Char('9'), M::NONE);
    assert!(status(&a).contains("#if 0"), "{}", status(&a));
    assert_eq!(text(&a), "int f(void) {\n    a(); /* x */\n}\n");
}

#[test]
fn review_menus_do_nothing_after_the_text_changed() {
    let mut a = app("surround-stale", "main.c", F);
    caret(&mut a, 1, 2);
    key(&mut a, KeyCode::Char('t'), M::CONTROL | M::ALT);
    // The file changes under the menu (e.g. reloaded from disk).
    let d = &mut a.docs[a.active].doc;
    let tx = myde_core::Transaction::new(d.rope(), vec![myde_core::Change { from: 0, to: 0, text: "// x\n".into() }]);
    d.apply(myde_core::Edit::new(tx, Selections::caret(0))).unwrap();
    key(&mut a, KeyCode::Char('1'), M::NONE);
    assert_eq!(text(&a), format!("// x\n{F}"));
    assert!(status(&a).contains("geändert"), "{}", status(&a));
}

// ---- Surround selection on typing quote or brace (Smart Keys) ----

#[test]
fn typed_brackets_and_quotes_surround_the_selection() {
    let mut a = app("smart-surround", "main.c", "int f(void) {\n    foo bar;\n}\n");
    caret(&mut a, 1, 4);
    for _ in 0..3 {
        key(&mut a, KeyCode::Right, M::SHIFT);
    }
    // kitty reports Shift+8 on a German layout as `(` with Shift; AltGr+8 may arrive as Ctrl+Alt+[.
    key(&mut a, KeyCode::Char('('), M::SHIFT);
    key(&mut a, KeyCode::Char('['), M::CONTROL | M::ALT);
    key(&mut a, KeyCode::Char('"'), M::SHIFT);
    key(&mut a, KeyCode::Char('`'), M::SHIFT);
    assert_eq!(text(&a), "int f(void) {\n    ([\"`foo`\"]) bar;\n}\n");
    let d = &a.docs[a.active].doc;
    let s = d.sels().primary();
    assert_eq!(d.rope().slice(s.from()..s.to()).to_string(), "foo", "the content stays selected");
    key(&mut a, KeyCode::Char('z'), M::CONTROL);
    assert_eq!(text(&a), "int f(void) {\n    foo bar;\n}\n", "one undo step");
}

#[test]
fn typed_bracket_surrounds_a_selection_inside_a_template_field() {
    let mut a = app("smart-surround-field", "main.c", F);
    select_lines(&mut a, 1, 1);
    key(&mut a, KeyCode::Char('t'), M::CONTROL | M::ALT);
    key(&mut a, KeyCode::Char('3'), M::NONE);
    typ(&mut a, "n > 0");
    for _ in 0..4 {
        key(&mut a, KeyCode::Left, M::NONE);
    }
    key(&mut a, KeyCode::Left, M::SHIFT);
    key(&mut a, KeyCode::Char('('), M::SHIFT);
    assert!(text(&a).contains("    while ((n) > 0) {\n"), "{}", text(&a));
}

#[test]
fn surround_on_typing_can_be_switched_off() {
    let d = tmp("smart-surround-off");
    fs::write(d.join("config/config.toml"), "[lsp]\ncommand = []\n[editor]\nsurround_selection = false\n").unwrap();
    fs::write(d.join("main.c"), "foo\n").unwrap();
    let mut a = App::new(Options {
        files: vec![d.join("main.c")],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    key(&mut a, KeyCode::End, M::SHIFT);
    key(&mut a, KeyCode::Char('('), M::SHIFT);
    assert_eq!(text(&a), "(\n");
}
