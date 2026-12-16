//! Exam round ex1, area build: a Makefile that does not build the file (a typical microcontroller
//! Makefile) leaves Shift+F10/Ctrl+F9/Shift+F9 to the automatic build; `[build] makefile`.

#![cfg(feature = "run")]

use myde::app::{App, Options};
use myde::run::Phase;
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers as M};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// A typical AVR Makefile, its upload replaced by a marker file.
const AVR: &str = "%.elf: %.c\n\tavr-gcc -mmcu=attiny85 -O2 -DF_CPU=8000000UL -o $@ $<\n\n%.hex: %.elf\n\t\
                   avr-objcopy -j .text -j .data -O ihex $< $@\n\nflash:\n\ttouch MARKER\n";

const HELLO: &str = "#include <stdio.h>\nint main(void)\n{\n  printf(\"hallo-aufgabe\\n\");\n  return 0;\n}\n";

fn tmp(name: &str, config: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-ex1-build-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(d.join("config")).unwrap();
    let config = format!("[lsp]\ncommand = []\n[build]\ncflags = [\"-Wall\"]\n{config}");
    fs::write(d.join("config/config.toml"), config).unwrap();
    // Else Shift+F10 asks for compile_flags.txt first.
    fs::write(d.join("compile_flags.txt"), "-Wall\n").unwrap();
    d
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

#[test]
fn shift_f10_beside_the_avr_makefile_builds_and_runs_the_file() {
    if !has("gcc") {
        return eprintln!("gcc fehlt – übersprungen");
    }
    let root = tmp("avr", "");
    fs::write(root.join("Makefile"), AVR).unwrap();
    let mut a = app(&root, "zaehler.c", HELLO);
    let text = run_key(&mut a, KeyCode::F(10), M::SHIFT);
    assert!(text.contains("Makefile baut zaehler nicht (Standardziel „flash“) – automatischer Bau"), "{text}");
    assert!(text.contains("$ gcc -Wall zaehler.c -o build/zaehler"), "{text}");
    assert!(text.contains("hallo-aufgabe"), "{text}");
    assert!(!root.join("MARKER").exists(), "make ran the default goal");
    // Ctrl+F9 decides the same.
    key(&mut a, KeyCode::F(9), M::CONTROL);
    wait_for(&mut a, "built", |a| a.run.phase == Phase::Idle && a.status().is_some_and(|s| s.contains("Gebaut")));
    let text = a.run.console.text();
    assert!(!text.contains("$ make") && text.contains("$ gcc"), "{text}");
    assert!(!root.join("MARKER").exists());
}

#[test]
fn makefile_always_keeps_the_old_way_and_never_ignores_any_makefile() {
    if !has("gcc") || !has("make") {
        return eprintln!("gcc/make fehlt – übersprungen");
    }
    let root = tmp("always", "makefile = \"always\"\n");
    fs::write(root.join("Makefile"), AVR).unwrap();
    let mut a = app(&root, "zaehler.c", HELLO);
    let text = run_key(&mut a, KeyCode::F(10), M::SHIFT);
    assert!(text.contains("$ make"), "{text}");
    assert!(root.join("MARKER").exists(), "{text}");

    // A student Makefile that builds the file: `never` builds it automatically all the same.
    let root = tmp("never", "makefile = \"never\"\n");
    fs::write(root.join("Makefile"), "prog: prog.c\n\ttouch MARKER\n\tgcc -o prog prog.c\n").unwrap();
    let mut a = app(&root, "prog.c", HELLO);
    let text = run_key(&mut a, KeyCode::F(10), M::SHIFT);
    assert!(text.contains("$ gcc -Wall prog.c -o build/prog") && text.contains("hallo-aufgabe"), "{text}");
    assert!(!root.join("MARKER").exists());
    // With `auto` it builds with make.
    let root = tmp("auto", "");
    fs::write(root.join("Makefile"), "prog: prog.c\n\ttouch MARKER\n\tgcc -o prog prog.c\n").unwrap();
    let mut a = app(&root, "prog.c", HELLO);
    let text = run_key(&mut a, KeyCode::F(10), M::SHIFT);
    assert!(text.contains("$ make") && text.contains("hallo-aufgabe"), "{text}");
    assert!(root.join("MARKER").exists());
}

#[test]
fn a_target_named_like_the_file_is_made_by_name() {
    if !has("gcc") || !has("make") {
        return eprintln!("gcc/make fehlt – übersprungen");
    }
    let root = tmp("byname", "");
    fs::write(root.join("Makefile"), "flash:\n\ttouch MARKER\n\nprog: prog.c\n\tgcc -o prog prog.c\n").unwrap();
    let mut a = app(&root, "prog.c", HELLO);
    let text = run_key(&mut a, KeyCode::F(10), M::SHIFT);
    assert!(text.contains("$ make prog") && text.contains("hallo-aufgabe"), "{text}");
    assert!(!root.join("MARKER").exists());
}

#[test]
fn an_unknown_makefile_mode_is_reported_and_auto_applies() {
    if !has("gcc") {
        return eprintln!("gcc fehlt – übersprungen");
    }
    let root = tmp("badmode", "makefile = \"ja\"\n");
    fs::write(root.join("Makefile"), AVR).unwrap();
    let mut a = app(&root, "zaehler.c", HELLO);
    let s = a.status().unwrap_or_default();
    assert!(s.contains("[build] makefile „ja“ gibt es nicht"), "{s}");
    let text = run_key(&mut a, KeyCode::F(10), M::SHIFT);
    assert!(text.contains("hallo-aufgabe") && !root.join("MARKER").exists(), "{text}");
}

#[cfg(feature = "debugger")]
#[test]
fn shift_f9_beside_the_avr_makefile_debugs_the_file() {
    if myde::debug::gdb_check().is_err() || !has("gcc") {
        return eprintln!("gdb/gcc fehlt – übersprungen");
    }
    let root = tmp("avr-debug", "");
    fs::write(root.join("Makefile"), AVR).unwrap();
    let mut a = app(&root, "zaehler.c", HELLO);
    key(&mut a, KeyCode::F(9), M::SHIFT);
    wait_for(&mut a, "debug end", |a| a.debug.console.text().contains("Programm beendet"));
    assert!(a.debug.console.text().contains("hallo-aufgabe"), "{}", a.debug.console.text());
    assert!(a.run.console.text().contains("Makefile baut zaehler nicht"), "{}", a.run.console.text());
    assert!(!root.join("MARKER").exists());
}

// ---- „Ausführen wie in der Aufgabe“ (myDE.RunPlain) ----

/// One byte behind a malloc'ed block: AddressSanitizer stops it, plain gcc prints on.
const OVERFLOW: &str = "#include <stdio.h>\n#include <stdlib.h>\nint main(void)\n{\n  char *p = malloc(4);\n  \
                        volatile int i = 4;\n  p[i] = 1;\n  printf(\"weiter-nach-ueberlauf\\n\");\n  free(p);\n  return 0;\n}\n";

/// A project whose automatic build uses AddressSanitizer (the default `cflags`).
fn asan_project(name: &str, extra: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-ex1-build-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(d.join("config")).unwrap();
    fs::write(d.join("config/config.toml"), format!("[lsp]\ncommand = []\n{extra}")).unwrap();
    fs::write(d.join("compile_flags.txt"), "-Wall\n").unwrap();
    d
}

/// Ctrl+Shift+A, the action's name, Enter – as the user does it.
fn run_as_exercise(a: &mut App) -> String {
    key(a, KeyCode::Char('a'), M::CONTROL | M::SHIFT);
    for c in "wie in der aufgabe".chars() {
        key(a, KeyCode::Char(c), M::NONE);
    }
    run_key(a, KeyCode::Enter, M::NONE)
}

fn asan_works() -> bool {
    has("gcc")
        && std::process::Command::new("gcc")
            .args(["-fsanitize=address", "-x", "c", "-", "-o", "/dev/null"])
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

#[test]
fn run_as_in_the_exercise_builds_without_sanitizers_and_ctrl_f5_repeats_it() {
    if !asan_works() {
        return eprintln!("gcc mit AddressSanitizer fehlt – übersprungen");
    }
    let root = asan_project("plain", "");
    let mut a = app(&root, "ueberlauf.c", OVERFLOW);
    // Shift+F10: AddressSanitizer stops the program.
    let text = run_key(&mut a, KeyCode::F(10), M::SHIFT);
    assert!(text.contains("AddressSanitizer") && !text.contains("weiter-nach-ueberlauf"), "{text}");
    let text = run_as_exercise(&mut a);
    assert!(text.contains("Wie in der Aufgabe: ohne Sanitizer"), "{text}");
    assert!(text.contains("$ gcc -Wall ueberlauf.c -o build/.plain/ueberlauf -lm"), "{text}");
    assert!(text.contains("weiter-nach-ueberlauf") && !text.contains("AddressSanitizer"), "{text}");
    assert!(root.join("build/ueberlauf").is_file() && root.join("build/.plain/ueberlauf").is_file());
    // Ctrl+F5 repeats the plain build, Shift+F10 goes back to the normal one.
    let text = run_key(&mut a, KeyCode::F(5), M::CONTROL);
    assert!(text.contains("-o build/.plain/ueberlauf") && text.contains("weiter-nach-ueberlauf"), "{text}");
    let text = run_key(&mut a, KeyCode::F(10), M::SHIFT);
    assert!(text.contains("-o build/ueberlauf ") && text.contains("AddressSanitizer"), "{text}");
}

#[test]
fn run_as_in_the_exercise_keeps_the_projects_target_flags_and_its_own_cflags() {
    if !has("gcc") {
        return eprintln!("gcc fehlt – übersprungen");
    }
    let root = asan_project("plain-flags", "[build]\nplain_cflags = [\"-Wall\", \"-Wextra\"]\n");
    fs::create_dir_all(root.join(".myde")).unwrap();
    fs::write(root.join(".myde/build.toml"), "add = [\"-std=c99\", \"-O2\", \"-DZWEI=2\"]\nldadd = [\"-lpthread\"]\n")
        .unwrap();
    let mut a =
        app(&root, "main.c", "#include <stdio.h>\nint main(void) { printf(\"zwei=%d\\n\", ZWEI); return 0; }\n");
    let text = run_as_exercise(&mut a);
    assert!(
        text.contains("$ gcc -Wall -Wextra -std=c99 -DZWEI=2 -O2 main.c -o build/.plain/main -lm -lpthread"),
        "{text}"
    );
    assert!(text.contains("zwei=2"), "{text}");
}

#[test]
fn run_as_in_the_exercise_in_a_makefile_project_runs_make() {
    if !has("gcc") || !has("make") {
        return eprintln!("gcc/make fehlt – übersprungen");
    }
    let root = tmp("plain-make", "");
    fs::write(root.join("Makefile"), "prog: prog.c\n\tgcc -Wall -o prog prog.c\n").unwrap();
    let mut a = app(&root, "prog.c", HELLO);
    let text = run_as_exercise(&mut a);
    assert!(text.contains("$ make") && text.contains("hallo-aufgabe"), "{text}");
    // Not a C file: nothing starts.
    let mut a = app(&root, "s.py", "print('x')\n");
    key(&mut a, KeyCode::Char('a'), M::CONTROL | M::SHIFT);
    for c in "wie in der aufgabe".chars() {
        key(&mut a, KeyCode::Char(c), M::NONE);
    }
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(a.status().unwrap_or_default().contains("nur für C und C++"), "{:?}", a.status());
    assert_eq!(a.run.phase, Phase::Idle);
}

/// The compile_flags.txt question on the first start keeps the plain build.
#[test]
fn run_as_in_the_exercise_stays_plain_after_the_compile_flags_question() {
    if !has("gcc") {
        return eprintln!("gcc fehlt – übersprungen");
    }
    let root = asan_project("plain-ask", "");
    fs::remove_file(root.join("compile_flags.txt")).unwrap();
    let mut a = app(&root, "main.c", HELLO);
    key(&mut a, KeyCode::Char('a'), M::CONTROL | M::SHIFT);
    for c in "wie in der aufgabe".chars() {
        key(&mut a, KeyCode::Char(c), M::NONE);
    }
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(matches!(a.overlay, myde::overlay::Overlay::Confirm(_)), "compile_flags.txt question");
    let text = run_key(&mut a, KeyCode::Enter, M::NONE);
    assert!(text.contains("-o build/.plain/main") && text.contains("hallo-aufgabe"), "{text}");
}

/// Shift+F10 in a helper file after the plain run builds the normal way again.
#[test]
fn shift_f10_from_a_helper_file_forgets_the_plain_build() {
    if !has("gcc") {
        return eprintln!("gcc fehlt – übersprungen");
    }
    let root = tmp("plain-helper", "");
    fs::write(root.join("hilfe.c"), "int hilfe(void) { return 1; }\n").unwrap();
    let mut a = app(&root, "main.c", HELLO);
    assert!(run_as_exercise(&mut a).contains("-o build/.plain/main"));
    a.open(&root.join("hilfe.c"));
    let text = run_key(&mut a, KeyCode::F(10), M::SHIFT);
    assert!(text.contains("-o build/main ") && !text.contains("Wie in der Aufgabe"), "{text}");
}

/// Review build K4: the plain build of `main.c` and the normal build of `main-plain.c` are two
/// programs; neither overwrites the other.
#[test]
fn the_plain_build_never_overwrites_the_program_of_a_file_named_plain() {
    if !has("gcc") {
        return eprintln!("gcc fehlt – übersprungen");
    }
    let root = asan_project("plain-clash", "");
    let other = "#include <stdio.h>\nint main(void)\n{\n  puts(\"ich-bin-main-plain\");\n  return 0;\n}\n";
    fs::write(root.join("main-plain.c"), other).unwrap();
    let mut a = app(&root, "main.c", HELLO);
    let text = run_as_exercise(&mut a);
    assert!(text.contains("-o build/.plain/main ") && text.contains("hallo-aufgabe"), "{text}");
    a.open(&root.join("main-plain.c"));
    let text = run_key(&mut a, KeyCode::F(10), M::SHIFT);
    assert!(text.contains("-o build/main-plain ") && text.contains("ich-bin-main-plain"), "{text}");
    let out = std::process::Command::new(root.join("build/.plain/main")).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout), "hallo-aufgabe\n");
}

