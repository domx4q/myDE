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

#[test]
fn show_row_scrolls_only_for_rows_out_of_view() {
    let mut c = Console::new(3, 20);
    c.print(&(0..10).map(|i| format!("{i}\n")).collect::<String>());
    c.show_row(0);
    assert_eq!(c.top_row(), 0);
    c.show_row(2);
    assert_eq!(c.top_row(), 0, "the last visible row: no scrolling");
    c.show_row(3);
    assert_eq!(c.top_row(), 2, "the first row below: centered");
}

/// `pid` still runs; a zombie counts as gone.
fn alive(pid: i32) -> bool {
    // SAFETY: probing with signal 0.
    let exists = unsafe { libc::kill(pid, 0) } == 0;
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
    exists && !stat.rsplit_once(") ").is_some_and(|(_, rest)| rest.starts_with('Z'))
}

fn gone_within_5s(pid: i32) {
    let end = Instant::now() + Duration::from_secs(5);
    while alive(pid) {
        assert!(Instant::now() < end, "{pid} survived");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Reads output of `p` until it contains `what`; returns all of it.
fn until(p: &mut Proc, what: &str) -> String {
    let mut out = String::new();
    let end = Instant::now() + Duration::from_secs(10);
    while !out.contains(what) {
        assert!(Instant::now() < end, "timeout waiting for {what:?}, got {out:?}");
        out.push_str(&String::from_utf8_lossy(&p.read(64)));
        std::thread::sleep(Duration::from_millis(5));
    }
    out
}

fn number_after(out: &str, key: &str) -> i32 {
    let tail = &out[out.find(key).unwrap() + key.len()..];
    tail[..tail.find('.').unwrap()].parse().unwrap()
}

#[test]
fn every_input_reaches_the_program_not_just_the_first() {
    let argv = sh("stty -echo; echo bereit; read a; read b; echo \"got $a $b\"");
    let mut p = Proc::pty(&spec(&argv), 5, 40, None).unwrap();
    until(&mut p, "bereit");
    p.write(b"eins\r");
    std::thread::sleep(Duration::from_millis(50));
    p.write(b"zwei\r");
    until(&mut p, "got eins zwei");
    assert_eq!(p.backlog(), 0);
}

#[test]
fn programs_get_term_unless_the_configuration_sets_it() {
    let argv = sh("echo \"T=$TERM.\"");
    let mut p = Proc::pty(&spec(&argv), 5, 40, None).unwrap();
    until(&mut p, "T=xterm-256color.");
    let s = Spec { env: &[("TERM", "dumb")], ..spec(&argv) };
    let mut p = Proc::program(&s, 5, 40, None).unwrap();
    until(&mut p, "T=dumb.");
    let s = Spec { env: &[("X", "1")], ..spec(&argv) };
    let mut p = Proc::program(&s, 5, 40, None).unwrap();
    until(&mut p, "T=xterm-256color.");
}

/// A program that ends on SIGHUP ends the drop at once; the grace for one that ignores it
/// (200 ms) is not waited out. The fastest of five drops counts: the machine may be busy.
#[test]
fn drop_does_not_wait_for_a_program_that_ended_on_sighup() {
    let argv = sh("echo bereit; exec sleep 30");
    let fastest = (0..5)
        .map(|_| {
            let mut p = Proc::pty(&spec(&argv), 5, 40, None).unwrap();
            until(&mut p, "bereit");
            within(5, move || {
                let t = Instant::now();
                drop(p);
                t.elapsed()
            })
        })
        .min()
        .unwrap();
    assert!(fastest < Duration::from_millis(150), "drop took {fastest:?}");
}

/// The terminal's descriptors of myDE do not leak into the program (only 0, 1 and 2 are it).
#[test]
fn programs_inherit_no_terminal_descriptors_of_myde() {
    let argv = sh("for f in /proc/$$/fd/*; do printf '%s=%s;' \"${f##*/}\" \"$(readlink $f)\"; done; echo ENDE");
    for program in [false, true] {
        let mut p =
            if program { Proc::program(&spec(&argv), 5, 200, None) } else { Proc::pty(&spec(&argv), 5, 200, None) }
                .unwrap();
        let out = until(&mut p, "ENDE");
        for entry in out.split(';').filter(|e| e.contains('=')) {
            let (fd, target) = entry.trim().split_once('=').unwrap();
            let fd: u32 = fd.trim_start_matches(|c: char| !c.is_ascii_digit()).parse().unwrap_or(0);
            assert!(fd <= 2 || !(target.contains("ptmx") || target.contains("/dev/pts")), "{program}: {out:?}");
        }
    }
}

/// Pressing stop again and again does not postpone the SIGKILL that follows the first one.
#[test]
fn repeated_stop_still_kills_a_program_that_ignores_sigterm() {
    let argv = sh("trap '' TERM; echo bereit; while :; do sleep 1; done");
    let mut p = Proc::pipe(&spec(&argv), None).unwrap();
    until(&mut p, "bereit");
    let end = Instant::now() + Duration::from_secs(4);
    loop {
        p.stop();
        p.read(64);
        if p.poll_exit(Instant::now()).is_some() {
            break;
        }
        assert!(Instant::now() < end, "SIGKILL never came");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The program ended, a child it left still holds the output open: dropping the process ends it.
#[test]
fn drop_after_the_end_kills_what_still_holds_the_output() {
    let argv = sh("sleep 30 & echo \"pid=$!.\"");
    let mut p = Proc::pipe(&spec(&argv), None).unwrap();
    let out = until(&mut p, ".");
    let pid = number_after(&out, "pid=");
    let end = Instant::now() + Duration::from_secs(5);
    // Reaped, but the output is not at its end: the sleep keeps the pipe.
    while p.poll_exit(Instant::now()).is_none() && Instant::now() < end {
        p.read(64);
        std::thread::sleep(Duration::from_millis(5));
    }
    drop(p);
    gone_within_5s(pid);
}

/// A foreground job of an interactive shell that ignores SIGHUP ends with the terminal too.
#[test]
fn drop_kills_a_foreground_job_that_ignores_sighup() {
    if std::process::Command::new("bash").arg("-c").arg("true").status().is_err() {
        return;
    }
    let argv: Vec<String> = ["bash", "--norc", "--noprofile", "-i"].map(String::from).to_vec();
    let mut p = Proc::pty(&spec(&argv), 24, 80, None).unwrap();
    p.write(b"sh -c 'trap \"\" HUP; echo \"P\"\"ID=$$.\"; exec sleep 777'\n");
    let mut out = until(&mut p, "PID=");
    while !out[out.find("PID=").unwrap()..].contains('.') {
        out += &until(&mut p, ".");
    }
    let pid = number_after(&out, "PID=");
    std::thread::sleep(Duration::from_millis(100));
    drop(p);
    gone_within_5s(pid);
}

/// A shell that ignores SIGHUP does not hold up the drop: SIGKILL follows after a short grace.
#[test]
fn drop_does_not_wait_for_a_shell_that_ignores_sighup() {
    let argv = sh("trap '' HUP; echo bereit; while :; do sleep 1; done");
    let mut p = Proc::pty(&spec(&argv), 5, 40, None).unwrap();
    until(&mut p, "bereit");
    let t = within(5, move || {
        let t = Instant::now();
        drop(p);
        t.elapsed()
    });
    assert!(t < Duration::from_secs(2), "drop took {t:?}");
}

/// While the program does not read its input, status queries get no answers: they would only
/// pile up behind what waits already.
#[test]
fn no_answers_while_the_input_is_not_read() {
    let argv = sh(
        "stty raw -echo; printf bereit; sleep 0.5; i=0; while [ $i -lt 200 ]; do printf '\\033[6n'; i=$((i+1)); done; \
         printf fragen; sleep 0.5; n=$(timeout --foreground 1 cat | tr -dc R | wc -c); printf \"N=%s.\" $n",
    );
    let mut c = Console::new(5, 30);
    c.attach(Proc::pty(&spec(&argv), 5, 30, None).unwrap(), false);
    let end = Instant::now() + Duration::from_secs(10);
    let mut written = false;
    while !c.text().contains('.') {
        assert!(Instant::now() < end, "no end: {:?}", c.text());
        c.poll(Instant::now());
        if !written && c.text().contains("bereit") {
            c.write(&[b'a'; 1024 * 1024]);
            written = true;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(c.text().contains("N=0."), "{:?}", c.text());
}

/// Controlling terminal of this process (field 7 of /proc/self/stat), 0 for none.
fn own_tty() -> i64 {
    let stat = std::fs::read_to_string("/proc/self/stat").unwrap();
    stat.rsplit_once(") ").unwrap().1.split(' ').nth(4).unwrap().parse().unwrap()
}

/// Run by `myde_never_takes_a_terminal_as_its_own` as session leader without a terminal.
#[test]
#[ignore = "helper, started by myde_never_takes_a_terminal_as_its_own"]
fn helper_session_leader_without_terminal() {
    if std::env::var_os("QA7_SETSID").is_none() || own_tty() != 0 {
        println!("SKIP");
        return;
    }
    let argv = sh("echo bereit");
    let mut p = Proc::pty(&spec(&argv), 5, 40, None).unwrap();
    until(&mut p, "bereit");
    assert_eq!(own_tty(), 0, "the program's terminal became myDE's own");
    println!("OHNE-TERMINAL");
}

/// A myDE that leads a session without a terminal (a systemd unit, `setsid myde`) must not get
/// the first terminal it opens as its controlling one: closing it would hang up myDE.
#[test]
fn myde_never_takes_a_terminal_as_its_own() {
    let exe = std::env::current_exe().unwrap();
    let out = match std::process::Command::new("setsid")
        .arg("-w")
        .arg(exe)
        .args(["--ignored", "--exact", "helper_session_leader_without_terminal", "--nocapture"])
        .env("QA7_SETSID", "1")
        .stdin(std::process::Stdio::null())
        .output()
    {
        Ok(out) => out,
        Err(_) => return, // no setsid
    };
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{text}{}", String::from_utf8_lossy(&out.stderr));
    assert!(text.contains("OHNE-TERMINAL") || text.contains("SKIP"), "{text}");
}
