//! The general Makefile templates (`genc`, `gengtk`, `gengtk3`, `gengtk4`): one program per C
//! file, so several exercises in one folder never end up in each other's program, and Shift+F10
//! builds just the file's program (`make <name>`), even while another file does not compile.

#![cfg(all(feature = "templates", feature = "run"))]

use myde::app::{App, Options};
use myde::run::Phase;
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers as M};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const ABBRS: [&str; 4] = ["genc", "gengtk", "gengtk3", "gengtk4"];

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-genmk-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(d.join("config")).unwrap();
    fs::write(d.join("config/config.toml"), "[lsp]\ncommand = []\n").unwrap();
    // Else Shift+F10 asks for compile_flags.txt first.
    fs::write(d.join("compile_flags.txt"), "-Wall\n").unwrap();
    d
}

fn app(d: &Path, file: &str, text: &str) -> App {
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

fn has(cmd: &str) -> bool {
    std::process::Command::new(cmd).arg("--version").output().is_ok_and(|o| o.status.success())
}

/// `abbr` + Tab in an empty Makefile: the text with its default field values, or None when the
/// program has no Makefile language.
fn expand(abbr: &str) -> Option<String> {
    let d = tmp(&format!("tpl-{abbr}"));
    let mut a = app(&d, "Makefile", "");
    if a.docs[a.active].doc.lang.id != "makefile" {
        return None;
    }
    for c in abbr.chars() {
        key(&mut a, KeyCode::Char(c), M::NONE);
    }
    key(&mut a, KeyCode::Tab, M::NONE);
    let t = a.docs[a.active].doc.rope().to_string();
    // No helper files by default (an empty field, not its name).
    assert!(t.lines().any(|l| l.trim_end() == "COMMON ="), "{abbr}:\n{t}");
    assert!(t.contains("\n%: %.c $(OBJS) $(HDRS)") && t.contains("\n\t$(CC) $(CFLAGS)"), "{abbr}:\n{t}");
    Some(t)
}

/// Two exercises with a function of the same name, a file that does not compile and a
/// microcontroller file side by side, as in an exam folder.
fn exam_folder(d: &Path) {
    let prog = |n: &str| {
        format!(
            "#include <stdio.h>\nint hilfe(int x) {{ return x * {n}; }}\nint main(void)\n{{\n  \
             printf(\"aufgabe{n}: %d\\n\", hilfe(7));\n  return 0;\n}}\n"
        )
    };
    fs::write(d.join("aufgabe1.c"), prog("1")).unwrap();
    fs::write(d.join("aufgabe2.c"), prog("2")).unwrap();
    fs::write(d.join("halb.c"), "int main(void) { return noch nicht fertig }\n").unwrap();
    fs::write(d.join("blink.c"), "#include <avr/io.h>\nint main(void) { DDRB = 1; for (;;); }\n").unwrap();
}

#[test]
fn every_general_makefile_makes_the_file_by_name() {
    for abbr in ABBRS {
        let Some(mk) = expand(abbr) else { return eprintln!("Makefile nicht eingebaut – übersprungen") };
        for stem in ["aufgabe1", "teil-2b"] {
            let file = format!("{stem}.c");
            let got = myde_core::build::makefile_use_in(&mk, stem, true, &[], Some(&file));
            assert_eq!(got, myde_core::build::MakeUse::Target(stem.into()), "{abbr}");
        }
    }
}

#[test]
fn shift_f10_with_genc_builds_only_the_files_program() {
    if !has("gcc") || !has("make") {
        return eprintln!("gcc/make fehlt – übersprungen");
    }
    let Some(mk) = expand("genc") else { return eprintln!("Makefile nicht eingebaut – übersprungen") };
    let d = tmp("genc-run");
    fs::write(d.join("Makefile"), mk).unwrap();
    exam_folder(&d);
    let mut a = app(&d, "aufgabe2.c", &fs::read_to_string(d.join("aufgabe2.c")).unwrap());
    key(&mut a, KeyCode::F(10), M::SHIFT);
    let end = Instant::now() + Duration::from_secs(60);
    loop {
        let t = a.run.console.text();
        if a.run.phase == Phase::Idle && !a.run.console.running() && t.contains("Prozess beendet") {
            break;
        }
        assert!(Instant::now() < end, "Run:\n{t}\nStatus: {:?}", a.status());
        std::thread::sleep(Duration::from_millis(10));
        a.tick(Instant::now());
        a.after_event();
    }
    let t = a.run.console.text();
    assert!(t.contains("$ make aufgabe2"), "{t}");
    assert!(t.contains("aufgabe2: 14"), "{t}");
    assert!(!d.join("aufgabe1").exists(), "another exercise was built:\n{t}");

    // A plain `make` builds every exercise on its own (same function name, no clash); the
    // microcontroller file is left out; `make -k` keeps going past the unfinished one.
    let out = std::process::Command::new("make").arg("-k").current_dir(&d).output().unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("halb"), "{err}");
    assert!(!err.contains("multiple definition") && !err.contains("mehrfache Definition"), "{err}");
    assert!(!err.contains("avr/io.h"), "{err}");
    let run = std::process::Command::new(d.join("aufgabe1")).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&run.stdout), "aufgabe1: 7\n");

    // `make run-<name>` builds and starts; `make clean` removes the programs, not the sources.
    let out = std::process::Command::new("make").args(["-s", "run-aufgabe2"]).current_dir(&d).output().unwrap();
    assert!(String::from_utf8_lossy(&out.stdout).contains("aufgabe2: 14"));
    assert!(std::process::Command::new("make").arg("clean").current_dir(&d).status().unwrap().success());
    assert!(!d.join("aufgabe1").exists() && d.join("aufgabe1.c").exists() && d.join("blink.c").exists());
}

