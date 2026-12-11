//! QA round 7 (mutation testing): console and process behaviour the earlier tests left open.
//! Every wait has a deadline: a mutant that hangs fails here instead of timing out.

use myde_term::console::Console;
use myde_term::proc::{Proc, Spec};
use std::path::Path;
use std::process::ExitStatus;
use std::time::{Duration, Instant};

fn sh(script: &str) -> Vec<String> {
    vec!["sh".into(), "-c".into(), script.into()]
}

fn spec(argv: &[String]) -> Spec<'_> {
    Spec { argv, cwd: Path::new("/"), env: &[], env_remove: &[], stdin: None }
}

fn run_to_end(c: &mut Console) -> ExitStatus {
    let end = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(s) = c.poll(Instant::now()) {
            return s;
        }
        assert!(Instant::now() < end, "no exit: {}", c.text());
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// A console with a program that, once it says `bereit`, waits for `n` input bytes and prints
/// them with ESC as `E` and CR as `R`.
fn echo_input(n: usize) -> Console {
    let argv = sh(&format!("stty raw -echo; printf bereit; head -c {n} | tr '\\033\\r' ER"));
    let mut c = Console::new(5, 30);
    c.attach(Proc::pty(&spec(&argv), 5, 30, None).unwrap(), false);
    let end = Instant::now() + Duration::from_secs(10);
    while !c.text().contains("bereit") {
        assert!(Instant::now() < end, "program did not start: {:?}", c.text());
        c.poll(Instant::now());
        std::thread::sleep(Duration::from_millis(5));
    }
    c
}

#[test]
fn the_wheel_scrolls_the_history() {
    let mut c = Console::new(3, 20);
    c.print(&(0..10).map(|i| format!("{i}\n")).collect::<String>());
    let top = c.top_row();
    c.wheel(false);
    assert_eq!(c.top_row(), top - 3, "one notch up: three rows back");
    c.wheel(false);
    c.wheel(true);
    assert_eq!(c.top_row(), top - 3);
    c.wheel(true);
    c.wheel(true);
    assert_eq!(c.top_row(), top, "never past the newest row");
    c.scroll(1000);
    assert_eq!(c.top_row(), 0, "never before the oldest row");
}

/// A full-screen program gets cursor keys for the wheel, in the cursor mode it asked for.
#[test]
fn the_wheel_sends_cursor_keys_to_a_full_screen_program() {
    for (setup, down, want) in [
        ("\x1b[?1049h", true, "E[BE[BE[B"),
        ("\x1b[?1049h", false, "E[AE[AE[A"),
        ("\x1b[?1049h\x1b[?1h", true, "EOBEOBEOB"),
        ("\x1b[?1049h\x1b[?1h", false, "EOAEOAEOA"),
    ] {
        let mut c = echo_input(9);
        c.print(setup);
        c.wheel(down);
        assert_eq!(run_to_end(&mut c).code(), Some(0));
        assert!(c.text().contains(want), "{setup:?} {down}: {:?}", c.text());
    }
}

#[test]
fn pasted_lines_reach_the_program_as_enter() {
    let mut c = echo_input(5);
    c.paste("ab\ncd");
    assert_eq!(run_to_end(&mut c).code(), Some(0));
    assert!(c.text().contains("abRcd"), "{:?}", c.text());
}

#[test]
fn pid_running_and_detach() {
    let mut c = Console::new(5, 30);
    assert_eq!((c.running(), c.pid()), (false, None));
    let argv = sh("sleep 30");
    let p = Proc::pty(&spec(&argv), 5, 30, None).unwrap();
    let id = p.id();
    assert!(id > 1);
    c.attach(p, false);
    assert_eq!((c.running(), c.pid()), (true, Some(id)));
    c.stop();
    run_to_end(&mut c);
    assert_eq!((c.running(), c.pid()), (false, None));

    let (tty, _path) = Proc::tty(5, 30, None).unwrap();
    c.attach(tty, false);
    assert_eq!(c.pid(), Some(0), "a bare terminal has no process");
    c.detach();
    assert!(!c.running());
}

/// Runs `f` on its own thread; an endless loop fails the test instead of hanging it.
fn within<T: Send + 'static>(secs: u64, f: impl FnOnce() -> T + Send + 'static) -> T {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(f());
    });
    rx.recv_timeout(Duration::from_secs(secs)).expect("hung or panicked")
}