/// The compiler-options form warns about make only where make builds the file (decided once when
/// the form opens, not on every frame: Review build K5).
#[test]
fn the_compiler_options_form_names_make_only_where_it_builds_the_file() {
    for (n, (mk, file, warned)) in
        [("prog: prog.c\n\tgcc -o prog prog.c\n", "prog.c", true), (AVR, "zaehler.c", false)].into_iter().enumerate()
    {
        let root = tmp(&format!("form-{n}"), "");
        fs::write(root.join("Makefile"), mk).unwrap();
        let mut a = app(&root, file, HELLO);
        key(&mut a, KeyCode::F(10), M::ALT | M::SHIFT);
        let myde::overlay::Overlay::Pick(p) = &a.overlay else { panic!("run configuration list") };
        let at = p.rows.iter().position(|r| r.starts_with("Compiler-Optionen")).expect("entry in the list");
        for _ in 0..at {
            key(&mut a, KeyCode::Down, M::NONE);
        }
        key(&mut a, KeyCode::Enter, M::NONE);
        let mut t = ratatui::Terminal::new(ratatui::backend::TestBackend::new(120, 30)).unwrap();
        t.draw(|f| a.render(f)).unwrap();
        let screen = myde_tui::buffer_lines(t.backend().buffer()).join("\n");
        assert!(screen.contains("Ergebnis:"), "{screen}");
        assert_eq!(screen.contains("hier baut make"), warned, "{mk}\n{screen}");
    }
}

