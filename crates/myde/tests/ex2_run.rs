//! C exam material (round ex2), Run window: „Ausführen wie in der Aufgabe“ with the project's
//! optimisation flags, the hint after a sanitizer report, and C programs modelled on typical tasks.

#![cfg(feature = "run")]

use myde::app::{App, Options};
use myde::run::Phase;
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers as M};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// A project with the default `[build]` (sanitizers, `-O3`) plus `config`.
fn project(name: &str, config: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-ex2-run-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(d.join("config")).unwrap();
    fs::write(d.join("config/config.toml"), format!("[lsp]\ncommand = []\n{config}")).unwrap();
    // Else Shift+F10 asks for compile_flags.txt first.
    fs::write(d.join("compile_flags.txt"), "-Wall\n").unwrap();
    d
}

/// `.myde/build.toml` of `root` with these `add` flags.
fn add_flags(root: &Path, add: &[&str]) {
    fs::create_dir_all(root.join(".myde")).unwrap();
    let list: Vec<String> = add.iter().map(|f| format!("{f:?}")).collect();
    fs::write(root.join(".myde/build.toml"), format!("add = [{}]\n", list.join(", "))).unwrap();
}

fn app(root: &Path, file: &str, text: &str) -> App {
    fs::write(root.join(file), text).unwrap();
    App::new(Options {
        files: vec![root.join(file)],
        state_dir: root.join("state"),
        config_dir: root.join("config"),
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

fn wait_for(a: &mut App, what: &str, f: impl Fn(&mut App) -> bool) {
    let end = Instant::now() + Duration::from_secs(60);
    while !f(a) {
        if Instant::now() >= end {
            let run = a.run.console.text();
            panic!("timeout: {what}\nstatus {:?}\nRun:\n{run}", a.status());
        }
        std::thread::sleep(Duration::from_millis(10));
        a.tick(Instant::now());
        a.after_event();
    }
}

fn ended(a: &mut App) -> bool {
    let t = a.run.console.text();
    a.run.phase == Phase::Idle
        && !a.run.console.running()
        && ["Prozess beendet", "fehlgeschlagen", "nicht gefunden", "Kein Programm"].iter().any(|w| t.contains(w))
}

fn run_key(a: &mut App, code: KeyCode, mods: M) -> String {
    key(a, code, mods);
    wait_for(a, "end", ended);
    a.run.console.text()
}

/// Ctrl+Shift+A, the action's name, Enter – as the user does it.
fn run_as_exercise(a: &mut App) -> String {
    key(a, KeyCode::Char('a'), M::CONTROL | M::SHIFT);
    for c in "wie in der aufgabe".chars() {
        key(a, KeyCode::Char(c), M::NONE);
    }
    run_key(a, KeyCode::Enter, M::NONE)
}

const HELLO: &str = "#include <stdio.h>\nint main(void) { printf(\"hallo\\n\"); return 0; }\n";

// ---- B1: -O… of the project's compiler options ----

/// Exercises are compiled like `gcc -Wall -O -m32`: an `-O…` the project's compiler options name
/// explicitly reaches the plain build, the `-O3` of the global `cflags` never does.
#[test]
fn run_as_in_the_exercise_takes_the_projects_optimisation_flags() {
    if !has("gcc") {
        return eprintln!("gcc fehlt – übersprungen");
    }
    for (add, want) in [
        (&["-O", "-DN=1"][..], "$ gcc -Wall -DN=1 -O t.c -o build/.plain/t -lm"),
        (&["-Og"][..], "$ gcc -Wall -Og t.c"),
        (&["-O2", "-O0"][..], "$ gcc -Wall -O2 -O0 t.c"),
        (&["-Os", "-std=c99"][..], "$ gcc -Wall -std=c99 -Os t.c"),
        (&[][..], "$ gcc -Wall t.c -o build/.plain/t -lm"),
    ] {
        let root = project("plain-o", "");
        add_flags(&root, add);
        let mut a = app(&root, "t.c", HELLO);
        let text = run_as_exercise(&mut a);
        assert!(text.contains(want) && text.contains("hallo"), "{add:?}: {text}");
        assert!(!text.contains("-O3") && !text.contains("-fsanitize"), "{add:?}: {text}");
    }
}

/// `[build] plain_optimization = false`: the plain build leaves out every `-O…` again.
#[test]
fn plain_optimization_can_be_switched_off() {
    if !has("gcc") {
        return eprintln!("gcc fehlt – übersprungen");
    }
    let root = project("plain-o-off", "[build]\nplain_optimization = false\n");
    add_flags(&root, &["-O1", "-DN=1"]);
    let mut a = app(&root, "t.c", HELLO);
    let text = run_as_exercise(&mut a);
    assert!(text.contains("$ gcc -Wall -DN=1 t.c -o build/.plain/t -lm"), "{text}");
    // Shift+F10 still builds with it.
    let text = run_key(&mut a, KeyCode::F(10), M::SHIFT);
    assert!(text.contains("-O3 -g -fsanitize=address,undefined -O1 -DN=1 t.c"), "{text}");
}

// ---- B2: hint after a sanitizer report ----

const HINT: &str = "Ohne Sanitizer wie in der Aufgabe: Ctrl+Shift+A „Ausführen wie in der Aufgabe“";

/// One byte behind a malloc'ed block: AddressSanitizer stops it.
const OVERFLOW: &str = "#include <stdio.h>\n#include <stdlib.h>\nint main(void)\n{\n  char *p = malloc(4);\n  \
                        volatile int i = 4;\n  p[i] = 1;\n  printf(\"weiter\\n\");\n  free(p);\n  return 0;\n}\n";
/// UBSan reports and goes on (no summary line with AddressSanitizer).
const SIGNED: &str = "#include <limits.h>\n#include <stdio.h>\nint main(void)\n{\n  volatile int x = INT_MAX;\n  \
                      x++;\n  printf(\"x=%d\\n\", x);\n  return 0;\n}\n";
/// LeakSanitizer reports at the end.
const LEAK: &str = "#include <stdio.h>\n#include <stdlib.h>\nint main(void)\n{\n  char *p = malloc(7);\n  \
                    p[0] = 1;\n  printf(\"%d\\n\", p[0]);\n  p = NULL;\n  return 0;\n}\n";

fn asan_works() -> bool {
    has("gcc")
        && std::process::Command::new("gcc")
            .args(["-fsanitize=address,undefined", "-x", "c", "-", "-o", "/dev/null"])
            .stdin(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
            .and_then(|mut c| {
                use std::io::Write;
                c.stdin.take().unwrap().write_all(b"int main(void){return 0;}")?;
                c.wait()
            })
            .is_ok_and(|s| s.success())
}

/// After an AddressSanitizer, UBSan or leak report of the automatic build one line names the
/// build as in the exercise – once, after the program's end; a clean run has none.
#[test]
fn sanitizer_report_points_to_run_as_in_the_exercise() {
    if !asan_works() {
        return eprintln!("gcc mit Sanitizern fehlt – übersprungen");
    }
    for (src, report) in [(OVERFLOW, "AddressSanitizer"), (SIGNED, "runtime error"), (LEAK, "leaked")] {
        let root = project("hint", "");
        let mut a = app(&root, "t.c", src);
        let text = run_key(&mut a, KeyCode::F(10), M::SHIFT);
        assert!(text.contains(report), "{text}");
        assert_eq!(text.matches(HINT).count(), 1, "{text}");
        let end = text.find("Prozess beendet").unwrap();
        assert!(text.find(HINT).unwrap() > end, "after the end line: {text}");
        // The plain build itself never shows it.
        let text = run_as_exercise(&mut a);
        assert!(text.contains("-o build/.plain/t") && !text.contains(HINT), "{text}");
    }
    let root = project("hint-clean", "");
    let mut a = app(&root, "t.c", HELLO);
    let text = run_key(&mut a, KeyCode::F(10), M::SHIFT);
    assert!(text.contains("hallo") && !text.contains(HINT), "{text}");
}

/// `[run] sanitizer_hint = false` switches it off; a Makefile's program gets none (its flags are
/// the Makefile's).
#[test]
fn sanitizer_hint_can_be_switched_off_and_skips_make() {
    if !asan_works() || !has("make") {
        return eprintln!("gcc mit Sanitizern / make fehlt – übersprungen");
    }
    let root = project("hint-off", "[run]\nsanitizer_hint = false\n");
    let mut a = app(&root, "t.c", OVERFLOW);
    assert!(a.status().is_none(), "a known setting: {:?}", a.status());
    let text = run_key(&mut a, KeyCode::F(10), M::SHIFT);
    assert!(text.contains("AddressSanitizer") && !text.contains(HINT), "{text}");

    let root = project("hint-make", "");
    fs::write(root.join("Makefile"), "t: t.c\n\tgcc -g -fsanitize=address -o t t.c\n").unwrap();
    let mut a = app(&root, "t.c", OVERFLOW);
    let text = run_key(&mut a, KeyCode::F(10), M::SHIFT);
    assert!(text.contains("$ make") && text.contains("AddressSanitizer") && !text.contains(HINT), "{text}");
}

// ---- B5: a picture the program wrote ----

/// Writes a 2×1 PBM next to itself (the working folder).
const WRITES_PBM: &str = "#include <stdio.h>\nint main(void)\n{\n  FILE *f = fopen(\"bild.pbm\", \"w\");\n  \
                          if (f == NULL)\n    return 1;\n  fprintf(f, \"P1\\n2 1\\n1 0\\n\");\n  fclose(f);\n  \
                          printf(\"fertig\\n\");\n  return 0;\n}\n";

/// After the run, each PBM/PGM/PPM the program wrote gets one line naming the picture window;
/// an older picture in the folder gets none; `[media] preview = false` none at all.
#[cfg(feature = "media")]
#[test]
fn a_picture_the_program_wrote_points_to_the_picture_window() {
    if !has("gcc") {
        return eprintln!("gcc fehlt – übersprungen");
    }
    let hint = "bild.pbm geschrieben – Bildvorschau: Ctrl+Shift+A „Bildvorschau“";
    let root = project("pbm", "");
    let old = root.join("alt.pgm");
    fs::write(&old, "P2 1 1 255 0\n").unwrap();
    let hour_ago = std::time::SystemTime::now() - Duration::from_secs(3600);
    fs::File::options().write(true).open(&old).unwrap().set_modified(hour_ago).unwrap();
    let mut a = app(&root, "t.c", WRITES_PBM);
    let text = run_key(&mut a, KeyCode::F(10), M::SHIFT);
    assert!(text.contains("fertig") && text.contains(hint), "{text}");
    assert!(text.find(hint).unwrap() > text.find("Prozess beendet").unwrap(), "{text}");
    assert!(!text.contains("alt.pgm"), "{text}");
    // A run that writes nothing new: no line.
    let mut a = app(&root, "u.c", HELLO);
    let text = run_key(&mut a, KeyCode::F(10), M::SHIFT);
    assert!(text.contains("hallo") && !text.contains("geschrieben"), "{text}");

    let root = project("pbm-off", "[media]\npreview = false\n");
    let mut a = app(&root, "t.c", WRITES_PBM);
    let text = run_key(&mut a, KeyCode::F(10), M::SHIFT);
    assert!(text.contains("fertig") && !text.contains("geschrieben"), "{text}");
}

// ---- C: programs modelled on typical exercises (own code) ----

fn m32_works() -> bool {
    has("gcc")
        && std::process::Command::new("gcc")
            .args(["-m32", "-x", "c", "-", "-o", "/dev/null"])
            .stdin(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
            .and_then(|mut c| {
                use std::io::Write;
                c.stdin.take().unwrap().write_all(b"int main(void){return 0;}")?;
                c.wait()
            })
            .is_ok_and(|s| s.success())
}

/// A struct printed with `%s`: its `long` holds four letters. With `-m32` (long = 4 bytes) the
/// text goes on into the array, with `-m64` the zero bytes of the long end it.
const STRUCT_AS_TEXT: &str = "#include <stdio.h>\n\nstruct eintrag {\n  long code;\n  char rest[8];\n};\n\n\
                              int main(void)\n{\n  struct eintrag e = { 0x6c6c6148, \"o Welt\" };\n  \
                              printf(\"%s\\n\", (char *) &e);\n  printf(\"%d\\n\", (int) sizeof e);\n  return 0;\n}\n";

#[test]
fn struct_printed_as_text_depends_on_m32() {
    if !m32_works() {
        return eprintln!("gcc -m32 fehlt (gcc-multilib) – übersprungen");
    }
    for (flag, want) in [("-m32", "Hallo Welt\n12\n"), ("-m64", "Hall\n16\n")] {
        let root = project("struct", "");
        add_flags(&root, &[flag, "-O"]);
        let mut a = app(&root, "eintrag.c", STRUCT_AS_TEXT);
        let text = run_as_exercise(&mut a);
        assert!(text.contains(&format!("$ gcc -Wall {flag} -O eintrag.c")), "{text}");
        let out = text.split("$ build/.plain/eintrag\n").nth(1).unwrap_or_else(|| panic!("{text}"));
        assert!(out.starts_with(want), "{flag}: {out:?}");
    }
}

/// An `int` cast to a pointer and back: gcc warns under -m64 (8-byte pointers), not under -m32.
const INT_POINTER: &str = "#include <stdio.h>\n\nint main(void)\n{\n  int a = 0x41424344;\n  char *p = (char *) a;\n  \
                           int b = (int) p;\n  printf(\"%d\\n\", a == b);\n  return 0;\n}\n";

#[test]
fn int_to_pointer_warnings_only_under_m64() {
    if !m32_works() {
        return eprintln!("gcc -m32 fehlt (gcc-multilib) – übersprungen");
    }
    for (flag, warned) in [("-m64", true), ("-m32", false)] {
        let root = project("intptr", "");
        add_flags(&root, &[flag]);
        let mut a = app(&root, "zeiger.c", INT_POINTER);
        let text = run_as_exercise(&mut a);
        assert!(text.contains("\n1\n"), "{flag}: {text}");
        for w in ["-Wint-to-pointer-cast", "-Wpointer-to-int-cast"] {
            assert_eq!(text.contains(w), warned, "{flag} {w}: {text}");
        }
    }
}

/// A program that clears the screen (`\e[H\e[J`) between two outputs, like a sorting animation:
/// like a terminal, the Run window shows only what came after the last clear (the build lines
/// above are cleared too) and still reports the end.
const CLEARS: &str = "#include <stdio.h>\n\nint main(void)\n{\n  int a[] = { 3, 1, 2 };\n  \
                      for (int runde = 0; runde < 3; runde++) {\n    printf(\"\\033[H\\033[J\");\n    \
                      printf(\"Runde %d:\", runde);\n    for (int i = 0; i < 3; i++)\n      printf(\" %d\", a[i]);\n    \
                      printf(\"\\n\");\n    int t = a[runde % 2];\n    a[runde % 2] = a[runde % 2 + 1];\n    \
                      a[runde % 2 + 1] = t;\n  }\n  printf(\"fertig\\n\");\n  return 0;\n}\n";

#[test]
fn a_program_clearing_the_screen_shows_its_last_picture() {
    if !has("gcc") {
        return eprintln!("gcc fehlt – übersprungen");
    }
    let root = project("clear", "");
    let mut a = app(&root, "sortieren.c", CLEARS);
    let text = run_key(&mut a, KeyCode::F(10), M::SHIFT);
    assert!(text.contains("Runde 2: 1 2 3\nfertig\n"), "{text}");
    assert!(!text.contains("Runde 0") && !text.contains("Runde 1"), "cleared: {text}");
    assert!(text.contains("Prozess beendet mit Code 0"), "{text}");
}

/// A linked list freed completely: AddressSanitizer's leak check stays quiet (and so the hint).
const LIST_FREED: &str = "#include <stdio.h>\n#include <stdlib.h>\n\ntypedef struct knoten {\n  int wert;\n  \
                          struct knoten *next;\n} knoten;\n\nint main(void)\n{\n  knoten *kopf = NULL;\n  \
                          for (int i = 1; i <= 5; i++) {\n    knoten *k = malloc(sizeof *k);\n    if (k == NULL)\n      \
                          return 1;\n    k->wert = i * i;\n    k->next = kopf;\n    kopf = k;\n  }\n  \
                          for (knoten *k = kopf; k != NULL; k = k->next)\n    printf(\"%d \", k->wert);\n  \
                          printf(\"\\n\");\n  while (kopf != NULL) {\n    knoten *n = kopf->next;\n    free(kopf);\n    \
                          kopf = n;\n  }\n  return 0;\n}\n";

#[test]
fn a_list_freed_completely_has_no_leak_report() {
    if !asan_works() {
        return eprintln!("gcc mit Sanitizern fehlt – übersprungen");
    }
    let root = project("list", "");
    let mut a = app(&root, "liste.c", LIST_FREED);
    let text = run_key(&mut a, KeyCode::F(10), M::SHIFT);
    assert!(text.contains("-fsanitize=address,undefined") && text.contains("25 16 9 4 1\n"), "{text}");
    assert!(!text.contains("Sanitizer") && !text.contains(HINT), "{text}");
    assert!(text.contains("Prozess beendet mit Code 0"), "{text}");
    // The list dropped instead of freed: it leaks (how many nodes the report counts depends on the
    // gcc version: some still sit in a register).
    let freeing = "  while (kopf != NULL) {\n    knoten *n = kopf->next;\n    free(kopf);\n    kopf = n;\n  }\n";
    assert!(LIST_FREED.contains(freeing));
    let leaky = LIST_FREED.replace(freeing, "  kopf = NULL;\n");
    let mut a = app(&root, "leck.c", &leaky);
    let text = run_key(&mut a, KeyCode::F(10), M::SHIFT);
    assert!(text.contains("byte(s) leaked in") && text.contains(HINT), "{text}");
}
