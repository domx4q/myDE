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
