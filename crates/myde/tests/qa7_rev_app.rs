//! QA round 7 (rev-app): regression tests for crashes, hangs and silent failures found by
//! reviewing the app crate.

use myde::app::{App, Options};
use myde_core::{Selection, Selections};
use std::fs;
use std::path::{Path, PathBuf};

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-qa7-app-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(d.join("config")).unwrap();
    fs::write(d.join("config/config.toml"), "[lsp]\ncommand = []\n").unwrap();
    d
}

fn app_with(d: &Path, name: &str, text: &str) -> App {
    fs::write(d.join(name), text).unwrap();
    App::new(Options {
        files: vec![d.join(name)],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    })
}

fn text(a: &App) -> String {
    a.docs[a.active].doc.rope().to_string()
}

/// Alt+/ with a second caret closer than the prefix length behind the same prefix: the
/// replacements would overlap (the transaction asserts) – only the primary caret completes.
#[test]
fn hippie_with_carets_closer_than_the_prefix() {
    let d = tmp("hippie");
    let mut a = app_with(&d, "a.txt", "aaaa aaab\n");
    a.docs[0].doc.set_sels(Selections::new(vec![Selection::caret(2), Selection::caret(3)], 0));
    myde::actions::dispatch(&mut a, "HippieCompletion");
    a.after_event();
    let t = text(&a);
    assert!(t.ends_with("a aaab\n") && t.len() > "aaaa aaab\n".len(), "{t:?}");
    let len = a.docs[0].doc.rope().len_chars();
    assert!(a.docs[0].doc.sels().ranges().iter().all(|s| s.head <= len));
    let _ = fs::remove_dir_all(&d);
}

#[cfg(feature = "vim")]
mod vim {
    use super::*;
    use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers as M};

    fn vim_app(text: &str) -> (PathBuf, App) {
        let d = tmp("vim");
        fs::write(d.join("config/config.toml"), "[lsp]\ncommand = []\n[editor]\nvim = true\n").unwrap();
        let a = app_with(&d, "a.txt", text);
        (d, a)
    }

    /// Plain chars plus `<Esc>` and `<C-v>`.
    fn keys(a: &mut App, s: &str) {
        let s = s.replace("<Esc>", "\u{1b}").replace("<C-v>", "\u{16}");
        for c in s.chars() {
            let k = match c {
                '\u{1b}' => KeyEvent::new(KeyCode::Esc, M::NONE),
                '\u{16}' => KeyEvent::new(KeyCode::Char('v'), M::CONTROL),
                c => KeyEvent::new(KeyCode::Char(c), M::NONE),
            };
            a.handle_event(Event::Key(k));
            a.after_event();
        }
    }

    /// `p` of lines ending in an empty line below a last line without a line break keeps the
    /// empty line (all trailing line breaks were dropped).
    #[test]
    fn put_lines_below_a_last_line_without_line_break_keeps_empty_lines() {
        let (d, mut a) = vim_app("x\n\na");
        keys(&mut a, "yjGp");
        assert_eq!(text(&a), "x\n\na\nx\n");
        let _ = fs::remove_dir_all(&d);
    }

    /// A charwise register put over a block of 30 rows 10000 times: 30 MB, not the 1 MB the
    /// register check saw – refused like any put over 10 MB.
    #[test]
    fn put_over_a_block_counts_every_row() {
        let first = "x".repeat(100);
        let start = format!("{first}\n{}", "ab\n".repeat(40));
        let (d, mut a) = vim_app(&start);
        keys(&mut a, "y$<C-v>29j10000p");
        assert!(text(&a) == start, "the text changed: {} chars", text(&a).len());
        assert!(a.status().is_some_and(|s| s.contains("10 MB")), "{:?}", a.status());
        let _ = fs::remove_dir_all(&d);
    }

    /// A block register of 30 rows padded to 100 columns, put 10000 times: 30 MB, refused.
    #[test]
    fn put_block_counts_the_padded_rows() {
        let start = format!("{}\n{}", "x".repeat(100), "\n".repeat(40));
        let (d, mut a) = vim_app(&start);
        keys(&mut a, "<C-v>29j$y10000p");
        assert!(text(&a) == start, "the text changed: {} chars", text(&a).len());
        assert!(a.status().is_some_and(|s| s.contains("10 MB")), "{:?}", a.status());
        let _ = fs::remove_dir_all(&d);
    }
}
