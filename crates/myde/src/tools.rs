//! Own actions (External Tools): `[tools.<name>]` in config.toml becomes the action
//! `myDE.Tool.<name>` – in Ctrl+Shift+A, bindable in keymap.xml, and its `key` is bound at start
//! and whenever config.toml is saved in myDE. The command runs without a shell in the project
//! folder; `{file}` … in its arguments are replaced. `output = "run"` runs it in the Run window
//! like a run configuration (Stop, Rerun); the other outputs run it in the background (stdin
//! written from a thread, stdout capped, the process group killed after `timeout`) and `tick`
//! applies the result – to the document it started on, and only if its text has not changed.

use crate::app::{App, Waker};
use crate::config::{Config, ToolConfig, tool_error};
use myde_core::{Change, Edit, Selection, Selections, Transaction};
use myde_keymap::KeyStroke;
use std::io::{Read, Write};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

/// Action id of a tool without its name.
pub const PREFIX: &str = "myDE.Tool.";
/// Most bytes taken from a tool's stdout; more stops it and changes nothing.
pub const MAX_OUTPUT: usize = 10 * 1024 * 1024;
/// Of stderr only the start is kept (the rest is read and dropped so the tool never blocks).
const MAX_STDERR: usize = 64 * 1024;
/// Longest text an `output = "message"` window shows.
const MAX_MESSAGE: usize = 64 * 1024;

pub fn action_id(name: &str) -> String {
    format!("{PREFIX}{name}")
}

/// Ctrl+Shift+A label of a tool.
pub fn label(name: &str) -> String {
    format!("Tool: {name}")
}

/// The tools of `cfg` that can run (the others are reported by `config::problems`), by name.
pub fn usable(cfg: &Config) -> impl Iterator<Item = (&String, &ToolConfig)> {
    cfg.tools.tools.iter().filter(|(n, t)| tool_error(n, t).is_none())
}

/// Values of the placeholders.
#[derive(Clone, Debug, Default)]
pub struct Context {
    pub file: String,
    pub dir: String,
    pub root: String,
    pub stem: String,
    pub line: String,
    pub column: String,
    pub selection: String,
    pub word: String,
}

