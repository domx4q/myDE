//! Scratch files (Spec 14.3): Ctrl+Alt+Shift+Insert, outside the project, runnable.

use myde::app::{App, Options};
use myde::overlay::Overlay;
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers as M};
use std::fs;
use std::path::PathBuf;
#[cfg(feature = "run")]
use std::time::{Duration, Instant};

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-scratch-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(d.join("config")).unwrap();
    fs::create_dir_all(d.join("projekt")).unwrap();
    fs::write(d.join("config/config.toml"), "[lsp]\ncommand = []\n[build]\ncflags = [\"-Wall\"]\n").unwrap();
    d
}

fn app(name: &str) -> (PathBuf, App) {
    let d = tmp(name);
    fs::write(d.join("projekt/main.c"), "int main(void) { return 0; }\n").unwrap();
    let a = App::new(Options {
        files: vec![d.join("projekt/main.c")],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    (d, a)
}

fn key(a: &mut App, code: KeyCode, mods: M) {
    a.handle_event(Event::Key(KeyEvent::new(code, mods)));
    a.after_event();
}

fn rows(a: &App) -> Vec<String> {
    match &a.overlay {
        Overlay::Pick(p) => p.rows.clone(),
        _ => panic!("no list"),
    }
}

fn new_scratch(a: &mut App, lang: &str) {
    key(a, KeyCode::Insert, M::CONTROL | M::ALT | M::SHIFT);
    let r = rows(a);
    let i = r.iter().position(|x| x == lang).unwrap_or_else(|| panic!("{lang} in {r:?}"));
    for _ in 0..i {
        key(a, KeyCode::Down, M::NONE);
    }
    key(a, KeyCode::Enter, M::NONE);
}

fn path(a: &App) -> PathBuf {
    a.docs[a.active].doc.path.clone()
}

fn text(a: &App) -> String {
    a.docs[a.active].doc.rope().to_string()
}

#[test]
fn a_c_scratch_starts_with_main_and_runs_beside_itself() {
    let (d, mut a) = app("c");
    key(&mut a, KeyCode::Insert, M::CONTROL | M::ALT | M::SHIFT);
    assert_eq!(rows(&a)[0], "C");
    assert!(rows(&a).contains(&"Text".to_string()));
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(path(&a), d.join("config/scratches/scratch_1.c"));
    assert!(text(&a).contains("#include <stdio.h>") && text(&a).contains("int main(void)"), "{}", text(&a));
    // The caret waits inside main.
    let dv = &a.docs[a.active];
    let line = dv.doc.rope().char_to_line(dv.doc.sels().primary().head);
    assert_eq!(dv.doc.rope().line(line + 1).to_string().trim(), "return 0;");
    for c in "printf(\"hallo\\n\");".chars() {
        key(&mut a, KeyCode::Char(c), M::NONE);
    }
    #[cfg(feature = "run")]
    runs_beside_itself(&d, &mut a);
}

/// Shift+F10 in the scratch file of the test above (feature `run`).
#[cfg(feature = "run")]
fn runs_beside_itself(d: &std::path::Path, a: &mut App) {
    if std::process::Command::new("gcc").arg("--version").output().is_err() {
        return;
    }
    key(a, KeyCode::F(10), M::SHIFT);
    assert!(!matches!(a.overlay, Overlay::Confirm(_)), "no compile_flags.txt question for a scratch");
    let end = Instant::now() + Duration::from_secs(30);
    while !a.run.console.text().contains("Prozess beendet") {
        assert!(Instant::now() < end, "{}", a.run.console.text());
        std::thread::sleep(Duration::from_millis(10));
        a.tick(Instant::now());
        a.after_event();
    }
    let t = a.run.console.text();
    assert!(t.contains("hallo") && t.contains("-o build/scratch_1"), "{t}");
    assert!(d.join("config/scratches/build/scratch_1").is_file());
    assert!(!d.join("projekt/build").exists() && !d.join("projekt/compile_flags.txt").exists());
}

#[test]
fn scratches_count_up_and_text_ones_are_empty() {
    let (d, mut a) = app("count");
    new_scratch(&mut a, "C");
    new_scratch(&mut a, "C");
    assert_eq!(path(&a), d.join("config/scratches/scratch_2.c"));
    new_scratch(&mut a, "Text");
    assert_eq!(path(&a), d.join("config/scratches/scratch_1.txt"));
    assert_eq!(text(&a), "");
}

#[test]
fn a_new_scratch_never_takes_a_name_in_use() {
    let (d, mut a) = app("taken");
    let dir = d.join("config/scratches");
    fs::create_dir_all(&dir).unwrap();
    // A dangling link holds scratch_1.c; scratch_2.c is open with unsaved text, gone on disk.
    std::os::unix::fs::symlink(d.join("nirgends.c"), dir.join("scratch_1.c")).unwrap();
    new_scratch(&mut a, "C");
    assert_eq!(path(&a), dir.join("scratch_2.c"));
    let i = a.active;
    a.docs[i].doc.replace_all("mein ungespeicherter Text\n").unwrap();
    fs::remove_file(dir.join("scratch_2.c")).unwrap();
    new_scratch(&mut a, "C");
    assert_eq!(path(&a), dir.join("scratch_3.c"));
    assert!(text(&a).contains("int main(void)"), "{}", text(&a));
    assert_eq!(a.docs[i].doc.rope().to_string(), "mein ungespeicherter Text\n");
    assert!(!d.join("nirgends.c").exists());
}

#[test]
fn the_list_opens_and_deletes_scratches() {
    let (d, mut a) = app("list");
    new_scratch(&mut a, "C");
    // File times are coarse (both could get the same): the first one is clearly older.
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(10);
    let first = fs::File::options().write(true).open(d.join("config/scratches/scratch_1.c")).unwrap();
    first.set_modified(old).unwrap();
    new_scratch(&mut a, "Text");
    a.open(&d.join("projekt/main.c"));
    assert!(myde::actions::dispatch(&mut a, "ShowScratchFiles"));
    let r = rows(&a);
    assert_eq!(r.len(), 2, "{r:?}");
    assert!(r[0].starts_with("scratch_1.txt"), "newest first: {r:?}");
    key(&mut a, KeyCode::Down, M::NONE);
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(path(&a), d.join("config/scratches/scratch_1.c"));
    assert!(myde::actions::dispatch(&mut a, "ShowScratchFiles"));
    key(&mut a, KeyCode::Delete, M::NONE);
    assert!(matches!(a.overlay, Overlay::Confirm(_)));
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(!d.join("config/scratches/scratch_1.txt").exists());
    assert!(d.join("config/scratches/scratch_1.c").exists());
}

#[cfg(feature = "run")]
#[test]
fn a_scratch_is_recognised_with_an_uncleaned_config_path() {
    if std::process::Command::new("gcc").arg("--version").output().is_err() {
        return;
    }
    let d = tmp("unclean");
    fs::write(d.join("projekt/main.c"), "int main(void) { return 0; }\n").unwrap();
    fs::write(d.join("projekt/Makefile"), "all:\n\tfalse\n").unwrap();
    let mut a = App::new(Options {
        files: vec![d.join("projekt/main.c")],
        state_dir: d.join("state"),
        config_dir: d.join("projekt/../config"),
        system_clipboard: false,
    });
    new_scratch(&mut a, "C");
    key(&mut a, KeyCode::F(10), M::SHIFT);
    let end = Instant::now() + Duration::from_secs(30);
    while !a.run.console.text().contains("Prozess beendet") {
        assert!(Instant::now() < end, "{}", a.run.console.text());
        std::thread::sleep(Duration::from_millis(10));
        a.tick(Instant::now());
        a.after_event();
    }
    assert!(!a.run.console.text().contains("$ make"), "{}", a.run.console.text());
}