// ---- Fix round 2 (Gegenprüfung) ----

const INTS: &str = "#include <stdio.h>\nint main(void)\n{\n  printf(\"INTEGERS-OUT\\n\");\n  return 0;\n}\n";

/// Review round 2: `all:` that only uploads (an avrdude stand-in): Shift+F10 does not run it.
#[test]
fn all_that_only_uploads_is_not_run() {
    if !has("gcc") {
        return eprintln!("gcc fehlt – übersprungen");
    }
    let root = tmp("allup", "");
    fs::write(root.join("Makefile"), "all:\n\ttouch MARKER # avrdude -p m328p -U flash:w:main.hex\n").unwrap();
    let mut a = app(&root, "main.c", INTS);
    let text = run_key(&mut a, KeyCode::F(10), M::SHIFT);
    assert!(!root.join("MARKER").exists(), "make ran the upload:\n{text}");
    assert!(text.contains("INTEGERS-OUT"), "{text}");
}

/// The list of upload tools comes from `[build] upload_tools` (late override).
#[test]
fn the_upload_tools_are_configurable() {
    if !has("gcc") {
        return eprintln!("gcc fehlt – übersprungen");
    }
    let root = tmp("uptools", "upload_tools = [\"my-flasher\"]\n");
    fs::write(root.join("Makefile"), "all:\n\tmy-flasher main.hex && touch MARKER\n").unwrap();
    let mut a = app(&root, "main.c", INTS);
    let text = run_key(&mut a, KeyCode::F(10), M::SHIFT);
    assert!(!text.contains("$ make") && text.contains("INTEGERS-OUT"), "{text}");
}