/// `arg` with its placeholders replaced in one pass: a selection holding `{file}` stays as it
/// is. Anything else in braces (`{x}`, `{}`, a lone `{`) stays literally.
pub fn expand(arg: &str, cx: &Context) -> String {
    let mut out = String::with_capacity(arg.len());
    let mut rest = arg;
    while let Some(at) = rest.find('{') {
        out.push_str(&rest[..at]);
        let after = &rest[at + 1..];
        let value = after.find('}').and_then(|end| {
            let v = match &after[..end] {
                "file" => &cx.file,
                "dir" => &cx.dir,
                "root" => &cx.root,
                "stem" => &cx.stem,
                "line" => &cx.line,
                "column" => &cx.column,
                "selection" => &cx.selection,
                "word" => &cx.word,
                _ => return None,
            };
            Some((v, end))
        });
        match value {
            Some((v, end)) => {
                out.push_str(v);
                rest = &after[end + 1..];
            }
            None => {
                out.push('{');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// How a background run ended.
#[derive(Debug)]
pub(crate) enum Outcome {
    Done {
        code: Option<i32>,
        stdout: Vec<u8>,
        stderr: Vec<u8>,
    },
    /// Not started; the text says why.
    Failed(String),
    TimedOut,
    TooBig,
}

/// A tool running in the background.
pub struct Job {
    name: String,
    output: String,
    timeout: u64,
    /// Document it started on, its version then, and the char range its output replaces.
    path: Option<PathBuf>,
    version: u64,
    range: (usize, usize),
    /// `range` is the selection (else the whole text or the caret).
    selected: bool,
    rx: Receiver<Outcome>,
}

/// Tools of this session: the one running in the background.
#[derive(Default)]
pub struct ToolState {
    pub(crate) job: Option<Job>,
}

impl ToolState {
    /// Name of the tool running in the background.
    pub fn running(&self) -> Option<&str> {
        self.job.as_ref().map(|j| j.name.as_str())
    }
}

/// Reads `pipe` to its end, keeping at most `cap` bytes; with `kill`, more than `cap` kills the
/// process group `pgid` (its output would be dropped anyway). Returns the bytes and whether
/// there were more.
fn drain(pipe: Option<impl Read>, cap: usize, kill: Option<i32>) -> (Vec<u8>, bool) {
    let Some(mut pipe) = pipe else { return (Vec::new(), false) };
    let mut buf = Vec::new();
    let _ = pipe.by_ref().take(cap as u64 + 1).read_to_end(&mut buf);
    let over = buf.len() > cap;
    if over {
        buf.truncate(cap);
        match kill {
            // SAFETY: plain kill(2) on the group `run` created.
            Some(pgid) => unsafe {
                libc::kill(-pgid, libc::SIGKILL);
            },
            None => {
                let _ = std::io::copy(&mut pipe, &mut std::io::sink());
            }
        }
    }
    (buf, over)
}

/// Runs `argv` in `cwd` with `input` on stdin and waits at most `timeout`; blocks, so it runs on
/// a thread of its own (`spawn`). `name` is the tool's, for the messages.
pub(crate) fn run(name: &str, argv: &[String], cwd: &Path, input: Option<String>, timeout: Duration) -> Outcome {
    let Some((exe, args)) = argv.split_first() else { return Outcome::Failed(format!("{name}: kein Befehl")) };
    let mut c = Command::new(myde_core::paths::program(exe));
    c.args(args).current_dir(cwd).process_group(0);
    c.stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() });
    let mut child = match c.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn() {
        Ok(ch) => ch,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && !cwd.is_dir() => {
            return Outcome::Failed(format!("{name}: Ordner {} gibt es nicht", cwd.display()));
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Outcome::Failed(format!("{exe} nicht gefunden – installieren oder [tools.{name}] command ändern"));
        }
        Err(e) => return Outcome::Failed(format!("{name}: {exe}: {e}")),
    };
    let pgid = child.id() as i32;
    // Written from a thread: a tool that does not read would block on a full pipe; killing it
    // ends the write.
    if let (Some(mut stdin), Some(text)) = (child.stdin.take(), input) {
        std::thread::spawn(move || {
            let _ = stdin.write_all(text.as_bytes());
        });
    }
    let (out_tx, out_rx) = mpsc::channel();
    let stdout = child.stdout.take();
    std::thread::spawn(move || {
        let _ = out_tx.send(drain(stdout, MAX_OUTPUT, Some(pgid)));
    });
    let (err_tx, err_rx) = mpsc::channel();
    let stderr = child.stderr.take();
    std::thread::spawn(move || {
        let _ = err_tx.send(drain(stderr, MAX_STDERR, None));
    });
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break Some(s),
            Ok(None) if start.elapsed() < timeout => std::thread::sleep(Duration::from_millis(5)),
            _ => break None,
        }
    };
    // The whole group: what a `sh -c` started would keep the pipes open.
    // SAFETY: plain kill(2) on the group this call created; `wait` reaps the leader.
    unsafe { libc::kill(-pgid, libc::SIGKILL) };
    let _ = child.wait();
    // A grandchild that left the group may hold a pipe open: wait for it only a little.
    let grace = Duration::from_secs(2);
    let (stdout, over) = out_rx.recv_timeout(grace).unwrap_or_default();
    let (stderr, _) = err_rx.recv_timeout(grace).unwrap_or_default();
    match status {
        _ if over => Outcome::TooBig,
        None => Outcome::TimedOut,
        Some(s) => Outcome::Done { code: s.code(), stdout, stderr },
    }
}

/// `run` on a thread; the result arrives on the receiver, then `waker` wakes the event loop.
fn spawn(
    name: String,
    argv: Vec<String>,
    cwd: PathBuf,
    input: Option<String>,
    timeout: Duration,
    waker: Option<Waker>,
) -> Receiver<Outcome> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(run(&name, &argv, &cwd, input, timeout));
        if let Some(w) = waker {
            w();
        }
    });
    rx
}

/// The first line of `bytes` that is not blank, trimmed.
fn first_line(bytes: &[u8]) -> Option<String> {
    let text = crate::places::decode(bytes.to_vec());
    text.lines().map(str::trim).find(|l| !l.is_empty()).map(String::from)
}

