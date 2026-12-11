//! Clipboard: internal copy plus system clipboard via `[clipboard] copy/paste` of config.toml,
//! then wl-copy/xclip/xsel, OSC 52 as fallback.

use std::io::{Read, Write};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

pub struct Clipboard {
    text: String,
    whole_line: bool,
    system: bool,
    /// Copied texts, newest first (Ctrl+Shift+V); only in memory.
    history: Vec<(String, bool)>,
    /// `[clipboard] copy` / `paste`: tried before the built-in tools (empty: none).
    copy: Vec<String>,
    paste: Vec<String>,
}

const TIMEOUT: Duration = Duration::from_millis(500);
const HISTORY: usize = 20;
/// Larger texts are pasted as usual but not kept in the history.
const HISTORY_MAX_BYTES: usize = 1 << 20;

impl Clipboard {
    pub fn new(system: bool) -> Self {
        Self {
            text: String::new(),
            whole_line: false,
            system,
            history: Vec::new(),
            copy: Vec::new(),
            paste: Vec::new(),
        }
    }

    /// With the programs of `[clipboard]` tried first.
    pub fn with_commands(mut self, cfg: &crate::config::ClipboardConfig) -> Self {
        self.set_commands(cfg);
        self
    }

    /// Takes the programs of `[clipboard]` (config.toml saved while running).
    pub fn set_commands(&mut self, cfg: &crate::config::ClipboardConfig) {
        self.copy = cfg.copy.clone();
        self.paste = cfg.paste.clone();
    }

    pub fn set(&mut self, text: String, whole_line: bool) {
        self.remember(&text, whole_line);
        self.set_quiet(text, whole_line);
    }

    /// Like `set`, without an entry in the history.
    pub fn set_quiet(&mut self, text: String, whole_line: bool) {
        if self.system {
            system_set(&self.copy, &text);
        }
        self.text = text;
        self.whole_line = whole_line;
    }

    /// Puts `text` first in the history (also text from other programs, seen when pasting).
    pub fn remember(&mut self, text: &str, whole_line: bool) {
        if text.is_empty() || text.len() > HISTORY_MAX_BYTES {
            return;
        }
        self.history.retain(|h| h.0 != text);
        self.history.insert(0, (text.to_string(), whole_line));
        self.history.truncate(HISTORY);
    }

    pub fn history(&self) -> &[(String, bool)] {
        &self.history
    }

    pub fn forget(&mut self, i: usize) {
        if i < self.history.len() {
            self.history.remove(i);
        }
    }

    /// Text and whether it was copied as whole lines (JetBrains line paste).
    pub fn get(&self) -> (String, bool) {
        if self.system {
            if let Some(t) = system_get(&self.paste) {
                if !t.is_empty() && t != self.text {
                    return (t, false);
                }
            }
        }
        (self.text.clone(), self.whole_line)
    }
}

/// The programs tried in order: the own one (`[clipboard]`), then the session's tools.
fn tools(own: &[String], copy: bool) -> Vec<(String, Vec<String>)> {
    let builtin = tools_for(copy, std::env::var_os("WAYLAND_DISPLAY").is_some(), std::env::var_os("DISPLAY").is_some());
    candidates(own, builtin)
}

