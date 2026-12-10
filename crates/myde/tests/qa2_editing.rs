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

#[cfg(feature = "lsp")]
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

#[cfg(feature = "lsp")]
#[test]
fn completion_works_at_every_caret() {
    let mut a = app("carets", "t.c", "int alpha_beta;\nint x = |;\nint y = |;\n");
    keys(&mut a, "alp\n");
    assert_eq!(shown(&a), "int alpha_beta;\nint x = alpha_beta|;\nint y = alpha_beta|;\n");
    press(&mut a, KeyCode::Char('z'), M::CONTROL);
    assert_eq!(shown(&a), "int alpha_beta;\nint x = alp|;\nint y = alp|;\n", "one undo step");
}

#[cfg(feature = "lsp")]
#[test]
fn tab_replaces_the_rest_of_the_word_at_each_caret() {
    // What follows differs: what fits at the primary caret took or doubled text elsewhere.
    let mut a = app("rest", "t.c", "int alpha_beta(int x);\nint x = |pha(3);\nint y = |;\nint z;\n");
    keys(&mut a, "al");
    press(&mut a, KeyCode::Char(' '), M::CONTROL);
    keys(&mut a, "\t");
    let text = "int alpha_beta(int x);\nint x = alpha_beta(|3);\nint y = alpha_beta(|);\nint z;\n";
    assert_eq!(shown(&a), text);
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

/// The popup of a language server offering `words` for the word before the caret.
fn offer(a: &mut App, words: &[&str]) {
    let item = |w: &&str| myde_core::textpos::CompletionItem {
        label: w.to_string(),
        detail: String::new(),
        kind: 14,
        filter: w.to_string(),
        sort: w.to_string(),
        text: w.to_string(),
        snippet: false,
        range: None,
        extra: Vec::new(),
    };
    let head = a.docs[0].doc.sels().primary().head;
    let text = a.docs[0].doc.rope().to_string();
    let word = text.chars().take(head).collect::<Vec<_>>();
    let n = word.iter().rev().take_while(|c| c.is_alphanumeric()).count();
    a.completion = Some(myde::completion::CompletionState {
        doc: a.docs[0].doc.path.clone(),
        anchor: head - n,
        items: words.iter().map(item).collect(),
        shown: Vec::new(),
        selected: 0,
        waiting: None,
        incomplete: false,
        serverless: false,
    });
    a.refilter_completion();
}

#[test]
fn enter_after_a_word_typed_in_full_makes_the_new_line() {
    // bash-language-server offers `do`, `then`, `else` … as typed: Enter only closed the popup.
    let mut a = app("full", "t.txt", "for i in 1 2; do|");
    offer(&mut a, &["do", "done"]);
    press(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(shown(&a), "for i in 1 2; do\n|");
    assert!(a.completion.is_none());
    // Any other entry is taken as before.
    let mut a = app("other", "t.txt", "do|");
    offer(&mut a, &["do", "done"]);
    press(&mut a, KeyCode::Down, M::NONE);
    press(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(shown(&a), "done|");
    // So is one that does more than the word: it brings its import along.
    let mut a = app("import", "t.txt", "x\nmap|");
    offer(&mut a, &["map", "maps"]);
    let at = (0, 0);
    a.completion.as_mut().unwrap().items[0].extra.push(((at, at), "use map;\n".into()));
    press(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(shown(&a), "use map;\nx\nmap|");
}

#[cfg(feature = "lang-go")]
#[test]
fn package_main_is_no_template() {
    for key in [KeyCode::Enter, KeyCode::Tab] {
        let mut a = app("package", "t.go", "|");
        keys(&mut a, "package main");
        press(&mut a, key, M::NONE);
        let blank = if key == KeyCode::Enter { "\n" } else { "\t" };
        assert_eq!(shown(&a), format!("package main{blank}|"));
    }
}

#[cfg(feature = "format")]
#[test]
fn formatting_a_selection_keeps_the_tabs_of_the_file() {
    if std::process::Command::new("clang-format").arg("--version").output().is_err() {
        return; // not installed
    }
    let mut a = app("tabs", "t.c", "void f(void) {\n\tg();\n«\tif(x)  g();»\n}\n");
    myde::actions::dispatch(&mut a, "ReformatCode");
    let text = a.docs[0].doc.rope().to_string();
    assert_eq!(text, "void f(void) {\n\tg();\n\tif (x)\n\t\tg();\n}\n", "{:?}", a.status());
}
