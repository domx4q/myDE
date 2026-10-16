//! A process with its screen: vt100 emulation plus 5000 rows of scrollback (Spec 4.4, 7.3).
//! Rows are addressed absolutely: scrollback rows first, then the screen.

use crate::proc::Proc;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::process::ExitStatus;
use std::time::Instant;

pub const SCROLLBACK: usize = 5000;
/// Chunks fed to the screen per poll: endless output costs at most this per loop turn.
const PER_POLL: usize = 64;
/// vt100 panics on wrapping and wide chars with a single row or column.
const MIN_SIZE: u16 = 2;
/// Shown when a panic in vt100 cost the screen content.
const RESET_NOTICE: &str = "[Anzeige zurückgesetzt]\r\n";

/// Answers the status queries programs send to the terminal: shells such as fish wait
/// for them at start (`ESC [ c`, `ESC [ 6 n`).
#[derive(Default)]
struct Replies(Vec<u8>);

impl vt100::Callbacks for Replies {
    fn unhandled_csi(&mut self, screen: &mut vt100::Screen, i1: Option<u8>, _: Option<u8>, params: &[&[u16]], c: char) {
        let first = params.first().and_then(|p| p.first()).copied().unwrap_or(0);
        match (i1, c, first) {
            // Primary Device Attributes: a VT100 with advanced video.
            (None, 'c', 0) => self.0.extend_from_slice(b"\x1b[?1;2c"),
            // Device status: OK.
            (None, 'n', 5) => self.0.extend_from_slice(b"\x1b[0n"),
            // Cursor position, 1-based.
            (None, 'n', 6) => {
                let (row, col) = screen.cursor_position();
                self.0.extend_from_slice(format!("\x1b[{};{}R", row + 1, col + 1).as_bytes());
            }
            _ => {}
        }
    }
}

pub struct Console {
    parser: vt100::Parser<Replies>,
    proc: Option<Proc>,
    /// Build steps print `\n` without `\r`.
    pipe: bool,
}

fn new_parser(rows: u16, cols: u16) -> vt100::Parser<Replies> {
    vt100::Parser::new_with_callbacks(rows.max(MIN_SIZE), cols.max(MIN_SIZE), SCROLLBACK, Replies::default())
}

fn crlf(b: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(b.len() + 16);
    for &c in b {
        if c == b'\n' {
            out.push(b'\r');
        }
        out.push(c);
    }
    out
}

impl Console {
    pub fn new(rows: u16, cols: u16) -> Self {
        Self { parser: new_parser(rows, cols), proc: None, pipe: false }
    }

    /// Feeds `bytes` to the screen. vt100 has panics on rare input after a resize: then the
    /// screen starts over with a notice instead of taking the process status down with it.
    fn process(&mut self, bytes: &[u8]) {
        if catch_unwind(AssertUnwindSafe(|| self.parser.process(bytes))).is_err() {
            let (rows, cols) = self.size();
            self.reset(rows, cols);
        }
    }

    fn reset(&mut self, rows: u16, cols: u16) {
        let replies = std::mem::take(&mut self.parser.callbacks_mut().0);
        self.parser = new_parser(rows, cols);
        self.parser.callbacks_mut().0 = replies;
        self.parser.process(RESET_NOTICE.as_bytes());
    }

    pub fn screen(&self) -> &vt100::Screen {
        self.parser.screen()
    }

    pub fn size(&self) -> (u16, u16) {
        self.parser.screen().size()
    }

    /// Text from myDE itself (commands, results); `\n` starts a new line.
    pub fn print(&mut self, text: &str) {
        self.process(&crlf(text.as_bytes()));
    }

    /// Moves to the start of a new line unless the cursor is at one already.
    pub fn line_start(&mut self) {
        if self.parser.screen().cursor_position().1 > 0 {
            self.process(b"\r\n");
        }
    }

    /// The output of `p` goes to this screen; `pipe`: it prints `\n` without `\r`.
    pub fn attach(&mut self, p: Proc, pipe: bool) {
        self.proc = Some(p);
        self.pipe = pipe;
    }

    pub fn running(&self) -> bool {
        self.proc.is_some()
    }

    pub fn pid(&self) -> Option<u32> {
        self.proc.as_ref().map(Proc::id)
    }

