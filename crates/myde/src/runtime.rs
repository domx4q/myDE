//! Terminal setup, event loop, panic safety and signals.

use crate::app::{App, Options, now_ms};
use myde_tui::termcolor::TermColors;
use ratatui::backend::CrosstermBackend;
use ratatui::crossterm::cursor::{SetCursorStyle, Show};
use ratatui::crossterm::event::{
    self, DisableBracketedPaste, DisableFocusChange, DisableMouseCapture, EnableBracketedPaste, EnableFocusChange,
    EnableMouseCapture, KeyboardEnhancementFlags, PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags,
};
use ratatui::crossterm::execute;
use ratatui::crossterm::terminal::{self, EnterAlternateScreen, LeaveAlternateScreen};
use ratatui::{Frame, Terminal};
use std::ffi::OsString;
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

enum Msg {
    Term(event::Event),
    Wake,
    /// The terminal input is gone for good (see `read_input`).
    InputGone,
}

/// Reads terminal events until the app is gone. Reading that keeps failing, or a panic in the
/// terminal's input parser (crossterm keeps the bad bytes and fails on them again), ends with
/// `Msg::InputGone`: without input the app would run on deaf, unable to be quit.
fn read_input(mut read: impl FnMut() -> io::Result<event::Event>, tx: &mpsc::Sender<Msg>) {
    let mut errors = 0;
    let gone = panic::catch_unwind(AssertUnwindSafe(|| {
        loop {
            match read() {
                Ok(ev) => {
                    errors = 0;
                    if tx.send(Msg::Term(ev)).is_err() {
                        return false;
                    }
                }
                Err(_) if errors < 20 => {
                    errors += 1;
                    std::thread::sleep(Duration::from_millis(50));
                }
                Err(_) => return true,
            }
        }
    }));
    if gone.unwrap_or(true) {
        let _ = tx.send(Msg::InputGone);
    }
}

/// Restores the terminal on every exit path, including panics that unwind out of `run`.
struct TerminalGuard {
    kitty: bool,
}

impl TerminalGuard {
    fn enter() -> io::Result<Self> {
        terminal::enable_raw_mode().map_err(|e| {
            io::Error::other(format!(
                "braucht ein Terminal ({e}) – dort starten, oder myde-gui für ein eigenes Fenster"
            ))
        })?;
        // From here on the guard restores the terminal, also when a step below fails.
        let mut guard = Self { kitty: false };
        let kitty = terminal::supports_keyboard_enhancement().unwrap_or(false);
        let mut out = io::stdout();
        execute!(
            out,
            EnterAlternateScreen,
            EnableMouseCapture,
            EnableBracketedPaste,
            EnableFocusChange,
            SetCursorStyle::SteadyBar
        )?;
        if kitty {
            execute!(
                out,
                PushKeyboardEnhancementFlags(
                    KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES
                        | KeyboardEnhancementFlags::REPORT_ALTERNATE_KEYS
                        // Lone Shift presses for Double-Shift (Spec 7.1); checked in kitty with a German layout.
                        | KeyboardEnhancementFlags::REPORT_EVENT_TYPES
                        | KeyboardEnhancementFlags::REPORT_ALL_KEYS_AS_ESCAPE_CODES
                )
            )?;
            guard.kitty = true;
        }
        Ok(guard)
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let mut out = io::stdout();
        if self.kitty {
            let _ = execute!(out, PopKeyboardEnhancementFlags);
        }
        let _ = execute!(
            out,
            SetCursorStyle::DefaultUserShape,
            DisableFocusChange,
            DisableBracketedPaste,
            DisableMouseCapture,
            LeaveAlternateScreen,
            Show
        );
        let _ = terminal::disable_raw_mode();
        let _ = out.flush();
    }
}

/// Writes panics with a backtrace to `log` (crash.log); also used by `myde-gui`.
pub fn install_panic_hook(log: PathBuf) {
    panic::set_hook(Box::new(move |info| {
        let bt = std::backtrace::Backtrace::force_capture();
        write_crash(&log, &format!("[{}] {info}\n{bt}\n", now_ms()));
    }));
}

