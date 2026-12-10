//! QA round 5: the editor's own indentation (Tab, Enter) follows the project's `.editorconfig`.
//! The file's own indentation, Makefiles and Go keep theirs; `.editorconfig` beats config.toml;
//! it is read when the file is opened or reloaded and when an `.editorconfig` is saved in myDE.

use myde::app::{App, Options};
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers as M};
use std::fs;
use std::path::{Path, PathBuf};

/// A project folder with these files (relative path, text) and myDE's config.toml.
fn project(name: &str, config: &str, files: &[(&str, &str)]) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-qa5-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(d.join("config")).unwrap();
    fs::write(d.join("config/config.toml"), format!("[lsp]\ncommand = []\n{config}")).unwrap();
    for (path, text) in files {
        let p = d.join(path);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }
    d
}

fn open(d: &Path, files: &[&str]) -> App {
    App::new(Options {
        files: files.iter().map(|f| d.join(f)).collect(),
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    })
}

fn key(a: &mut App, code: KeyCode) {
    a.handle_event(Event::Key(KeyEvent::new(code, M::NONE)));
    a.after_event();
}

/// The text the key adds at the end of the active file.
fn added(a: &mut App, code: KeyCode) -> String {
    let i = a.active;
    let before = a.docs[i].doc.rope().to_string();
    let end = a.docs[i].doc.rope().len_chars();
    a.docs[i].doc.set_sels(myde_core::Selections::caret(end));
    key(a, code);
    let after = a.docs[i].doc.rope().to_string();
    after.strip_prefix(&before).unwrap_or_else(|| panic!("not at the end: {after:?}")).to_string()
}

/// What Tab inserts at the end of `file` (with `text`) next to this `.editorconfig`.
fn tab(name: &str, config: &str, editorconfig: &str, file: &str, text: &str) -> String {
    let d = project(name, config, &[(".editorconfig", editorconfig), (file, text)]);
    added(&mut open(&d, &[file]), KeyCode::Tab)
}

#[test]
fn the_editorconfig_sets_tab_and_enter() {
    let ec = "root = true\n[*.c]\nindent_size = 2\n";
    assert_eq!(tab("size", "", ec, "a.c", "x;\n"), "  ");
    let d = project("enter", "", &[(".editorconfig", ec), ("a.c", "int f() {")]);
    assert_eq!(added(&mut open(&d, &["a.c"]), KeyCode::Enter), "\n  ");
    assert_eq!(tab("style", "", "root = true\n[*]\nindent_style = tab\n", "a.c", "x;\n"), "\t");
    // A section for other files only: config.toml as before.
    assert_eq!(tab("other", "", "root = true\n[*.py]\nindent_size = 2\n", "a.c", "x;\n"), "    ");
    // A huge number cannot make a line of millions of blanks: at most 16, like config.toml.
    assert_eq!(tab("huge", "", "root = true\n[*]\nindent_size = 99999999999\n", "a.c", "x;\n"), " ".repeat(16));
}

#[test]
fn the_editorconfig_beats_config_toml() {
    let ec = "root = true\n[*]\nindent_style = space\nindent_size = 3\n";
    assert_eq!(tab("cfg-size", "[editor]\nindent_size = 8\n", ec, "a.c", "x;\n"), "   ");
    assert_eq!(tab("cfg-tabs", "[editor]\nuse_tabs = true\n", ec, "a.c", "x;\n"), "   ");
    // Only the width set: the style stays config.toml's.
    let ec = "root = true\n[*]\ntab_width = 8\n";
    assert_eq!(tab("cfg-width", "[editor]\nuse_tabs = true\n", ec, "a.c", "x;\n"), "\t");
    let d = project("cfg-width2", "[editor]\nuse_tabs = true\n", &[(".editorconfig", ec), ("a.c", "x;\n")]);
    assert_eq!(open(&d, &["a.c"]).doc_settings().tab_width, 8);
}

#[test]
fn the_files_own_indentation_beats_the_editorconfig() {
    // Tabs in a file that the .editorconfig wants with spaces: a mix breaks Python and make.
    let spaces = "root = true\n[*]\nindent_style = space\nindent_size = 2\n";
    assert_eq!(tab("own-tabs", "", spaces, "a.c", "int f() {\n\tx;\n}\n"), "\t");
    // The other way round alike; the width is the .editorconfig's.
    let tabs = "root = true\n[*]\nindent_style = tab\nindent_size = 2\n";
    assert_eq!(tab("own-spaces", "", tabs, "a.c", "int f() {\n    x;\n}\n"), "  ");
    // Also against config.toml's tabs (no .editorconfig section).
    assert_eq!(tab("own-cfg", "[editor]\nuse_tabs = true\n", "", "a.c", "int f() {\n    x;\n}\n"), "    ");
    // Nothing indented yet: the .editorconfig decides.
    assert_eq!(tab("own-none", "", tabs, "a.c", "int f() {\n}\n"), "\t");
}

