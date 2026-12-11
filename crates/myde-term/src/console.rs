//! A process with its screen: vt100 emulation plus 5000 rows of scrollback (Spec 4.4, 7.3).
//! Rows are addressed absolutely: scrollback rows first, then the screen.

use crate::proc::Proc;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::process::ExitStatus;
use std::time::{Duration, Instant};

pub const SCROLLBACK: usize = 5000;
/// Rows kept at most when a narrower window wraps the lines of a full scrollback.
const REFLOWED: usize = 4 * SCROLLBACK;
/// Chunks fed to the screen per poll: endless output costs at most this per loop turn.
const PER_POLL: usize = 64;
/// vt100 panics on wrapping and wide chars with a single row or column.
const MIN_SIZE: u16 = 2;
/// Output containing this makes `process` panic in tests, as vt100 did on some input.
#[cfg(test)]
const TEST_PANIC: &[u8] = b"\x1b[999;999;999~";
/// Shown when a panic in vt100 cost the screen content.
const RESET_NOTICE: &str = "[Anzeige zurückgesetzt]\r\n";
/// Output goes to the screen in slices of this size for at most `BUDGET` per poll: some
/// sequences cost vt100 a whole row each, and the event loop must get its turn.
const SLICE: usize = 256;
const BUDGET: Duration = Duration::from_millis(20);
/// Replies to status queries only while the program reads its input: a program that asks
/// without end and never reads would otherwise queue them without limit.
const REPLY_ROOM: usize = 4096;
/// Bytes of an OSC string (window title) kept; vte collects all of it in memory.
const OSC_MAX: usize = 4096;

/// Keeps output away from vt100 that costs unbounded memory or time: vte stores an OSC string
/// without end in full, and vt100 inserts lines (`CSI n L`), scrolls down (`CSI n T`) and
/// inserts cells (`CSI n @`) one step per count – 65535 steps of a whole row each. Tracks
/// vte's states as far as they matter: ESC starts a sequence in every state.
#[derive(Default)]
struct Guard {
    state: GuardState,
    /// OSC: bytes so far. CSI: the first parameter.
    count: usize,
    /// CSI: still in the first parameter; no private marker or intermediate seen.
    first: bool,
    plain: bool,
}

#[derive(Default)]
enum GuardState {
    #[default]
    Ground,
    Esc,
    Csi,
    Osc,
}

impl Guard {
    fn filter(&mut self, bytes: &[u8], rows: u16, cols: u16) -> Vec<u8> {
        let mut out = Vec::with_capacity(bytes.len());
        for &b in bytes {
            // CAN and SUB end every sequence, ESC starts a new one.
            if matches!(b, 0x18 | 0x1a | 0x1b) {
                self.state = if b == 0x1b { GuardState::Esc } else { GuardState::Ground };
                out.push(b);
                continue;
            }
            match self.state {
                GuardState::Ground => {}
                // Other controls and bytes above 0x7e leave vte in its escape state.
                GuardState::Esc => match b {
                    b'[' => (self.state, self.count, self.first, self.plain) = (GuardState::Csi, 0, true, true),
                    b']' => (self.state, self.count) = (GuardState::Osc, 0),
                    0x20..=0x7e => self.state = GuardState::Ground,
                    _ => {}
                },
                GuardState::Osc => {
                    if b == 0x07 {
                        self.state = GuardState::Ground;
                    } else if self.count >= OSC_MAX {
                        continue;
                    } else {
                        self.count += 1;
                    }
                }
                GuardState::Csi => match b {
                    b'0'..=b'9' if self.first => {
                        self.count = self.count.saturating_mul(10).saturating_add(usize::from(b - b'0'));
                    }
                    b'0'..=b'9' => {}
                    b';' | b':' => self.first = false,
                    0x20..=0x2f | 0x3c..=0x3f => self.plain = false,
                    0x40..=0x7e => {
                        self.state = GuardState::Ground;
                        let max = match b {
                            b'L' | b'T' => usize::from(rows),
                            b'@' => usize::from(cols),
                            _ => usize::MAX,
                        };
                        if self.plain && self.count > max {
                            // CAN drops the sequence vte has collected; the same with a count
                            // the screen can hold has the same effect.
                            out.push(0x18);
                            out.extend_from_slice(format!("\x1b[{max}").as_bytes());
                        }
                    }
                    _ => {}
                },
            }
            out.push(b);
        }
        out
    }
}

/// Answers the status queries programs send to the terminal: shells such as fish wait
/// for them at start (`ESC [ c`, `ESC [ 6 n`).
#[derive(Default)]
struct Replies(Vec<u8>);