impl App {
    /// Binds the `key` of every usable tool over the keymap (keymap.xml naming the tool's id
    /// wins); at start and after config.toml was saved.
    pub(crate) fn bind_tools(&mut self) {
        let wanted: Vec<(String, KeyStroke)> = usable(&self.config)
            .filter_map(|(n, t)| KeyStroke::parse_java(&t.key).map(|k| (action_id(n), k)))
            .collect();
        self.keymap.set_extra(&wanted);
        // set_extra took the tools' fallbacks away with their old keys: new ones for the new keys.
        if self.legacy_keys {
            self.add_legacy_fallbacks();
        }
    }

    /// Action ids of the usable tools (Ctrl+Shift+A).
    pub(crate) fn tool_ids(&self) -> Vec<String> {
        usable(&self.config).map(|(n, _)| action_id(n)).collect()
    }

    /// Placeholder values from the active tab and its primary caret (other carets do not count).
    fn tool_context(&self) -> Context {
        let mut cx = Context { root: self.root.display().to_string(), ..Context::default() };
        let Some(dv) = self.active_doc() else { return cx };
        let path = &dv.doc.path;
        cx.file = path.display().to_string();
        cx.dir = path.parent().map(|p| p.display().to_string()).unwrap_or_default();
        cx.stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let rope = dv.doc.rope();
        let s = dv.doc.sels().primary();
        let head = s.head.min(rope.len_chars());
        let line = rope.char_to_line(head);
        cx.line = (line + 1).to_string();
        cx.column = (head - rope.line_to_char(line) + 1).to_string();
        cx.selection = rope.slice(s.from().min(head)..s.to().min(rope.len_chars())).to_string();
        let (a, b) = myde_core::text::word_at(rope, head);
        cx.word = rope.slice(a..b).to_string();
        cx
    }

    /// The folder tools run in: the project's, else the file's.
    fn tool_cwd(&self) -> PathBuf {
        if self.root.is_dir() {
            return self.root.clone();
        }
        let file_dir = self.active_doc().and_then(|d| d.doc.path.parent()).filter(|d| d.is_dir());
        file_dir.map_or_else(|| PathBuf::from("/"), Path::to_path_buf)
    }

    /// `myDE.Tool.<name>`: runs the tool. Always handled (a missing tool says so).
    pub fn run_tool(&mut self, name: &str) -> bool {
        let Some(tool) = self.config.tools.tools.get(name).cloned() else {
            self.set_error(format!("Tool „{name}“ gibt es nicht ([tools.{name}] in config.toml)"));
            return true;
        };
        if let Some(e) = tool_error(name, &tool) {
            self.set_error(e);
            return true;
        }
        let edits = tool.output == "replace" || tool.output == "insert";
        if tool.output != "run" {
            if let Some(job) = &self.tools.job {
                let msg = format!("{} läuft noch – {name} nicht gestartet", job.name);
                self.set_error(msg);
                return true;
            }
        }
        if edits {
            match self.active_doc().map(|d| d.doc.read_only.clone()) {
                None => {
                    self.set_error(format!("{name}: keine Datei offen"));
                    return true;
                }
                Some(Some(r)) => {
                    self.set_error(format!("Schreibgeschützt: {r}"));
                    return true;
                }
                Some(None) => {}
            }
        }
        if tool.save {
            self.finish_inplace_renames();
            if !self.save_all() {
                self.set_error(format!("Nicht alle Dateien gespeichert – {name} nicht gestartet"));
                return true;
            }
        }
        // After saving: it may add the last line break.
        let cx = self.tool_context();
        let argv: Vec<String> = tool.command.iter().map(|a| expand(a, &cx)).collect();
        let doc =
            self.active_doc().map(|d| (d.doc.path.clone(), d.doc.version(), d.doc.sels().primary(), d.doc.rope()));
        let whole = doc.as_ref().map(|d| (0, d.3.len_chars())).unwrap_or_default();
        let picked = doc.as_ref().map(|d| (d.2.from(), d.2.to())).filter(|(a, b)| a < b);
        let range = match tool.output.as_str() {
            "insert" => doc.as_ref().map(|d| (d.2.head, d.2.head)).unwrap_or_default(),
            _ => picked.unwrap_or(whole),
        };
        let text_of = |(a, b): (usize, usize)| doc.as_ref().map(|d| d.3.slice(a..b).to_string()).unwrap_or_default();
        let input = match tool.input.as_str() {
            "selection" => Some(text_of(picked.unwrap_or(whole))),
            "file" => Some(text_of(whole)),
            _ => None,
        };
        let selected = picked.is_some();
        let (path, version) = doc.as_ref().map(|d| (Some(d.0.clone()), d.1)).unwrap_or_default();
        let cwd = self.tool_cwd();
        if tool.output == "run" {
            return self.run_tool_in_window(name, argv, input, cwd);
        }
        let timeout = Duration::from_secs(tool.timeout);
        let rx = spawn(name.to_string(), argv, cwd, input, timeout, self.waker.clone());
        self.tools.job = Some(Job {
            name: name.to_string(),
            output: tool.output,
            timeout: tool.timeout,
            path,
            version,
            range,
            selected,
            rx,
        });
        self.set_status(format!("{name} läuft …"));
        true
    }