/// Appends a panic report to `log`. Repeated panics (a hostile program output) never fill the
/// disk: past 1 MB the log becomes crash.log.old, the newest panics stay.
fn write_crash(log: &Path, report: &str) {
    // Threads panicking at once: without the lock both could rotate, and the second rename
    // would put the first one's fresh report over the old log.
    static LOCK: Mutex<()> = Mutex::new(());
    let _one = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(dir) = log.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if std::fs::metadata(log).is_ok_and(|m| m.len() > 1 << 20) {
        let _ = std::fs::rename(log, log.with_extension("log.old"));
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).mode(0o600).open(log) {
        let _ = writeln!(f, "{report}");
    }
}

/// Runs `f`; a panic becomes a status message instead of a crash (state stays intact).
pub fn guarded(app: &mut App, f: impl FnOnce(&mut App)) {
    if panic::catch_unwind(AssertUnwindSafe(|| f(app))).is_err() {
        let log = app.crash_log.display().to_string();
        app.set_error(format!("Interner Fehler – Zustand erhalten, Details in {log}"));
    }
}

/// `App::force_quit` that never unwinds and always ends the loop. A panic part-way (in its
/// `after_event`, say) would otherwise exit with code 101 before the tabs and journals are saved:
/// then those are saved on their own, each step guarded.
fn force_quit_guarded(app: &mut App) {
    guarded(app, App::force_quit);
    if !app.should_exit() {
        guarded(app, |a| {
            a.save_all();
        });
        guarded(app, |a| {
            for dv in &mut a.docs {
                if let Some(j) = &mut dv.journal {
                    let _ = j.sync();
                }
            }
        });
        app.quit = true;
    }
}

/// A command line split at the first `--`, which ends the options: before it options and files,
/// after it only files (also `-v` or `--check`). For myde and myde-gui.
pub fn split_at_dashes(mut args: Vec<OsString>) -> (Vec<OsString>, Vec<OsString>) {
    let after = args.iter().position(|a| a == "--").map(|i| args.split_off(i).split_off(1));
    (args, after.unwrap_or_default())
}

/// The files to open from both parts of `split_at_dashes` once the options are answered. Err for
/// a missing folder (`gibtsnicht/`), which would open as a new file without the slash.
pub fn files_to_open(before: Vec<OsString>, after: Vec<OsString>) -> Result<Vec<PathBuf>, String> {
    let files: Vec<PathBuf> = before.into_iter().chain(after).map(PathBuf::from).collect();
    match files.iter().find(|f| f.as_os_str().as_encoded_bytes().ends_with(b"/") && !f.exists()) {
        Some(f) => Err(format!("{}: Ordner gibt es nicht", f.display())),
        None => Ok(files),
    }
}

