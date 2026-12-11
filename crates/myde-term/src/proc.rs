//! Child processes of the Run window and the terminal. Programs and shells get a pseudo
//! terminal (real stdin, line buffering, colors); build steps one pipe for stdout and stderr.
//! A reader thread hands output over in bounded chunks: a program that prints without end
//! blocks in its own `write` instead of filling memory or freezing myDE. Input goes through a
//! writer thread, so a program that never reads cannot block myDE either.
//!
//! A program of the Run window gets a keeper process as session leader of its terminal: when
//! the program exits, its leftover children can still print, and the run ends only after them.

use std::ffi::CStr;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::time::{Duration, Instant};

pub type Waker = Arc<dyn Fn() + Send + Sync>;

/// Bytes per chunk; with `IN_FLIGHT` at most 128 KiB wait for the event loop.
pub const CHUNK: usize = 16 * 1024;
const IN_FLIGHT: usize = 8;
/// After `stop`, SIGKILL follows if the process still runs.
const KILL_AFTER: Duration = Duration::from_millis(500);
/// A process whose descendant left its group and keeps the terminal or pipe open still counts
/// as ended once it was reaped (for a Run program: its keeper, which waits for the group) and
/// reading found no new output for this long. Output the reader holds back because nobody read
/// it yet is no sign of such a descendant: it is the program's last output.
const LINGER: Duration = Duration::from_millis(300);
/// Drop gives a shell this long after SIGHUP to hang up its jobs, then SIGKILL follows.
const HANGUP_GRACE: Duration = Duration::from_millis(200);

pub struct Spec<'a> {
    pub argv: &'a [String],
    pub cwd: &'a Path,
    pub env: &'a [(&'a str, &'a str)],
    pub env_remove: &'a [&'a str],
    /// Standard input from this file instead of the terminal (`prog < file`); output stays there.
    pub stdin: Option<&'a Path>,
}

pub struct Proc {
    /// `None` for a bare terminal (`tty`) whose user is another process.
    child: Option<Child>,
    /// Keeps a bare terminal open while nobody else has it (reading the master would end).
    _slave: Option<File>,
    /// Pseudo terminal (resize); `None` for pipes.
    master: Option<File>,
    input: Option<Sender<Vec<u8>>>,
    /// Input bytes the writer thread has not handed to the terminal yet.
    backlog: Arc<AtomicUsize>,
    rx: Receiver<Vec<u8>>,
    eof: bool,
    /// Since when `read` has found no output (see `LINGER`); `None` after output.
    quiet_since: Option<Instant>,
    /// `stop` was asked for: once the process ended, whoever still keeps its output open gets
    /// `LINGER`, however much it prints.
    stopped: bool,
    stop_at: Option<Instant>,
    status: Option<(ExitStatus, Instant)>,
}

fn command(spec: &Spec) -> io::Result<Command> {
    let (prog, args) =
        spec.argv.split_first().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "leerer Befehl"))?;
    let mut cmd = Command::new(prog);
    cmd.args(args).current_dir(spec.cwd);
    for k in spec.env_remove {
        cmd.env_remove(k);
    }
    for (k, v) in spec.env {
        cmd.env(k, v);
    }
    Ok(cmd)
}

/// Master and slave side of a new pseudo terminal with the given size, and the slave's path.
fn open_pty(rows: u16, cols: u16) -> io::Result<(File, File, PathBuf)> {
    // SAFETY: libc calls on a descriptor we own; ptsname_r NUL-terminates `name` on success.
    unsafe {
        let fd = libc::posix_openpt(libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC);
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        let master = File::from_raw_fd(fd);
        if libc::grantpt(fd) != 0 || libc::unlockpt(fd) != 0 {
            return Err(io::Error::last_os_error());
        }
        let mut name = [0 as libc::c_char; 128];
        let rc = libc::ptsname_r(fd, name.as_mut_ptr(), name.len());
        if rc != 0 {
            return Err(io::Error::from_raw_os_error(rc));
        }
        let path = CStr::from_ptr(name.as_ptr()).to_string_lossy().into_owned();
        let slave =
            OpenOptions::new().read(true).write(true).custom_flags(libc::O_NOCTTY | libc::O_CLOEXEC).open(&path)?;
        set_size(&master, rows, cols);
        // No XON/XOFF: Ctrl+S out of habit (save) must not freeze the program's output.
        let mut t: libc::termios = std::mem::zeroed();
        if libc::tcgetattr(slave.as_raw_fd(), &mut t) == 0 {
            t.c_iflag &= !libc::IXON;
            libc::tcsetattr(slave.as_raw_fd(), libc::TCSANOW, &t);
        }
        Ok((master, slave, PathBuf::from(path)))
    }
}