#[test]
fn printing_and_polling_always_end() {
    let text = within(5, || {
        let mut c = Console::new(5, 20);
        c.print("");
        c.print("eins\nzwei");
        c.line_start();
        c.poll(Instant::now());
        // Output of a program, also more than one slice of the screen's budget.
        let argv = sh("printf 'drei\\n'; i=0; while [ $i -lt 300 ]; do printf 'x'; i=$((i+1)); done");
        c.attach(Proc::pipe(&spec(&argv), None).unwrap(), true);
        let end = Instant::now() + Duration::from_secs(4);
        while c.poll(Instant::now()).is_none() {
            assert!(Instant::now() < end, "no end: {:?}", c.text());
            std::thread::sleep(Duration::from_millis(5));
        }
        c.text()
    });
    assert!(text.starts_with("eins\nzwei\ndrei\nxxx"), "{text:?}");
    assert_eq!(text.matches('x').count(), 300);
}

#[test]
fn size_is_the_window_but_at_least_two_by_two() {
    assert_eq!(Console::new(5, 20).size(), (5, 20));
    assert_eq!(Console::new(0, 1).size(), (2, 2));
    let mut c = Console::new(5, 20);
    c.resize(7, 33);
    assert_eq!(c.size(), (7, 33));
    c.reflow(9, 12);
    assert_eq!(c.size(), (9, 12));
}

/// `drain` returns once nothing came for `quiet`, long before `limit`.
#[test]
fn drain_ends_when_the_terminal_is_quiet() {
    let (tty, _path) = Proc::tty(5, 30, None).unwrap();
    let mut c = Console::new(5, 30);
    c.attach(tty, false);
    let t = Instant::now();
    c.drain(Duration::from_millis(50), Duration::from_secs(5));
    assert!(t.elapsed() < Duration::from_secs(2), "took {:?}", t.elapsed());
    let mut idle = Console::new(5, 30);
    idle.drain(Duration::from_secs(5), Duration::from_secs(5));
}

/// With a program running: lines are laid out anew only while its cursor sits at the end of
/// the output; drawing inside earlier rows gets the plain resize, and the view stays where it was.
#[test]
fn reflow_while_a_program_runs() {
    let argv = sh("sleep 30");
    let mut c = Console::new(5, 40);
    c.print(&(0..20).map(|i| format!("zeile {i} mit etwas mehr Text\n")).collect::<String>());
    c.attach(Proc::pty(&spec(&argv), 5, 40, None).unwrap(), false);
    assert!(c.reflow(5, 30).is_some(), "the cursor waits behind the output");
    c.print("\x1b[2;1H");
    c.scroll(2);
    let top = c.top_row();
    assert_eq!(c.reflow(5, 25), None, "the program draws in earlier rows");
    assert_eq!(c.top_row(), top, "the view stays");
    c.stop();
    run_to_end(&mut c);
}

/// At the newest output the view stays there after a reflow.
#[test]
fn reflow_at_the_bottom_stays_at_the_bottom() {
    let mut c = Console::new(5, 40);
    c.print(&(0..30).map(|i| format!("zeile {i} mit etwas mehr Text\n")).collect::<String>());
    c.reflow(5, 12).unwrap();
    assert_eq!(c.screen().scrollback(), 0);
    assert!(c.text().ends_with("zeile 29 mit etwas mehr Text"), "{:?}", c.text());
}

/// Wide characters leave the last column of a narrow row free: such lines need more rows than
/// their width suggests, and none of them may be lost.
#[test]
fn reflow_of_wide_characters_into_a_narrow_window_keeps_every_line() {
    let mut c = Console::new(10, 40);
    for i in 0..1000 {
        c.print(&format!("{}\n", ["你", "好"][i % 2].repeat(10)));
    }
    let before = c.text();
    let t = Instant::now();
    let moved = c.reflow(10, 3).unwrap();
    assert_eq!(moved.len(), 1001, "every line still there");
    assert_eq!(c.text().replace('\n', ""), before.replace('\n', ""));
    assert!(t.elapsed() < Duration::from_secs(5), "took {:?}", t.elapsed());
}

/// Exactly as many rows as a reflow keeps at most: it is not full, the moved rows are reported.
#[test]
fn reflow_at_exactly_the_row_limit_is_not_full() {
    let mut c = Console::new(10, 40);
    let mut text = "abc\n".repeat(4999);
    text.push_str("abc");
    c.print(&text);
    let t = Instant::now();
    let moved = c.reflow(10, 2).unwrap();
    assert_eq!(moved.len(), 5000, "4 rows per line, 20000 in all: just within the limit");
    assert!(t.elapsed() < Duration::from_secs(5), "took {:?}", t.elapsed());
}