pub fn run(opts: Options) -> io::Result<()> {
    let mut app = App::new(opts);
    install_panic_hook(app.crash_log.clone());
    #[cfg(feature = "media")]
    crate::media::sweep_stale(&std::env::temp_dir());
    let stop = Arc::new(AtomicBool::new(false));
    // In raw mode Ctrl+C and Ctrl+\ arrive as keys; SIGINT/SIGQUIT only come from outside
    // (`kill -INT`, a closing session manager) and must save like SIGTERM, not kill unsaved.
    for sig in [
        signal_hook::consts::SIGTERM,
        signal_hook::consts::SIGHUP,
        signal_hook::consts::SIGINT,
        signal_hook::consts::SIGQUIT,
    ] {
        signal_hook::flag::register(sig, Arc::clone(&stop))?;
    }
    let guard = TerminalGuard::enter()?;
    if !guard.kitty {
        app.use_legacy_keys();
    }
    app.graphics =
        std::env::var("TERM").is_ok_and(|t| t == "xterm-kitty") || std::env::var_os("KITTY_WINDOW_ID").is_some();
    let colors = TermColors::detect(guard.kitty, |name| std::env::var(name).ok());
    let mut term = Terminal::new(CrosstermBackend::new(io::stdout()))?;
    let (tx, rx) = mpsc::channel();
    let wake_tx = tx.clone();
    app.lsp.set_waker(Arc::new(move || {
        let _ = wake_tx.send(Msg::Wake);
    }));
    let wake_tx2 = tx.clone();
    app.waker = Some(Arc::new(move || {
        let _ = wake_tx2.send(Msg::Wake);
    }));
    std::thread::spawn(move || read_input(event::read, &tx));
    let mut input_gone = false;
    loop {
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(msg) => {
                for msg in std::iter::once(msg).chain(std::iter::from_fn(|| rx.try_recv().ok())) {
                    match msg {
                        Msg::Term(ev) => {
                            guarded(&mut app, |a| a.handle_event(ev));
                            guarded(&mut app, App::after_event);
                        }
                        // Like a closed terminal: everything saved, then out.
                        Msg::InputGone => {
                            input_gone = true;
                            force_quit_guarded(&mut app);
                        }
                        Msg::Wake => {}
                    }
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => force_quit_guarded(&mut app),
        }
        if stop.load(Ordering::Relaxed) {
            force_quit_guarded(&mut app);
        }
        guarded(&mut app, |a| {
            a.isolate(crate::health::Part::Lsp, App::poll_lsp);
        });
        guarded(&mut app, |a| a.tick(Instant::now()));
        guarded(&mut app, App::after_event);
        if app.should_exit() {
            break;
        }
        let draw = |f: &mut Frame| {
            app.render_safe(f);
            colors.adapt(f.buffer_mut());
        };
        match panic::catch_unwind(AssertUnwindSafe(|| term.draw(draw).map(|_| ()))) {
            #[cfg(feature = "media")]
            Ok(Ok(())) => {
                let mut update = None;
                guarded(&mut app, |a| update = a.graphics_update());
                if let Some(bytes) = update {
                    let mut out = io::stdout();
                    let _ = out.write_all(&bytes).and_then(|()| out.flush());
                }
            }
            #[cfg(not(feature = "media"))]
            Ok(Ok(())) => {}
            Ok(Err(e)) => {
                force_quit_guarded(&mut app);
                #[cfg(feature = "media")]
                crate::media::cleanup();
                return Err(e);
            }
            Err(_) => {
                app.set_error("Darstellungsfehler – Details im crash.log");
                let _ = term.clear();
                #[cfg(feature = "media")]
                if let Some(bytes) = app.screen_cleared() {
                    let mut out = io::stdout();
                    let _ = out.write_all(&bytes).and_then(|()| out.flush());
                }
            }
        }
    }
    if app.image_shown.is_some() {
        let mut out = io::stdout();
        let _ = out.write_all(&myde_tui::graphics::kitty_delete()).and_then(|()| out.flush());
    }
    drop(term);
    drop(guard);
    #[cfg(feature = "media")]
    crate::media::cleanup();
    if input_gone {
        return Err(io::Error::other("Terminaleingabe nicht mehr lesbar – alles gespeichert, myDE beendet"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};

    #[test]
    fn a_full_crash_log_is_rotated_instead_of_growing() {
        let d = std::env::temp_dir().join(format!("myde-crashlog-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let log = d.join("crash.log");
        std::fs::write(&log, vec![b'x'; (1 << 20) + 1]).unwrap();
        let old = panic::take_hook();
        install_panic_hook(log.clone());
        let _ = panic::catch_unwind(|| panic!("boom"));
        panic::set_hook(old);
        assert!(std::fs::metadata(&log).unwrap().len() < 1 << 20, "the log starts anew");
        assert!(std::fs::read_to_string(&log).unwrap().contains("boom"), "the newest panic is kept");
        assert_eq!(std::fs::metadata(log.with_extension("log.old")).unwrap().len(), (1 << 20) + 1);
        std::fs::remove_dir_all(&d).unwrap();
    }

    fn key() -> io::Result<Event> {
        Ok(Event::Key(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE)))
    }

    #[test]
    fn input_that_breaks_never_leaves_the_app_deaf() {
        // The parser panics after one key (crossterm's mouse parse in a debug build).
        let (tx, rx) = mpsc::channel();
        let mut n = 0;
        read_input(
            || {
                n += 1;
                if n > 1 { panic!("attempt to subtract with overflow") } else { key() }
            },
            &tx,
        );
        assert!(matches!(rx.try_recv(), Ok(Msg::Term(_))));
        assert!(matches!(rx.try_recv(), Ok(Msg::InputGone)));
        // A passing error is read over; one that stays ends the input.
        let (tx, rx) = mpsc::channel();
        let mut n = 0;
        read_input(
            || {
                n += 1;
                match n {
                    1 => Err(io::Error::other("EINTR")),
                    2 => key(),
                    _ => Err(io::Error::other("EIO")),
                }
            },
            &tx,
        );
        assert!(matches!(rx.try_recv(), Ok(Msg::Term(_))));
        assert!(matches!(rx.try_recv(), Ok(Msg::InputGone)));
        assert!(n > 20);
        // The app gone: the reader just stops.
        let (tx, rx) = mpsc::channel::<Msg>();
        drop(rx);
        read_input(key, &tx);
    }

    #[test]
    fn a_panic_in_force_quit_still_saves_and_ends_the_loop() {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let d = std::env::temp_dir().join(format!("myde-force-quit-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(d.join("config")).unwrap();
        // Without isolation the injected failure unwinds out of `after_event` in `force_quit`.
        std::fs::write(d.join("config/config.toml"), "[lsp]\ncommand = []\n[robust]\nisolate = false\n").unwrap();
        std::fs::write(d.join("main.c"), "int main;\n").unwrap();
        let mut app = App::new(Options {
            files: vec![d.join("main.c")],
            state_dir: d.join("state"),
            config_dir: d.join("config"),
            system_clipboard: false,
        });
        app.handle_event(Event::Key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE)));
        app.health.inject(crate::health::Part::Lsp, 1);
        force_quit_guarded(&mut app);
        assert!(app.should_exit(), "the loop ends");
        assert!(std::fs::read_to_string(d.join("main.c")).unwrap().starts_with('x'), "the tab was saved");
        std::fs::remove_dir_all(&d).unwrap();
    }
}

#[cfg(test)]
mod qa_tests {
    use super::*;

    #[test]
    fn panics_of_several_threads_at_once_rotate_the_log_once() {
        for round in 0..20 {
            let d = std::env::temp_dir().join(format!("myde-crashlog-race-{}-{round}", std::process::id()));
            std::fs::create_dir_all(&d).unwrap();
            let log = d.join("crash.log");
            std::fs::write(&log, vec![b'x'; (1 << 20) + 1]).unwrap();
            let barrier = Arc::new(std::sync::Barrier::new(8));
            let threads: Vec<_> = (0..8)
                .map(|i| {
                    let (log, barrier) = (log.clone(), Arc::clone(&barrier));
                    std::thread::spawn(move || {
                        barrier.wait();
                        write_crash(&log, &format!("bericht-{i}"));
                    })
                })
                .collect();
            for t in threads {
                t.join().unwrap();
            }
            let text = std::fs::read_to_string(&log).unwrap();
            assert!((0..8).all(|i| text.contains(&format!("bericht-{i}"))), "round {round}: {text}");
            let old = std::fs::metadata(log.with_extension("log.old")).unwrap().len();
            assert_eq!(old, (1 << 20) + 1, "round {round}: the old log is kept");
            std::fs::remove_dir_all(&d).unwrap();
        }
    }
}

#[cfg(test)]
mod qa4_tests {
    use super::*;

    fn os(args: &[&str]) -> Vec<OsString> {
        args.iter().map(OsString::from).collect()
    }

    #[test]
    fn double_dash_ends_the_options_and_a_missing_folder_is_refused() {
        assert_eq!(split_at_dashes(os(&["a", "--", "--check", "--"])), (os(&["a"]), os(&["--check", "--"])));
        assert_eq!(split_at_dashes(os(&["--check"])), (os(&["--check"]), vec![]));
        let (before, after) = split_at_dashes(os(&["a.c", "--", "-v"]));
        assert_eq!(files_to_open(before, after), Ok(vec![PathBuf::from("a.c"), PathBuf::from("-v")]));
        let missing = std::env::temp_dir().join(format!("myde-qa4-gibtsnicht-{}/", std::process::id()));
        let missing = missing.to_str().unwrap();
        assert_eq!(files_to_open(vec![], os(&[missing])), Err(format!("{missing}: Ordner gibt es nicht")));
        let here = format!("{}/", std::env::temp_dir().display());
        assert_eq!(files_to_open(os(&[&here]), vec![]), Ok(vec![PathBuf::from(&here)]));
    }
}