fn set_size(master: &File, rows: u16, cols: u16) {
    let ws = libc::winsize { ws_row: rows.max(2), ws_col: cols.max(2), ws_xpixel: 0, ws_ypixel: 0 };
    // SAFETY: TIOCSWINSZ only reads the winsize behind the pointer.
    unsafe {
        libc::ioctl(master.as_raw_fd(), libc::TIOCSWINSZ, &ws);
    }
}

/// `io::pipe` (Rust 1.87): both ends close on exec.
fn pipe() -> io::Result<(File, File)> {
    let mut fds = [0; 2];
    // SAFETY: pipe2 writes two descriptors into the local array.
    if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: both descriptors are new, open and owned by nothing else.
    Ok(unsafe { (File::from_raw_fd(fds[0]), File::from_raw_fd(fds[1])) })
}

fn reader(mut src: impl Read + Send + 'static, wake: Option<Waker>) -> Receiver<Vec<u8>> {
    let (tx, rx) = mpsc::sync_channel::<Vec<u8>>(IN_FLIGHT);
    std::thread::spawn(move || {
        let mut buf = vec![0u8; CHUNK];
        loop {
            match src.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    if tx.send(buf[..n].to_vec()).is_err() {
                        return;
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                // EIO: every holder of the terminal's other side is gone.
                Err(_) => break,
            }
            if let Some(w) = &wake {
                w();
            }
        }
        drop(tx);
        if let Some(w) = &wake {
            w();
        }
    });
    rx
}

fn writer(mut dst: File, backlog: Arc<AtomicUsize>) -> Sender<Vec<u8>> {
    let (tx, rx) = mpsc::channel::<Vec<u8>>();
    std::thread::spawn(move || {
        while let Ok(bytes) = rx.recv() {
            let ok = dst.write_all(&bytes).is_ok();
            backlog.fetch_sub(bytes.len(), Ordering::Relaxed);
            if !ok {
                return;
            }
        }
    });
    tx
}

fn signal_group(pid: u32, sig: i32) {
    if let Ok(pid) = i32::try_from(pid) {
        if pid > 1 {
            // SAFETY: kill has no memory effects; a negative pid addresses the process group.
            unsafe {
                libc::kill(-pid, sig);
            }
        }
    }
}

/// Signals the keeper ignores: the terminal sends them to its whole foreground group, and they
/// are meant for the program. SIGTERM too, so that `stop` lets a program's handler still print.
const KEEPER_IGNORES: [libc::c_int; 6] =
    [libc::SIGINT, libc::SIGQUIT, libc::SIGTSTP, libc::SIGTTIN, libc::SIGTTOU, libc::SIGTERM];