    /// `output = "run"`: the command in the Run window like a run configuration; stdin from a
    /// private temporary file (removed once the program has it open).
    #[cfg(feature = "run")]
    fn run_tool_in_window(&mut self, name: &str, argv: Vec<String>, input: Option<String>, cwd: PathBuf) -> bool {
        if !self.feature_on(crate::features::Feature::Run) {
            self.set_error(format!("{name}: Run-Fenster abgeschaltet ([features] run) – output = \"message\" geht"));
            return true;
        }
        // Switched off after internal errors: nobody would read the program's output.
        if self.health.is_disabled(crate::health::Part::Run) {
            self.set_error(format!(
                "{name}: Run-Fenster nach internen Fehlern abgeschaltet – output = \"message\" geht"
            ));
            return true;
        }
        let stdin = match input.map(|t| write_input(&t)) {
            Some(Ok(p)) => Some(p),
            Some(Err(e)) => {
                self.set_error(format!("{name}: Eingabe: {e}"));
                return true;
            }
            None => None,
        };
        let file = self.active_doc().map_or_else(|| self.root.clone(), |d| d.doc.path.clone());
        let config = stdin
            .as_ref()
            .map(|p| crate::runconfig::RunConfig { input: p.display().to_string(), ..Default::default() });
        let target = crate::run::Target {
            file,
            kind: myde_core::build::Kind::Script,
            steps: Vec::new(),
            program: None,
            command: Some(argv),
            stem: None,
            cwd,
            sources: Vec::new(),
            config,
            plain: false,
        };
        self.start_target(target, true);
        if let Some(p) = stdin {
            let _ = std::fs::remove_file(p);
        }
        // Ctrl+F5 runs the tool again, with the placeholders of then.
        self.run.tool = Some(name.to_string());
        true
    }

    #[cfg(not(feature = "run"))]
    fn run_tool_in_window(&mut self, name: &str, _: Vec<String>, _: Option<String>, _: PathBuf) -> bool {
        self.set_error(format!("{name}: dieses myDE hat kein Run-Fenster – output = \"message\" geht"));
        true
    }

    /// Takes the result of a tool that ended in the background.
    pub(crate) fn tick_tools(&mut self) {
        let outcome = match self.tools.job.as_ref().map(|j| j.rx.try_recv()) {
            None | Some(Err(TryRecvError::Empty)) => return,
            Some(Ok(o)) => o,
            Some(Err(TryRecvError::Disconnected)) => Outcome::Failed("abgebrochen".into()),
        };
        let Some(job) = self.tools.job.take() else { return };
        let name = job.name.clone();
        let stdout = match outcome {
            Outcome::Failed(m) => return self.set_error(m),
            Outcome::TimedOut => {
                return self.set_error(format!("{name}: nach {} s abgebrochen ([tools.{name}] timeout)", job.timeout));
            }
            Outcome::TooBig => {
                return self.set_error(format!("{name}: mehr als {} MB Ausgabe – nichts übernommen", MAX_OUTPUT >> 20));
            }
            Outcome::Done { code: Some(0), stdout, .. } => stdout,
            Outcome::Done { code, stdout, stderr } => {
                let why = first_line(&stderr).or_else(|| first_line(&stdout));
                let msg = match (why, code) {
                    (Some(l), _) => format!("{name}: {l}"),
                    (None, Some(c)) => format!("{name}: Code {c}"),
                    (None, None) => format!("{name}: abgebrochen"),
                };
                return self.set_error(msg);
            }
        };
        // Like a file: UTF-8, else ISO-8859-1; documents hold LF only.
        let text = crate::places::decode(stdout).replace("\r\n", "\n");
        match job.output.as_str() {
            "message" => self.tool_message(&name, &text),
            "replace" | "insert" => self.apply_tool_output(&job, text),
            _ => self.set_status(format!("{name}: fertig")),
        }
    }