/// Review round 2: an exercise named plain.c beside „wie in der Aufgabe“, in both orders: its
/// program and the folder of the exercise build never collide.
#[test]
fn an_exercise_named_plain_and_the_exercise_build_live_side_by_side() {
    if !has("gcc") {
        return eprintln!("gcc fehlt – übersprungen");
    }
    let root = tmp("plainc", "");
    let mut a = app(&root, "main.c", HELLO);
    assert!(run_as_exercise(&mut a).contains("hallo-aufgabe"));
    fs::write(root.join("plain.c"), INTS).unwrap();
    a.open(&root.join("plain.c"));
    let text = run_key(&mut a, KeyCode::F(10), M::SHIFT);
    assert!(text.contains("INTEGERS-OUT"), "{text}");

    let root = tmp("plainc2", "");
    let mut a = app(&root, "plain.c", INTS);
    assert!(run_key(&mut a, KeyCode::F(10), M::SHIFT).contains("INTEGERS-OUT"));
    fs::write(root.join("main.c"), HELLO).unwrap();
    a.open(&root.join("main.c"));
    let text = run_as_exercise(&mut a);
    assert!(text.contains("hallo-aufgabe"), "{text}");
}

// ---- Fix round 3: when unsure, the automatic build of this file; make's program otherwise ----

