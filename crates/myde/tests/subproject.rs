//! Subprojects (Spec 7.3): in a repository with several folders, Shift+F10 builds a file in the
//! nearest folder with a Makefile, CMakeLists.txt, compile_flags.txt or `.myde/`; `build/` and
//! `.myde/run.toml` live there, not at the repository root.
#![cfg(feature = "run")]

use myde::app::{App, Options};
use myde::overlay::Overlay;
use myde::run::Phase;
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers as M};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn has(cmd: &str) -> bool {
    std::process::Command::new(cmd).arg("--version").output().is_ok()
}

const HELLO: &str = "#include <stdio.h>\nint main(int argc, char **argv)\n{\n    printf(\"hallo %s\\n\", argc > 1 ? argv[1] : \"-\");\n    return 0;\n}\n";

/// A repository (`.git`) with no build file at its root; myDE opened on the root folder.
fn repo(name: &str) -> (PathBuf, App) {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-sub-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(d.join(".git")).unwrap();
    fs::create_dir_all(d.join("config")).unwrap();
    fs::write(d.join("config/config.toml"), "[lsp]\ncommand = []\n[build]\ncflags = [\"-Wall\"]\n").unwrap();
    let a = App::new(Options {
        files: vec![d.clone()],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    assert_eq!(a.root, d);
    (d, a)
}

fn write(d: &Path, rel: &str, text: &str) {
    let p = d.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}

fn key(a: &mut App, code: KeyCode, mods: M) {
    a.handle_event(Event::Key(KeyEvent::new(code, mods)));
    a.after_event();
}

fn wait_end(a: &mut App) -> String {
    let end = Instant::now() + Duration::from_secs(30);
    loop {
        a.tick(Instant::now());
        a.after_event();
        let t = a.run.console.text();
        if a.run.phase == Phase::Idle && (t.contains("Prozess beendet") || t.contains("fehlgeschlagen")) {
            return t;
        }
        assert!(Instant::now() < end, "timeout\n{t}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn makefile_in_a_subfolder_builds_there_with_its_run_configuration() {
    if !has("make") || !has("cc") {
        return;
    }
    let (d, mut a) = repo("make");
    write(&d, "gtk/src/main.c", HELLO);
    write(&d, "gtk/Makefile", "hallo: src/main.c\n\tcc -o hallo src/main.c\n");
    write(&d, "gtk/.myde/run.toml", "[[config]]\nname = \"welt\"\nfile = \"src/main.c\"\nargs = [\"welt\"]\n");
    a.open(&d.join("gtk/src/main.c"));
    key(&mut a, KeyCode::F(10), M::SHIFT);
    let t = wait_end(&mut a);
    assert!(t.contains("hallo welt") && t.contains("Prozess beendet mit Code 0"), "{t}");
    assert!(d.join("gtk/hallo").is_file(), "make ran in gtk/");
    assert!(!d.join("build").exists() && !d.join(".myde").exists(), "nothing at the root");
}

#[test]
fn automatic_build_puts_build_into_the_subproject() {
    if !has("gcc") {
        return;
    }
    let (d, mut a) = repo("auto");
    write(&d, "b/main.c", HELLO);
    write(&d, "b/compile_flags.txt", "-Wall\n");
    a.open(&d.join("b/main.c"));
    key(&mut a, KeyCode::F(10), M::SHIFT);
    let t = wait_end(&mut a);
    assert!(t.contains("hallo -"), "{t}");
    assert!(d.join("b/build/main").is_file());
    assert!(!d.join("build").exists(), "not at the root");
}

#[test]
fn compile_flags_question_makes_the_files_folder_a_subproject() {
    if !has("gcc") {
        return;
    }
    let (d, mut a) = repo("flags");
    write(&d, "c/main.c", HELLO);
    a.open(&d.join("c/main.c"));
    key(&mut a, KeyCode::F(10), M::SHIFT);
    assert!(matches!(a.overlay, Overlay::Confirm(_)), "asks for compile_flags.txt");
    key(&mut a, KeyCode::Enter, M::NONE);
    let t = wait_end(&mut a);
    assert!(t.contains("hallo -"), "{t}");
    assert!(d.join("c/compile_flags.txt").is_file() && !d.join("compile_flags.txt").exists());
    assert!(d.join("c/build/main").is_file() && !d.join("build").exists());
}

#[test]
fn without_a_marker_the_root_builds_as_before() {
    if !has("gcc") {
        return;
    }
    let (d, mut a) = repo("plain");
    write(&d, "compile_flags.txt", "-Wall\n");
    write(&d, "src/main.c", HELLO);
    a.open(&d.join("src/main.c"));
    key(&mut a, KeyCode::F(10), M::SHIFT);
    let t = wait_end(&mut a);
    assert!(t.contains("hallo -"), "{t}");
    assert!(d.join("build/main").is_file());
}

/// The GTK example of the manual (docs/beispiele/gtk) builds with Ctrl+F9 in a subfolder.
#[test]
fn gtk_example_builds_in_its_subfolder() {
    let gtk = std::process::Command::new("pkg-config").args(["--exists", "gtk4"]).status();
    if !has("make") || !gtk.is_ok_and(|s| s.success()) {
        return;
    }
    let (d, mut a) = repo("gtk");
    let example = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/beispiele/gtk");
    for f in ["Makefile", "main.c"] {
        write(&d, &format!("uebung/gtk/{f}"), &fs::read_to_string(example.join(f)).unwrap());
    }
    a.open(&d.join("uebung/gtk/main.c"));
    key(&mut a, KeyCode::F(9), M::CONTROL);
    let end = Instant::now() + Duration::from_secs(60);
    while a.run.phase != Phase::Idle {
        assert!(Instant::now() < end, "{}", a.run.console.text());
        std::thread::sleep(Duration::from_millis(20));
        a.tick(Instant::now());
        a.after_event();
    }
    let t = a.run.console.text();
    assert_eq!(a.status(), Some("Gebaut"), "{t}");
    assert!(d.join("uebung/gtk/main").is_file() && d.join("uebung/gtk/compile_flags.txt").is_file(), "{t}");
    assert!(!d.join("build").exists() && !d.join("compile_flags.txt").exists());
}
