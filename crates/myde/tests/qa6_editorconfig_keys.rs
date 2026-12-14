//! QA round 6: two more `.editorconfig` keys. `insert_final_newline = true` ends a saved file
//! with a line break (in the buffer too: caret, undo and journal stay consistent);
//! `max_line_length` is the line length the formatters get.

use myde::app::{App, Options};
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers as M};
use std::fs;
use std::path::{Path, PathBuf};

/// A project folder with these files (relative path, text) and myDE's config.toml.
fn project(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-qa6-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(d.join("config")).unwrap();
    fs::write(d.join("config/config.toml"), "[lsp]\ncommand = []\n").unwrap();
    for (path, text) in files {
        let p = d.join(path);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }
    d
}

fn open(d: &Path, file: &str) -> App {
    App::new(Options {
        files: vec![d.join(file)],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    })
}

fn key(a: &mut App, code: KeyCode) {
    a.handle_event(Event::Key(KeyEvent::new(code, M::NONE)));
    a.after_event();
}

/// Types `y` at the end of the first line of `file` (with `text`) next to `editorconfig`, saves,
/// and returns the bytes on disk; the app for further checks.
fn type_and_save(name: &str, editorconfig: &str, file: &str, text: &str) -> (Vec<u8>, App) {
    let d = project(name, &[(".editorconfig", editorconfig), (file, text)]);
    let mut a = open(&d, file);
    let end = a.docs[0].doc.rope().line(0).len_chars();
    let end = if text.contains('\n') { end - 1 } else { end };
    a.docs[0].doc.set_sels(myde_core::Selections::caret(end));
    key(&mut a, KeyCode::Char('y'));
    assert!(a.save_all());
    a.after_event();
    (fs::read(d.join(file)).unwrap(), a)
}

const ON: &str = "root = true\n[*]\ninsert_final_newline = true\n";

#[test]
fn saving_adds_the_final_line_break() {
    let (disk, a) = type_and_save("add", ON, "a.c", "x");
    assert_eq!(disk, b"xy\n");
    let doc = &a.docs[0].doc;
    assert_eq!(doc.rope().to_string(), "xy\n", "the buffer has it too: no difference to the disk");
    assert_eq!(doc.sels().primary().head, 2, "the caret stays at the end of the line");
    assert!(!doc.is_dirty());
    assert!(a.docs[0].journal.is_none(), "saved: no journal left");
}

#[test]
fn undo_takes_the_break_with_the_last_edit() {
    let (_, mut a) = type_and_save("undo", ON, "a.c", "x");
    let doc = &mut a.docs[0].doc;
    assert!(doc.undo());
    assert_eq!(doc.rope().to_string(), "x", "one undo step: back to the text as opened");
    assert!(doc.redo());
    assert_eq!(doc.rope().to_string(), "xy\n");
    // Saving after an undo adds it again, once.
    assert!(doc.undo());
    assert!(a.save_all());
    assert_eq!(a.docs[0].doc.rope().to_string(), "x\n");
    assert!(!a.docs[0].doc.redo(), "an edit clears redo: a redo cannot add a second break");
    assert!(a.save_all());
    assert_eq!(fs::read(a.docs[0].doc.path.clone()).unwrap(), b"x\n");
}

#[test]
fn no_second_break_and_line_endings_kept() {
    assert_eq!(type_and_save("has", ON, "a.c", "x\n").0, b"xy\n");
    assert_eq!(type_and_save("crlf", ON, "a.c", "x\r\nz").0, b"xy\r\nz\r\n");
}

#[test]
fn only_true_counts_and_false_removes_nothing() {
    let off = "root = true\n[*]\ninsert_final_newline = false\n";
    assert_eq!(type_and_save("false", off, "a.c", "x").0, b"xy", "false adds nothing");
    assert_eq!(type_and_save("false-kept", off, "a.c", "x\n").0, b"xy\n", "false removes nothing");
    assert_eq!(type_and_save("none", "root = true\n", "a.c", "x").0, b"xy", "without the key: as before");
    let other = "root = true\n[*.py]\ninsert_final_newline = true\n";
    assert_eq!(type_and_save("glob", other, "a.c", "x").0, b"xy", "only for the files of its section");
}

#[test]
fn empty_and_read_only_files_stay_as_they_are() {
    // A file emptied in the editor stays empty.
    let d = project("empty", &[(".editorconfig", ON), ("a.c", "x")]);
    let mut a = open(&d, "a.c");
    a.docs[0].doc.set_sels(myde_core::Selections::caret(1));
    key(&mut a, KeyCode::Backspace);
    assert!(a.save_all());
    assert_eq!(fs::read(d.join("a.c")).unwrap(), b"");
    // A binary file is read-only: never written.
    let d = project("binary", &[(".editorconfig", ON), ("b.bin", "a\0b")]);
    let mut a = open(&d, "b.bin");
    assert!(a.save_all());
    assert_eq!(fs::read(d.join("b.bin")).unwrap(), b"a\0b");
    // No final newline added to the buffer either (it shows the hex view, ending in the length).
    assert_ne!(a.docs[0].doc.rope().to_string().chars().last(), Some('\n'));
}

#[test]
fn autosave_adds_it_too() {
    let d = project("auto", &[(".editorconfig", ON), ("a.c", "x")]);
    let mut a = open(&d, "a.c");
    a.docs[0].doc.set_sels(myde_core::Selections::caret(1));
    key(&mut a, KeyCode::Char('y'));
    let later = std::time::Instant::now() + std::time::Duration::from_secs(60);
    a.tick(later);
    assert_eq!(fs::read(d.join("a.c")).unwrap(), b"xy\n");
}