/// Built by make only (`-DFROM_MAKE`), with a helper file.
const FROMMAKE: &str = "#include <stdio.h>\n#include \"util.h\"\n#ifndef FROM_MAKE\n#error nicht von make gebaut\n#endif\n\
                        int main(void)\n{\n  util();\n  printf(\"MAKE-APP-OUT\\n\");\n  return 0;\n}\n";

fn util(root: &Path) {
    fs::write(root.join("util.h"), "void util(void);\n").unwrap();
    fs::write(root.join("util.c"), "#include <stdio.h>\nvoid util(void){ puts(\"UTIL\"); }\n").unwrap();
}

/// Review round 3 R1, R1b, R2, R2b: a normal project runs make's program, whatever its name or folder.
#[test]
fn a_makefile_project_runs_makes_program_whatever_its_name() {
    if !has("gcc") || !has("make") {
        return eprintln!("gcc/make fehlt – übersprungen");
    }
    let makefiles = [
        "PROG := app\nCFLAGS := -Wall -DFROM_MAKE\nSRCS := $(wildcard *.c)\nOBJS := $(SRCS:%.c=build/%.o)\n\nall: $(PROG)\n\n\
         $(PROG): $(OBJS)\n\t$(CC) $(CFLAGS) -o $@ $^\n\nbuild/%.o: %.c | build\n\t$(CC) $(CFLAGS) -c -o $@ $<\n\nbuild:\n\t\
         mkdir -p $@\n",
        "prog: $(wildcard *.c) util.h\n\tgcc -Wall -DFROM_MAKE -o prog *.c\n",
        "CFLAGS=-Wall -DFROM_MAKE\nall: bin/app\nbin/app: main.o util.o\n\tmkdir -p bin\n\t$(CC) -o $@ $^\n",
        "BIN=out\nTARGET=app\nCFLAGS=-Wall -DFROM_MAKE\nOBJ=main.o util.o\nall: $(BIN)/$(TARGET)\n$(BIN)/$(TARGET): $(OBJ)\n\t\
         mkdir -p $(BIN)\n\t$(CC) -o $@ $^\n",
    ];
    for (i, mk) in makefiles.iter().enumerate() {
        let root = tmp(&format!("app{i}"), "");
        fs::write(root.join("Makefile"), mk).unwrap();
        util(&root);
        let mut a = app(&root, "main.c", FROMMAKE);
        let text = run_key(&mut a, KeyCode::F(10), M::SHIFT);
        assert!(text.contains("$ make") && text.contains("MAKE-APP-OUT"), "{mk}\n{text}");
    }
}

/// Review round 2/3 (R12): shared flags included before the rules; a second exercise beside the
/// Makefile's program is built on its own, also again after an edit.
#[test]
fn an_include_does_not_make_another_exercise_run_the_makefiles_program() {
    if !has("gcc") {
        return eprintln!("gcc fehlt – übersprungen");
    }
    let root = tmp("incl", "");
    fs::write(root.join("common.mk"), "CFLAGS = -Wall\n").unwrap();
    fs::write(root.join("Makefile"), "include common.mk\nall: prog\nprog: prog.c\n\t$(CC) $(CFLAGS) -o $@ $<\n")
        .unwrap();
    fs::write(root.join("prog.c"), HELLO).unwrap();
    let mut a = app(&root, "zaehler.c", &INTS.replace("INTEGERS-OUT", "AUFGABE-V1"));
    let text = run_key(&mut a, KeyCode::F(10), M::SHIFT);
    assert!(!text.contains("$ make") && text.contains("AUFGABE-V1"), "{text}");
    std::thread::sleep(Duration::from_millis(1100));
    let mut b = app(&root, "zaehler.c", &INTS.replace("INTEGERS-OUT", "AUFGABE-V2"));
    let text = run_key(&mut b, KeyCode::F(10), M::SHIFT);
    assert!(text.contains("AUFGABE-V2") && !text.contains("hallo-aufgabe"), "{text}");
}

