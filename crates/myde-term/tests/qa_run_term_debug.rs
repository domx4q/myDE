//! QA edge cases for processes and consoles (area run-term-debug).

use myde_term::console::Console;
use myde_term::proc::{Proc, Spec};
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::ExitStatus;
use std::time::{Duration, Instant};

fn sh(script: &str) -> Vec<String> {
    vec!["sh".into(), "-c".into(), script.into()]
}

fn spec(argv: &[String]) -> Spec<'_> {
    Spec { argv, cwd: Path::new("/"), env: &[], env_remove: &[], stdin: None }
}

fn run_to_end(c: &mut Console, secs: u64) -> ExitStatus {
    let end = Instant::now() + Duration::from_secs(secs);
    loop {
        if let Some(s) = c.poll(Instant::now()) {
            return s;
        }
        assert!(Instant::now() < end, "no exit: {}", c.text());
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn c1_csi_costs_no_time() {
    let mut c = Console::new(24, 80);
    let t = Instant::now();
    for _ in 0..50 {
        c.print("\u{9b}65535L\u{9b}65535T\u{9b}65535@");
    }
    assert!(t.elapsed() < Duration::from_millis(500), "took {:?}", t.elapsed());
}

#[test]
fn ctrl_z_does_not_hang_the_run() {
    let argv = sh("echo bereit; sleep 1; echo fertig");
    let p = Proc::program(&spec(&argv), 24, 80, None).unwrap();
    let mut c = Console::new(24, 80);
    c.attach(p, false);
    let end = Instant::now() + Duration::from_secs(5);
    while !c.text().contains("bereit") {
        assert!(Instant::now() < end);
        c.poll(Instant::now());
        std::thread::sleep(Duration::from_millis(5));
    }
    c.write(b"\x1a");
    let s = run_to_end(&mut c, 5);
    assert_eq!(s.code(), Some(0), "{}", c.text());
}

#[test]
fn binary_and_invalid_utf8_output_is_shown() {
    let argv = sh("head -c 300000 /dev/urandom; printf '\\377\\376ende'");
    let p = Proc::program(&spec(&argv), 24, 80, None).unwrap();
    let mut c = Console::new(24, 80);
    c.attach(p, false);
    let s = run_to_end(&mut c, 20);
    assert!(s.code().is_some() || s.signal().is_some());
    let _ = c.text();
}

#[test]
fn the_last_output_survives_a_slow_screen() {
    // Lots of output costly for the screen, then the end: everything must still arrive.
    let file = std::env::temp_dir().join(format!("myde-qa-slow-{}", std::process::id()));
    let mut data = String::new();
    for i in 0..1000 {
        data.push_str(&format!("{}zeile {i}\n", "\x1b[60L\x1b[200@".repeat(20)));
    }
    std::fs::write(&file, data).unwrap();
    let argv = sh(&format!("cat '{}'; printf ENDE", file.display()));
    let p = Proc::program(&spec(&argv), 60, 200, None).unwrap();
    let mut c = Console::new(60, 200);
    c.attach(p, false);
    let end = Instant::now() + Duration::from_secs(120);
    let s = loop {
        if let Some(s) = c.poll(Instant::now()) {
            break s;
        }
        assert!(Instant::now() < end);
        // A busy event loop: a poll every 50 ms.
        std::thread::sleep(Duration::from_millis(50));
    };
    let _ = std::fs::remove_file(&file);
    assert_eq!(s.code(), Some(0));
    let text = c.text();
    assert!(text.contains("ENDE"), "{}", &text[text.len().saturating_sub(300)..]);
}

#[test]
fn a_slow_reader_gets_the_whole_output_before_the_end() {
    let argv = sh("head -c 400000 /dev/zero | tr '\\0' x; printf ENDE");
    let mut p = Proc::program(&spec(&argv), 24, 80, None).unwrap();
    let mut got = Vec::new();
    let end = Instant::now() + Duration::from_secs(60);
    let s = loop {
        got.extend(p.read(1));
        if let Some(s) = p.poll_exit(Instant::now()) {
            got.extend(p.read(usize::MAX));
            break s;
        }
        assert!(Instant::now() < end);
        std::thread::sleep(Duration::from_millis(50));
    };
    assert_eq!(s.code(), Some(0));
    let n = got.iter().filter(|&&b| b == b'x').count();
    assert!(
        got.ends_with(b"ENDE"),
        "{n} of 400000 bytes, end {:?}",
        String::from_utf8_lossy(&got[got.len().saturating_sub(20)..])
    );
}

/// Random escape-heavy output with resizes in between: no panic, no slow sequence.
#[test]
fn random_escape_soup_stays_fast_and_never_panics() {
    const PARTS: &[&str] = &[
        "\x1b",
        "[",
        "]",
        "?",
        ";",
        ":",
        "0",
        "1",
        "9",
        "65535",
        "99999999999",
        "L",
        "T",
        "@",
        "S",
        "M",
        "P",
        "X",
        "H",
        "J",
        "K",
        "m",
        "r",
        "t",
        "c",
        "n",
        "\x07",
        "\x18",
        "\x1a",
        "你",
        "😀",
        "\u{308}",
        "\n",
        "\r",
        "\t",
        "\u{9b}",
        "a",
        " ",
        "\x1b\\",
        "\x1b]0;",
        "\x1bP",
        "\x1b#8",
        "\x1bM",
        "\x1bc",
        "\x08",
    ];
    let mut seed: u64 = 0x9e37_79b9_7f4a_7c15;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    let t = Instant::now();
    let mut c = Console::new(24, 80);
    for round in 0..3000 {
        let n = (next() % 40) as usize;
        let s: String = (0..n).map(|_| PARTS[(next() % PARTS.len() as u64) as usize]).collect();
        c.print(&s);
        if round % 97 == 0 {
            let (rows, cols) = ((next() % 50) as u16, (next() % 120) as u16);
            c.resize(rows, cols);
        }
        if round % 501 == 0 {
            let _ = c.text();
            c.scroll((next() % 20) as isize - 10);
            let _ = (c.top_row(), c.cursor_row());
        }
    }
    let _ = c.lines();
    assert!(t.elapsed() < Duration::from_secs(30), "took {:?}", t.elapsed());
}

#[test]
fn the_end_waits_while_output_is_unread() {
    // A busy screen reads nothing for a while: the program's last output waits in the
    // reader, and the end must not be reported (and the output dropped) before it was read.
    let argv = sh("head -c 30000 /dev/zero | tr '\\0' x; printf ENDE");
    let mut p = Proc::program(&spec(&argv), 24, 80, None).unwrap();
    let end = Instant::now() + Duration::from_millis(1200);
    while Instant::now() < end {
        assert!(p.poll_exit(Instant::now()).is_none(), "ended with its output unread");
        std::thread::sleep(Duration::from_millis(20));
    }
    let mut got = Vec::new();
    let end = Instant::now() + Duration::from_secs(10);
    let s = loop {
        got.extend(p.read(1));
        if let Some(s) = p.poll_exit(Instant::now()) {
            got.extend(p.read(usize::MAX));
            break s;
        }
        assert!(Instant::now() < end);
        std::thread::sleep(Duration::from_millis(5));
    };
    assert_eq!(s.code(), Some(0));
    assert!(got.ends_with(b"ENDE"), "{} bytes", got.len());
}

#[test]
fn stop_ends_a_run_kept_open_by_a_chatty_daemon() {
    // A child that left the session prints on: the run ends on Ctrl+F2.
    let argv = sh("setsid sh -c 'while :; do echo d; sleep 0.05; done' & echo pid=$!");
    let mut p = Proc::program(&spec(&argv), 24, 80, None).unwrap();
    let mut out = String::new();
    let end = Instant::now() + Duration::from_millis(1500);
    while Instant::now() < end {
        out.push_str(&String::from_utf8_lossy(&p.read(64)));
        assert!(p.poll_exit(Instant::now()).is_none(), "its output still comes");
        std::thread::sleep(Duration::from_millis(10));
    }
    let pid: i32 = out.split("pid=").nth(1).and_then(|r| r.split_whitespace().next()).unwrap().parse().unwrap();
    p.stop();
    let s = p.poll_exit(Instant::now());
    // SAFETY: kill has no memory effects; the daemon is this test's.
    unsafe {
        libc::kill(pid, libc::SIGKILL);
    }
    assert_eq!(s.and_then(|s| s.code()), Some(0));
}

#[test]
fn one_stop_ends_a_running_program_with_a_chatty_daemon() {
    let argv = sh("setsid sh -c 'while :; do echo d; sleep 0.05; done' & echo pid=$!; sleep 30");
    let mut p = Proc::program(&spec(&argv), 24, 80, None).unwrap();
    let mut out = String::new();
    while !out.contains("pid=") || !out.contains("d\r\n") {
        out.push_str(&String::from_utf8_lossy(&p.read(64)));
        std::thread::sleep(Duration::from_millis(10));
    }
    let pid: i32 = out.split("pid=").nth(1).and_then(|r| r.split_whitespace().next()).unwrap().parse().unwrap();
    p.stop();
    let t = Instant::now();
    let s = loop {
        let _ = p.read(64);
        if let Some(s) = p.poll_exit(Instant::now()) {
            break s;
        }
        if t.elapsed() > Duration::from_secs(5) {
            break ExitStatus::from_raw(-1);
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    // SAFETY: kill has no memory effects; the daemon is this test's.
    unsafe {
        libc::kill(pid, libc::SIGKILL);
    }
    assert!(t.elapsed() < Duration::from_secs(3), "took {:?}", t.elapsed());
    assert_eq!(s.signal(), Some(libc::SIGTERM));
}
