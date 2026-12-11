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
