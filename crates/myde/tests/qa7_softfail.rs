//! Soft fails (crate::health): a component that panics is reset, after repeated failures switched
//! off, and a render that keeps panicking leaves an emergency screen; editing, saving and quitting
//! keep working. Failures are injected with `Health::inject*`.

use myde::app::{App, Options};
use myde::health::{Part, RenderFault};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers as M};
use std::fs;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::time::{Duration, Instant};

fn tmp(name: &str, config: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-qa7-softfail-{name}-{}-{nanos}", std::process::id()));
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

fn status(a: &App) -> String {
    a.status().unwrap_or_default().to_string()
}

fn saved_text(d: &std::path::Path) -> String {
    fs::read_to_string(d.join("main.c")).unwrap()
}

/// Types at the start of the file and saves with Ctrl+S: the file on disk gets it.
fn edit_and_save(a: &mut App, d: &std::path::Path, mark: &str) {
    key(a, KeyCode::Home, M::CONTROL);
    typed(a, mark);
    key(a, KeyCode::Char('s'), M::CONTROL);
    assert!(saved_text(d).starts_with(mark), "Ctrl+S saved {mark:?}: {:?} / {}", saved_text(d), status(a));
}

#[test]
fn one_failure_resets_the_part_and_names_it() {
    let (d, mut a) = app("one");
    key(&mut a, KeyCode::Char('1'), M::ALT);
    assert!(a.tree.focused);
    a.health.inject(Part::Tree, 1);
    tick(&mut a);
    let s = status(&a);
    assert!(s.starts_with("Projektbaum: interner Fehler – neu gestartet, Details in "), "{s}");
    assert!(s.contains("crash.log"), "{s}");
    assert_eq!(a.health.failures(Part::Tree), 1);
    assert!(!a.health.is_disabled(Part::Tree));
    // The tree was read anew and keeps working; the rest too.
    assert!(!a.tree.tree.rows.is_empty());
    key(&mut a, KeyCode::Down, M::NONE);
    key(&mut a, KeyCode::Esc, M::NONE);
    edit_and_save(&mut a, &d, "eins");
}

#[test]
fn a_panic_in_a_focused_window_s_keys_belongs_to_it() {
    let (_d, mut a) = app("keys");
    key(&mut a, KeyCode::Char('1'), M::ALT);
    assert!(a.tree.focused);
    let before = a.docs[0].doc.rope().to_string();
    a.health.inject(Part::Tree, 1);
    key(&mut a, KeyCode::Char('x'), M::NONE);
    assert!(status(&a).starts_with("Projektbaum: interner Fehler"), "{}", status(&a));
    assert_eq!(a.docs[0].doc.rope().to_string(), before, "the key was used up, not typed");
}

#[test]
fn three_failures_switch_the_part_off_and_the_restart_action_brings_it_back() {
    let (d, mut a) = app("three");
    key(&mut a, KeyCode::Char('1'), M::ALT);
    a.health.inject(Part::Tree, 3);
    for _ in 0..3 {
        tick(&mut a);
    }
    assert!(a.health.is_disabled(Part::Tree));
    let s = status(&a);
    assert!(
        s.starts_with("Projektbaum ist nach wiederholten internen Fehlern abgeschaltet – der Rest läuft weiter."),
        "{s}"
    );
    assert!(s.contains("„Komponenten neu starten“"), "{s}");
    assert!(!a.tree.open && !a.tree.focused, "window closed, keys back in the editor");
    // Opening it again only says why.
    key(&mut a, KeyCode::Char('1'), M::ALT);
    assert!(!a.tree.open);
    assert!(status(&a).contains("abgeschaltet"), "{}", status(&a));
    // Its tick is skipped; the marker stays in the status bar (after the next key the message is gone).
    tick(&mut a);
    key(&mut a, KeyCode::Right, M::NONE);
    let rows = screen(&mut a);
    assert!(rows.last().unwrap().contains("⚠ Projektbaum aus"), "{rows:?}");
    edit_and_save(&mut a, &d, "drei");
    // Ctrl+Shift+A „Komponenten neu starten“.
    assert!(myde::actions::dispatch(&mut a, "myDE.RestartComponents"));
    assert!(!a.health.is_disabled(Part::Tree));
    assert_eq!(a.health.failures(Part::Tree), 0);
    assert_eq!(status(&a), "Wieder eingeschaltet: Projektbaum");
    key(&mut a, KeyCode::Right, M::NONE);
    assert!(!screen(&mut a).last().unwrap().contains('⚠'));
    key(&mut a, KeyCode::Char('1'), M::ALT);
    assert!(a.tree.open && a.tree.focused);
    assert!(myde::actions::dispatch(&mut a, "myDE.RestartComponents"));
    assert_eq!(status(&a), "Alle Komponenten laufen");
}

#[test]
fn failures_further_apart_than_the_window_do_not_add_up() {
    let (_d, mut a) = app_with("window", "[robust]\nwindow_secs = 1\n");
    for _ in 0..2 {
        a.health.inject(Part::Tree, 1);
        tick(&mut a);
    }
    assert_eq!(a.health.failures(Part::Tree), 2);
    std::thread::sleep(Duration::from_millis(1100));
    a.health.inject(Part::Tree, 1);
    tick(&mut a);
    assert_eq!(a.health.failures(Part::Tree), 1, "the old ones expired");
    assert!(!a.health.is_disabled(Part::Tree));
}

#[test]
fn a_reset_that_panics_never_escapes() {
    let (d, mut a) = app("reset");
    a.health.inject(Part::Tree, 1);
    a.health.inject_reset(Part::Tree, 10);
    let out = catch_unwind(AssertUnwindSafe(|| tick(&mut a)));
    assert!(out.is_ok(), "the panic of the reset stayed inside");
    assert!(a.health.is_disabled(Part::Tree), "each failed reset counts");
    assert!(catch_unwind(AssertUnwindSafe(|| tick(&mut a))).is_ok());
    edit_and_save(&mut a, &d, "reset");
}

#[test]
fn a_failing_language_server_part_does_not_stop_autosave() {
    let (d, mut a) = app("autosave");
    typed(&mut a, "auto");
    a.health.inject(Part::Lsp, 1);
    a.tick(Instant::now() + Duration::from_secs(5));
    assert!(saved_text(&d).starts_with("auto"), "autosave ran after the failed part: {}", status(&a));
    assert_eq!(a.health.failures(Part::Lsp), 1);
}

/// The language server hears of a save inside the save itself: a panic there stays in its part,
/// and the other tabs are still saved.
#[test]
fn a_failing_language_server_part_during_a_save_does_not_stop_saving() {
    let (d, mut a) = app("save");
    fs::write(d.join("zwei.c"), "int zwei;\n").unwrap();
    a.open(&d.join("zwei.c"));
    typed(&mut a, "b");
    a.active = 0;
    typed(&mut a, "a");
    a.health.inject(Part::Lsp, 1);
    assert!(a.save_all(), "{}", status(&a));
    assert_eq!(a.health.failures(Part::Lsp), 1);
    assert!(saved_text(&d).starts_with('a'));
    assert!(fs::read_to_string(d.join("zwei.c")).unwrap().starts_with('b'));
}

/// Answering the compile_flags.txt question restarts the language server: a panic there stays in
/// its part, and the build still runs.
#[cfg(feature = "run")]
#[test]
fn a_failing_language_server_part_after_creating_compile_flags_does_not_stop_the_build() {
    let (d, mut a) = app("flags");
    key(&mut a, KeyCode::F(10), M::SHIFT);
    a.health.inject(Part::Lsp, 1);
    a.handle_event(Event::Key(KeyEvent::new(KeyCode::Enter, M::NONE)));
    assert_eq!(a.health.failures(Part::Lsp), 1, "{}", status(&a));
    assert!(d.join("compile_flags.txt").is_file());
    assert_ne!(a.run.phase, myde::run::Phase::Idle, "the build started");
}

#[test]
fn every_part_survives_its_failures_and_the_next_normal_events_work() {
    // Keys of everyday use, including the tool windows of every part.
    let keys: &[(KeyCode, M)] = &[
        (KeyCode::Char('a'), M::NONE),
        (KeyCode::Enter, M::NONE),
        (KeyCode::Backspace, M::NONE),
        (KeyCode::Left, M::NONE),
        (KeyCode::Down, M::SHIFT),
        (KeyCode::Char('z'), M::CONTROL),
        (KeyCode::Esc, M::NONE),
        (KeyCode::Char('1'), M::ALT),
        (KeyCode::Char('2'), M::ALT),
        (KeyCode::Char('4'), M::ALT),
        (KeyCode::Char('5'), M::ALT),
        (KeyCode::Char('6'), M::ALT),
        (KeyCode::F(12), M::ALT),
        (KeyCode::Char('f'), M::CONTROL | M::SHIFT),
        (KeyCode::Tab, M::NONE),
        (KeyCode::Char('x'), M::NONE),
    ];
    for part in Part::ALL {
        let (d, mut a) = app(&format!("fuzz-{part:?}"));
        let mut seed = 0x2545_f491_u32 ^ part as u32;
        for round in 0..4 {
            a.health.inject(part, 1);
            for _ in 0..12 {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                let (code, mods) = keys[(seed >> 16) as usize % keys.len()];
                let step = catch_unwind(AssertUnwindSafe(|| {
                    key(&mut a, code, mods);
                    tick(&mut a);
                    screen(&mut a);
                }));
                assert!(step.is_ok(), "{part:?}, round {round}: {code:?} {mods:?} panicked");
            }
        }
        // Whatever is on or off now: back to the editor, edit and save.
        for _ in 0..3 {
            key(&mut a, KeyCode::Esc, M::NONE);
        }
        a.tree.focused = false;
        a.notes.focused = false;
        a.term.focused = false;
        a.run.focused = false;
        a.debug.focused = false;
        a.problems = None;
        edit_and_save(&mut a, &d, "fuzz");
    }
}

#[test]
fn a_render_that_always_panics_leaves_an_emergency_screen_where_save_and_quit_work() {
    let (d, mut a) = app("emergency");
    a.health.inject_render(Some(RenderFault::Frames(u32::MAX)));
    // First failed frame: empty, like before.
    let first = screen(&mut a);
    assert!(first.iter().all(|r| r.is_empty()), "{first:?}");
    assert!(status(&a).starts_with("Darstellungsfehler"), "{}", status(&a));
    assert!(!a.health.emergency());
    // Second one in a row: windows closed, still failing → emergency screen.
    let rows = screen(&mut a);
    assert!(a.health.emergency());
    assert_eq!(rows[0], "myDE: Darstellungsfehler.");
    assert!(rows[1].contains("speichert alles") && rows[1].contains("beendet"), "{rows:?}");
    let details = rows[2..].iter().take_while(|r| !r.is_empty()).cloned().collect::<String>();
    assert!(details.starts_with("Details in ") && details.ends_with("/state/crash.log"), "{rows:?}");
    assert!(!a.tree.open, "the windows were closed on the way");
    // Keys keep working; the screen shows the status.
    key(&mut a, KeyCode::Home, M::CONTROL);
    typed(&mut a, "notfall");
    key(&mut a, KeyCode::Char('s'), M::CONTROL);
    assert!(saved_text(&d).starts_with("notfall"));
    let rows = screen(&mut a);
    assert_eq!(rows[0], "myDE: Darstellungsfehler.");
    // Without an event the emergency screen stays without trying again.
    assert_eq!(screen(&mut a)[0], "myDE: Darstellungsfehler.");
    // The render works again: the next event brings the normal screen back.
    a.health.inject_render(None);
    key(&mut a, KeyCode::Right, M::NONE);
    let rows = screen(&mut a);
    assert!(!a.health.emergency());
    assert!(rows.iter().any(|r| r.contains("notfallint main")), "{rows:?}");
    // Quitting from the emergency screen.
    a.health.inject_render(Some(RenderFault::Frames(u32::MAX)));
    screen(&mut a);
    screen(&mut a);
    assert!(a.health.emergency());
    key(&mut a, KeyCode::Char('q'), M::CONTROL | M::SHIFT);
    assert!(a.should_exit(), "{}", status(&a));
}

#[test]
fn the_emergency_screen_shows_the_quit_warning_instead_of_closing_it() {
    let (d, mut a) = app("emergency-warning");
    a.health.inject_render(Some(RenderFault::Frames(u32::MAX)));
    screen(&mut a);
    screen(&mut a);
    assert!(a.health.emergency());
    typed(&mut a, "x");
    // Saving fails (folder write-protected): the warning must be seen, not closed away.
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(&d, fs::Permissions::from_mode(0o555)).unwrap();
    fs::set_permissions(d.join("main.c"), fs::Permissions::from_mode(0o444)).unwrap();
    key(&mut a, KeyCode::Char('q'), M::CONTROL | M::SHIFT);
    let rows = screen(&mut a);
    fs::set_permissions(&d, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(!a.should_exit());
    assert!(matches!(a.overlay, myde::overlay::Overlay::Message(_)), "the warning stays open");
    assert!(rows.iter().any(|r| r.contains("trotzdem beenden")), "{rows:?}");
    key(&mut a, KeyCode::Char('q'), M::CONTROL | M::SHIFT);
    assert!(a.should_exit());
}

#[test]
fn switched_off_notes_leave_the_notes_panel_alone() {
    let (_d, mut a) = app_with("notes-panel", "[robust]\nmax_failures = 1\n");
    a.health.inject(Part::Notes, 1);
    tick(&mut a);
    assert!(a.health.is_disabled(Part::Notes));
    for id in ["ResizeToolWindowLeft", "ActivateFindToolWindow"] {
        a.set_status("-");
        myde::actions::dispatch(&mut a, id);
        assert!(!status(&a).contains("abgeschaltet"), "{id}: {}", status(&a));
    }
}

#[test]
fn a_window_that_breaks_the_render_is_closed_and_counted() {
    let (d, mut a) = app("window-render");
    key(&mut a, KeyCode::Char('1'), M::ALT);
    assert!(a.tree.open);
    a.health.inject_render(Some(RenderFault::WhileOpen(Part::Tree)));
    screen(&mut a);
    let rows = screen(&mut a);
    assert!(!a.health.emergency());
    assert!(!a.tree.open, "the tree was closed");
    assert!(rows.iter().any(|r| r.contains("int main")), "the editor is drawn: {rows:?}");
    assert_eq!(a.health.failures(Part::Tree), 1);
    assert!(status(&a).starts_with("Projektbaum: interner Fehler"), "{}", status(&a));
    // Opened again it breaks again: the third time it is switched off.
    for _ in 0..2 {
        key(&mut a, KeyCode::Char('1'), M::ALT);
        screen(&mut a);
        screen(&mut a);
    }
    assert!(a.health.is_disabled(Part::Tree));
    key(&mut a, KeyCode::Right, M::NONE);
    assert!(screen(&mut a).last().unwrap().contains("⚠ Projektbaum aus"));
    edit_and_save(&mut a, &d, "fenster");
}

#[test]
fn a_single_render_panic_is_only_reported() {
    let (_d, mut a) = app("render-once");
    a.health.inject_render(Some(RenderFault::Frames(1)));
    screen(&mut a);
    let rows = screen(&mut a);
    assert!(rows.iter().any(|r| r.contains("int main")), "{rows:?}");
    assert!(!a.health.emergency());
}

#[test]
fn isolate_false_keeps_the_old_behaviour() {
    let (_d, mut a) = app_with("off", "[robust]\nisolate = false\n");
    a.health.inject(Part::Tree, 1);
    let out = catch_unwind(AssertUnwindSafe(|| a.tick(Instant::now())));
    assert!(out.is_err(), "the panic goes on to runtime::guarded");
    assert_eq!(a.health.failures(Part::Tree), 0);
    // Rendering: reported, never an emergency screen or closed windows.
    a.health.inject_render(Some(RenderFault::Frames(u32::MAX)));
    for _ in 0..3 {
        screen(&mut a);
    }
    assert!(!a.health.emergency());
    assert!(status(&a).starts_with("Darstellungsfehler"));
}

#[test]
fn max_failures_from_config_and_odd_values_fall_back_with_a_message() {
    let (_d, mut a) = app_with("one-strike", "[robust]\nmax_failures = 1\n");
    a.health.inject(Part::Tree, 1);
    tick(&mut a);
    assert!(a.health.is_disabled(Part::Tree));
    let (_d, mut a) = app_with("odd", "[robust]\nmax_failures = 0\nwindow_secs = -5\n");
    let s = status(&a);
    assert!(s.contains("[robust] max_failures = 0 geht nicht (1 bis 100) – Standard gilt"), "{s}");
    assert!(s.contains("[robust] window_secs = -5 geht nicht"), "{s}");
    a.health.inject(Part::Tree, 2);
    tick(&mut a);
    tick(&mut a);
    assert!(!a.health.is_disabled(Part::Tree), "the default 3 applies");
    tick(&mut a);
    a.health.inject(Part::Tree, 1);
    tick(&mut a);
    assert!(a.health.is_disabled(Part::Tree));
}

#[cfg(feature = "terminal")]
#[test]
fn a_failing_terminal_is_restarted_then_switched_off() {
    let (d, mut a) = app("terminal");
    key(&mut a, KeyCode::F(12), M::ALT);
    assert!(a.terminal_focused());
    let old = a.term.console.as_ref().and_then(|c| c.pid()).expect("shell");
    a.health.inject(Part::Terminal, 1);
    tick(&mut a);
    assert!(status(&a).starts_with("Terminal: interner Fehler – neu gestartet"), "{}", status(&a));
    // A new shell at once, still focused: keys typed on never land in the file.
    let new = a.term.console.as_ref().and_then(|c| c.pid()).expect("a new shell");
    assert_ne!(old, new);
    assert!(a.terminal_focused());
    assert!(!std::path::Path::new(&format!("/proc/{old}")).exists(), "the old shell was reaped");
    let before = a.docs[0].doc.rope().to_string();
    typed(&mut a, "echo x");
    assert_eq!(a.docs[0].doc.rope().to_string(), before);
    // Two more failures in its tick switch it off.
    for _ in 0..2 {
        a.health.inject(Part::Terminal, 1);
        tick(&mut a);
    }
    assert!(a.health.is_disabled(Part::Terminal));
    assert!(!a.term.open && !a.terminal_focused() && a.term.console.is_none());
    key(&mut a, KeyCode::F(12), M::ALT);
    assert!(!a.term.open);
    assert!(status(&a).starts_with("Terminal ist nach wiederholten internen Fehlern abgeschaltet"), "{}", status(&a));
    // Keys go to the editor.
    edit_and_save(&mut a, &d, "term");
    key(&mut a, KeyCode::Right, M::NONE);
    assert!(screen(&mut a).last().unwrap().contains("⚠ Terminal aus"));
    myde::actions::dispatch(&mut a, "myDE.RestartComponents");
    key(&mut a, KeyCode::F(12), M::ALT);
    assert!(a.terminal_focused() && a.term.console.is_some());
}

#[cfg(all(feature = "run", feature = "lang-shell"))]
#[test]
fn a_failing_run_window_stops_its_program() {
    let (d, mut a) = app("run");
    fs::write(d.join("s.sh"), "echo bereit\nsleep 30\n").unwrap();
    a.open(&d.join("s.sh"));
    key(&mut a, KeyCode::F(10), M::SHIFT);
    let end = Instant::now() + Duration::from_secs(20);
    while !a.run.console.text().contains("bereit") {
        assert!(Instant::now() < end, "never started: {:?}", status(&a));
        std::thread::sleep(Duration::from_millis(5));
        tick(&mut a);
    }
    let pid = a.run.console.pid().expect("the script runs");
    a.health.inject(Part::Run, 1);
    tick(&mut a);
    assert!(status(&a).starts_with("Run-Fenster: interner Fehler"), "{}", status(&a));
    assert_eq!(a.run.phase, myde::run::Phase::Idle);
    assert!(!a.run.console.running());
    assert!(!std::path::Path::new(&format!("/proc/{pid}")).exists(), "stopped and reaped, no zombie");
}

#[cfg(feature = "lsp")]
#[test]
fn a_switched_off_language_server_blocks_its_actions_but_not_typing() {
    let (d, mut a) = app_with("lsp", "[robust]\nmax_failures = 1\n");
    a.health.inject(Part::Lsp, 1);
    tick(&mut a);
    assert!(a.health.is_disabled(Part::Lsp));
    assert!(myde::actions::dispatch(&mut a, "GotoDeclaration"));
    assert!(status(&a).starts_with("Sprachserver ist nach wiederholten internen Fehlern abgeschaltet"));
    typed(&mut a, "abc");
    tick(&mut a);
    edit_and_save(&mut a, &d, "lsp");
}