/// Review round 3 R11: make's program built from $(wildcard *.c) runs the edited code.
#[test]
fn after_an_edit_make_runs_the_new_program() {
    if !has("gcc") || !has("make") {
        return eprintln!("gcc/make fehlt – übersprungen");
    }
    let root = tmp("edit", "");
    fs::write(root.join("Makefile"), "SRCS := $(wildcard *.c)\nall: app\napp: $(SRCS)\n\t$(CC) -Wall -o $@ $^\n")
        .unwrap();
    util(&root);
    let v1 = FROMMAKE
        .replace("#ifndef FROM_MAKE\n#error nicht von make gebaut\n#endif\n", "")
        .replace("MAKE-APP-OUT", "VERSION-1");
    let mut a = app(&root, "main.c", &v1);
    assert!(run_key(&mut a, KeyCode::F(10), M::SHIFT).contains("VERSION-1"));
    std::thread::sleep(Duration::from_millis(1100));
    let mut b = app(&root, "main.c", &v1.replace("VERSION-1", "VERSION-2"));
    let text = run_key(&mut b, KeyCode::F(10), M::SHIFT);
    assert!(text.contains("VERSION-2"), "stale program ran after an edit:\n{text}");
}

/// The automatic build (`makefile = "never"`) of main.c leaves build/main behind.
fn stale_auto_build(root: &Path) {
    let cfg = root.join("config/config.toml");
    let normal = fs::read_to_string(&cfg).unwrap();
    fs::write(&cfg, format!("{normal}makefile = \"never\"\n")).unwrap();
    let stale = FROMMAKE.replace("#error nicht von make gebaut", "").replace("MAKE-APP-OUT", "STALE-AUTO-OUT");
    let mut a = app(root, "main.c", &stale);
    assert!(run_key(&mut a, KeyCode::F(10), M::SHIFT).contains("STALE-AUTO-OUT"));
    assert!(root.join("build/main").is_file());
    fs::write(&cfg, normal).unwrap();
}

/// Review round 3 R6 (N5): after make, myDE's own build/<file> from an earlier automatic build
/// never wins over make's program, also when the Makefile writes to build/ itself.
#[test]
fn after_make_the_automatic_builds_old_program_does_not_run() {
    if !has("gcc") || !has("make") {
        return eprintln!("gcc/make fehlt – übersprungen");
    }
    let makefiles = [
        "CFLAGS=-Wall -DFROM_MAKE\napp: main.o util.o\n\t$(CC) -o $@ $^\n",
        "CFLAGS=-Wall -DFROM_MAKE\napp: build/main.o build/util.o\n\t$(CC) -o $@ $^\nbuild/%.o: %.c\n\tmkdir -p build\n\t\
         $(CC) $(CFLAGS) -c -o $@ $<\n",
    ];
    for mk in makefiles {
        let root = tmp("stale", "");
        util(&root);
        fs::write(root.join("Makefile"), mk).unwrap();
        stale_auto_build(&root);
        let mut a = app(&root, "main.c", FROMMAKE);
        let text = run_key(&mut a, KeyCode::F(10), M::SHIFT);
        assert!(text.contains("$ make") && text.contains("MAKE-APP-OUT") && !text.contains("STALE"), "{mk}\n{text}");
        // Up to date: make builds nothing, its program still runs.
        let text = run_key(&mut a, KeyCode::F(10), M::SHIFT);
        assert!(text.contains("MAKE-APP-OUT") && !text.contains("STALE"), "{mk}\n{text}");
    }
}

/// A Makefile whose program is build/app keeps it, also when make has nothing to do.
#[test]
fn a_program_the_makefile_writes_to_build_still_runs() {
    if !has("gcc") || !has("make") {
        return eprintln!("gcc/make fehlt – übersprungen");
    }
    let root = tmp("buildapp", "");
    util(&root);
    fs::write(
        root.join("Makefile"),
        "CFLAGS=-Wall -DFROM_MAKE\nbuild/app: main.c util.c\n\tmkdir -p build\n\t$(CC) $(CFLAGS) -o $@ $^\n",
    )
    .unwrap();
    let mut a = app(&root, "main.c", FROMMAKE);
    for _ in 0..2 {
        let text = run_key(&mut a, KeyCode::F(10), M::SHIFT);
        assert!(text.contains("$ make") && text.contains("MAKE-APP-OUT"), "{text}");
    }
}

/// Review round 3 R9 (N6): a CMake project with a second exercise it does not name: Shift+F10
/// there builds the exercise itself; in main.c CMake builds and runs its program.
#[test]
fn an_exercise_beside_a_cmake_project_builds_itself() {
    if !has("gcc") || !has("cmake") {
        return eprintln!("gcc/cmake fehlt – übersprungen");
    }
    let root = tmp("cmake", "");
    fs::write(
        root.join("CMakeLists.txt"),
        "cmake_minimum_required(VERSION 3.10)\nproject(p C)\nadd_executable(app main.c)\n",
    )
    .unwrap();
    let main = HELLO.replace("hallo-aufgabe", "CMAKE-APP");
    fs::write(root.join("main.c"), &main).unwrap();
    let mut a = app(&root, "zaehler.c", INTS);
    let text = run_key(&mut a, KeyCode::F(10), M::SHIFT);
    assert!(text.contains("CMakeLists.txt baut zaehler nicht – automatischer Bau"), "{text}");
    assert!(text.contains("INTEGERS-OUT") && !text.contains("CMAKE-APP") && !text.contains("$ cmake"), "{text}");
    let mut b = app(&root, "main.c", &main);
    let text = run_key(&mut b, KeyCode::F(10), M::SHIFT);
    assert!(text.contains("$ cmake") && text.contains("CMAKE-APP"), "{text}");
}

