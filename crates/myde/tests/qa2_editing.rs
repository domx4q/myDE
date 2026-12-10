//! QA round 2, editing: keys through the whole app. `|` is a caret, `«»` a selection.

use myde::app::{App, Options};
use myde_core::testutil::{parse, render};
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers as M};
use std::fs;

fn app(name: &str, file: &str, marked: &str) -> App {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("myde-qa2-edit-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(dir.join("config")).unwrap();
    fs::write(dir.join("config/config.toml"), "[lsp]\ncommand = []\n").unwrap();
    let (text, sels) = parse(marked);
    fs::write(dir.join(file), &text).unwrap();
    let mut a = App::new(Options {
        files: vec![dir.join(file)],
        state_dir: dir.join("state"),
        config_dir: dir.join("config"),
        system_clipboard: false,
    });
    a.docs[0].doc.set_sels(sels);
    a.after_event();
    a
}

fn press(a: &mut App, code: KeyCode, m: M) {
    a.handle_event(Event::Key(KeyEvent::new(code, m)));
    a.after_event();
}

fn keys(a: &mut App, s: &str) {
    for c in s.chars() {
        let code = match c {
            '\n' => KeyCode::Enter,
            '\t' => KeyCode::Tab,
            c => KeyCode::Char(c),
        };
        press(a, code, M::NONE);
    }
}

fn shown(a: &App) -> String {
    render(a.docs[0].doc.rope(), a.docs[0].doc.sels())
}

#[test]
fn completion_keeps_the_call_brackets_that_are_there() {
    let mut a = app("call", "t.c", "int alpha_beta(int x);\nint y = |(3);\n");
    keys(&mut a, "alpha_b\n");
    assert_eq!(shown(&a), "int alpha_beta(int x);\nint y = alpha_beta(|3);\n");
    let mut a = app("nocall", "t.c", "int alpha_beta(int x);\nint y = |;\n");
    keys(&mut a, "alpha_b\n");
    assert_eq!(shown(&a), "int alpha_beta(int x);\nint y = alpha_beta(|);\n");
    // Tab replaces the rest of the word, then the bracket follows directly.
    let mut a = app("replace", "t.c", "int alpha_beta(int x);\nint y = |pha(3);\n");
    keys(&mut a, "al");
    press(&mut a, KeyCode::Char(' '), M::CONTROL);
    keys(&mut a, "\t");
    assert_eq!(shown(&a), "int alpha_beta(int x);\nint y = alpha_beta(|3);\n");
}

#[test]
fn completion_works_at_every_caret() {
    let mut a = app("carets", "t.c", "int alpha_beta;\nint x = |;\nint y = |;\n");
    keys(&mut a, "alp\n");
    assert_eq!(shown(&a), "int alpha_beta;\nint x = alpha_beta|;\nint y = alpha_beta|;\n");
    press(&mut a, KeyCode::Char('z'), M::CONTROL);
    assert_eq!(shown(&a), "int alpha_beta;\nint x = alp|;\nint y = alp|;\n", "one undo step");
}

#[cfg(feature = "lang-python")]
#[test]
fn python_class_template_is_valid_as_it_comes() {
    let mut a = app("cls", "t.py", "|");
    keys(&mut a, "cls\tPunkt\t\tpass");
    assert_eq!(shown(&a), "class Punkt:\n    def __init__(self, params):\n        pass|");
}

#[test]
fn a_byte_order_mark_stays_at_the_start_of_the_file() {
    let mut a = app("bom", "t.c", "\u{feff}int x;\nint y;\n|");
    let path = a.docs[0].doc.path.clone();
    assert_eq!(shown(&a).replace('|', ""), "int x;\nint y;\n", "no part of the text");
    press(&mut a, KeyCode::Home, M::CONTROL);
    keys(&mut a, "//\n");
    myde::actions::dispatch(&mut a, "SaveAll");
    assert_eq!(fs::read_to_string(&path).unwrap(), "\u{feff}//\nint x;\nint y;\n");
}

#[test]
fn word_completion_works_at_every_caret_and_undoes_at_once() {
    let mut a = app("hippie", "t.c", "alpha alpen\nint x = al|;\nint y = al|;\n");
    let alt_slash = |a: &mut App| press(a, KeyCode::Char('/'), M::ALT);
    alt_slash(&mut a);
    assert_eq!(shown(&a), "alpha alpen\nint x = alpen|;\nint y = alpen|;\n");
    alt_slash(&mut a);
    assert_eq!(shown(&a), "alpha alpen\nint x = alpha|;\nint y = alpha|;\n", "the next word");
    // The only word there is: a second Alt+/ changes nothing, also not the undo steps.
    let mut a = app("hippie1", "t.c", "alpha\nal|");
    alt_slash(&mut a);
    alt_slash(&mut a);
    assert_eq!(shown(&a), "alpha\nalpha|");
    press(&mut a, KeyCode::Char('z'), M::CONTROL);
    assert_eq!(shown(&a), "alpha\nal|");
}
