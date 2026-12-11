//! QA round 7, corrections after the cross-check: soft fails (crate::health) and fixes of the
//! review areas. One test (or a few) per finding, each failed before its fix.

use myde::app::{App, Options};
use myde::health::RenderFault;
use myde::overlay::Overlay;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers as M};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

fn tmp(name: &str, config: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-qa7-fix-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(d.join("config")).unwrap();
    fs::write(
        d.join("config/config.toml"),
        format!("[lsp]\ncommand = []\n[terminal]\nshell = [\"/bin/sh\"]\n{config}"),
    )
    .unwrap();
    fs::write(d.join("main.c"), "int main() {\n    return 0;\n}\n").unwrap();
    d
}

fn app_with(name: &str, config: &str) -> (PathBuf, App) {
    let d = tmp(name, config);
    let a = App::new(Options {
        files: vec![d.join("main.c")],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    (d, a)
}

fn app(name: &str) -> (PathBuf, App) {
    app_with(name, "")
}

fn key(a: &mut App, code: KeyCode, mods: M) {
    a.handle_event(Event::Key(KeyEvent::new(code, mods)));
    a.after_event();
}

fn typed(a: &mut App, s: &str) {
    for c in s.chars() {
        key(a, KeyCode::Char(c), M::NONE);
    }
}

#[allow(dead_code)]
fn tick(a: &mut App) {
    a.tick(Instant::now());
    a.after_event();
}

/// One frame as the program draws it (`render_safe`), as text rows.
fn screen(a: &mut App) -> Vec<String> {
    let mut t = Terminal::new(TestBackend::new(100, 30)).unwrap();
    t.draw(|f| a.render_safe(f)).unwrap();
    let buf = t.backend().buffer();
    (0..buf.area.height)
        .map(|y| (0..buf.area.width).map(|x| buf[(x, y)].symbol()).collect::<String>().trim_end().to_string())
        .collect()
}

fn saved_text(d: &Path) -> String {
    fs::read_to_string(d.join("main.c")).unwrap()
}

thread_local! {
    /// Panics of this test thread so far (see `panic_hook`).
    static PANICS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Each panic of this test thread takes 15 ms more, like on a slow PC.
    static SLOW_PANICS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// One process-wide panic hook for all tests (setting one per test races between threads): it
/// counts the panics of each thread and slows them down where asked, then reports as before.
fn panic_hook() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let prev = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            PANICS.with(|p| p.set(p.get() + 1));
            if SLOW_PANICS.with(std::cell::Cell::get) {
                std::thread::sleep(std::time::Duration::from_millis(15));
            }
            prev(info);
        }));
    });
}

fn panics() -> usize {
    PANICS.with(std::cell::Cell::get)
}

/// Brings `a` onto the emergency screen (every render panics).
fn emergency(a: &mut App) {
    a.health.inject_render(Some(RenderFault::Frames(u32::MAX)));
    screen(a);
    screen(a);
    assert!(a.health.emergency());
}

// ---- SF-R1: a dialog opened on the emergency screen swallowed saving and quitting ----

/// The emergency screen promises "<SaveAll> speichert alles, <Exit> beendet". A dialog opened by a
/// key there (Goto Action, Goto Line, Settings …) is not drawn; it must neither eat Ctrl+S nor
/// Ctrl+Shift+Q, and the screen names it and how to close it.
#[test]
fn sf_r1_an_invisible_dialog_on_the_emergency_screen_lets_save_and_quit_through() {
    for (label, code, mods) in [
        ("GotoAction", KeyCode::Char('a'), M::CONTROL | M::SHIFT),
        ("GotoLine", KeyCode::Char('g'), M::CONTROL),
        ("Settings", KeyCode::Char('s'), M::CONTROL | M::ALT),
    ] {
        let (d, mut a) = app(&format!("sf-r1-{label}"));
        emergency(&mut a);
        key(&mut a, KeyCode::Home, M::CONTROL);
        typed(&mut a, "notfall");
        key(&mut a, code, mods);
        assert!(!matches!(a.overlay, Overlay::None), "{label}: the key opens a dialog");
        let rows = screen(&mut a);
        assert!(rows.iter().any(|r| r.contains("Esc schließt")), "{label}: {rows:?}");
        key(&mut a, KeyCode::Char('s'), M::CONTROL);
        assert!(saved_text(&d).starts_with("notfall"), "{label}: Ctrl+S saves");
        key(&mut a, KeyCode::Char('q'), M::CONTROL | M::SHIFT);
        if !a.should_exit() {
            key(&mut a, KeyCode::Char('q'), M::CONTROL | M::SHIFT);
        }
        assert!(a.should_exit(), "{label}: Ctrl+Shift+Q quits");
    }
}