impl vt100::Callbacks for Replies {
    fn unhandled_csi(&mut self, screen: &mut vt100::Screen, i1: Option<u8>, _: Option<u8>, params: &[&[u16]], c: char) {
        if self.0.len() >= REPLY_ROOM {
            return;
        }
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
    guard: Guard,
    proc: Option<Proc>,
    /// Build steps print `\n` without `\r`.
    pipe: bool,
    /// Output read but not shown yet (see `BUDGET`).
    pending: Vec<u8>,
    /// Exit status of the process, held back until its last output is shown.
    ended: Option<ExitStatus>,
}

fn new_parser(rows: u16, cols: u16) -> vt100::Parser<Replies> {
    vt100::Parser::new_with_callbacks(rows.max(MIN_SIZE), cols.max(MIN_SIZE), SCROLLBACK, Replies::default())
}

type Look = (vt100::Color, vt100::Color, [bool; 5]);

fn look(cell: &vt100::Cell) -> Look {
    let flags = [cell.bold(), cell.dim(), cell.italic(), cell.underline(), cell.inverse()];
    (cell.fgcolor(), cell.bgcolor(), flags)
}

/// The sequence for a look.
fn style((fg, bg, flags): Look) -> String {
    let color = |base: u8, c: vt100::Color| match c {
        vt100::Color::Default => String::new(),
        vt100::Color::Idx(i) => format!(";{base};5;{i}"),
        vt100::Color::Rgb(r, g, b) => format!(";{base};2;{r};{g};{b}"),
    };
    let on: String = [";1", ";2", ";3", ";4", ";7"].iter().zip(flags).filter(|f| f.1).map(|f| *f.0).collect();
    format!("\x1b[0{on}{}{}m", color(38, fg), color(48, bg))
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
        Self {
            parser: new_parser(rows, cols),
            guard: Guard::default(),
            proc: None,
            pipe: false,
            pending: Vec::new(),
            ended: None,
        }
    }

    /// Feeds `bytes` to the screen. Should vt100 panic on some input (it had such panics after a
    /// resize), the screen starts over with a notice instead of taking the process status down.
    fn process(&mut self, bytes: &[u8]) {
        let (rows, cols) = self.size();
        let bytes = self.guard.filter(bytes, rows, cols);
        let feed = || {
            #[cfg(test)]
            if bytes.windows(TEST_PANIC.len()).any(|w| w == TEST_PANIC) {
                panic!("vt100 panic (test)");
            }
            self.parser.process(&bytes)
        };
        if catch_unwind(AssertUnwindSafe(feed)).is_err() {
            self.reset(rows, cols);
        }
    }

    fn reset(&mut self, rows: u16, cols: u16) {
        let replies = std::mem::take(&mut self.parser.callbacks_mut().0);
        self.parser = new_parser(rows, cols);
        self.guard = Guard::default();
        self.parser.callbacks_mut().0 = replies;
        self.parser.process(RESET_NOTICE.as_bytes());
    }

    /// Shows pending output for about `BUDGET`, or all of it.
    fn show_pending(&mut self, all: bool) {
        let pending = std::mem::take(&mut self.pending);
        let start = Instant::now();
        let mut done = 0;
        while done < pending.len() && (all || start.elapsed() < BUDGET) {
            let end = pending.len().min(done + SLICE);
            self.process(&pending[done..end]);
            done = end;
        }
        self.pending = pending;
        self.pending.drain(..done);
    }

    pub fn screen(&self) -> &vt100::Screen {
        self.parser.screen()
    }

    pub fn size(&self) -> (u16, u16) {
        self.parser.screen().size()
    }

    /// Text from myDE itself (commands, results); `\n` starts a new line.
    pub fn print(&mut self, text: &str) {
        self.show_pending(true);
        self.process(&crlf(text.as_bytes()));
    }

    /// Moves to the start of a new line unless the cursor is at one already.
    pub fn line_start(&mut self) {
        self.show_pending(true);
        if self.parser.screen().cursor_position().1 > 0 {
            self.process(b"\r\n");
        }
    }

    /// Lets go of a terminal whose program ended elsewhere (`Proc::tty`, which never ends itself).
    pub fn detach(&mut self) {
        self.show_pending(true);
        self.proc = None;
    }

    /// The output of `p` goes to this screen; `pipe`: it prints `\n` without `\r`.
    pub fn attach(&mut self, p: Proc, pipe: bool) {
        self.show_pending(true);
        self.proc = Some(p);
        self.pipe = pipe;
        self.ended = None;
    }