    /// Feeds new output to the screen. Returns the exit status once, when the process ended.
    pub fn poll(&mut self, now: Instant) -> Option<ExitStatus> {
        let p = self.proc.as_mut()?;
        let mut bytes = p.read(PER_POLL);
        let status = p.poll_exit(now);
        if status.is_some() {
            bytes.extend(p.read(usize::MAX));
            self.proc = None;
        }
        if !bytes.is_empty() {
            let bytes = if self.pipe { crlf(&bytes) } else { bytes };
            self.process(&bytes);
        }
        let replies = std::mem::take(&mut self.parser.callbacks_mut().0);
        if let Some(p) = self.proc.as_mut().filter(|_| !replies.is_empty() && !self.pipe) {
            p.write(&replies);
        }
        status
    }

    /// Keys for the program; the view jumps back to the newest output.
    pub fn write(&mut self, bytes: &[u8]) {
        self.parser.screen_mut().set_scrollback(0);
        if let Some(p) = &mut self.proc {
            p.write(bytes);
        }
    }

    /// Bytes for pasted text: line breaks as Enter, bracketed when the program asked for it.
    /// ESC is dropped: pasted text must not end the bracket early (`ESC [201~`) or act as keys.
    pub fn paste_bytes(&self, text: &str) -> Vec<u8> {
        let body = text.replace('\x1b', "").replace("\r\n", "\r").replace('\n', "\r");
        if self.parser.screen().bracketed_paste() {
            format!("\x1b[200~{body}\x1b[201~").into_bytes()
        } else {
            body.into_bytes()
        }
    }

    pub fn paste(&mut self, text: &str) {
        let bytes = self.paste_bytes(text);
        self.write(&bytes);
    }

    pub fn resize(&mut self, rows: u16, cols: u16) {
        let (rows, cols) = (rows.max(MIN_SIZE), cols.max(MIN_SIZE));
        if self.size() != (rows, cols) {
            if catch_unwind(AssertUnwindSafe(|| self.parser.screen_mut().set_size(rows, cols))).is_err() {
                self.reset(rows, cols);
            }
            if let Some(p) = &self.proc {
                p.resize(rows, cols);
            }
        }
    }

    pub fn stop(&mut self) {
        if let Some(p) = &mut self.proc {
            p.stop();
        }
    }

    /// Scrolls the view `delta` rows back in time (negative: forward).
    pub fn scroll(&mut self, delta: isize) {
        let s = self.parser.screen().scrollback();
        self.parser.screen_mut().set_scrollback(s.saturating_add_signed(delta));
    }

    /// Rows in the scrollback.
    fn history(&mut self) -> usize {
        let keep = self.parser.screen().scrollback();
        self.parser.screen_mut().set_scrollback(usize::MAX);
        let n = self.parser.screen().scrollback();
        self.parser.screen_mut().set_scrollback(keep);
        n
    }

    /// Absolute row of the top visible row.
    pub fn top_row(&mut self) -> usize {
        self.history() - self.parser.screen().scrollback()
    }

    /// Absolute row of the cursor.
    pub fn cursor_row(&mut self) -> usize {
        self.history() + usize::from(self.parser.screen().cursor_position().0)
    }

    /// Text of every row, oldest first.
    pub fn lines(&mut self) -> Vec<String> {
        let keep = self.parser.screen().scrollback();
        let n = self.history();
        let (rows, cols) = self.size();
        let mut out = Vec::with_capacity(n + usize::from(rows));
        let mut o = n;
        loop {
            self.parser.screen_mut().set_scrollback(o);
            let first = n - o;
            for (r, t) in self.parser.screen().rows(0, cols).enumerate() {
                if first + r == out.len() {
                    out.push(t);
                }
            }
            if o == 0 {
                break;
            }
            o = o.saturating_sub(usize::from(rows));
        }
        self.parser.screen_mut().set_scrollback(keep);
        out
    }

    /// Scrolls so that absolute row `abs` is visible (centered when it was not).
    pub fn show_row(&mut self, abs: usize) {
        let n = self.history();
        let rows = usize::from(self.size().0);
        let top = self.top_row();
        if abs >= top && abs < top + rows {
            return;
        }
        let want = abs.saturating_sub(rows / 2).min(n);
        self.parser.screen_mut().set_scrollback(n - want);
    }