/// Runs between fork and exec, as session leader of the new terminal: forks the program, which
/// returns `Ok` for std to exec it. The forked-from process stays as keeper, so the terminal is
/// not hung up when the program exits: it adopts orphaned descendants, reaps all of them and
/// then ends with the program's status. `Child` therefore ends only after the last descendant.
///
/// # Safety
/// Only in `pre_exec`: async-signal-safe calls only, no allocation, no panics.
unsafe fn keep_session() -> io::Result<()> {
    // SAFETY: plain syscalls; every pointer refers to a live local.
    unsafe {
        // Not inherited by the program; set before the fork so no orphan can slip past.
        if libc::prctl(libc::PR_SET_CHILD_SUBREAPER, 1 as libc::c_ulong, 0 as libc::c_ulong) < 0 {
            return Err(io::Error::last_os_error());
        }
        let program = libc::fork();
        if program < 0 {
            return Err(io::Error::last_os_error());
        }
        if program == 0 {
            return Ok(());
        }
        // std's exec-error pipe among them: `spawn` waits for its last writer to close.
        close_from(3);
        for sig in 1..=64 {
            let ignore = KEEPER_IGNORES.contains(&sig);
            set_action(sig, if ignore { libc::SIG_IGN } else { libc::SIG_DFL });
        }
        // Exit code 1 should `waitpid` ever fail.
        let mut status: libc::c_int = 1 << 8;
        while libc::waitpid(program, &mut status, 0) < 0 && interrupted() {}
        // Only the program's own group, like a shell: a daemon that left it with setsid() is
        // left to init instead of keeping the run going. Polled: a blocking wait for the group
        // would not notice a child leaving it and wait for that child after all.
        let group = libc::getpgrp();
        let pause = libc::timespec { tv_sec: 0, tv_nsec: 20_000_000 };
        loop {
            match libc::waitpid(-group, std::ptr::null_mut(), libc::WNOHANG) {
                0 => {
                    libc::nanosleep(&pause, std::ptr::null_mut());
                }
                r if r > 0 || interrupted() => {}
                _ => break,
            }
        }
        if libc::WIFSIGNALED(status) {
            let sig = libc::WTERMSIG(status);
            // The program dumped its core already; not a second one of myDE's memory.
            libc::setrlimit(libc::RLIMIT_CORE, &libc::rlimit { rlim_cur: 0, rlim_max: 0 });
            libc::prctl(libc::PR_SET_DUMPABLE, 0 as libc::c_ulong);
            set_action(sig, libc::SIG_DFL);
            let mut none: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut none);
            libc::sigprocmask(libc::SIG_SETMASK, &none, std::ptr::null_mut());
            libc::kill(libc::getpid(), sig);
            libc::_exit(128 + sig);
        }
        libc::_exit(libc::WEXITSTATUS(status))
    }
}

/// Closes every descriptor from `first` on; async-signal-safe.
///
/// # Safety
/// Only where no live object owns one of these descriptors (between fork and exec).
unsafe fn close_from(first: libc::c_int) {
    // SAFETY: plain syscalls on descriptors this process owns.
    unsafe {
        if libc::syscall(libc::SYS_close_range, first as libc::c_uint, libc::c_uint::MAX, 0 as libc::c_uint) == 0 {
            return;
        }
        let mut lim: libc::rlimit = std::mem::zeroed();
        let max = if libc::getrlimit(libc::RLIMIT_NOFILE, &mut lim) == 0 { lim.rlim_cur.min(1 << 20) } else { 1024 };
        for fd in first..max as libc::c_int {
            libc::close(fd);
        }
    }
}

/// Sets the action of `sig` to `SIG_DFL` or `SIG_IGN`; async-signal-safe.
///
/// # Safety
/// `action` must be `SIG_DFL` or `SIG_IGN`, never a handler address.
unsafe fn set_action(sig: libc::c_int, action: libc::sighandler_t) {
    // SAFETY: a zeroed sigaction with an empty mask is valid; unknown signals fail harmlessly.
    unsafe {
        let mut act: libc::sigaction = std::mem::zeroed();
        act.sa_sigaction = action;
        libc::sigemptyset(&mut act.sa_mask);
        libc::sigaction(sig, &act, std::ptr::null_mut());
    }
}

fn interrupted() -> bool {
    io::Error::last_os_error().raw_os_error() == Some(libc::EINTR)
}

impl Proc {
    /// Starts `spec` as session leader on a new pseudo terminal (`TERM=xterm-256color`).
    pub fn pty(spec: &Spec, rows: u16, cols: u16, wake: Option<Waker>) -> io::Result<Proc> {
        Proc::terminal(spec, rows, cols, wake, false)
    }

    /// Like `pty`, but under a keeper (`keep_session`): output of children the program leaves
    /// behind still arrives, and the run ends after the last of them with the program's status.
    pub fn program(spec: &Spec, rows: u16, cols: u16, wake: Option<Waker>) -> io::Result<Proc> {
        Proc::terminal(spec, rows, cols, wake, true)
    }

