//! What students do by accident in an exam: programs that never stop, flood the Run window with
//! one endless line or binary garbage, wait for input, ask for all the memory, leave children
//! behind – and very big or pathological files. myDE must stay responsive and stoppable.

#![cfg(feature = "run")]

use myde::app::{App, Options};
use myde::run::Phase;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers as M};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-stress-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(d.join("config")).unwrap();
    // The default build flags (sanitizers on), as on the exam PCs.
    fs::write(d.join("config/config.toml"), "[lsp]\ncommand = []\n").unwrap();
    // A project with compile_flags.txt: Shift+F10 builds without asking first.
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

/// Ticks (and draws, as the real loop does) until `f` holds; panics after `secs`.
fn wait_for(a: &mut App, secs: u64, what: &str, f: impl Fn(&mut App) -> bool) {
    let mut t = Terminal::new(TestBackend::new(100, 30)).unwrap();
    let end = Instant::now() + Duration::from_secs(secs);
    while !f(a) {
        assert!(Instant::now() < end, "timeout: {what}\nRun:\n{}", tail(a));
        std::thread::sleep(Duration::from_millis(10));
        a.tick(Instant::now());
        a.after_event();
        t.draw(|f| a.render(f)).unwrap();
    }
}

fn tail(a: &mut App) -> String {
    let t = a.run.console.text();
    let n = t.len().saturating_sub(2000);
    t[t.floor_char_boundary_compat(n)..].to_string()
}

trait Floor {
    fn floor_char_boundary_compat(&self, i: usize) -> usize;
}

impl Floor for String {
    fn floor_char_boundary_compat(&self, mut i: usize) -> usize {
        while i > 0 && !self.is_char_boundary(i) {
            i -= 1;
        }
        i
    }
}

/// The longest time one tick plus one frame takes while `f` runs for `secs`.
fn worst_frame(a: &mut App, secs: u64) -> Duration {
    let mut t = Terminal::new(TestBackend::new(100, 30)).unwrap();
    let end = Instant::now() + Duration::from_secs(secs);
    let mut worst = Duration::ZERO;
    while Instant::now() < end {
        let s = Instant::now();
        a.tick(Instant::now());
        a.after_event();
        t.draw(|f| a.render(f)).unwrap();
        worst = worst.max(s.elapsed());
        std::thread::sleep(Duration::from_millis(20));
    }
    worst
}

/// A C program `main.c`, built and started with Shift+F10; returns once it runs.
fn start(name: &str, body: &str) -> Option<(PathBuf, App)> {
    if !has("gcc") {
        eprintln!("gcc fehlt – übersprungen");
        return None;
    }
    let d = tmp(name);
    let src = format!("#include <stdio.h>\n#include <stdlib.h>\n#include <string.h>\n#include <unistd.h>\n{body}\n");
    let mut a = app(&d, "main.c", &src);
    key(&mut a, KeyCode::F(10), M::SHIFT);
    wait_for(&mut a, 60, "running", |a| a.run.phase != Phase::Building);
    Some((d, a))
}

// Debug builds are slow; the budgets are far below what a user would notice as a hang anyway.
const FRAME: Duration = Duration::from_millis(400);

#[test]
fn endless_loop_without_output_stops_with_ctrl_f2() {
    let Some((_d, mut a)) = start("loop", "int main(void) { volatile unsigned long i = 0; for (;;) i++; }") else {
        return;
    };
    assert_eq!(a.run.phase, Phase::Running);
    assert!(worst_frame(&mut a, 1) < FRAME);
    let t = Instant::now();
    key(&mut a, KeyCode::F(2), M::CONTROL);
    wait_for(&mut a, 5, "stopped", |a| a.run.phase == Phase::Idle);
    assert!(t.elapsed() < Duration::from_secs(3), "{:?}", t.elapsed());
}

#[test]
fn one_endless_line_keeps_the_ui_responsive() {
    let Some((_d, mut a)) = start("line", "int main(void) { for (;;) fputs(\"abcdefghij\", stdout); }") else {
        return;
    };
    let worst = worst_frame(&mut a, 3);
    assert!(worst < FRAME, "frame took {worst:?}");
    let t = Instant::now();
    key(&mut a, KeyCode::F(2), M::CONTROL);
    wait_for(&mut a, 5, "stopped", |a| a.run.phase == Phase::Idle);
    assert!(t.elapsed() < Duration::from_secs(3), "{:?}", t.elapsed());
    // Copying everything after such a flood stays bounded too.
    let s = Instant::now();
    key(&mut a, KeyCode::Char('c'), M::CONTROL);
    assert!(s.elapsed() < Duration::from_secs(2), "copy took {:?}", s.elapsed());
    assert!(a.clipboard.get().0.len() < 64 * 1024 * 1024);
}

