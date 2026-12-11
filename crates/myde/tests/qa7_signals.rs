//! External signals against the real program in a pseudo terminal: every signal that ends myDE
//! from outside must save the text and give the terminal back (raw mode, alternate screen).

use std::io::{Read, Write};
use std::os::fd::{FromRawFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const EXE: &str = env!("CARGO_BIN_EXE_myde");

fn tmp(name: &str) -> std::path::PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-qa7-sig-{name}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Starts myde on `file` in a new pty, types `keys`, sends `sig` and returns (saved text, output).
fn signal_after_typing(name: &str, sig: libc::c_int) -> (String, String) {
    let d = tmp(name);
    let file = d.join("a.c");
    std::fs::write(&file, "x\n").unwrap();
    let (mut master, mut slave) = (0, 0);
    let ws = libc::winsize { ws_row: 24, ws_col: 80, ws_xpixel: 0, ws_ypixel: 0 };
    // SAFETY: plain openpty with valid out-pointers.
    let rc = unsafe { libc::openpty(&mut master, &mut slave, std::ptr::null_mut(), std::ptr::null(), &ws) };
    assert_eq!(rc, 0, "openpty");
    // SAFETY: both fds are fresh and owned here.
    let (master, slave) = unsafe { (OwnedFd::from_raw_fd(master), OwnedFd::from_raw_fd(slave)) };
    let mut cmd = Command::new(EXE);
    cmd.arg(&file)
        .current_dir(&d)
        .env("TERM", "xterm-256color")
        .env("MYDE_STATE_DIR", d.join("state"))
        .env("MYDE_CONFIG_DIR", d.join("config"))
        .stdin(Stdio::from(slave.try_clone().unwrap()))
        .stdout(Stdio::from(slave.try_clone().unwrap()))
        .stderr(Stdio::from(slave));
    // SAFETY: setsid and ioctl are async-signal-safe; fd 0 is the pty slave.
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            libc::ioctl(0, libc::TIOCSCTTY as _, 0);
            Ok(())
        });
    }
    let mut child = cmd.spawn().unwrap();
    let mut reader = std::fs::File::from(master.try_clone().unwrap());
    let out = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let sink = std::sync::Arc::clone(&out);
    std::thread::spawn(move || {
        let mut buf = [0u8; 4096];
        while let Ok(n) = reader.read(&mut buf) {
            if n == 0 {
                break;
            }
            sink.lock().unwrap().extend_from_slice(&buf[..n]);
        }
    });
    let mut writer = std::fs::File::from(master);
    // Wait for the first picture (the alternate screen) before typing.
    let end = Instant::now() + Duration::from_secs(10);
    while !String::from_utf8_lossy(&out.lock().unwrap()).contains("\x1b[?1049h") && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(20));
    }
    std::thread::sleep(Duration::from_millis(300));
    writer.write_all(b"abc").unwrap();
    std::thread::sleep(Duration::from_millis(500));
    // SAFETY: plain kill of our own child.
    unsafe { libc::kill(child.id() as libc::pid_t, sig) };
    let end = Instant::now() + Duration::from_secs(10);
    let status = loop {
        if let Some(s) = child.try_wait().unwrap() {
            break Some(s);
        }
        if Instant::now() > end {
            let _ = child.kill();
            break None;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(status.is_some(), "myde did not end on signal {sig}");
    std::thread::sleep(Duration::from_millis(100));
    let text = std::fs::read_to_string(&file).unwrap();
    let output = String::from_utf8_lossy(&out.lock().unwrap()).into_owned();
    let _ = std::fs::remove_dir_all(&d);
    (text, output)
}

#[test]
fn every_terminating_signal_saves_and_restores_the_terminal() {
    for (name, sig) in [("term", libc::SIGTERM), ("int", libc::SIGINT), ("quit", libc::SIGQUIT)] {
        let (text, output) = signal_after_typing(name, sig);
        assert_eq!(text, "abcx\n", "{name}: the typed text is saved");
        assert!(output.contains("\x1b[?1049l"), "{name}: the alternate screen is left");
    }
}
