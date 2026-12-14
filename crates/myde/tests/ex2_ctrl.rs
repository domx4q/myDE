//! Control characters in the editor (round ex2): ESC is drawn as a dimmed `⎋`, every other control
//! char as a dimmed `⍰` instead of `?`, one cell like before; the text itself is unchanged.
//! Ctrl+Q on one names it.

use myde::app::{App, Options};
use myde::overlay::Overlay;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers as M};
use std::fs;
use std::path::PathBuf;

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-ex2-ctrl-{name}-{}-{nanos}", std::process::id()));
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

/// The screen rows as text, and the buffer.
fn screen(a: &mut App) -> (Vec<String>, ratatui::buffer::Buffer) {
    let mut term = Terminal::new(TestBackend::new(60, 8)).unwrap();
    term.draw(|f| a.render(f)).unwrap();
    let buf = term.backend().buffer().clone();
    let rows = (0..buf.area.height).map(|y| (0..buf.area.width).map(|x| buf[(x, y)].symbol()).collect()).collect();
    (rows, buf)
}

const TEXT: &str = "a\u{1b}b?c\u{7f}d\u{1}e\u{85}f\rg\n";

#[test]
fn control_characters_are_dimmed_pictures_one_cell_wide() {
    let mut a = app("draw", "t.txt", TEXT);
    let (rows, buf) = screen(&mut a);
    let row = rows.iter().position(|r| r.contains("a⎋b?c⍰d⍰e")).unwrap_or_else(|| panic!("{rows:#?}"));
    assert!(rows[row].contains("a⎋b?c⍰d⍰e⍰f⍰g"), "{}", rows[row]);
    let x = |s: &str| (0..buf.area.width).find(|&x| buf[(x, row as u16)].symbol() == s).unwrap();
    let fg = |s: &str| buf[(x(s), row as u16)].fg;
    assert_ne!(fg("⎋"), fg("b"), "dimmed");
    assert_eq!(fg("⎋"), fg("⍰"));
    assert_eq!(fg("?"), fg("b"), "a real '?' is text");
    // The buffer is unchanged, and the caret steps over each control char as one column.
    assert_eq!(a.docs[0].doc.rope().to_string(), TEXT);
    for _ in 0..3 {
        key(&mut a, KeyCode::Right, M::NONE);
    }
    assert_eq!(a.docs[0].doc.sels().primary().head, 3);
    key(&mut a, KeyCode::Char('c'), M::CONTROL);
    let (_, buf2) = screen(&mut a);
    assert_eq!(buf2[(x("?"), row as u16)].symbol(), "?", "same columns after moving");
}

/// Ctrl+Q with the caret on (or right after) a control character: its name and code.
#[test]
fn ctrl_q_names_a_control_character() {
    for (file, text, right, title) in [
        ("t.c", "x\u{1b}[H\n", 1, "U+001B ESC (Escape)"),
        ("t.c", "x\u{1b}\n", 2, "U+001B ESC (Escape)"),
        ("t.txt", "\u{7}\n", 0, "U+0007 BEL (Klingel)"),
        ("t.txt", "a\u{7f}\n", 1, "U+007F DEL (Löschen)"),
        ("t.txt", "\u{85}\n", 0, "U+0085 C1-Steuerzeichen"),
    ] {
        let mut a = app("q", file, text);
        for _ in 0..right {
            key(&mut a, KeyCode::Right, M::NONE);
        }
        key(&mut a, KeyCode::Char('q'), M::CONTROL);
        let Overlay::Doc(s) = &a.overlay else { panic!("{text:?}: no info, status {:?}", a.status()) };
        assert_eq!(s.title, title, "{text:?}");
        assert!(s.lines.iter().any(|l| l.contains("Steuerzeichen")), "{:?}", s.lines);
    }
    // A number at the caret is still the number's.
    let mut a = app("q-num", "t.c", "int x = 27;\n");
    for _ in 0..8 {
        key(&mut a, KeyCode::Right, M::NONE);
    }
    key(&mut a, KeyCode::Char('q'), M::CONTROL);
    let Overlay::Doc(s) = &a.overlay else { panic!("no info") };
    assert!(!s.title.contains("U+"), "{}", s.title);
}

/// `[editor] control_chars = false`: `?` as before (e.g. for a font without these symbols).
#[test]
fn control_chars_can_be_drawn_as_question_marks_again() {
    let d = tmp("off");
    fs::write(d.join("config/config.toml"), "[lsp]\ncommand = []\n[editor]\ncontrol_chars = false\n").unwrap();
    fs::write(d.join("t.txt"), TEXT).unwrap();
    let mut a = App::new(Options {
        files: vec![d.join("t.txt")],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    assert!(a.status().is_none(), "{:?}", a.status());
    let (rows, _) = screen(&mut a);
    assert!(rows.iter().any(|r| r.contains("a?b?c?d?e?f?g")), "{rows:#?}");
}

/// A number that ends at the caret wins over a control char right at the caret (as before the
/// control chars were named): `x = 27` + SOH, caret between them → 27.
#[test]
fn ctrl_q_right_after_a_number_names_the_number() {
    let mut a = app("q-num-ctrl", "t.txt", "x = 27\u{1}\n");
    key(&mut a, KeyCode::End, M::NONE);
    key(&mut a, KeyCode::Left, M::NONE);
    key(&mut a, KeyCode::Char('q'), M::CONTROL);
    let Overlay::Doc(s) = &a.overlay else { panic!("no info {:?}", a.status()) };
    assert_eq!(s.title, "27");
}