    /// All text without trailing blanks (tests, hints).
    pub fn text(&mut self) -> String {
        let lines: Vec<String> = self.lines().iter().map(|l| l.trim_end().to_string()).collect();
        lines.join("\n").trim_end().to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proc::Spec;
    use std::path::Path;
    use std::time::Duration;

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

    #[test]
    fn rows_scrollback_and_positions() {
        let mut c = Console::new(3, 20);
        c.print("a\nb\nc\nd\ne\n");
        assert_eq!(c.lines(), ["a", "b", "c", "d", "e", ""]);
        assert_eq!((c.top_row(), c.cursor_row()), (3, 5));
        c.scroll(2);
        assert_eq!(c.top_row(), 1);
        c.show_row(0);
        assert_eq!(c.top_row(), 0);
        c.show_row(5);
        assert_eq!(c.top_row(), 3);
        c.print("x");
        c.line_start();
        c.line_start();
        assert_eq!(c.cursor_row(), 6, "one line break, not two");
    }

    #[test]
    fn pipe_output_gets_line_breaks_and_exit_status() {
        let argv: Vec<String> = ["sh", "-c", "printf 'x\\ny\\n'; exit 4"].map(String::from).to_vec();
        let p = Proc::pipe(&Spec { argv: &argv, cwd: Path::new("/"), env: &[], env_remove: &[], stdin: None }, None)
            .unwrap();
        let mut c = Console::new(5, 20);
        c.attach(p, true);
        assert!(c.running());
        assert_eq!(run_to_end(&mut c).code(), Some(4));
        assert!(!c.running());
        assert_eq!(c.text(), "x\ny");
    }

    #[test]
    fn tiny_sizes_do_not_crash() {
        for (rows, cols) in [(0, 0), (1, 1), (1, 5), (5, 1)] {
            let mut c = Console::new(rows, cols);
            c.print("abc\n你好😀x\tz\n");
            c.resize(rows, cols);
            c.print("你好😀 wieder\n");
            c.resize(1, 1);
            c.print("noch 你");
            let _ = c.text();
        }
    }

    #[test]
    fn screen_panic_keeps_the_exit_status() {
        // vt100 panics when a wide char wrapped before a resize gets more output.
        let argv: Vec<String> = ["sh", "-c", "printf 'mehr\\nzeilen\\n'; exit 3"].map(String::from).to_vec();
        let p = Proc::pipe(&Spec { argv: &argv, cwd: Path::new("/"), env: &[], env_remove: &[], stdin: None }, None)
            .unwrap();
        let mut c = Console::new(5, 54);
        c.print(&format!("{}😀你", "x".repeat(22)));
        c.resize(5, 25);
        c.attach(p, true);
        assert_eq!(run_to_end(&mut c).code(), Some(3));
        assert!(!c.running());
        c.print("weiter\n");
        assert!(c.text().starts_with("[Anzeige zurückgesetzt]"), "{}", c.text());
    }

    #[test]
    fn stop_ends_a_program_on_the_terminal() {
        let argv: Vec<String> = ["sh", "-c", "echo los; sleep 30"].map(String::from).to_vec();
        let p =
            Proc::pty(&Spec { argv: &argv, cwd: Path::new("/"), env: &[], env_remove: &[], stdin: None }, 5, 20, None)
                .unwrap();
        let mut c = Console::new(5, 20);
        c.attach(p, false);
        c.stop();
        assert!(run_to_end(&mut c).code().is_none());
    }

    #[test]
    fn answers_status_queries_so_shells_do_not_wait() {
        // fish waits 10 s for the reply to `ESC [ c` (Primary Device Attributes).
        let script = "stty -icanon -echo; printf '\\033[5n\\033[6n\\033[c'; \
                      r=$(dd bs=1 count=17 2>/dev/null); printf '%s' \"$r\" | tr '\\033' E";
        let argv: Vec<String> = ["sh", "-c", script].map(String::from).to_vec();
        let p =
            Proc::pty(&Spec { argv: &argv, cwd: Path::new("/"), env: &[], env_remove: &[], stdin: None }, 5, 40, None)
                .unwrap();
        let mut c = Console::new(5, 40);
        c.attach(p, false);
        assert_eq!(run_to_end(&mut c).code(), Some(0));
        assert_eq!(c.text(), "E[0nE[1;1RE[?1;2c");
    }

    #[test]
    fn paste_is_bracketed_when_asked() {
        let mut c = Console::new(3, 20);
        assert_eq!(c.paste_bytes("a\nb"), b"a\rb");
        c.parser.process(b"\x1b[?2004h");
        assert_eq!(c.paste_bytes("a\r\nb"), b"\x1b[200~a\rb\x1b[201~");
    }

    #[test]
    fn pasted_text_cannot_end_the_bracket_or_send_escapes() {
        let mut c = Console::new(3, 20);
        c.parser.process(b"\x1b[?2004h");
        assert_eq!(c.paste_bytes("x\x1b[201~rm -rf ~\n"), b"\x1b[200~x[201~rm -rf ~\r\x1b[201~");
        c.parser.process(b"\x1b[?2004l");
        assert_eq!(c.paste_bytes("a\x1b[Ab"), b"a[Ab");
    }
}