    fn terminal(spec: &Spec, rows: u16, cols: u16, wake: Option<Waker>, keeper: bool) -> io::Result<Proc> {
        let (master, slave, _) = open_pty(rows, cols)?;
        // Before the spawn: a failure after it would drop the `Child` unkilled and unreaped.
        let (out, inp) = (master.try_clone()?, master.try_clone()?);
        let child = {
            let mut cmd = command(spec)?;
            let stdin = match spec.stdin {
                Some(p) => Stdio::from(File::open(p)?),
                None => Stdio::from(slave.try_clone()?),
            };
            // A run configuration may ask for another one (`TERM=dumb`: no colors).
            if !spec.env.iter().any(|(k, _)| *k == "TERM") {
                cmd.env("TERM", "xterm-256color");
            }
            cmd.stdin(stdin).stdout(slave.try_clone()?).stderr(slave);
            // SAFETY: only async-signal-safe calls between fork and exec.
            unsafe {
                cmd.pre_exec(move || {
                    // Through stdout: stdin may be a file.
                    if libc::setsid() < 0 || libc::ioctl(1, libc::TIOCSCTTY, 0) < 0 {
                        return Err(io::Error::last_os_error());
                    }
                    if keeper { keep_session() } else { Ok(()) }
                });
            }
            cmd.spawn()?
            // `cmd` and its copies of the slave side drop here: reading the master ends with
            // EIO once the program and its children closed the terminal.
        };
        let rx = reader(out, wake);
        let backlog = Arc::default();
        let input = Some(writer(inp, Arc::clone(&backlog)));
        Ok(Proc {
            child: Some(child),
            _slave: None,
            master: Some(master),
            input,
            backlog,
            rx,
            eof: false,
            quiet_since: None,
            stopped: false,
            stop_at: None,
            status: None,
        })
    }

    /// Starts `spec` in its own process group with stdout and stderr on one pipe and no stdin.
    pub fn pipe(spec: &Spec, wake: Option<Waker>) -> io::Result<Proc> {
        let (r, w) = pipe()?;
        let child = {
            let mut cmd = command(spec)?;
            cmd.stdin(Stdio::null()).stdout(w.try_clone()?).stderr(w).process_group(0);
            cmd.spawn()?
        };
        let rx = reader(r, wake);
        Ok(Proc {
            child: Some(child),
            _slave: None,
            master: None,
            input: None,
            backlog: Arc::default(),
            rx,
            eof: false,
            quiet_since: None,
            stopped: false,
            stop_at: None,
            status: None,
        })
    }

    /// A pseudo terminal without a program: another process opens the returned path (gdb's
    /// `set inferior-tty`). It never ends by itself; `poll_exit` stays `None`.
    pub fn tty(rows: u16, cols: u16, wake: Option<Waker>) -> io::Result<(Proc, PathBuf)> {
        let (master, slave, path) = open_pty(rows, cols)?;
        let rx = reader(master.try_clone()?, wake);
        let backlog = Arc::default();
        let input = Some(writer(master.try_clone()?, Arc::clone(&backlog)));
        let p = Proc {
            child: None,
            _slave: Some(slave),
            master: Some(master),
            input,
            backlog,
            rx,
            eof: false,
            quiet_since: None,
            stopped: false,
            stop_at: None,
            status: None,
        };
        Ok((p, path))
    }

    /// Process id; 0 for a bare terminal.
    pub fn id(&self) -> u32 {
        self.child.as_ref().map_or(0, Child::id)
    }

    /// Output that arrived since the last call, at most `max` chunks.
    pub fn read(&mut self, max: usize) -> Vec<u8> {
        let mut out = Vec::new();
        let mut chunks = 0;
        for _ in 0..max {
            match self.rx.try_recv() {
                Ok(c) => {
                    out.extend_from_slice(&c);
                    chunks += 1;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.eof = true;
                    break;
                }
            }
        }
        if chunks > 0 {
            self.quiet_since = None;
        } else {
            self.quiet_since.get_or_insert_with(Instant::now);
        }
        out
    }