#[test]
fn binary_garbage_and_escape_sequences_do_not_break_the_window() {
    // Every byte value, among them ESC c (reset), alternate screen, OSC 52 (clipboard), window
    // title, bells and a half UTF-8 sequence at the end.
    let body = "int main(void) {\n\
        for (int r = 0; r < 200; r++) for (int b = 0; b < 256; b++) putchar(b);\n\
        fputs(\"\\033c\\033[?1049h\\033]52;c;SGFjaw==\\007\\033]0;titel\\007\\033[999;999H\\a\", stdout);\n\
        fputs(\"\\033[?1049l\\nENDE\\n\\xe2\\x82\", stdout);\n\
        return 3; }";
    let Some((_d, mut a)) = start("binary", body) else { return };
    wait_for(&mut a, 20, "ended", |a| a.run.phase == Phase::Idle);
    let text = a.run.console.text();
    assert!(text.contains("ENDE") && text.contains("Code 3"), "{}", tail(&mut a));
    assert_ne!(a.clipboard.get().0, "Hack", "OSC 52 must not set the clipboard");
    assert!(worst_frame(&mut a, 1) < FRAME);
}

#[test]
fn program_waiting_for_input_stops_and_takes_typed_lines() {
    let body = "int main(void) { char s[64]; while (fgets(s, sizeof s, stdin)) printf(\"gelesen: %s\", s); return 0; }";
    let Some((_d, mut a)) = start("stdin", body) else { return };
    for c in "hallo".chars() {
        key(&mut a, KeyCode::Char(c), M::NONE);
    }
    key(&mut a, KeyCode::Enter, M::NONE);
    wait_for(&mut a, 5, "echo", |a| a.run.console.text().contains("gelesen: hallo"));
    key(&mut a, KeyCode::F(2), M::CONTROL);
    wait_for(&mut a, 5, "stopped", |a| a.run.phase == Phase::Idle);
}

#[test]
fn asking_for_all_the_memory_ends_with_a_message() {
    let body = "int main(void) { size_t n = (size_t)1 << 46; char *p = malloc(n); if (!p) { puts(\"kein Speicher\"); return 1; } memset(p, 1, n); return 0; }";
    let Some((_d, mut a)) = start("malloc", body) else { return };
    wait_for(&mut a, 30, "ended", |a| a.run.phase == Phase::Idle);
    let text = a.run.console.text();
    assert!(text.contains("kein Speicher") || text.contains("Code") || text.contains("Signal"), "{}", tail(&mut a));
}

#[test]
fn a_child_left_behind_does_not_keep_the_run_busy_and_stop_kills_it() {
    let body = "int main(void) { if (fork() == 0) { for (;;) { sleep(1); } } puts(\"Eltern fertig\"); return 0; }";
    let Some((_d, mut a)) = start("orphan", body) else { return };
    wait_for(&mut a, 5, "parent output", |a| a.run.console.text().contains("Eltern fertig"));
    // The child holds the terminal: either the run ends, or Ctrl+F2 ends it at once.
    let ended = {
        let end = Instant::now() + Duration::from_secs(3);
        while a.run.phase != Phase::Idle && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(20));
            a.tick(Instant::now());
        }
        a.run.phase == Phase::Idle
    };
    if !ended {
        key(&mut a, KeyCode::F(2), M::CONTROL);
        wait_for(&mut a, 5, "stopped", |a| a.run.phase == Phase::Idle);
    }
    // A new run starts cleanly afterwards.
    key(&mut a, KeyCode::F(10), M::SHIFT);
    wait_for(&mut a, 60, "second run", |a| a.run.console.text().contains("Eltern fertig"));
    key(&mut a, KeyCode::F(2), M::CONTROL);
    wait_for(&mut a, 5, "stopped again", |a| a.run.phase == Phase::Idle);
}

/// Found by the long UI fuzz: a 200 000-character line with soft wraps in a narrow window took
/// 14 s per key.
#[test]
fn a_huge_wrapped_line_in_a_narrow_window_stays_fast() {
    let d = tmp("wrapline");
    let text = format!("int a;\n{}\nint b;\n", "x".repeat(200_000));
    let mut a = app(&d, "w.c", &text);
    key(&mut a, KeyCode::Char('z'), M::ALT); // soft wraps on
    assert!(a.docs[0].view.wrap);
    for (w, h) in [(20, 5), (11, 4), (80, 24)] {
        let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
        a.handle_event(Event::Resize(w, h));
        let keys = [KeyCode::Down, KeyCode::End, KeyCode::Char('q'), KeyCode::Backspace, KeyCode::Down];
        let slowest = slowest_key(&keys, |code| {
            key(&mut a, code, M::NONE);
            t.draw(|f| a.render(f)).unwrap();
        });
        assert!(slowest.0 < KEY, "{w}x{h}: a key took {slowest:?}");
    }
}

/// The time (and key) of the slowest of `keys` (each pressed by `press`, frame included), taking for each
/// key the fastest of three rounds: a key that is slow every time is a real problem, a single
/// slow round is a busy machine (parallel builds), which made these budgets flaky.
fn slowest_key(keys: &[KeyCode], mut press: impl FnMut(KeyCode)) -> (Duration, KeyCode) {
    let mut best = vec![Duration::MAX; keys.len()];
    for _ in 0..3 {
        for (i, &code) in keys.iter().enumerate() {
            let s = Instant::now();
            press(code);
            best[i] = best[i].min(s.elapsed());
        }
    }
    best.into_iter().zip(keys.iter().copied()).max_by_key(|b| b.0).unwrap_or((Duration::ZERO, KeyCode::Null))
}