#[test]
fn read_on_open_and_reload_and_when_saved_in_myde() {
    let d = project(
        "cache",
        "",
        &[(".editorconfig", "root = true\n[*]\nindent_size = 2\n"), ("a.c", "x;\n"), ("b.c", "y;\n")],
    );
    let mut a = open(&d, &["a.c", "b.c", ".editorconfig"]);
    let idx = |a: &App, n: &str| a.docs.iter().position(|dv| dv.doc.path.ends_with(n)).unwrap();
    // A change on disk counts once the file is reloaded (no disk read per key).
    fs::write(d.join(".editorconfig"), "root = true\n[*]\nindent_size = 3\n").unwrap();
    a.activate(idx(&a, "a.c"));
    assert_eq!(added(&mut a, KeyCode::Tab), "  ");
    let i = idx(&a, "b.c");
    fs::write(d.join("b.c"), "y;\nz;\n").unwrap();
    assert!(a.reload(i), "{:?}", a.status());
    a.activate(i);
    assert_eq!(added(&mut a, KeyCode::Tab), "   ");
    // Saved in myDE: every open file at once.
    let e = idx(&a, ".editorconfig");
    assert!(a.reload(e), "{:?}", a.status());
    a.docs[e].doc.replace_all("root = true\n[*]\nindent_size = 5\n").unwrap();
    assert!(a.save_doc(e));
    a.activate(idx(&a, "a.c"));
    assert_eq!(a.doc_settings().indent_unit, "     ");
}

#[cfg(feature = "lang-python")]
#[test]
fn python_keeps_the_files_own_indentation() {
    let spaces = "root = true\n[*.py]\nindent_style = space\nindent_size = 4\n";
    let d = project("py-tabs", "", &[(".editorconfig", spaces), ("a.py", "def f():\n\tif x:")]);
    assert_eq!(added(&mut open(&d, &["a.py"]), KeyCode::Enter), "\n\t\t");
    let tabs = "root = true\n[*.py]\nindent_style = tab\n";
    let d = project("py-spaces", "", &[(".editorconfig", tabs), ("a.py", "def f():\n    if x:")]);
    assert_eq!(added(&mut open(&d, &["a.py"]), KeyCode::Enter), "\n        ");
    let d = project("py-new", "", &[(".editorconfig", "root = true\n[*.py]\nindent_size = 2\n"), ("a.py", "if x:")]);
    assert_eq!(added(&mut open(&d, &["a.py"]), KeyCode::Enter), "\n  ");
}

#[cfg(feature = "lang-data")]
#[test]
fn makefiles_keep_tabs() {
    let spaces = "root = true\n[*]\nindent_style = space\nindent_size = 2\n";
    assert_eq!(tab("make", "", spaces, "Makefile", "all:\n"), "\t");
    assert_eq!(tab("make-own", "", spaces, "Makefile", "all:\n    x\n"), "\t", "spaces in it are an error");
}

#[cfg(feature = "lang-go")]
#[test]
fn go_keeps_tabs_with_the_editorconfigs_width() {
    let ec = "root = true\n[*.go]\nindent_style = space\nindent_size = 2\n";
    assert_eq!(tab("go", "", ec, "a.go", "package a\n"), "\t");
    let d = project("go-width", "", &[(".editorconfig", ec), ("a.go", "package a\n")]);
    assert_eq!(open(&d, &["a.go"]).doc_settings().tab_width, 2);
}

#[cfg(feature = "lang-js")]
#[test]
fn javascript_follows_the_editorconfig() {
    let ec = "root = true\n[*.{js,ts}]\nindent_style = space\nindent_size = 2\n";
    let d = project("js", "", &[(".editorconfig", ec), ("a.js", "function f() {")]);
    assert_eq!(added(&mut open(&d, &["a.js"]), KeyCode::Enter), "\n  ");
    // `indent_size = tab`: tabs, as prettier reads it.
    assert_eq!(tab("js-sizetab", "", "root = true\n[*]\nindent_size = tab\n", "a.js", "x;\n"), "\t");
}