    /// Input for the program (pseudo terminal only); never blocks.
    pub fn write(&mut self, bytes: &[u8]) {
        if let Some(tx) = &self.input {
            self.backlog.fetch_add(bytes.len(), Ordering::Relaxed);
            if tx.send(bytes.to_vec()).is_err() {
                self.backlog.fetch_sub(bytes.len(), Ordering::Relaxed);
            }
        }
    }

    /// Input bytes waiting for the program to read them.
    pub fn backlog(&self) -> usize {
        self.backlog.load(Ordering::Relaxed)
    }

    pub fn resize(&self, rows: u16, cols: u16) {
        if let Some(m) = &self.master {
            set_size(m, rows, cols);
        }
    }

    /// SIGTERM to the process group; `poll_exit` sends SIGKILL 500 ms later. Its end is then
    /// reported `LINGER` after it, even while a descendant that left the group still prints.
    pub fn stop(&mut self) {
        self.stopped = true;
        if self.status.is_none() && self.stop_at.is_none() {
            signal_group(self.id(), libc::SIGTERM);
            self.stop_at = Some(Instant::now());
        }
    }

    /// The exit status once the process ended and its output was read.
    pub fn poll_exit(&mut self, now: Instant) -> Option<ExitStatus> {
        if self.stop_at.is_some_and(|t| now.saturating_duration_since(t) >= KILL_AFTER) {
            signal_group(self.id(), libc::SIGKILL);
            self.stop_at = None;
        }
        if self.status.is_none() {
            if let Some(Ok(Some(s))) = self.child.as_mut().map(Child::try_wait) {
                self.status = Some((s, now));
            }
        }
        let (s, at) = self.status?;
        let since = if self.stopped { Some(at) } else { self.quiet_since.map(|q| q.max(at)) };
        (self.eof || since.is_some_and(|t| now.saturating_duration_since(t) >= LINGER)).then_some(s)
    }
}