/// Review round 3 R7 (N4): Shift+F9 beside a Makefile that does not build the file debugs an
/// automatic build with `debug_cflags` (-O0 -g), never with `-O3`.
#[test]
fn shift_f9_beside_a_foreign_makefile_builds_for_the_debugger() {
    // Without gdb Shift+F9 only says so and builds nothing (the mutation-test runner has none).
    if !has("gcc") || !has("gdb") {
        return eprintln!("gcc oder gdb fehlt – übersprungen");
    }
    let root = tmp("dbg", "");
    fs::write(root.join("config/config.toml"), "[lsp]\ncommand = []\n[build]\ncflags = [\"-Wall\", \"-O3\"]\n")
        .unwrap();
    fs::write(root.join("common.mk"), "CFLAGS = -Wall\n").unwrap();
    fs::write(root.join("Makefile"), "include common.mk\nall: prog\nprog: prog.c\n\t$(CC) $(CFLAGS) -o $@ $<\n")
        .unwrap();
    fs::write(root.join("prog.c"), HELLO).unwrap();
    let mut a = app(&root, "zaehler.c", INTS);
    key(&mut a, KeyCode::F(9), M::SHIFT);
    wait_for(&mut a, "gcc", |a| a.run.console.text().contains("$ gcc") && a.run.phase != Phase::Building);
    let text = a.run.console.text();
    let gcc = text.lines().find(|l| l.starts_with("$ gcc")).unwrap();
    assert!(gcc.contains("-O0 -g") && !gcc.contains("-O3") && !text.contains("$ make"), "{text}");
    let _ = a.stop_run();
}

// ---- Fix round 4: exact facts instead of words ----

fn prog_out(out: &str) -> String {
    format!("#include <stdio.h>\nint main(void) {{ puts(\"{out}\"); return 0; }}\n")
}

/// An old program build/<name> that myDE did not build (made by hand with gcc).
fn stale_by_hand(root: &Path, name: &str) {
    fs::create_dir_all(root.join("build")).unwrap();
    fs::write(root.join("stale.c"), prog_out("STALE-OUT")).unwrap();
    let ok = std::process::Command::new("gcc")
        .arg("-o")
        .arg(root.join("build").join(name))
        .arg(root.join("stale.c"))
        .status();
    assert!(ok.unwrap().success());
    fs::remove_file(root.join("stale.c")).unwrap();
}

/// Review round 4 A, A2: CMake's program app runs, not an old build/main, whatever words the
/// CMakeLists.txt holds (`project(main C)`, a comment); also again when up to date.
#[test]
fn after_cmake_only_a_target_of_cmake_runs() {
    if !has("gcc") || !has("cmake") {
        return eprintln!("gcc/cmake fehlt – übersprungen");
    }
    for lists in [
        "cmake_minimum_required(VERSION 3.10)\nproject(main C)\nadd_executable(app main.c)\n",
        "cmake_minimum_required(VERSION 3.10)\nproject(p C)\n# the main program\nadd_executable(app main.c)\n",
    ] {
        let root = tmp("cmstale", "");
        fs::write(root.join("CMakeLists.txt"), lists).unwrap();
        stale_by_hand(&root, "main");
        let mut a = app(&root, "main.c", &prog_out("CMAKE-APP-OUT"));
        for _ in 0..2 {
            let text = run_key(&mut a, KeyCode::F(10), M::SHIFT);
            assert!(text.contains("CMAKE-APP-OUT") && !text.contains("STALE-OUT"), "{lists}\n{text}");
        }
    }
}