/// A helper file listed under COMMON is linked into every program; one with a header change
/// rebuilds the programs.
#[test]
fn genc_links_the_common_helpers_and_follows_headers() {
    if !has("gcc") || !has("make") {
        return eprintln!("gcc/make fehlt – übersprungen");
    }
    let Some(mk) = expand("genc") else { return eprintln!("Makefile nicht eingebaut – übersprungen") };
    let d = tmp("genc-common");
    let mk: Vec<&str> = mk.lines().map(|l| if l.starts_with("COMMON =") { "COMMON = liste.c" } else { l }).collect();
    assert!(mk.contains(&"COMMON = liste.c"), "{mk:?}");
    fs::write(d.join("Makefile"), mk.join("\n") + "\n").unwrap();
    fs::write(d.join("liste.h"), "int laenge(void);\n").unwrap();
    fs::write(d.join("liste.c"), "#include \"liste.h\"\nint laenge(void) { return 3; }\n").unwrap();
    let main = "#include <stdio.h>\n#include \"liste.h\"\nint main(void) { printf(\"%d\\n\", laenge()); return 0; }\n";
    fs::write(d.join("aufgabe1.c"), main).unwrap();
    let make = |args: &[&str]| std::process::Command::new("make").args(args).current_dir(&d).output().unwrap();
    let out = make(&["aufgabe1"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(std::process::Command::new(d.join("aufgabe1")).output().unwrap().stdout, b"3\n");
    let again = make(&["-q", "aufgabe1"]);
    assert!(again.status.success(), "up to date after a build");
    // A header newer than the program: out of date (make -q exits 1).
    std::thread::sleep(Duration::from_millis(1100));
    fs::write(d.join("liste.h"), "int laenge(void); /* geändert */\n").unwrap();
    assert_eq!(make(&["-q", "aufgabe1"]).status.code(), Some(1));
}

#[test]
fn gengtk_builds_a_gtk_program_where_gtk_is_installed() {
    if !has("gcc") || !has("make") {
        return eprintln!("gcc/make fehlt – übersprungen");
    }
    let has_gtk =
        |p: &str| std::process::Command::new("pkg-config").args(["--exists", p]).status().is_ok_and(|s| s.success());
    for (abbr, pkg, src) in [
        ("gengtk4", "gtk4", "#include <gtk/gtk.h>\nint main(void) { return GTK_MAJOR_VERSION == 4 ? 0 : 1; }\n"),
        ("gengtk3", "gtk+-3.0", "#include <gtk/gtk.h>\nint main(void) { return GTK_MAJOR_VERSION == 3 ? 0 : 1; }\n"),
        ("gengtk", "gtk+-3.0", "#include <gtk/gtk.h>\nint main(void) { return GTK_MAJOR_VERSION >= 3 ? 0 : 1; }\n"),
    ] {
        if !has_gtk(pkg) {
            eprintln!("{pkg} fehlt – {abbr} übersprungen");
            continue;
        }
        let Some(mk) = expand(abbr) else { return eprintln!("Makefile nicht eingebaut – übersprungen") };
        let d = tmp(abbr);
        // The Makefile writes its own (one newer than the Makefile stays as it is).
        fs::remove_file(d.join("compile_flags.txt")).unwrap();
        fs::write(d.join("Makefile"), mk).unwrap();
        fs::write(d.join("fenster.c"), src).unwrap();
        fs::write(d.join("ohne.c"), "int main(void) { return 0; }\n").unwrap();
        let out = std::process::Command::new("make").current_dir(&d).output().unwrap();
        assert!(out.status.success(), "{abbr}: {}", String::from_utf8_lossy(&out.stderr));
        let run = std::process::Command::new(d.join("fenster")).status().unwrap();
        assert!(run.success(), "{abbr}: wrong GTK version");
        assert!(d.join("ohne").exists(), "{abbr}: a program without GTK builds too");
        // clangd and the offline error display find <gtk/gtk.h> through compile_flags.txt.
        let flags = fs::read_to_string(d.join("compile_flags.txt")).unwrap();
        assert!(flags.lines().any(|l| l.starts_with("-I") && l.contains("gtk")), "{abbr}: {flags}");
        // Shift+F10's `make <name>` writes it too.
        fs::remove_file(d.join("compile_flags.txt")).unwrap();
        fs::remove_file(d.join("ohne")).unwrap();
        let out = std::process::Command::new("make").arg("ohne").current_dir(&d).output().unwrap();
        assert!(out.status.success() && d.join("compile_flags.txt").exists(), "{abbr}");
    }
}

/// Review: exercises named like the Makefile or its own targets never break the folder.
#[test]
fn genc_survives_files_named_like_its_targets() {
    if !has("gcc") || !has("make") {
        return eprintln!("gcc/make fehlt – übersprungen");
    }
    let Some(mk) = expand("genc") else { return eprintln!("Makefile nicht eingebaut – übersprungen") };
    let d = tmp("genc-names");
    fs::write(d.join("Makefile"), &mk).unwrap();
    let main = "int main(void) { return 0; }\n";
    for f in ["Makefile.c", "clean.c", "aufgabe1.c"] {
        fs::write(d.join(f), main).unwrap();
    }
    // A main() at the end of its line counts too.
    fs::write(d.join("zwei.c"), "int\nmain\n(void)\n{\n  return 0;\n}\n").unwrap();
    // A helper that only mentions main( in a comment is no program.
    fs::write(d.join("hilfe.c"), "/* wird von main() benutzt */\nint hilfe(void) { return 1; }\n").unwrap();
    let out = std::process::Command::new("make").current_dir(&d).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(fs::read_to_string(d.join("Makefile")).unwrap(), mk, "the Makefile was rebuilt");
    assert!(d.join("aufgabe1").exists() && d.join("zwei").exists() && !d.join("hilfe").exists());
    assert!(d.join("clean.c").exists() && !d.join("clean").exists());
    // `make clean` keeps a given object without a source.
    fs::write(d.join("gegeben.o"), "kein Quelltext dazu").unwrap();
    assert!(std::process::Command::new("make").arg("clean").current_dir(&d).status().unwrap().success());
    assert!(d.join("gegeben.o").exists() && !d.join("aufgabe1").exists());
}