impl Drop for Proc {
    fn drop(&mut self) {
        // Reaped and drained: the group is empty and its id may already belong to someone else.
        if self.status.is_some() && self.eof {
            return;
        }
        // A shell on a terminal hands SIGHUP on to its jobs, which have process groups of their
        // own; SIGKILL alone would leave them running.
        let mut groups = [self.id(), 0];
        if let (Some(m), Some(_), None) = (&self.master, &self.child, self.status) {
            groups[1] = foreground(m).filter(|&g| g != groups[0]).unwrap_or(0);
            for g in groups {
                signal_group(g, libc::SIGHUP);
                signal_group(g, libc::SIGCONT);
            }
            let end = Instant::now() + HANGUP_GRACE;
            while Instant::now() < end && running(groups[0]) {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        for g in groups {
            signal_group(g, libc::SIGKILL);
        }
        if let Some(c) = &mut self.child {
            let _ = c.wait();
        }
    }
}

/// Foreground process group of the terminal behind `master`.
fn foreground(master: &File) -> Option<u32> {
    // SAFETY: tcgetpgrp only queries the descriptor.
    let g = unsafe { libc::tcgetpgrp(master.as_raw_fd()) };
    u32::try_from(g).ok()
}

/// Whether child `pid` has not exited yet. Does not reap it: its id, and so its process group,
/// cannot be reused before `wait`.
fn running(pid: u32) -> bool {
    // SAFETY: waitid writes only into the zeroed siginfo behind the pointer.
    unsafe {
        let mut info: libc::siginfo_t = std::mem::zeroed();
        let rc =
            libc::waitid(libc::P_PID, libc::id_t::from(pid), &mut info, libc::WEXITED | libc::WNOHANG | libc::WNOWAIT);
        rc == 0 && info.si_pid() == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::process::ExitStatusExt;

    /// `pid` still runs. A zombie counts as gone: where nothing reaps orphans (a container whose
    /// first process is no init) a killed orphan stays a zombie that `kill(pid, 0)` still finds.
    fn alive(pid: i32) -> bool {
        // SAFETY: probing with signal 0.
        let exists = unsafe { libc::kill(pid, 0) } == 0;
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
        // The state follows the command name in parentheses, which may contain spaces.
        let zombie = stat.rsplit_once(") ").is_some_and(|(_, rest)| rest.starts_with('Z'));
        exists && !zombie
    }

    fn sh(script: &str) -> Vec<String> {
        vec!["sh".into(), "-c".into(), script.into()]
    }

    fn spec(argv: &[String]) -> Spec<'_> {
        Spec { argv, cwd: Path::new("/"), env: &[], env_remove: &[], stdin: None }
    }

    fn until(p: &mut Proc, out: &mut String, what: &str) {
        let end = Instant::now() + Duration::from_secs(10);
        while !out.contains(what) {
            assert!(Instant::now() < end, "timeout waiting for {what:?}, got {out:?}");
            out.push_str(&String::from_utf8_lossy(&p.read(64)));
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn finish(p: &mut Proc, out: &mut String) -> ExitStatus {
        let end = Instant::now() + Duration::from_secs(10);
        loop {
            out.push_str(&String::from_utf8_lossy(&p.read(64)));
            if let Some(s) = p.poll_exit(Instant::now()) {
                out.push_str(&String::from_utf8_lossy(&p.read(usize::MAX)));
                return s;
            }
            assert!(Instant::now() < end, "process did not end: {out:?}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn pty_shows_a_prompt_without_newline_and_takes_input() {
        let argv = sh("printf 'Zahl: '; read x; echo \"got $x\"");
        let mut p = Proc::pty(&spec(&argv), 24, 80, None).unwrap();
        let mut out = String::new();
        until(&mut p, &mut out, "Zahl: ");
        p.write(b"42\r");
        until(&mut p, &mut out, "got 42");
        assert_eq!(finish(&mut p, &mut out).code(), Some(0));
    }

    #[test]
    fn tty_without_a_program_connects_whoever_opens_it() {
        let (mut p, path) = Proc::tty(24, 80, None).unwrap();
        let mut other = OpenOptions::new().read(true).write(true).open(&path).unwrap();
        other.write_all(b"hallo\n").unwrap();
        let mut out = String::new();
        until(&mut p, &mut out, "hallo");
        p.write(b"42\r");
        let mut got = [0u8; 3];
        other.read_exact(&mut got).unwrap();
        assert_eq!(&got, b"42\n");
        drop(other);
        assert!(p.poll_exit(Instant::now()).is_none(), "no program, no end");
        p.stop();
        assert_eq!(p.id(), 0);
    }

    #[test]
    fn program_reads_stdin_from_a_file_and_writes_to_the_terminal() {
        let file = std::env::temp_dir().join(format!("myde-stdin-{}", std::process::id()));
        std::fs::write(&file, "zeile 1\nzeile 2\n").unwrap();
        let argv = sh("[ -t 0 ] || echo kein-terminal; [ -t 1 ] && echo ausgabe-terminal; cat; echo ende");
        let spec = Spec { stdin: Some(&file), ..spec(&argv) };
        let mut p = Proc::program(&spec, 24, 80, None).unwrap();
        let mut out = String::new();
        assert_eq!(finish(&mut p, &mut out).code(), Some(0));
        assert!(out.contains("kein-terminal") && out.contains("ausgabe-terminal"), "{out:?}");
        assert!(out.contains("zeile 1\r\nzeile 2\r\nende"), "{out:?}");
        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn pty_size_reaches_the_program() {
        let argv = sh("sleep 0.3; stty size");
        let mut p = Proc::pty(&spec(&argv), 24, 80, None).unwrap();
        p.resize(20, 100);
        let mut out = String::new();
        until(&mut p, &mut out, "20 100");
    }

    #[test]
    fn ctrl_s_does_not_freeze_the_output() {
        let argv = sh("stty -a");
        let mut p = Proc::pty(&spec(&argv), 24, 80, None).unwrap();
        let mut out = String::new();
        finish(&mut p, &mut out);
        assert!(out.contains("-ixon"), "flow control off: {out}");
    }

    #[test]
    fn pipe_merges_stdout_and_stderr() {
        let argv = sh("echo out; echo err >&2; exit 3");
        let mut p = Proc::pipe(&spec(&argv), None).unwrap();
        let mut out = String::new();
        assert_eq!(finish(&mut p, &mut out).code(), Some(3));
        assert!(out.contains("out\n") && out.contains("err\n"), "{out:?}");
    }

    #[test]
    fn stop_ends_the_whole_group() {
        let argv = sh("sleep 30 & echo pid=$!; wait");
        let mut p = Proc::pipe(&spec(&argv), None).unwrap();
        let mut out = String::new();
        until(&mut p, &mut out, "\n");
        let pid: i32 = out.trim().trim_start_matches("pid=").parse().unwrap();
        p.stop();
        let s = finish(&mut p, &mut out);
        assert!(s.code().is_none(), "ended by a signal");
        let end = Instant::now() + Duration::from_secs(5);
        while alive(pid) {
            assert!(Instant::now() < end, "sleep {pid} survived");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn drop_kills_the_whole_group() {
        let argv = sh("sleep 30 & echo pid=$!; wait");
        let mut p = Proc::pty(&spec(&argv), 24, 80, None).unwrap();
        let mut out = String::new();
        until(&mut p, &mut out, "\n");
        let pid: i32 = out.trim().trim_start_matches("pid=").parse().unwrap();
        drop(p);
        let end = Instant::now() + Duration::from_secs(5);
        while alive(pid) {
            assert!(Instant::now() < end, "sleep {pid} survived");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn drop_hangs_up_the_jobs_of_an_interactive_shell() {
        // Jobs of `bash -i` get their own process groups; the shell forwards SIGHUP to them.
        if Command::new("bash").arg("-c").arg("true").status().is_err() {
            return;
        }
        let argv: Vec<String> = ["bash", "--norc", "--noprofile", "-i"].map(String::from).to_vec();
        let mut p = Proc::pty(&spec(&argv), 24, 80, None).unwrap();
        p.write(b"sleep 777 & echo \"P\"\"ID=$!.\"\n");
        let mut out = String::new();
        until(&mut p, &mut out, "PID=");
        until(&mut p, &mut out, ".\r");
        let tail = &out[out.find("PID=").unwrap() + 4..];
        let pid: i32 = tail[..tail.find('.').unwrap()].parse().unwrap();
        let t = Instant::now();
        drop(p);
        assert!(t.elapsed() < Duration::from_secs(1), "drop blocked for {:?}", t.elapsed());
        let end = Instant::now() + Duration::from_secs(5);
        while alive(pid) {
            assert!(Instant::now() < end, "background job {pid} survived");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn endless_output_stays_bounded_and_stops() {
        let argv = sh("yes");
        let mut p = Proc::pty(&spec(&argv), 24, 80, None).unwrap();
        std::thread::sleep(Duration::from_millis(200));
        assert!(p.read(4).len() <= 4 * CHUNK);
        p.stop();
        let mut out = String::new();
        let t = Instant::now();
        finish(&mut p, &mut out);
        assert!(t.elapsed() < Duration::from_secs(3));
    }

    #[test]
    fn write_never_blocks() {
        let argv = sh("sleep 5");
        let mut p = Proc::pty(&spec(&argv), 24, 80, None).unwrap();
        let t = Instant::now();
        p.write(&vec![b'x'; 1024 * 1024]);
        assert!(t.elapsed() < Duration::from_millis(500), "write returned at once");
        assert!(p.backlog() > 512 * 1024, "the program reads nothing: {}", p.backlog());
    }

    #[test]
    fn backlog_falls_as_the_program_reads() {
        let argv = sh("cat > /dev/null");
        let mut p = Proc::pty(&spec(&argv), 24, 80, None).unwrap();
        p.write("zeile\n".repeat(20_000).as_bytes());
        let end = Instant::now() + Duration::from_secs(10);
        while p.backlog() > 0 {
            assert!(Instant::now() < end, "backlog stays at {}", p.backlog());
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn missing_program_is_not_found() {
        let argv = vec!["myde-gibt-es-nicht".to_string()];
        let e = Proc::pipe(&spec(&argv), None).err().unwrap();
        assert_eq!(e.kind(), io::ErrorKind::NotFound);
        assert!(Proc::pty(&spec(&argv), 24, 80, None).is_err());
        let t = Instant::now();
        let e = Proc::program(&spec(&argv), 24, 80, None).err().unwrap();
        assert_eq!(e.kind(), io::ErrorKind::NotFound);
        assert!(t.elapsed() < Duration::from_secs(2), "the keeper did not hang");
    }

    #[test]
    fn program_shows_output_of_orphans_and_keeps_its_exit_code() {
        for (code, script) in
            [(0, "(sleep 0.3; echo spaet) & echo frueh"), (3, "(sleep 0.3; echo spaet) & echo frueh; exit 3")]
        {
            let argv = sh(script);
            let mut p = Proc::program(&spec(&argv), 24, 80, None).unwrap();
            let mut out = String::new();
            let s = finish(&mut p, &mut out);
            assert!(out.contains("frueh") && out.contains("spaet"), "{out:?}");
            assert_eq!(s.code(), Some(code), "{out:?}");
        }
    }

    #[test]
    fn program_does_not_wait_for_a_daemon_that_left_the_session() {
        let argv = sh("setsid sleep 3 & echo frueh");
        let mut p = Proc::program(&spec(&argv), 24, 80, None).unwrap();
        let mut out = String::new();
        let t = Instant::now();
        let s = finish(&mut p, &mut out);
        assert!(t.elapsed() < Duration::from_secs(2), "ends like in a shell: {:?}", t.elapsed());
        assert_eq!(s.code(), Some(0), "{out:?}");
    }

    #[test]
    fn program_reports_the_signal_it_died_from() {
        let argv = sh("kill -USR1 $$");
        let mut p = Proc::program(&spec(&argv), 24, 80, None).unwrap();
        let s = finish(&mut p, &mut String::new());
        assert_eq!(s.signal(), Some(libc::SIGUSR1));
    }

    #[test]
    fn ctrl_c_reaches_the_program() {
        let argv = sh("echo bereit; exec sleep 30");
        let mut p = Proc::program(&spec(&argv), 24, 80, None).unwrap();
        let mut out = String::new();
        until(&mut p, &mut out, "bereit");
        std::thread::sleep(Duration::from_millis(100));
        p.write(b"\x03");
        let t = Instant::now();
        assert_eq!(finish(&mut p, &mut out).signal(), Some(libc::SIGINT));
        assert!(t.elapsed() < Duration::from_secs(3));
    }

    #[test]
    fn program_stop_ends_orphans_too() {
        let argv = sh("sleep 30 & echo pid=$!");
        let mut p = Proc::program(&spec(&argv), 24, 80, None).unwrap();
        let mut out = String::new();
        until(&mut p, &mut out, "\n");
        let pid: i32 = out.trim().trim_start_matches("pid=").parse().unwrap();
        std::thread::sleep(Duration::from_millis(100));
        assert!(p.poll_exit(Instant::now()).is_none(), "runs while the orphan lives");
        p.stop();
        finish(&mut p, &mut out);
        let end = Instant::now() + Duration::from_secs(5);
        while alive(pid) {
            assert!(Instant::now() < end, "sleep {pid} survived");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

#[cfg(test)]
mod qa7_tests {
    use super::*;

    /// Once every holder of the terminal is gone, reading reaches the end (EIO is no retry).
    #[test]
    fn reading_ends_when_the_program_closed_the_terminal() {
        let argv = vec!["true".to_string()];
        let spec = Spec { argv: &argv, cwd: Path::new("/"), env: &[], env_remove: &[], stdin: None };
        for keeper in [false, true] {
            let mut p = Proc::terminal(&spec, 5, 20, None, keeper).unwrap();
            let end = Instant::now() + Duration::from_secs(5);
            while !p.eof {
                assert!(Instant::now() < end, "no end of output (keeper {keeper})");
                p.read(64);
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }
}