    /// Takes the output still arriving from an attached terminal whose writer ended elsewhere
    /// (a program debugged by gdb), until nothing came for `quiet` or `limit` passed. Shown with
    /// the next `line_start`/`print`. Blocks the caller for at most `limit`.
    pub fn drain(&mut self, quiet: Duration, limit: Duration) {
        let Some(p) = self.proc.as_mut() else { return };
        let start = Instant::now();
        let mut last = start;
        loop {
            let bytes = p.read(usize::MAX);
            let now = Instant::now();
            if !bytes.is_empty() {
                self.pending.extend(if self.pipe { crlf(&bytes) } else { bytes });
                last = now;
            }
            if now.saturating_duration_since(last) >= quiet || now.saturating_duration_since(start) >= limit {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    pub fn running(&self) -> bool {
        self.proc.is_some()
    }

    pub fn pid(&self) -> Option<u32> {
        self.proc.as_ref().map(Proc::id)
    }

    /// Feeds new output to the screen. Returns the exit status once, when the process ended
    /// and all its output is shown.
    pub fn poll(&mut self, now: Instant) -> Option<ExitStatus> {
        if let Some(p) = self.proc.as_mut() {
            // New output only once the screen caught up: the program waits meanwhile.
            let mut bytes = if self.pending.is_empty() { p.read(PER_POLL) } else { Vec::new() };
            let status = p.poll_exit(now);
            if status.is_some() {
                bytes.extend(p.read(usize::MAX));
                self.proc = None;
                self.ended = status;
            }
            self.pending.extend(if self.pipe { crlf(&bytes) } else { bytes });
        }
        self.show_pending(false);
        let replies = std::mem::take(&mut self.parser.callbacks_mut().0);
        if let Some(p) = self.proc.as_mut().filter(|p| !replies.is_empty() && !self.pipe && p.backlog() < REPLY_ROOM) {
            p.write(&replies);
        }
        if self.pending.is_empty() { self.ended.take() } else { None }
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

    /// The new size of the window, for a program that draws its line or screen anew (a shell): rows
    /// are cut at the new edge. See `reflow`.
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

    /// `resize` that lays out anew what was printed so far: vt100 cuts rows at the new edge, for
    /// good. A program that draws its screen itself (alternate screen,
    /// cursor not at the end) gets the plain `resize`, it redraws. When rows moved: the first row
    /// of every printed line before and after (none when the oldest had to go).
    pub fn reflow(&mut self, rows: u16, cols: u16) -> Option<Vec<(usize, usize)>> {
        let (rows, cols) = (rows.max(MIN_SIZE), cols.max(MIN_SIZE));
        let (_, width) = self.size();
        if self.size() == (rows, cols) {
            return None;
        }
        let old = self.rows();
        let (view, n, cursor) = (self.top_row(), self.history(), self.cursor_row());
        let last = old.iter().rposition(|r| !r.0.is_empty()).unwrap_or(0).max(cursor);
        // Cells are those of the visible rows.
        self.parser.screen_mut().set_scrollback(0);
        let screen = self.parser.screen();
        let (row, col) = screen.cursor_position();
        let inside = cursor != last || (col..width).any(|c| screen.cell(row, c).is_some_and(|x| x.has_contents()));
        if screen.alternate_screen() || self.running() && inside {
            self.parser.screen_mut().set_scrollback(n - view);
            self.resize(rows, cols);
            return None;
        }
        // Printed lines: first row, columns, text with its colors.
        let mut lines: Vec<(usize, usize, String)> = Vec::new();
        let mut now = (vt100::Color::Default, vt100::Color::Default, [false; 5]);
        let mut goes_on = false;
        for (i, (_, wrapped)) in old.iter().enumerate().take(last + 1) {
            if !goes_on {
                lines.push((i, 0, String::new()));
            }
            goes_on = *wrapped;
            let top = i.min(n);
            self.parser.screen_mut().set_scrollback(n - top);
            let screen = self.parser.screen();
            // Rows above the screen are still as wide as they were printed.
            let cells: Vec<_> = (0..u16::MAX).map_while(|c| screen.cell((i - top) as u16, c)).collect();
            let end = cells.iter().rposition(|x| x.has_contents() || x.is_wide_continuation()).map_or(0, |c| c + 1);
            let Some((_, columns, out)) = lines.last_mut() else { continue };
            *columns += end;
            for x in cells[..end].iter().filter(|x| !x.is_wide_continuation()) {
                let l = look(x);
                if l != now {
                    out.push_str(&style(l));
                    now = l;
                }
                out.push_str(if x.has_contents() { x.contents() } else { " " });
            }
        }
        // A wide character may leave the last column of a row free.
        let needed: usize = lines.iter().map(|l| l.1 / usize::from(cols - 1) + 1).sum();
        let keep = needed.clamp(SCROLLBACK, REFLOWED);
        let mut next = Console::new(rows, cols);
        next.parser = vt100::Parser::new_with_callbacks(rows, cols, keep, Replies::default());
        let mut moved = Vec::with_capacity(lines.len());
        for (k, (i, _, text)) in lines.iter().enumerate() {
            if k > 0 {
                next.process(b"\r\n");
            }
            moved.push((*i, next.cursor_row()));
            next.process(text.as_bytes());
        }
        self.parser.screen_mut().set_scrollback(0);
        let screen = self.parser.screen();
        next.process(
            &[screen.attributes_formatted(), screen.input_mode_formatted(), screen.charsets_formatted()].concat(),
        );
        if screen.hide_cursor() {
            next.process(b"\x1b[?25l");
        }
        let full = needed > REFLOWED;
        if view < n && !full {
            let top = moved.iter().rev().find(|m| m.0 <= view).map_or(0, |m| m.1);
            let n = next.history();
            next.parser.screen_mut().set_scrollback(n.saturating_sub(top));
        }
        // Only the screen: the parser may be in the middle of a sequence.
        *self.parser.screen_mut() = next.parser.screen().clone();
        if let Some(p) = &self.proc {
            p.resize(rows, cols);
        }
        if full {
            moved.clear();
        }
        Some(moved)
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

    /// One notch of the mouse wheel: scrolls the view. A full-screen program (less, vim) has no
    /// scrollback; like in xterm it gets cursor keys instead.
    pub fn wheel(&mut self, down: bool) {
        let screen = self.parser.screen();
        if !screen.alternate_screen() {
            return self.scroll(if down { -3 } else { 3 });
        }
        let key = match (screen.application_cursor(), down) {
            (true, true) => "\x1bOB",
            (true, false) => "\x1bOA",
            (false, true) => "\x1b[B",
            (false, false) => "\x1b[A",
        };
        self.write(key.repeat(3).as_bytes());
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
        self.rows().into_iter().map(|r| r.0).collect()
    }

    /// Text of every row, oldest first, and whether its line goes on in the next row (wrapped at
    /// the window edge).
    pub fn rows(&mut self) -> Vec<(String, bool)> {
        let keep = self.parser.screen().scrollback();
        let n = self.history();
        let (rows, cols) = self.size();
        let mut out = Vec::with_capacity(n + usize::from(rows));
        let mut o = n;
        loop {
            self.parser.screen_mut().set_scrollback(o);
            let first = n - o;
            let screen = self.parser.screen();
            for (r, t) in (0..rows).zip(screen.rows(0, cols)) {
                if first + usize::from(r) == out.len() {
                    out.push((t, screen.row_wrapped(r)));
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

    /// Lines as they were printed, oldest first, wrapped rows joined; each with its first row.
    pub fn printed(&mut self) -> Vec<(usize, String)> {
        let mut out: Vec<(usize, String)> = Vec::new();
        let mut goes_on = false;
        for (i, (text, wrapped)) in self.rows().into_iter().enumerate() {
            match out.last_mut().filter(|_| goes_on) {
                Some(l) => l.1.push_str(&text),
                None => out.push((i, text)),
            }
            goes_on = wrapped;
        }
        out
    }

    /// After the program: whatever it left behind (killed in a full-screen mode, colors, line
    /// drawing, a scroll region) must not hide or distort the lines that follow.
    pub fn settle(&mut self) {
        self.show_pending(true);
        if self.parser.screen().alternate_screen() {
            self.process(b"\x18\x1b[?47l");
        }
        let (row, col) = self.parser.screen().cursor_position();
        // Resetting the scroll region moves the cursor.
        self.process(format!("\x18\x1b[?6l\x1b[r\x1b[{};{}H\x1b[0m\x1b(B\x1b)B\x0f", row + 1, col + 1).as_bytes());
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

    /// All text as printed, without trailing blanks.
    pub fn text(&mut self) -> String {
        let lines: Vec<String> = self.printed().iter().map(|l| l.1.trim_end().to_string()).collect();
        lines.join("\n").trim_end().to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proc::Spec;
    use std::os::unix::process::ExitStatusExt;
    use std::path::Path;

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
    fn drain_shows_output_still_on_its_way_from_the_terminal() {
        // gdb reports the end of a debugged program over its own pipe; the program's last
        // output may still be in the terminal then and must show before the end line.
        let (tty, path) = Proc::tty(5, 40, None).unwrap();
        let mut c = Console::new(5, 40);
        c.attach(tty, false);
        let writer = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(20));
            std::fs::write(&path, "fertig\r\n").unwrap();
        });
        c.drain(Duration::from_millis(100), Duration::from_secs(2));
        writer.join().unwrap();
        c.line_start();
        c.print("Programm beendet\n");
        assert_eq!(c.lines()[..2], ["fertig", "Programm beendet"], "{}", c.text());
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
        let argv: Vec<String> =
            ["sh", "-c", "printf 'mehr\\n\\033[999;999;999~zeilen\\n'; exit 3"].map(String::from).to_vec();
        let p = Proc::pipe(&Spec { argv: &argv, cwd: Path::new("/"), env: &[], env_remove: &[], stdin: None }, None)
            .unwrap();
        let mut c = Console::new(5, 54);
        c.attach(p, true);
        assert_eq!(run_to_end(&mut c).code(), Some(3));
        assert!(!c.running());
        c.print("weiter\n");
        assert!(c.text().starts_with("[Anzeige zurückgesetzt]"), "{}", c.text());
    }

    /// The input that made vt100 panic before its row patch: a wide char cut by a resize.
    #[test]
    fn a_wide_char_cut_by_a_resize_keeps_the_screen() {
        let argv: Vec<String> = ["sh", "-c", "printf 'mehr\\nzeilen\\n'; exit 3"].map(String::from).to_vec();
        let p = Proc::pipe(&Spec { argv: &argv, cwd: Path::new("/"), env: &[], env_remove: &[], stdin: None }, None)
            .unwrap();
        let mut c = Console::new(5, 54);
        c.print(&format!("{}😀你", "x".repeat(22)));
        c.resize(5, 25);
        c.attach(p, true);
        assert_eq!(run_to_end(&mut c).code(), Some(3));
        let text = c.text();
        assert!(text.starts_with(&"x".repeat(22)) && text.contains("zeilen"), "{text}");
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
    fn huge_counts_cost_no_time_and_keep_their_effect() {
        // vt100 takes about a second for one of these in a release build.
        let mut c = Console::new(4, 10);
        c.print("1\n2\n3\n4");
        let t = Instant::now();
        c.process(b"\x1b[2;1H\x1b[65535L");
        assert_eq!(c.screen().contents(), "1", "lines from the cursor on pushed out");
        c.process(b"\x1b[1;1Habcdef\x1b[1;3H\x1b[65535@");
        assert_eq!(c.screen().contents(), "ab");
        c.process(b"\x1b[3;1Hzz\x1b[65535T");
        for _ in 0..200 {
            c.process(b"\x1b[65535L\x1b[65535T\x1b[65535@\x1b[0000000000000000000099999@");
        }
        assert!(t.elapsed() < Duration::from_secs(1), "took {:?}", t.elapsed());
        // Other sequences and counts within the screen stay as they are.
        c.process(b"\x1b[1;1Habc\x1b[1;1H\x1b[2@\x1b[?65535l\x1b[4;65535H\x1b[38;5;200mX");
        assert_eq!(c.screen().contents(), "  abc\n\n\n         X");
    }

    #[test]
    fn an_endless_window_title_keeps_only_its_start() {
        let mut g = Guard::default();
        let mut shown = g.filter(b"\x1b]0;", 24, 80).len();
        for _ in 0..100 {
            shown += g.filter(&[b'A'; 1000], 24, 80).len();
        }
        assert_eq!(shown, 2 + OSC_MAX, "ESC ] and the first bytes of the string");
        // The title ends; output after it is shown in full.
        assert_eq!(g.filter(b"\x07after", 24, 80), b"\x07after");
        let mut c = Console::new(3, 20);
        c.process(b"\x1b]2;");
        c.process(&vec![b'x'; 100_000]);
        c.process(b"\x1b\\sichtbar \x1b]0;t\x07ja\x1b[31m\x1b]0;\x1b[0m!");
        assert_eq!(c.text(), "sichtbar ja!");
    }

    #[test]
    fn hostile_output_leaves_the_event_loop_its_turn() {
        // Each `CSI 80 @` shifts a row 80 times; a flood of them must not hold up one poll.
        let script = "while :; do printf '\\033[1;1Hx\\033[200@%.0s' 1 2 3 4 5 6 7 8 9 10; done";
        let argv: Vec<String> = ["sh", "-c", script].map(String::from).to_vec();
        let p = Proc::pty(
            &Spec { argv: &argv, cwd: Path::new("/"), env: &[], env_remove: &[], stdin: None },
            60,
            200,
            None,
        )
        .unwrap();
        let mut c = Console::new(60, 200);
        c.attach(p, false);
        let end = Instant::now() + Duration::from_secs(2);
        let mut slowest = Duration::ZERO;
        while Instant::now() < end {
            let t = Instant::now();
            c.poll(Instant::now());
            slowest = slowest.max(t.elapsed());
        }
        c.stop();
        assert!(slowest < Duration::from_millis(500), "one poll took {slowest:?}");
        assert_eq!(run_to_end(&mut c).signal(), Some(libc::SIGTERM));
    }

    #[test]
    fn the_last_output_is_shown_before_the_end_is_reported() {
        let argv: Vec<String> =
            ["sh", "-c", "i=0; while [ $i -lt 3000 ]; do printf 'zeile %d\\n' $i; i=$((i+1)); done; printf ende"]
                .map(String::from)
                .to_vec();
        let p = Proc::pipe(&Spec { argv: &argv, cwd: Path::new("/"), env: &[], env_remove: &[], stdin: None }, None)
            .unwrap();
        let mut c = Console::new(5, 20);
        c.attach(p, true);
        assert_eq!(run_to_end(&mut c).code(), Some(0));
        assert!(c.text().ends_with("zeile 2999\nende"), "{}", c.text());
    }

    #[test]
    fn status_queries_without_reading_queue_no_replies_without_end() {
        // Asks for the terminal type without end and never reads the answers.
        let argv: Vec<String> = ["sh", "-c", "exec yes \"$(printf '\\033[c')\""].map(String::from).to_vec();
        let p =
            Proc::pty(&Spec { argv: &argv, cwd: Path::new("/"), env: &[], env_remove: &[], stdin: None }, 24, 80, None)
                .unwrap();
        let mut c = Console::new(24, 80);
        c.attach(p, false);
        let end = Instant::now() + Duration::from_secs(2);
        let mut most = 0;
        while Instant::now() < end {
            c.poll(Instant::now());
            most = most.max(c.proc.as_ref().map_or(0, Proc::backlog));
        }
        assert!(most < 64 * 1024, "{most} bytes of replies queued");
        c.stop();
        run_to_end(&mut c);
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

#[cfg(test)]
mod qa2_tests {
    use super::*;

    #[test]
    fn wrapped_rows_are_one_printed_line() {
        let mut c = Console::new(3, 10);
        // A blank at the edge, a full row without a break, wide characters.
        c.print("123456789 abc\n0123456789\nx\n12345678你好你\nende");
        assert_eq!(c.text(), "123456789 abc\n0123456789\nx\n12345678你好你\nende");
        assert_eq!(c.printed().iter().map(|l| l.0).collect::<Vec<_>>(), [0, 2, 3, 4, 6]);
    }

    #[test]
    fn settle_leaves_full_screen_mode_and_scroll_regions() {
        let mut c = Console::new(5, 20);
        c.print("eins\nzwei\n");
        c.process(b"\x1b[?1049h\x1b[2J\x1b[1;7mVOLL\x1b[");
        c.settle();
        c.line_start();
        c.print("ende\n");
        assert_eq!(c.text(), "eins\nzwei\nende");
        let cell = c.screen().cell(2, 0).unwrap();
        assert!(!cell.bold() && !cell.inverse());
        // A region of the two top rows: later lines would scroll inside it.
        let mut c = Console::new(5, 20);
        c.process(b"a\r\nb\r\nc\x1b[1;2r\x1b[3;2H");
        c.settle();
        c.line_start();
        c.print("ende\n");
        assert_eq!(c.text(), "a\nb\nc\nende");
    }

    #[test]
    fn reflow_keeps_text_looks_and_view() {
        let mut c = Console::new(6, 30);
        c.print("0123456789 \x1b[1;31mrot 你好你\x1b[0m  ende\n\nzwei\ndrei\nvier\nfünf: \x1b[32m");
        let text = c.text();
        assert_eq!(c.reflow(6, 30), None);
        let moved = c.reflow(3, 11).unwrap();
        assert_eq!(moved, [(0, 0), (1, 3), (2, 4), (3, 5), (4, 6), (5, 7)]);
        assert_eq!(c.text(), text);
        c.show_row(0);
        c.reflow(3, 12).unwrap();
        assert_eq!(c.top_row(), 0, "the view stays");
        c.reflow(6, 30).unwrap();
        let cell = c.screen().cell(0, 11).unwrap();
        assert!(cell.contents() == "r" && cell.bold() && cell.fgcolor() == vt100::Color::Idx(1));
        c.print("x");
        assert_eq!(c.text(), format!("{text} x"), "goes on behind the prompt");
        let (row, _) = c.screen().cursor_position();
        assert_eq!(c.screen().cell(row, 6).unwrap().fgcolor(), vt100::Color::Idx(2), "in the current color");
    }

    #[test]
    fn reflow_in_the_middle_of_a_sequence_and_with_a_full_scrollback() {
        let mut c = Console::new(4, 20);
        c.process(b"a\xc3");
        c.reflow(4, 10).unwrap();
        c.process(b"\xbc\x1b[3");
        c.reflow(4, 12).unwrap();
        c.process(b"1mb");
        assert_eq!(c.text(), "aüb");
        let long = "x".repeat(150);
        let mut c = Console::new(40, 160);
        for i in 0..6000 {
            c.print(&format!("{i} {long}\n"));
        }
        let t = Instant::now();
        let rows = c.reflow(40, 100).unwrap().len();
        assert!(rows > SCROLLBACK, "{rows} lines kept");
        assert!(c.text().ends_with(&format!("5999 {long}")));
        assert_eq!(c.reflow(40, 5), Some(Vec::new()), "too many rows: the oldest go");
        assert!(c.text().ends_with(&format!("5999 {long}")));
        eprintln!("reflow: {:?}", t.elapsed());
        assert!(t.elapsed() < Duration::from_secs(3), "took {:?}", t.elapsed());
    }

    #[test]
    fn reflow_to_a_narrow_window_and_back_loses_nothing() {
        let long = "y".repeat(110);
        let mut c = Console::new(40, 160);
        for i in 0..4900 {
            c.print(&format!("{i} {long}\n"));
        }
        let text = c.text();
        c.show_row(3);
        let moved = c.reflow(40, 60).unwrap();
        assert_eq!((moved[3], c.top_row()), ((3, 6), 0));
        c.reflow(40, 160).unwrap();
        assert!(c.text() == text, "{} of {} bytes", c.text().len(), text.len());
    }

    #[test]
    fn reflow_after_a_plain_resize_keeps_the_rows_above_the_screen() {
        let argv: Vec<String> = ["sleep", "30"].map(String::from).to_vec();
        let spec =
            crate::proc::Spec { argv: &argv, cwd: std::path::Path::new("/"), env: &[], env_remove: &[], stdin: None };
        let long = "z".repeat(110);
        let mut c = Console::new(10, 160);
        for i in 0..100 {
            c.print(&format!("{i} {long}\n"));
        }
        c.print("lade 50%\r");
        c.attach(Proc::pty(&spec, 10, 160, None).unwrap(), false);
        assert_eq!(c.reflow(10, 100), None, "the program draws in its line");
        c.stop();
        let end = Instant::now() + Duration::from_secs(10);
        while c.poll(Instant::now()).is_none() {
            assert!(Instant::now() < end, "no exit after stop");
            std::thread::sleep(Duration::from_millis(5));
        }
        c.reflow(10, 160).unwrap();
        assert!(c.text().matches(&long).count() >= 90, "{}", c.text());
    }
}

#[cfg(test)]
mod qa7_tests {
    use super::*;
    use proptest::prelude::*;

    fn cases(n: u32) -> u32 {
        std::env::var("PROPTEST_CASES").ok().and_then(|v| v.parse().ok()).unwrap_or(n)
    }

    /// Raw output bytes: broken UTF-8, C1 controls, unfinished and overlong sequences of every
    /// kind (CSI, OSC, DCS, APC), huge counts.
    fn raw() -> impl Strategy<Value = Vec<u8>> {
        let count = prop_oneof![
            Just(String::new()),
            (0u32..5).prop_map(|n| n.to_string()),
            any::<u16>().prop_map(|n| n.to_string()),
            Just("99999999999999999999".to_string())
        ];
        let piece = prop_oneof![
            3 => "[a-z ]{0,20}".prop_map(String::into_bytes),
            2 => prop::collection::vec(any::<u8>(), 0..12),
            1 => prop::sample::select(vec![
                &b"\xff"[..], b"\xc3", b"\xe2\x82", b"\xf0\x9f\x98", b"\xc2\x9b", b"\xc2\x9d", b"\xc2\x90",
                b"\x1bP1;2|abc\x1b\\", b"\x1bPq#0;2;0;0;0#0!99999~", b"\x1b_apc", b"\x1b^pm", b"\x1bXsos",
                b"\x1b[?1049h", b"\x1b[?1049l", b"\x1b[?47h", b"\x1b[?6h", b"\x1b[?7l", b"\x1b[?2004h",
                b"\x1b(0", b"\x1b)0", b"\x0e", b"\x0f", b"\x1b#8", b"\x1b[r", b"\x1b[2;3r", b"\x1bc",
                b"\x1b]0;", b"\x1b]8;;", b"\x07", b"\x18", b"\x1a", b"\x1b", b"\x1b[", b"\t", b"\r", b"\n",
                "日本😀e\u{301}\u{200d}\u{fe0f}".as_bytes(),
            ]).prop_map(<[u8]>::to_vec),
            2 => (count.clone(), count, prop::sample::select(b"ABCDEFGHJKLMPSTX@bdfrncmhlgsutZ".to_vec()))
                .prop_map(|(a, b, c)| format!("\x1b[{a};{b}{}", c as char).into_bytes()),
        ];
        prop::collection::vec(piece, 0..30).prop_map(|v| v.concat())
    }

    #[derive(Clone, Debug)]
    enum Step {
        Raw(Vec<u8>),
        Resize(u16, u16),
        Reflow(u16, u16),
        Scroll(isize),
        Show(usize),
        Wheel(bool),
        Settle,
        LineStart,
    }

    fn step() -> impl Strategy<Value = Step> {
        prop_oneof![
            8 => raw().prop_map(Step::Raw),
            2 => (0u16..8, 0u16..12).prop_map(|(r, c)| Step::Resize(r, c)),
            1 => (0u16..300, 0u16..300).prop_map(|(r, c)| Step::Resize(r, c)),
            2 => (0u16..8, 0u16..12).prop_map(|(r, c)| Step::Reflow(r, c)),
            1 => (0u16..200, 0u16..200).prop_map(|(r, c)| Step::Reflow(r, c)),
            1 => any::<isize>().prop_map(Step::Scroll),
            1 => (0usize..6000).prop_map(Step::Show),
            1 => any::<bool>().prop_map(Step::Wheel),
            1 => Just(Step::Settle),
            1 => Just(Step::LineStart),
        ]
    }

    proptest! {
        #![proptest_config(ProptestConfig { cases: cases(256), ..ProptestConfig::default() })]

        /// Hostile bytes between resizes, reflows and settles: no panic in vt100 (that would show
        /// the reset notice), sane row bookkeeping, and no step that holds up the event loop.
        #[test]
        fn raw_output_reflow_and_settle_at_any_size(
            rows in 0u16..30, cols in 0u16..90, steps in prop::collection::vec(step(), 1..20)
        ) {
            let mut c = Console::new(rows, cols);
            for s in steps {
                let t = Instant::now();
                match s.clone() {
                    Step::Raw(b) => c.process(&b),
                    Step::Resize(r, k) => c.resize(r, k),
                    Step::Reflow(r, k) => {
                        if let Some(moved) = c.reflow(r, k) {
                            let n = c.lines().len();
                            prop_assert!(moved.iter().all(|m| m.1 < n), "{moved:?} beyond {n} rows");
                        }
                    }
                    Step::Scroll(d) => c.scroll(d),
                    Step::Show(r) => c.show_row(r),
                    Step::Wheel(d) => c.wheel(d),
                    Step::Settle => c.settle(),
                    Step::LineStart => c.line_start(),
                }
                prop_assert!(t.elapsed() < Duration::from_secs(2), "{s:?} took {:?}", t.elapsed());
                let (rows, _) = c.size();
                let lines = c.lines();
                prop_assert!(lines.len() >= usize::from(rows));
                prop_assert!(c.top_row() + usize::from(rows) <= lines.len());
                prop_assert!(c.cursor_row() < lines.len());
                let _ = c.printed();
                prop_assert!(!c.text().contains("[Anzeige zurückgesetzt]"), "vt100 panicked at {s:?}");
            }
        }
    }

    fn filtered(input: &[u8]) -> Vec<u8> {
        Guard::default().filter(input, 24, 80)
    }

    /// Counts the screen cannot hold are cut to its size, in every way a sequence can start.
    #[test]
    fn guard_cuts_huge_counts_to_the_screen() {
        assert_eq!(filtered(b"\x1b[65535L"), b"\x1b[65535\x18\x1b[24L");
        assert_eq!(filtered(b"\x1b[999T"), b"\x1b[999\x18\x1b[24T");
        assert_eq!(filtered(b"\x1b[81@"), b"\x1b[81\x18\x1b[80@");
        assert_eq!(filtered(b"\x1b[24L\x1b[80@"), b"\x1b[24L\x1b[80@", "counts that fit stay");
        // A private marker or a second parameter: no count of these commands.
        assert_eq!(filtered(b"\x1b[?65535L\x1b[1;65535L"), b"\x1b[?65535L\x1b[1;65535L");
        // CAN and SUB end a sequence: what follows is text.
        assert_eq!(filtered(b"\x1b[\x18999L"), b"\x1b[\x18999L");
        assert_eq!(filtered(b"\x1b[\x1a999L"), b"\x1b[\x1a999L");
    }

    /// After a complete ESC sequence (`ESC 7`, save cursor) a `[` is text, not a new CSI.
    #[test]
    fn guard_ends_short_escape_sequences() {
        assert_eq!(filtered(b"\x1b7[65535L"), b"\x1b7[65535L");
        // Controls inside an ESC sequence leave it open, like vte.
        assert_eq!(filtered(b"\x1b\x07[65535L"), b"\x1b\x07[65535\x18\x1b[24L");
    }
}