/// `own` (unless empty or without a program name) before `builtin`.
fn candidates(own: &[String], builtin: Vec<(&'static str, &'static [&'static str])>) -> Vec<(String, Vec<String>)> {
    let mut v: Vec<(String, Vec<String>)> = Vec::new();
    if let Some(prog) = own.first().filter(|p| !p.is_empty()) {
        v.push((prog.clone(), own[1..].to_vec()));
    }
    v.extend(builtin.into_iter().map(|(t, args)| (t.to_string(), args.iter().map(|a| a.to_string()).collect())));
    v
}

/// The tools tried in a Wayland and/or X11 session, in order.
pub(crate) fn tools_for(copy: bool, wayland: bool, x11: bool) -> Vec<(&'static str, &'static [&'static str])> {
    let mut v: Vec<(&'static str, &'static [&'static str])> = Vec::new();
    if wayland {
        v.push(if copy { ("wl-copy", &[]) } else { ("wl-paste", &["--no-newline"]) });
    }
    if x11 {
        v.push(if copy {
            ("xclip", &["-selection", "clipboard"])
        } else {
            ("xclip", &["-selection", "clipboard", "-o"])
        });
        v.push(if copy { ("xsel", &["--clipboard", "--input"]) } else { ("xsel", &["--clipboard", "--output"]) });
    }
    v
}

pub(crate) fn wait_with_timeout(child: &mut Child, timeout: Duration) -> bool {
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(s)) => return s.success(),
            Ok(None) if start.elapsed() < timeout => std::thread::sleep(Duration::from_millis(5)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
}

/// How long the output of a program that has ended may still take to arrive: a child it left
/// behind (`cmd &`, also in a session of its own, out of reach of a process group kill) can hold
/// its pipe open without end, so waiting for the pipe's end (`read_to_string` + `join`) hangs.
const PIPE_GRACE: Duration = Duration::from_secs(1);

/// A pipe read on a thread as its output comes (see [`read_aside`]).
pub(crate) struct Aside(std::sync::mpsc::Receiver<Vec<u8>>);

/// Reads `pipe` on a thread, keeping at most `max` bytes (the rest is drained, so the writer
/// never blocks on a full pipe).
pub(crate) fn read_aside<R: Read + Send + 'static>(pipe: Option<R>, max: usize) -> Aside {
    let (tx, rx) = std::sync::mpsc::channel();
    if let Some(mut p) = pipe {
        std::thread::spawn(move || {
            let (mut buf, mut kept) = (vec![0; 64 << 10], 0);
            loop {
                match p.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        let keep = n.min(max - kept);
                        kept += keep;
                        if keep > 0 && tx.send(buf[..keep].to_vec()).is_err() {
                            break;
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(_) => break,
                }
            }
        });
    }
    Aside(rx)
}

impl Aside {
    /// Once the program has ended: what it printed, and whether the pipe ended (false: something
    /// still holds it open after `PIPE_GRACE`; the text may lack a part).
    pub(crate) fn take(self) -> (String, bool) {
        let deadline = Instant::now() + PIPE_GRACE;
        let mut out = Vec::new();
        loop {
            match self.0.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok(chunk) => out.extend_from_slice(&chunk),
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    return (String::from_utf8_lossy(&out).into_owned(), false);
                }
            }
        }
        (String::from_utf8_lossy(&out).into_owned(), true)
    }

    /// The text, also when the pipe was still held open.
    pub(crate) fn text(self) -> String {
        self.take().0
    }
}

fn system_set(own: &[String], text: &str) {
    for (cmd, args) in tools(own, true) {
        let spawned =
            Command::new(&cmd).args(args).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
        let Ok(mut child) = spawned else { continue };
        // Written from a thread: a tool that never reads (hung X server) would block on a pipe
        // fuller than 64 KiB; the timeout kills it, which ends the write.
        if let Some(mut stdin) = child.stdin.take() {
            let data = text.as_bytes().to_vec();
            std::thread::spawn(move || {
                let _ = stdin.write_all(&data);
            });
        }
        if wait_with_timeout(&mut child, TIMEOUT) {
            return;
        }
    }
    // Works over SSH in terminals that support OSC 52.
    let mut out = std::io::stdout();
    let _ = write!(out, "\x1b]52;c;{}\x07", base64(text.as_bytes()));
    let _ = out.flush();
}

fn system_get(own: &[String]) -> Option<String> {
    for (cmd, args) in tools(own, false) {
        let spawned =
            Command::new(&cmd).args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn();
        let Ok(mut child) = spawned else { continue };
        let mut stdout = child.stdout.take()?;
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut s = String::new();
            let _ = stdout.read_to_string(&mut s);
            let _ = tx.send(s);
        });
        if wait_with_timeout(&mut child, TIMEOUT) {
            // A child the tool left behind (`cmd &`) may keep the pipe open after it ended.
            return rx.recv_timeout(TIMEOUT).ok();
        }
    }
    None
}

pub fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(T[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_vectors() {
        assert_eq!(base64(b"Man"), "TWFu");
        assert_eq!(base64(b"Ma"), "TWE=");
        assert_eq!(base64(b"M"), "TQ==");
        assert_eq!(base64(b""), "");
    }

    #[test]
    fn own_programs_come_first() {
        let builtin = tools_for(true, true, true);
        let names = |v: &[(String, Vec<String>)]| v.iter().map(|(t, _)| t.clone()).collect::<Vec<_>>();
        assert_eq!(names(&candidates(&[], builtin.clone())), ["wl-copy", "xclip", "xsel"]);
        assert_eq!(names(&candidates(&["".into(), "x".into()], builtin.clone())), ["wl-copy", "xclip", "xsel"]);
        let own: Vec<String> = ["sh", "-c", "cat > /tmp/x"].map(String::from).to_vec();
        let c = candidates(&own, builtin);
        assert_eq!(c[0], ("sh".to_string(), vec!["-c".to_string(), "cat > /tmp/x".to_string()]));
        assert_eq!(c[1].0, "wl-copy");
        assert_eq!(candidates(&own, Vec::new()).len(), 1);
    }

    #[test]
    fn internal_roundtrip() {
        let mut c = Clipboard::new(false);
        c.set("foo\n".into(), true);
        assert_eq!(c.get(), ("foo\n".to_string(), true));
    }
}

#[cfg(test)]
mod qa_tests {
    use super::*;

    /// A clipboard tool that hangs (X server gone, Wayland compositor stuck) is killed after
    /// the timeout instead of freezing the editor; a quick one reports its result.
    #[test]
    fn hanging_clipboard_tools_are_killed_in_time() {
        let mut hang = Command::new("sleep").arg("30").spawn().unwrap();
        let t = Instant::now();
        assert!(!wait_with_timeout(&mut hang, TIMEOUT));
        assert!(t.elapsed() < TIMEOUT + Duration::from_secs(2), "{:?}", t.elapsed());
        assert!(hang.try_wait().unwrap().is_some(), "killed and reaped");
        let mut ok = Command::new("true").spawn().unwrap();
        assert!(wait_with_timeout(&mut ok, TIMEOUT));
        let mut fail = Command::new("false").spawn().unwrap();
        assert!(!wait_with_timeout(&mut fail, TIMEOUT));
    }
}

#[cfg(test)]
mod qa7_tests {
    use super::*;

    #[test]
    fn a_paste_program_leaving_a_child_behind_does_not_hang() {
        // The tool ends, its background child keeps stdout open: reading to the end of the pipe
        // waited for that child, with the UI frozen and no way to quit.
        let own: Vec<String> = ["sh", "-c", "printf eingefuegt; sleep 30 &"].map(String::from).to_vec();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || tx.send(system_get(&own)));
        assert!(rx.recv_timeout(Duration::from_secs(5)).is_ok(), "pasting must give up");
    }
}