    /// `output = "message"`: one line in the status bar, more in a window (unless one is open).
    fn tool_message(&mut self, name: &str, text: &str) {
        let text = text.trim_end();
        let mut lines = text.lines().filter(|l| !l.trim().is_empty());
        match (lines.next(), lines.next()) {
            (None, _) => self.set_status(format!("{name}: keine Ausgabe")),
            (Some(l), None) => self.set_status(format!("{name}: {}", l.trim())),
            (Some(l), Some(_)) if !matches!(self.overlay, crate::overlay::Overlay::None) => {
                self.set_status(format!("{name}: {} …", l.trim()))
            }
            _ => {
                let mut shown: String = text.chars().take(MAX_MESSAGE).collect();
                if shown.len() < text.len() {
                    shown.push_str("\n…");
                }
                self.overlay = crate::overlay::Overlay::Message(shown);
            }
        }
    }

    /// `output = "replace"`/`"insert"`: the output in place of the range the tool started with,
    /// as one undo step – only if that document is still open and unchanged.
    fn apply_tool_output(&mut self, job: &Job, mut text: String) {
        let name = &job.name;
        if text.contains('\0') {
            return self.set_error(format!("{name}: Ausgabe ist kein Text – nichts geändert"));
        }
        let Some(i) = job.path.as_ref().and_then(|p| self.docs.iter().position(|d| d.doc.path == *p)) else {
            return self.set_error(format!("{name}: Datei nicht mehr offen – nichts geändert"));
        };
        let dv = &mut self.docs[i];
        if dv.doc.version() != job.version {
            let msg = format!("{name}: {} wurde inzwischen geändert – nichts geändert", dv.title());
            return self.set_error(msg);
        }
        let len = dv.doc.rope().len_chars();
        let (from, to) = (job.range.0.min(len), job.range.1.min(len));
        let old = dv.doc.rope().slice(from..to).to_string();
        // `sort`, `date`: a line break at the end that the replaced text does not have.
        if text.ends_with('\n') && !old.ends_with('\n') {
            text.pop();
        }
        if job.output == "replace" && text.is_empty() && !old.is_empty() {
            return self.set_error(format!("{name} lieferte keine Ausgabe – nichts ersetzt"));
        }
        if text == old {
            return self.set_status(format!("{name}: keine Änderung"));
        }
        let end = from + text.chars().count();
        // A replaced selection stays selected, a replaced text keeps the caret where it was,
        // inserted text puts it behind.
        let sel = match job.output.as_str() {
            "replace" if job.selected => Selection::new(from, end),
            "replace" => Selection::caret(dv.doc.sels().primary().head.min(len - (to - from) + (end - from))),
            _ => Selection::caret(end),
        };
        let tx = Transaction::new(dv.doc.rope(), vec![Change { from, to, text }]);
        dv.template = None;
        match dv.doc.apply(Edit::new(tx, Selections::single(sel))) {
            Ok(()) => {
                dv.last_edit = Some(Instant::now());
                dv.view.follow = true;
                let done = if job.output == "replace" { "ersetzt" } else { "eingefügt" };
                self.set_status(format!("{name}: {done}"));
            }
            Err(r) => self.set_error(format!("Schreibgeschützt: {}", r.0)),
        }
    }
}