// ---- SF-R2: failing resets recursed until a time window closed (stack overflow) ----

/// part_failed retried a failing reset recursively until `max_failures` failures fell inside
/// `window_secs`. With slow panic reports (backtrace, crash.log on a slow PC) and allowed values
/// that never happens: the stack overflowed and myDE aborted without saving. A reset that fails
/// now switches the part off at once.
#[test]
fn sf_r2_a_failing_reset_switches_the_part_off_without_recursion() {
    use myde::health::Part;
    // A slow machine: each panic report of this test takes 15 ms.
    panic_hook();
    SLOW_PANICS.with(|s| s.set(true));
    let (d, mut a) = app_with("sf-r2", "[robust]\nmax_failures = 100\nwindow_secs = 1\n");
    a.health.inject(Part::Tree, 1);
    a.health.inject_reset(Part::Tree, u32::MAX);
    let start = Instant::now();
    tick(&mut a);
    assert!(a.health.is_disabled(Part::Tree));
    assert!(start.elapsed() < std::time::Duration::from_secs(3), "{:?}", start.elapsed());
    key(&mut a, KeyCode::Home, M::CONTROL);
    typed(&mut a, "r2");
    key(&mut a, KeyCode::Char('s'), M::CONTROL);
    assert!(saved_text(&d).starts_with("r2"));
}

// ---- SF-R3: a commit running while Git was switched off was never polled ----

fn has(program: &str) -> bool {
    let ok = std::process::Command::new(program).arg("--version").output().is_ok_and(|o| o.status.success());
    if !ok {
        eprintln!("{program} fehlt – Test übersprungen");
    }
    ok
}