/// Review round 4 B, B': make writes build/main through a variable; up to date it still runs.
#[test]
fn an_up_to_date_make_program_in_build_runs() {
    if !has("gcc") || !has("make") {
        return eprintln!("gcc/make fehlt – übersprungen");
    }
    let src = "#include <stdio.h>\nint main(void) {\n#ifdef FROM_MAKE\nputs(\"MAKE-OUT\");\n#else\nputs(\"AUTO-OUT\");\n#endif\nreturn 0; }\n";
    for mk in [
        "BUILD = build\nCFLAGS = -Wall -DFROM_MAKE\n$(BUILD)/main: main.c\n\tmkdir -p $(BUILD)\n\t$(CC) $(CFLAGS) -o $@ $<\n",
        "OUT = build/main\nCFLAGS = -Wall -DFROM_MAKE\nall: $(OUT)\n$(OUT): main.c\n\tmkdir -p build\n\t$(CC) $(CFLAGS) -o $@ $<\n",
    ] {
        let root = tmp("mkvar", "");
        fs::write(root.join("Makefile"), mk).unwrap();
        let mut a = app(&root, "main.c", src);
        for _ in 0..2 {
            let text = run_key(&mut a, KeyCode::F(10), M::SHIFT);
            assert!(text.contains("MAKE-OUT"), "{mk}\n{text}");
            std::thread::sleep(Duration::from_millis(1100));
        }
    }
}

/// A program myDE built itself counts again once make wrote it anew.
#[test]
fn a_program_make_rewrote_is_makes_again() {
    if !has("gcc") || !has("make") {
        return eprintln!("gcc/make fehlt – übersprungen");
    }
    let root = tmp("rewrite", "");
    let src = "#include <stdio.h>\nint main(void) {\n#ifdef FROM_MAKE\nputs(\"MAKE-OUT\");\n#else\nputs(\"AUTO-OUT\");\n#endif\nreturn 0; }\n";
    fs::write(root.join("main.c"), src).unwrap();
    stale_auto_build_of(&root, "main.c", src);
    fs::write(root.join("Makefile"), "build/main: main.c\n\t$(CC) -Wall -DFROM_MAKE -o $@ $<\n").unwrap();
    std::thread::sleep(Duration::from_millis(1100));
    fs::write(root.join("main.c"), format!("{src}\n")).unwrap();
    let mut a = app(&root, "main.c", &format!("{src}\n"));
    let text = run_key(&mut a, KeyCode::F(10), M::SHIFT);
    assert!(text.contains("$ make") && text.contains("MAKE-OUT"), "{text}");
}

/// Review round 5 R5-1: the automatic build wrote build/main, then a Makefile names exactly that
/// target and is up to date: the program is make's target, it runs (no „Kein Programm gefunden“).
#[test]
fn an_own_build_that_is_a_target_of_the_makefile_runs_after_make() {
    if !has("gcc") || !has("make") {
        return eprintln!("gcc/make fehlt – übersprungen");
    }
    let root = tmp("owntarget", "");
    let src = "#include <stdio.h>\nint main(void) { puts(\"MAIN-OUT\"); return 0; }\n";
    let mut a = app(&root, "main.c", src);
    let first = run_key(&mut a, KeyCode::F(10), M::SHIFT);
    assert!(first.contains("MAIN-OUT") && !first.contains("$ make"), "{first}");
    fs::write(root.join("Makefile"), "build/main: main.c\n\tmkdir -p build\n\t$(CC) -Wall -o $@ $<\n").unwrap();
    let text = run_key(&mut a, KeyCode::F(10), M::SHIFT);
    assert!(text.contains("$ make") && text.contains("MAIN-OUT"), "{text}");
}

/// The automatic build of `file` (`makefile = "never"`), in its own session.
fn stale_auto_build_of(root: &Path, file: &str, text: &str) {
    let cfg = root.join("config/config.toml");
    let normal = fs::read_to_string(&cfg).unwrap();
    fs::write(&cfg, format!("{normal}makefile = \"never\"\n")).unwrap();
    let mut a = app(root, file, text);
    assert!(run_key(&mut a, KeyCode::F(10), M::SHIFT).contains("Prozess beendet mit Code 0"));
    fs::write(&cfg, normal).unwrap();
}
/// Review round 4 C: the CMakeLists.txt names sub/main.c; the open file is the root's main.c.
#[test]
fn a_cmake_source_in_another_folder_is_another_file() {
    if !has("gcc") {
        return eprintln!("gcc fehlt – übersprungen");
    }
    let root = tmp("cmsub", "");
    fs::create_dir_all(root.join("sub")).unwrap();
    fs::write(root.join("sub/main.c"), prog_out("SUB-APP-OUT")).unwrap();
    fs::write(
        root.join("CMakeLists.txt"),
        "cmake_minimum_required(VERSION 3.10)\nproject(p C)\nadd_executable(app sub/main.c)\n",
    )
    .unwrap();
    let mut a = app(&root, "main.c", &prog_out("ROOT-MAIN-OUT"));
    let text = run_key(&mut a, KeyCode::F(10), M::SHIFT);
    assert!(text.contains("CMakeLists.txt baut main nicht") && text.contains("ROOT-MAIN-OUT"), "{text}");
}