// One key plus one frame on pathological text (debug build); a user notices far less as a hang.
const KEY: Duration = Duration::from_secs(1);

/// Found by the long UI fuzz: a Vim search for a pasted word of 200 000 characters made every
/// later key take 14 s (the highlight ran the regex engine with that pattern on each edit).
#[cfg(feature = "vim")]
#[test]
fn vim_search_for_a_giant_word_keeps_typing_fast() {
    let d = tmp("vimstar");
    fs::write(d.join("config/config.toml"), "[lsp]\ncommand = []\n[editor]\nvim = true\n").unwrap();
    let text = format!("int a;\n{}\nint b;\n", "x".repeat(200_000));
    let mut a = app(&d, "v.c", &text);
    let mut t = Terminal::new(TestBackend::new(40, 10)).unwrap();
    // `/` with the pasted giant word as the pattern.
    key(&mut a, KeyCode::Char('/'), M::NONE);
    a.handle_event(Event::Paste("x".repeat(200_000)));
    key(&mut a, KeyCode::Enter, M::NONE);
    key(&mut a, KeyCode::Char('g'), M::NONE);
    key(&mut a, KeyCode::Char('g'), M::NONE);
    t.draw(|f| a.render(f)).unwrap();
    let mut worst = Duration::ZERO;
    for c in ['o', 'n', 'e', 'u'] {
        let s = Instant::now();
        key(&mut a, KeyCode::Char(c), M::NONE);
        t.draw(|f| a.render(f)).unwrap();
        worst = worst.max(s.elapsed());
    }
    key(&mut a, KeyCode::Esc, M::NONE);
    assert!(worst < Duration::from_secs(1), "a key took {worst:?}");
}

#[test]
fn a_big_file_and_a_huge_line_stay_editable() {
    let d = tmp("bigfile");
    // ~6 MB of C, plus one line of 1 MB and deep nesting (below the 10 MB edit limit).
    let mut text = String::with_capacity(8 << 20);
    for i in 0..80_000 {
        text.push_str(&format!("int f{i}(int x) {{ return x * {i} + (x >> 2); }} /* Kommentar {i} */\n"));
    }
    text.push_str("const char *s = \"");
    text.push_str(&"x".repeat(1 << 20));
    text.push_str("\";\n");
    text.push_str(&"(".repeat(50_000));
    text.push('\n');
    let s = Instant::now();
    let mut a = app(&d, "gross.c", &text);
    assert!(a.docs[0].doc.read_only.is_none(), "{:?}", a.docs[0].doc.read_only);
    let mut t = Terminal::new(TestBackend::new(100, 30)).unwrap();
    t.draw(|f| a.render(f)).unwrap();
    assert!(s.elapsed() < Duration::from_secs(10), "open took {:?}", s.elapsed());
    // One-time work, measured on its own: the first edit writes the crash journal's copy of the
    // whole text, the first jump to the end lexes every line.
    let s = Instant::now();
    key(&mut a, KeyCode::Char('a'), M::NONE);
    t.draw(|f| a.render(f)).unwrap();
    assert!(s.elapsed() < Duration::from_secs(5), "first edit took {:?}", s.elapsed());
    let keys = [KeyCode::Char('a'), KeyCode::Enter, KeyCode::Backspace, KeyCode::Backspace];
    let slowest = slowest_key(&keys, |code| {
        key(&mut a, code, M::NONE);
        t.draw(|f| a.render(f)).unwrap();
    });
    assert!(slowest.0 < KEY, "a key at the top took {slowest:?}");
    let s = Instant::now();
    key(&mut a, KeyCode::End, M::CONTROL);
    t.draw(|f| a.render(f)).unwrap();
    assert!(s.elapsed() < Duration::from_secs(5), "jump to the end took {:?}", s.elapsed());
    // On the huge line, type there.
    key(&mut a, KeyCode::Up, M::NONE);
    key(&mut a, KeyCode::Up, M::NONE);
    let keys = [KeyCode::End, KeyCode::Char('z'), KeyCode::Backspace, KeyCode::Left, KeyCode::Right];
    let slowest = slowest_key(&keys, |code| {
        key(&mut a, code, M::NONE);
        t.draw(|f| a.render(f)).unwrap();
    });
    // Each word start there scans the 6 MB for offline completion words: ~0.6 s in a debug build.
    assert!(slowest.0 < 2 * KEY, "a key on the huge line took {slowest:?}");
    key(&mut a, KeyCode::Char('z'), M::NONE);
    let s = Instant::now();
    key(&mut a, KeyCode::Char('s'), M::CONTROL);
    assert!(s.elapsed() < Duration::from_secs(5), "save took {:?}", s.elapsed());
    let saved = fs::read_to_string(d.join("gross.c")).unwrap();
    assert!(saved.contains("x\";z\n"), "status {:?}, end: {:?}", a.status(), &saved[saved.len() - 60..]);
}