/// `git args` in `dir`; panics on failure.
fn git(dir: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git").args(args).current_dir(dir).output().unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// Ticks until `done`, at most 10 s.
fn wait(a: &mut App, what: &str, done: impl Fn(&App) -> bool) {
    let start = Instant::now();
    loop {
        a.tick(Instant::now());
        a.after_event();
        if done(a) {
            return;
        }
        assert!(start.elapsed() < std::time::Duration::from_secs(10), "waiting for {what}: {:?}", a.status());
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// Git switched off (three failures) while its commit runs: the commit's end must still be
/// reported, and quitting must not keep warning that Git is busy.
#[cfg(feature = "git")]
#[test]
fn sf_r3_a_commit_running_when_git_is_switched_off_still_ends() {
    use myde::health::Part;
    if !has("git") {
        return;
    }
    let d = tmp("sf-r3", "");
    for (k, v) in [
        ("init", ""),
        ("user.name", "Ann Tester"),
        ("user.email", "ann@example.org"),
        ("commit.gpgsign", "false"),
        ("core.hooksPath", "/dev/null"),
    ] {
        if k == "init" {
            git(&d, &["init", "-q", "-b", "main"]);
        } else {
            git(&d, &["config", k, v]);
        }
    }
    git(&d, &["add", "main.c"]);
    git(&d, &["commit", "-q", "-m", "First"]);
    let mut a = App::new(Options {
        files: vec![d.join("main.c")],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    wait(&mut a, "status", |a| !a.git.branch.is_empty());
    typed(&mut a, "// x");
    key(&mut a, KeyCode::Char('k'), M::CONTROL);
    assert!(matches!(a.overlay, Overlay::Commit(_)), "{:?}", a.status());
    typed(&mut a, "Zweiter");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(matches!(a.overlay, Overlay::None), "{:?}", a.status());
    // Three failures in a row, before the task was ever polled: Git is off.
    a.health.inject(Part::Git, 3);
    for _ in 0..3 {
        tick(&mut a);
    }
    assert!(a.health.is_disabled(Part::Git));
    wait(&mut a, "commit result", |a| a.status().is_some_and(|s| s.starts_with("Commit ")));
    assert_eq!(git(&d, &["log", "--format=%s"]), "Zweiter\nFirst\n");
    key(&mut a, KeyCode::Char('q'), M::CONTROL | M::SHIFT);
    assert!(a.should_exit(), "no busy warning: {:?}", a.status());
}

// ---- SF-R4: the Lsp reset revived servers given up after crashes ----

/// A project with `a.c` whose language server is `examples/fake_lsp` running `script`; the path
/// of its record of received messages.
#[cfg(feature = "lsp")]
fn fake_lsp(d: &Path, script: myde_lsp::serde_json::Value) -> PathBuf {
    // Beside the built myde, not beside the test: with `build.build-dir` the tests run elsewhere.
    let bin = Path::new(env!("CARGO_BIN_EXE_myde")).with_file_name("examples/fake_lsp");
    let record = d.join("record.txt");
    let mut script = script;
    script["record"] = myde_lsp::serde_json::json!(record.display().to_string());
    fs::write(d.join("script.json"), script.to_string()).unwrap();
    fs::write(d.join("a.c"), "int x;").unwrap();
    fs::write(
        d.join("config/config.toml"),
        format!(
            "[lsp]\ncommand = [{:?}, {:?}]\n",
            bin.display().to_string(),
            d.join("script.json").display().to_string()
        ),
    )
    .unwrap();
    record
}

#[cfg(feature = "lsp")]
fn recorded(record: &Path) -> String {
    fs::read_to_string(record).unwrap_or_default()
}

#[cfg(feature = "lsp")]
fn pump(a: &mut App, cond: impl Fn(&App) -> bool) -> bool {
    for _ in 0..500 {
        a.poll_lsp();
        a.after_event();
        if cond(a) {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    false
}

#[cfg(feature = "lsp")]
fn lsp_label(a: &App) -> String {
    a.lsp.label_for(&a.docs[0]).unwrap_or_default()
}

#[cfg(feature = "lsp")]
fn lsp_app(d: &Path) -> App {
    App::new(Options {
        files: vec![d.join("a.c")],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    })
}

/// A server given up after five crashes comes back only through „Sprachserver neu starten“
/// (settled decision). A soft-fail reset of the language server part must leave it given up.
#[cfg(feature = "lsp")]
#[test]
fn sf_r4_the_lsp_reset_leaves_a_given_up_server_alone() {
    use myde::health::Part;
    let d = tmp("sf-r4", "");
    let rec = fake_lsp(&d, myde_lsp::serde_json::json!({"exit_on": "textDocument/didOpen"}));
    let mut a = lsp_app(&d);
    for n in 1..=5 {
        let down = pump(&mut a, |a| lsp_label(a).ends_with("neu…") || lsp_label(a).contains("abgestürzt"));
        assert!(down, "crash {n}: {}", lsp_label(&a));
        if n < 5 {
            a.tick(Instant::now() + std::time::Duration::from_secs(31));
        }
    }
    assert_eq!(lsp_label(&a), "fake_lsp abgestürzt (Sprachserver neu starten)");
    a.health.inject(Part::Lsp, 1);
    tick(&mut a);
    assert_eq!(a.health.failures(Part::Lsp), 1, "the injected failure was counted");
    a.tick(Instant::now() + std::time::Duration::from_secs(120));
    pump(&mut a, |_| false);
    assert_eq!(lsp_label(&a), "fake_lsp abgestürzt (Sprachserver neu starten)");
    assert_eq!(recorded(&rec).matches("textDocument/didOpen").count(), 5, "no further start");
}

// ---- SF-R5: a panic in a Run window key was blamed on Run and killed the user's program ----

/// Keys and clicks of the Run window reach shared code (a place jump opens a file and moves the
/// caret). A panic there reset the whole Run part and killed the running program. Now only the
/// window's view is reset (focus back to the editor); the program goes on. Failures of the
/// background polling still stop it (qa7_softfail `a_failing_run_window_stops_its_program`).
#[cfg(feature = "run")]
#[test]
fn sf_r5_a_panic_in_a_run_window_key_keeps_the_program_running() {
    use myde::health::Part;
    let (d, mut a) = app("sf-r5");
    fs::write(d.join("s.sh"), "echo bereit\nsleep 30\n").unwrap();
    a.open(&d.join("s.sh"));
    key(&mut a, KeyCode::F(10), M::SHIFT);
    let end = Instant::now() + std::time::Duration::from_secs(20);
    while !a.run.console.text().contains("bereit") {
        assert!(Instant::now() < end, "never started: {:?}", a.status());
        std::thread::sleep(std::time::Duration::from_millis(5));
        tick(&mut a);
    }
    if !a.run_focused() {
        key(&mut a, KeyCode::Char('4'), M::ALT);
    }
    assert!(a.run_focused());
    let pid = a.run.console.pid().expect("the script runs");
    a.health.inject(Part::Run, 1);
    key(&mut a, KeyCode::Up, M::NONE);
    let status = a.status().unwrap_or_default().to_string();
    assert!(status.starts_with("Run-Fenster: interner Fehler"), "{status}");
    assert!(a.run.console.running(), "the program keeps running");
    assert_eq!(a.run.console.pid(), Some(pid));
    assert_eq!(a.run.phase, myde::run::Phase::Running);
    assert!(!a.run_focused(), "the keys went back to the editor");
    assert!(a.run.open, "the window stays");
    a.run.console.stop();
}

// ---- SF-R6: `[robust] isolate = false` at runtime left parts off and the emergency screen on ----

/// Switching soft fails off while running (config.toml saved in the editor) must not leave a part
/// switched off (nothing could switch it on again without isolation) or the emergency screen.
#[test]
fn sf_r6_isolate_false_at_runtime_switches_everything_on_again() {
    use myde::health::Part;
    let (d, mut a) = app("sf-r6");
    a.health.inject(Part::Tree, 3);
    for _ in 0..3 {
        tick(&mut a);
    }
    assert!(a.health.is_disabled(Part::Tree));
    emergency(&mut a);
    a.open(&d.join("config/config.toml"));
    key(&mut a, KeyCode::End, M::CONTROL);
    for line in ["[robust]", "isolate = false"] {
        key(&mut a, KeyCode::Enter, M::NONE);
        typed(&mut a, line);
    }
    key(&mut a, KeyCode::Char('s'), M::CONTROL);
    assert!(fs::read_to_string(d.join("config/config.toml")).unwrap().contains("isolate = false"));
    assert!(!a.config.robust.isolate, "applied: {:?}", a.status());
    assert!(!a.health.is_disabled(Part::Tree), "the tree is on again");
    assert!(!a.health.emergency(), "no emergency screen left");
}

// ---- SF-R7: health.rs mutations the tests did not notice ----

/// M6: the emergency screen tries a real frame only after an event, so a broken render costs at
/// most one panic (backtrace, crash.log entry) per key, not one per frame.
#[test]
fn sf_r7_the_emergency_screen_retries_only_after_an_event() {
    panic_hook();
    let (_d, mut a) = app("sf-r7-m6");
    emergency(&mut a);
    let before = panics();
    for _ in 0..3 {
        assert_eq!(screen(&mut a)[0], "myDE: Darstellungsfehler.");
    }
    assert_eq!(panics(), before, "no render tried without an event");
    key(&mut a, KeyCode::Right, M::NONE);
    screen(&mut a);
    screen(&mut a);
    assert_eq!(panics(), before + 1, "one try per event");
}

/// M9: „Komponenten neu starten“ gives a part switched off fresh state: the tree is read again and
/// shows a file made while it was off.
#[test]
fn sf_r7_restarting_components_reads_the_tree_again() {
    use myde::health::Part;
    let (d, mut a) = app("sf-r7-m9");
    a.health.inject(Part::Tree, 3);
    for _ in 0..3 {
        tick(&mut a);
    }
    assert!(a.health.is_disabled(Part::Tree));
    fs::write(d.join("neu.c"), "int neu;\n").unwrap();
    assert!(a.tree.tree.index_of(Path::new("neu.c")).is_none(), "read before the file was made");
    a.restart_components();
    assert!(!a.health.is_disabled(Part::Tree));
    assert!(a.tree.tree.index_of(Path::new("neu.c")).is_some(), "read again");
}

/// M12: the reset of the language server part really restarts the server: a new process gets the
/// open document again.
#[cfg(feature = "lsp")]
#[test]
fn sf_r7_the_lsp_reset_restarts_the_server() {
    use myde::health::Part;
    let d = tmp("sf-r7-m12", "");
    let rec = fake_lsp(&d, myde_lsp::serde_json::json!({}));
    let mut a = lsp_app(&d);
    assert!(pump(&mut a, |a| a.lsp.is_ready()));
    assert!(pump(&mut a, |_| recorded(&rec).matches("textDocument/didOpen").count() == 1));
    a.health.inject(Part::Lsp, 1);
    tick(&mut a);
    assert_eq!(a.health.failures(Part::Lsp), 1);
    tick(&mut a);
    assert!(pump(&mut a, |a| a.lsp.is_ready()));
    assert!(
        pump(&mut a, |_| recorded(&rec).matches("textDocument/didOpen").count() == 2),
        "a new server got the document: {}",
        recorded(&rec)
    );
}

// ---- SF-R8: the terminal reset saved everything, kept the focus without a shell, hid the error ----

/// The reset of a failing terminal went through Alt+F12's toggle: it saved all files as a side
/// effect, set the focus even when the new shell did not start, and the status said "neu
/// gestartet" over the start error.
#[cfg(feature = "terminal")]
#[test]
fn sf_r8_the_terminal_reset_neither_saves_nor_hides_a_failed_shell_start() {
    use myde::health::Part;
    let (d, mut a) = app("sf-r8");
    key(&mut a, KeyCode::F(12), M::ALT);
    assert!(a.terminal_focused());
    a.term.focused = false;
    key(&mut a, KeyCode::Home, M::CONTROL);
    typed(&mut a, "zz");
    a.term.focused = true;
    a.config.terminal.shell = vec!["/nonexistent/myde-qa7-shell".into()];
    a.health.inject(Part::Terminal, 1);
    tick(&mut a);
    let status = a.status().unwrap_or_default().to_string();
    assert!(status.starts_with("Terminal: interner Fehler"), "{status}");
    assert!(status.contains("/nonexistent/myde-qa7-shell"), "the start error stays visible: {status}");
    assert!(!a.terminal_focused() && !a.term.open, "no focus on a terminal without a shell");
    assert!(!saved_text(&d).starts_with("zz"), "the reset saves nothing");
    typed(&mut a, "y");
    assert!(a.docs[0].doc.rope().to_string().starts_with("zzy"), "keys go to the editor");
}

// ---- R2 regression: in Vim mode `:qa!` never confirmed the "nur im Speicher" warning ----

/// After the quit warning (saving failed), Vim users confirm with `:qa!`. The `:` closed the
/// warning and disarmed the quit, so `:qa!` warned again forever. A forcing quit typed right
/// after the warning confirms it; a plain `:qa`, Esc on the `:` line or any other key does not.
#[cfg(feature = "vim")]
#[test]
fn r2_vim_qa_bang_confirms_the_quit_warning() {
    use std::os::unix::fs::PermissionsExt;
    let ex = |a: &mut App, cmd: &str| {
        key(a, KeyCode::Char(':'), M::NONE);
        typed(a, cmd);
        key(a, KeyCode::Enter, M::NONE);
    };
    let (d, mut a) = app_with("r2-vim", "[editor]\nvim = true\n");
    typed(&mut a, "ix");
    key(&mut a, KeyCode::Esc, M::NONE);
    fs::set_permissions(d.join("main.c"), fs::Permissions::from_mode(0o444)).unwrap();
    fs::set_permissions(&d, fs::Permissions::from_mode(0o555)).unwrap();
    ex(&mut a, "qa");
    let warned = matches!(a.overlay, Overlay::Message(_)) && !a.should_exit();
    // A plain :qa right after the warning warns again.
    ex(&mut a, "qa");
    let plain_quits = a.should_exit();
    let warned_again = matches!(a.overlay, Overlay::Message(_));
    // `:` then Esc closes the line: no longer armed.
    key(&mut a, KeyCode::Char(':'), M::NONE);
    key(&mut a, KeyCode::Esc, M::NONE);
    ex(&mut a, "qa!");
    let bang_after_esc_quits = a.should_exit();
    // Right after the warning: `:qa!` quits.
    ex(&mut a, "qa!");
    let bang_quits = a.should_exit();
    fs::set_permissions(&d, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(warned && warned_again);
    assert!(!plain_quits, "a plain :qa does not confirm");
    assert!(!bang_after_esc_quits, "the warning was closed by Esc first");
    assert!(bang_quits, "`:qa!` right after the warning quits");
}

// ---- Child pipes: a leftover grandchild holding stdout kept the reader waiting ----

/// `f` on a thread; panics if it does not finish within `secs`.
fn within<T: Send + 'static>(secs: u64, f: impl FnOnce() -> T + Send + 'static) -> T {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(f());
    });
    match rx.recv_timeout(std::time::Duration::from_secs(secs)) {
        Ok(r) => r,
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => panic!("did not finish within {secs} s"),
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => panic!("the work panicked"),
    }
}

/// An executable script `name` in `d` with `body`.
fn script(d: &Path, name: &str, body: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let f = d.join(name);
    fs::write(&f, format!("#!/bin/sh\n{body}\n")).unwrap();
    fs::set_permissions(&f, fs::Permissions::from_mode(0o755)).unwrap();
    f
}

/// The formatter ends but leaves a child that holds its stdout. `sleep 30 &` dies with the
/// process group; `setsid sleep 30 &` escapes it and kept the reader (and the UI) waiting for 30 s.
/// Now the result comes at once: complete, or refused when the pipe is still held (a part of the
/// output must never replace the text).
#[test]
fn pipes_a_formatter_s_leftover_child_does_not_hold_the_result() {
    if !has("setsid") {
        return;
    }
    let d = tmp("pipe-format", "");
    let held = "ein Hintergrundprozess hält die Ausgabe offen – nichts geändert";
    let xml = "<?xml version='1.0'?>\n<replacements xml:space='preserve' incomplete_format='false'>\n</replacements>";
    for (name, leftover) in [("plain", "sleep 30 &"), ("session", "setsid sleep 30 &")] {
        let fmt = script(&d, &format!("fmt-{name}.sh"), &format!("cat\n{leftover}"));
        let (argv, dir) = (vec![fmt.display().to_string()], d.clone());
        let piped = within(8, move || myde::format::pipe(&argv, "int x;\n", &dir));
        let fmt = script(&d, &format!("cf-{name}.sh"), &format!("cat >/dev/null\necho \"{xml}\"\n{leftover}"));
        let (cmd, file) = (vec![fmt.display().to_string()], d.join("main.c"));
        let replacements = within(8, move || myde::format::run(&cmd, "--style=LLVM", &file, "int x;\n", None));
        if name == "plain" {
            assert_eq!(piped.as_deref(), Ok("int x;\n"));
            assert_eq!(replacements.map(|r| r.len()), Ok(0));
        } else {
            assert!(piped.as_ref().is_err_and(|e| e.ends_with(held)), "{piped:?}");
            assert!(replacements.as_ref().is_err_and(|e| e.ends_with(held)), "{:?}", replacements.err());
        }
    }
}

// ---- R9 minor: the find bar suppressed the "which program" list after a build ----

/// The find bar is no dialog (keys and clicks pass it): a make build with two programs ending
/// while it is open must still offer the "which program" list.
#[cfg(feature = "run")]
#[test]
fn r9_the_find_bar_does_not_hold_back_the_program_list() {
    if !has("make") || !has("gcc") {
        return;
    }
    let d = tmp("r9-find", "");
    fs::write(d.join("compile_flags.txt"), "-Wall\n").unwrap();
    fs::write(
        d.join("Makefile"),
        "all: prog_a prog_b\nprog_a: main.c\n\tgcc main.c -o prog_a\nprog_b: main.c\n\tgcc main.c -o prog_b\n",
    )
    .unwrap();
    let mut a = App::new(Options {
        files: vec![d.join("main.c")],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    key(&mut a, KeyCode::F(10), M::SHIFT);
    key(&mut a, KeyCode::Char('f'), M::CONTROL);
    assert!(matches!(a.overlay, Overlay::Find(_)));
    let end = Instant::now() + std::time::Duration::from_secs(30);
    while (a.run.phase != myde::run::Phase::Idle || a.run.console.running()) && Instant::now() < end {
        std::thread::sleep(std::time::Duration::from_millis(10));
        tick(&mut a);
    }
    assert!(d.join("prog_a").exists() && d.join("prog_b").exists(), "built: {}", a.run.console.text());
    assert!(matches!(&a.overlay, Overlay::Pick(_)), "the list is offered: {:?}", a.status());
}

// ---- Reads per frame: the Run window read Cargo.toml files on every frame ----

/// The places of a cargo build in a workspace below the project are relative to the workspace.
/// It was looked up (Cargo.toml files read) on every frame of the Run window; now once per
/// start, so the places stay what they were when the build ran.
#[cfg(feature = "run")]
#[test]
fn run_window_places_find_the_cargo_workspace_once_per_start() {
    if !has("cargo") {
        return;
    }
    let d = tmp("ws-once", "");
    let files = [
        ("rust/a/src/main.rs", "fn main() {\n    let _x: i32 = \"a\";\n}\n"),
        ("rust/Cargo.toml", "[workspace]\nmembers = [\"a\"]\nresolver = \"2\"\n"),
        ("rust/a/Cargo.toml", "[package]\nname = \"a\"\nversion = \"0.1.0\"\nedition = \"2021\"\n"),
    ];
    fs::create_dir_all(d.join(".git")).unwrap();
    for (f, text) in files {
        fs::create_dir_all(d.join(f).parent().unwrap()).unwrap();
        fs::write(d.join(f), text).unwrap();
    }
    let mut a = App::new(Options {
        files: vec![d.clone()],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    a.open(&d.join(files[0].0));
    key(&mut a, KeyCode::F(10), M::SHIFT);
    let end = Instant::now() + std::time::Duration::from_secs(60);
    while (a.run.phase != myde::run::Phase::Idle || a.run.console.running()) && Instant::now() < end {
        std::thread::sleep(std::time::Duration::from_millis(5));
        tick(&mut a);
    }
    let main = d.join("rust/a/src/main.rs");
    assert!(a.places().iter().any(|p| p.2 == main), "{}", a.run.console.text());
    // Not read again for the next frames.
    fs::write(d.join("rust/Cargo.toml"), "# weg\n").unwrap();
    assert!(a.places().iter().any(|p| p.2 == main), "{}", a.run.console.text());
}

// ---- Guard: soft fails and catch_unwind need panic = "unwind" ----

/// Soft fails (crate::health), `runtime::guarded` and the render fallback catch panics; with
/// `panic = "abort"` in a profile every panic would end myDE at once, without saving. No profile
/// of the workspace may switch to abort (unwind is also the default when the key is missing).
#[test]
fn every_build_profile_keeps_panic_unwind() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let manifest: toml::Table = toml::from_str(&fs::read_to_string(root.join("Cargo.toml")).unwrap()).unwrap();
    let profiles = manifest.get("profile").and_then(toml::Value::as_table).cloned().unwrap_or_default();
    assert_eq!(profiles["release"].get("panic").and_then(toml::Value::as_str), Some("unwind"), "stated for release");
    for (name, p) in &profiles {
        let panic = p.get("panic").and_then(toml::Value::as_str).unwrap_or("unwind");
        assert_eq!(panic, "unwind", "[profile.{name}]");
    }
    // Nor through flags for the compiler in the repository's cargo configuration.
    for f in [".cargo/config.toml", ".cargo/config"] {
        let text = fs::read_to_string(root.join(f)).unwrap_or_default();
        assert!(!text.contains("panic=abort") && !text.contains("panic = \"abort\""), "{f}");
    }
}

// ---- editorconfig: the glob budget was spent outermost first ----

/// All `.editorconfig` files of a path share one work budget for their section globs. It was
/// spent on the outermost file first, so a costly outer file (generated, broken) starved the
/// closest one, which has the last word. The closest file is matched first now.
#[test]
fn editorconfig_the_closest_file_gets_the_glob_budget_first() {
    let d = tmp("ec-budget", "");
    fs::create_dir_all(d.join("sub")).unwrap();
    let costly = format!("{}{}b]\nindent_size = 3\n[", "{a,b}".repeat(10), "*".repeat(900)).repeat(50) + "x";
    fs::write(d.join(".editorconfig"), format!("root = true\n[{costly}]\nindent_size = 3\n")).unwrap();
    fs::write(d.join("sub/.editorconfig"), "[*.c]\ntab_width = 5\n").unwrap();
    let file = d.join("sub").join(format!("{}.c", "a".repeat(40)));
    let props = within(5, move || myde::editorconfig::properties(&file));
    assert_eq!(props.get("tab_width").map(String::as_str), Some("5"), "{props:?}");
}