/// `text` in a new private file for a tool's stdin.
#[cfg(feature = "run")]
fn write_input(text: &str) -> std::io::Result<PathBuf> {
    use std::os::unix::fs::OpenOptionsExt;
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let path = std::env::temp_dir().join(format!("myde-tool-{}-{nanos}.txt", std::process::id()));
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&path)?;
    if let Err(e) = f.write_all(text.as_bytes()) {
        let _ = std::fs::remove_file(&path);
        return Err(e);
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cx() -> Context {
        Context {
            file: "/p/a b.c".into(),
            dir: "/p".into(),
            root: "/p".into(),
            stem: "a b".into(),
            line: "3".into(),
            column: "7".into(),
            selection: "x {file} y".into(),
            word: "main".into(),
        }
    }

    #[test]
    fn placeholders_are_replaced_once_and_unknown_ones_stay() {
        let c = cx();
        assert_eq!(expand("{file}", &c), "/p/a b.c", "one argument, spaces and all");
        assert_eq!(expand("--at={line}:{column}", &c), "--at=3:7");
        assert_eq!(expand("{dir}/{stem}.o {root}", &c), "/p/a b.o /p");
        assert_eq!(expand("{selection}", &c), "x {file} y", "no second pass over the inserted text");
        assert_eq!(expand("{word}{word}", &c), "mainmain");
        for literal in ["{x}", "{}", "{", "}", "{file", "a{b}c", "{{file}}", "{FILE}", "ä{ö}ü"] {
            let want = literal.replace("{file}", "/p/a b.c");
            assert_eq!(expand(literal, &c), want, "{literal}");
        }
        assert_eq!(expand("{{line}", &c), "{3");
        assert_eq!(expand("", &c), "");
    }

    #[test]
    fn background_runs_report_missing_failing_slow_and_huge_tools() {
        let dir = std::env::temp_dir();
        let sh = |s: &str| vec!["sh".to_string(), "-c".to_string(), s.to_string()];
        let t = Duration::from_secs(5);
        match run("t", &sh("tr a-z A-Z"), &dir, Some("abc\n".into()), t) {
            Outcome::Done { code: Some(0), stdout, .. } => assert_eq!(stdout, b"ABC\n"),
            o => panic!("{o:?}"),
        }
        // A tool that never reads stdin gets a big input without hanging anyone.
        let big = "x".repeat(4 << 20);
        assert!(matches!(run("t", &sh("exit 0"), &dir, Some(big), t), Outcome::Done { code: Some(0), .. }));
        match run("t", &sh("echo kaputt >&2; exit 3"), &dir, None, t) {
            Outcome::Done { code: Some(3), stderr, .. } => assert_eq!(first_line(&stderr).as_deref(), Some("kaputt")),
            o => panic!("{o:?}"),
        }
        match run("t", &["myde-gibt-es-nicht-xyz".to_string()], &dir, None, t) {
            Outcome::Failed(m) => assert!(m.contains("nicht gefunden") && m.contains("[tools.t]"), "{m}"),
            o => panic!("{o:?}"),
        }
        let start = Instant::now();
        // The child of the shell holds stdout too: the whole group goes.
        assert!(matches!(
            run("t", &sh("sleep 30 & sleep 30"), &dir, None, Duration::from_millis(300)),
            Outcome::TimedOut
        ));
        assert!(start.elapsed() < Duration::from_secs(5), "{:?}", start.elapsed());
        let start = Instant::now();
        assert!(matches!(run("t", &sh("yes"), &dir, None, Duration::from_secs(60)), Outcome::TooBig));
        assert!(start.elapsed() < Duration::from_secs(30), "stopped at the cap, not the timeout");
        assert!(matches!(run("t", &[], &dir, None, t), Outcome::Failed(_)));
    }
}

#[cfg(test)]
mod qa7_tests {
    use super::*;

    fn failure(argv: &[&str], cwd: &Path) -> String {
        let argv: Vec<String> = argv.iter().map(|s| s.to_string()).collect();
        match run("t", &argv, cwd, None, Duration::from_secs(5)) {
            Outcome::Failed(m) => m,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_tool_that_cannot_start_says_why() {
        let missing = Path::new("/nonexistent-qa7-dir");
        assert!(failure(&["true"], missing).contains("Ordner /nonexistent-qa7-dir gibt es nicht"));
        let here = std::env::temp_dir();
        assert!(failure(&["qa7-no-such-program"], &here).contains("qa7-no-such-program nicht gefunden"));
        // Found but not executable: the system's reason, not "nicht gefunden".
        let plain = here.join(format!("qa7-not-executable-{}", std::process::id()));
        std::fs::write(&plain, "#!/bin/sh\n").unwrap();
        let m = failure(&[plain.to_str().unwrap()], &here);
        std::fs::remove_file(&plain).unwrap();
        assert!(m.starts_with("t: ") && !m.contains("nicht gefunden"), "{m}");
    }
}
