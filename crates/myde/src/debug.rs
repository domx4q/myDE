//! Debugger (Spec 11.4): breakpoints in the gutter, gdb over DAP with the program on its own
//! pseudo terminal, the Debug window (Alt+5) with call stack, variables and the program's console.

use crate::app::App;
use crate::docview::DocView;
use crate::overlay::Overlay;
use myde_core::Lang;
use myde_core::build::{self, Kind};
use myde_keymap::Lookup;
use myde_lsp::dap::{DapClient, DapMsg};
use myde_lsp::serde_json::{Value, json};
use myde_term::console::Console;
use myde_term::proc::Proc;
use myde_tui::debugwin::{self, Pane};
use myde_tui::field::TextField;
use myde_tui::{input, termkeys};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

/// gdb understands DAP from this version on.
pub const GDB_DAP: u32 = 14;
/// A request without an answer for this long ends the session; a `variables` request (also the
/// automatic ones for a reference's target and an evaluated value's members) is only given up
/// (gdb may just be slow with a big value or a pretty printer).
const ANSWER_LIMIT: Duration = Duration::from_secs(10);
/// While gdb still works on a given-up `variables` request, other requests wait this long.
const BUSY_LIMIT: Duration = Duration::from_secs(60);
/// Array elements loaded at a time.
const PAGE: usize = 100;
/// After `disconnect`, gdb gets this long before it is killed.
const END_LIMIT: Duration = Duration::from_secs(1);
/// Running this long after a step or `continue`: the console comes to the front (input awaited).
const TO_CONSOLE: Duration = Duration::from_millis(300);
/// gdb's DAP reports code 0 for a program killed by a signal and for one that never started.
/// This gives the exit code, `SIGNALLED` + the signal, or `void`.
const EXIT_STATUS: &str = "$_isvoid($_exitsignal) ? $_exitcode : 1000 + $_exitsignal";
const SIGNALLED: i32 = 1000;
/// Actions that keep working while the Debug window's console has the keys.
const DEBUG_GLOBAL: &[&str] = &[
    "ToggleLineBreakpoint",
    "StepOver",
    "StepInto",
    "StepOut",
    "Resume",
    "RunToCursor",
    "EvaluateExpression",
    "Stop",
    "Debug",
    "ActivateDebugToolWindow",
    "ActivateRunToolWindow",
    "ActivateTerminalToolWindow",
    "ActivateProjectToolWindow",
    "ActivateProblemsViewToolWindow",
    "ActivateBookmarksToolWindow",
    "ActivateFindToolWindow",
    "HideActiveWindow",
    "Run",
    "Rerun",
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    #[default]
    Idle,
    /// gdb starts, breakpoints are set.
    Starting,
    Running,
    Stopped,
    /// `disconnect` sent.
    Ending,
}

/// What the Debug window shows and where its keys go. Without a session: the console.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum View {
    Frames,
    Vars,
    #[default]
    Console,
}

pub struct Frame {
    pub id: i64,
    pub name: String,
    pub path: Option<PathBuf>,
    /// 1-based.
    pub line: usize,
}

pub struct Var {
    pub depth: usize,
    pub name: String,
    pub value: String,
    /// DAP `variablesReference`: children to load, 0 for none.
    pub reference: i64,
    pub expanded: bool,
    pub loaded: bool,
    /// DAP `indexedVariables`: array elements, loaded a page at a time.
    pub indexed: usize,
    /// A "… weitere N" row: opening it loads the elements of `reference` from this index on.
    pub more_from: Option<usize>,
}

/// Requests whose answer belongs to one stop carry its number: an answer that arrives after the
/// program went on again is dropped.
enum Pending {
    Initialize,
    Launch,
    Setup,
    /// File and lines (0-based) the breakpoints were set on.
    Breakpoints(PathBuf, Vec<usize>),
    /// `Breakpoints` with the line of Alt+F9 as the last one: then on to it.
    RunTo(PathBuf, usize),
    StackTrace(u64),
    /// A `stackTrace` for a program that runs on after a step: it fails unless the step did.
    Probe(u64),
    /// The number of the signal the program stopped with.
    Signal(u64),
    Scopes(u64),
    /// Stop, reference, first element (0 unless a page further down).
    Variables(u64, i64, usize),
    /// A `variables`, `Target` or `Members` request given up after `ANSWER_LIMIT`: its answer is
    /// dropped.
    Late,
    Evaluate(String),
    /// The members of an evaluated struct or array: expression, its own text, number of elements.
    Members(String, String, usize),
    /// What the C++ reference in the row with this `variablesReference` refers to.
    Target(u64, i64),
    Resume,
    /// How the program ended (`EXIT_STATUS`).
    Exit,
    Disconnect,
}

struct Session {
    client: DapClient,
    rx: Receiver<DapMsg>,
    pending: HashMap<i64, (Pending, Instant)>,
    thread: i64,
    /// Counts the stops; see `Pending`.
    stops: u64,
    pid: Option<i32>,
    exit_code: Option<i64>,
    /// File with the one-time breakpoint of Alt+F9, cleared at the next stop.
    run_to: Option<PathBuf>,
    /// Arguments of the run configuration for gdb's shell (`a 'b c' < datei`); `None`: none.
    args: Option<String>,
    /// Since when the program runs (a step or `continue` without a stop yet).
    running_since: Option<Instant>,
    ending_since: Option<Instant>,
    /// The answer to `initialize` and the `initialized` event: `launch` waits for both.
    answered: bool,
    initialized: bool,
}

impl Drop for Session {
    fn drop(&mut self) {
        // gdb dies with its client; a program it was debugging must not run on unseen.
        if self.exit_code.is_none() {
            if let Some(pid) = self.pid.filter(|p| *p > 1) {
                // SAFETY: kill has no memory effects.
                unsafe {
                    libc::kill(pid, libc::SIGKILL);
                }
            }
        }
    }
}

pub struct DebugState {
    pub open: bool,
    pub focused: bool,
    pub view: View,
    pub phase: Phase,
    pub console: Console,
    pub frames: Vec<Frame>,
    pub frame: usize,
    pub vars: Vec<Var>,
    pub var: usize,
    /// Breakpoints of files whose tab was closed (this session).
    closed: HashMap<PathBuf, Vec<usize>>,
    /// File and line (0-based) where the program stopped.
    exec: Option<(PathBuf, usize)>,
    session: Option<Session>,
}

impl Default for DebugState {
    fn default() -> Self {
        let (rows, cols) = crate::bottom::DEFAULT_SIZE;
        Self {
            open: false,
            focused: false,
            view: View::default(),
            phase: Phase::Idle,
            console: Console::new(rows, cols),
            frames: Vec::new(),
            frame: 0,
            vars: Vec::new(),
            var: 0,
            closed: HashMap::new(),
            exec: None,
            session: None,
        }
    }
}

impl DebugState {
    /// After an internal error in the window's keys or clicks (crate::health): the console view
    /// starts anew and the keys go back to the editor; gdb and the program keep running.
    pub(crate) fn reset_view(&mut self) {
        (self.focused, self.view) = (false, View::default());
        self.console.scroll(isize::MIN);
    }

    /// After an internal error (crate::health): the session ends (gdb and the program are
    /// killed with it), the window starts empty; breakpoints of closed tabs stay.
    pub(crate) fn reset(&mut self) {
        let closed = std::mem::take(&mut self.closed);
        *self = Self { open: self.open, focused: self.focused, closed, ..Self::default() };
    }
}

/// Compiler flags for debugging: no optimization (`-O0`), debug info (`-g`).
pub fn debug_cflags(cflags: &[String]) -> Vec<String> {
    let mut out: Vec<String> = cflags.iter().filter(|f| !f.starts_with("-O")).cloned().collect();
    out.push("-O0".into());
    if !out.iter().any(|f| f.starts_with("-g")) {
        out.push("-g".into());
    }
    out
}

/// Major version from `gdb --version` (`GNU gdb (Debian 16.3-1) 16.3` → 16).
pub fn gdb_major(version_output: &str) -> Option<u32> {
    let first = version_output.lines().next()?;
    let last = first.split_whitespace().last()?;
    last.split('.').next()?.parse().ok()
}

/// The gdb of `[debugger] command` with its own arguments; empty (or an empty program): `gdb`.
pub fn gdb_command(configured: &[String]) -> Vec<String> {
    match configured.first() {
        Some(p) if !p.trim().is_empty() => configured.to_vec(),
        _ => vec!["gdb".into()],
    }
}

/// The program of `command` in messages, with where to fix it: plain gdb comes from apt,
/// another one from config.toml.
fn gdb_name(command: &[String]) -> (&str, &'static str) {
    let p = command.first().map_or("gdb", String::as_str);
    (p, if p == "gdb" { "apt: gdb" } else { "[debugger] command in config.toml" })
}

/// The command line that starts gdb (`command`: `gdb_command`, its arguments first) as DAP
/// adapter with the program on terminal `tty`.
pub fn gdb_argv(command: &[String], tty: &Path) -> Vec<String> {
    let ours = [
        "-q",
        // No ~/.gdbinit: pretty-printer frameworks (pwndbg, GEF) break the DAP mode.
        "-nx",
        "-iex",
        &format!("set inferior-tty {}", tty.display()),
        // Offline: never ask a server for debug info.
        "-iex",
        "set debuginfod enabled off",
        // DAP speaks UTF-8 JSON; under LANG=C gdb's host charset would be ASCII and `launch`
        // fail on arguments like `Wörter`. The program's locale and environment stay as they are.
        "-iex",
        "set host-charset UTF-8",
        "-i",
        "dap",
    ];
    command.iter().cloned().chain(ours.map(String::from)).collect()
}

/// The program's environment for gdb's `set environment`: the user's shell, the variables of
/// `[run] env` and the run configuration (`config`, in that order: the later one wins) and,
/// unless the user (`asan_set`) or `config` already set them, ASan options. LeakSanitizer cannot
/// run under ptrace; `abort_on_error` turns a report into SIGABRT, so gdb stops there with the
/// faulty line in the stack instead of the program ending with code 1.
fn program_env(shell: Option<String>, asan_set: bool, config: Vec<(String, String)>) -> Vec<String> {
    let asan_set = asan_set || config.iter().any(|(k, _)| k == "ASAN_OPTIONS");
    let asan = (!asan_set).then(|| "ASAN_OPTIONS=detect_leaks=0:abort_on_error=1".to_string());
    let config = config.into_iter().map(|(k, v)| format!("{k}={v}"));
    shell.map(|s| format!("SHELL={s}")).into_iter().chain(config).chain(asan).collect()
}

/// The last AddressSanitizer summary in the console text, paths relative to `root`:
/// `AddressSanitizer: heap-buffer-overflow main.c:4 in main`.
fn asan_summary(text: &str, root: &Path) -> Option<String> {
    let line = crate::run::sanitizer_summary(text).filter(|l| l.starts_with("AddressSanitizer:"))?;
    Some(line.replace(&format!("{}/", root.display()), ""))
}

fn body_str(v: &Value, k: &str) -> String {
    v.get(k).and_then(Value::as_str).unwrap_or_default().to_string()
}

fn body_list<'a>(v: &'a Value, k: &str) -> &'a [Value] {
    v.get(k).and_then(Value::as_array).map_or(&[], Vec::as_slice)
}

/// `variablesReference` and `indexedVariables` of a value.
fn parts_of(v: &Value) -> (i64, usize) {
    let indexed = v.get("indexedVariables").and_then(Value::as_u64).unwrap_or(0) as usize;
    (v.get("variablesReference").and_then(Value::as_i64).unwrap_or(0), indexed)
}

/// A value of DAP; structs and arrays have none of their own.
fn value_text(v: &Value) -> String {
    let value = body_str(v, "value");
    if value.is_empty() && parts_of(v).0 > 0 { "{…}".into() } else { value }
}

/// gdb shows a C++ reference as the address it refers to, the value as its only child.
fn is_cpp_reference(value: &str) -> bool {
    value.starts_with("@0x")
}

/// Members of a struct (`{x = 1, n = 0x0}`) or array (`{1, 2, … weitere 400}`, `count` elements).
fn members_text(list: &[Value], count: usize) -> String {
    let index = |v: &Value| body_str(v, "name").trim_matches(['[', ']']).parse::<usize>().is_ok();
    let mut parts: Vec<String> = list
        .iter()
        .map(|v| if index(v) { value_text(v) } else { format!("{} = {}", body_str(v, "name"), value_text(v)) })
        .collect();
    if count > list.len() {
        parts.push(format!("… weitere {}", count - list.len()));
    }
    format!("{{{}}}", parts.join(", "))
}

impl App {
    pub fn debug_focused(&self) -> bool {
        self.debug.open && self.debug.focused
    }

    /// A debug session runs (also while it starts or ends).
    pub fn debug_active(&self) -> bool {
        self.debug.session.is_some()
    }

    /// The line (0-based) the debugger stopped at, when it is in `path`.
    pub fn exec_line(&self, path: &Path) -> Option<usize> {
        self.exec_line_in(path)
    }

    /// The line the debugger stopped at, when it is in `path`.
    pub(crate) fn exec_line_in(&self, path: &Path) -> Option<usize> {
        self.debug.exec.as_ref().filter(|(p, _)| p == path).map(|(_, l)| *l)
    }

    // ---- breakpoints ----

    /// `ToggleLineBreakpoint` (Ctrl+F8) at the caret line.
    pub fn toggle_breakpoint(&mut self) {
        let Some(dv) = self.active_doc() else { return };
        let line = dv.doc.rope().char_to_line(dv.doc.sels().primary().head);
        self.toggle_breakpoint_at(self.active, line);
    }

    /// A click into the gutter of the active editor, `row` rows below its top.
    pub(crate) fn gutter_click(&mut self, row: usize) {
        // Below the last line: nothing.
        let Some(line) = self.gutter_line(row) else { return };
        self.toggle_breakpoint_at(self.active, line);
    }

    /// Sets or clears the breakpoint on `line` of tab `i`; a running session learns it at once.
    pub(crate) fn toggle_breakpoint_at(&mut self, i: usize, line: usize) {
        // Lines of a hex view are no source lines (crate::hexview).
        let Some(dv) = self.docs.get_mut(i).filter(|d| d.hex.is_none()) else { return };
        dv.doc.toggle_mark_line(line);
        let path = dv.doc.path.clone();
        let lines = dv.doc.mark_lines();
        if self.debug.session.is_some() && self.debug.phase != Phase::Ending {
            self.send_breakpoints(&path, &lines);
        }
    }

    /// A reopened file gets the breakpoints it had when its tab was closed.
    pub(crate) fn restore_breakpoints(&mut self, i: usize) {
        let Some(dv) = self.docs.get_mut(i) else { return };
        if let Some(lines) = self.debug.closed.remove(&dv.doc.path) {
            dv.doc.set_mark_lines(&lines);
        }
    }

    pub(crate) fn remember_breakpoints(&mut self, dv: &DocView) {
        let lines = dv.doc.mark_lines();
        if !lines.is_empty() {
            self.debug.closed.insert(dv.doc.path.clone(), lines);
        }
    }

    /// Every file with breakpoints and their lines (0-based).
    fn all_breakpoints(&self) -> Vec<(PathBuf, Vec<usize>)> {
        let mut all: Vec<(PathBuf, Vec<usize>)> =
            self.debug.closed.iter().map(|(p, l)| (p.clone(), l.clone())).collect();
        for dv in &self.docs {
            let lines = dv.doc.mark_lines();
            if !lines.is_empty() {
                all.push((dv.doc.path.clone(), lines));
            }
        }
        all
    }

    fn send_breakpoints(&mut self, path: &Path, lines: &[usize]) {
        self.request_breakpoints(path, lines, Pending::Breakpoints(path.to_path_buf(), lines.to_vec()));
    }

    fn request_breakpoints(&mut self, path: &Path, lines: &[usize], what: Pending) {
        let bps: Vec<Value> = lines.iter().map(|l| json!({"line": l + 1})).collect();
        // DAP speaks JSON strings: `json!` would panic on a path that is no UTF-8.
        let path = path.to_string_lossy();
        self.debug_request("setBreakpoints", json!({"source": {"path": path}, "breakpoints": bps}), what);
    }

    /// Breakpoints gdb found no code for never stop the program: say so. Not for files that are no
    /// part of it (breakpoints of another exercise in the same folder).
    fn report_unreachable(&mut self, path: &Path, lines: &[usize], answer: &[Value]) {
        let verified = |b: &Value| b.get("verified").and_then(Value::as_bool) != Some(false);
        let missed: Vec<String> =
            lines.iter().zip(answer).filter(|(_, b)| !verified(b)).map(|(l, _)| (l + 1).to_string()).collect();
        let ours = answer.iter().any(verified)
            || self.run.target.as_ref().is_some_and(|t| t.file == path || t.sources.iter().any(|s| s == path));
        if missed.is_empty() || !ours {
            return;
        }
        let name = path.file_name().unwrap_or_default().to_string_lossy().replace(|c: char| c.is_control(), "?");
        let text =
            format!("Haltepunkt ohne Wirkung: {name}:{} (kein Programmcode, oder ohne -g gebaut)", missed.join(", "));
        // In the console only before the program prints there.
        if self.debug.session.as_ref().is_some_and(|s| s.pid.is_none()) {
            self.debug.console.print(&format!("\x1b[33m{text}\x1b[0m\n"));
        }
        self.set_status(text);
    }

    // ---- starting ----

    /// `Debug` (Shift+F9): build like Shift+F10 without optimization, then start under gdb.
    pub fn start_debugging(&mut self) {
        if self.debug.session.is_some() {
            return self.set_status("Der Debugger läuft schon (Ctrl+F2 beendet ihn)");
        }
        let Some(path) = self.active_doc().map(|d| d.doc.path.clone()) else { return };
        let lang = self.active_doc().map(|d| d.doc.lang);
        let c_like = lang.is_some_and(|l| l == Lang::C || l.id == "cpp");
        if !c_like {
            return self.set_status("Debuggen: nur C und C++ (gdb)");
        }
        if let Err(e) = gdb_check_with(&self.config.debugger.command) {
            return self.set_error(e);
        }
        self.finish_inplace_renames();
        if !self.save_all() {
            return self.set_error("Nicht alle Dateien gespeichert – nichts gebaut");
        }
        // Like Shift+F10: from a file without main() (a helper file), the last program. Always
        // the automatic build: `[run.<id>] command` would start without gdb.
        self.run.automatic = true;
        let Some(mut target) = self.plan_configured(&path).or_else(|| self.replan_last()) else {
            return self.set_status("Keine main()-Funktion in dieser Datei");
        };
        // "The last program" from a header may be a script run before: never start it without gdb.
        let target_lang = Lang::from_path(&target.file);
        if target_lang != Lang::C && target_lang.id != "cpp" {
            return self.set_status("Debuggen: nur C und C++ (gdb) – keine main()-Funktion in dieser Datei");
        }
        if target.kind == Kind::Auto {
            let root = self.build_root(&target.file);
            let b = self.build_config_for(&target.file);
            // The target's language, not the tab's: from a header (C) the last program may be C++.
            let cc = if target_lang.id == "cpp" { &b.cxx } else { &b.cc };
            let (argv, out) = build::auto_command(cc, &debug_cflags(&b.cflags), &b.ldflags, &target.sources, &root);
            target.steps = vec![crate::run::Step { argv: crate::run::with_byte_columns(argv), cwd: root }];
            target.program = Some(out);
            // Debugged with myDE's flags even after „wie in der Aufgabe“.
            target.plain = false;
        }
        self.run.debug_after = true;
        self.start_target(target, true);
    }

    /// The build is done: `program` starts under gdb (instead of in the Run window).
    pub(crate) fn launch_debug(&mut self, program: PathBuf) {
        // Switched off while the build ran (crate::health).
        if let Some(msg) = self.health_blocks("Debug") {
            return self.set_error(msg);
        }
        let cwd = self.run.target.as_ref().map_or_else(|| self.root.clone(), |t| t.cwd.clone());
        let config = self.run.target.as_ref().and_then(|t| t.config.clone()).unwrap_or_default();
        // Else gdb fails to start (`NotFound`) and the message blames gdb.
        if !cwd.is_dir() {
            let shown = cwd.strip_prefix(&self.root).unwrap_or(&cwd).display().to_string();
            return self.set_error(format!("Arbeitsordner {shown} gibt es nicht"));
        }
        if !config.input.is_empty() && !cwd.join(&config.input).is_file() {
            return self.set_error(format!("Eingabedatei {} gibt es nicht", config.input));
        }
        // gdb gets the paths as JSON strings, which cannot carry other bytes.
        if let Some(p) = [&program, &cwd].into_iter().find(|p| p.to_str().is_none()) {
            let shown = p.strip_prefix(&self.root).unwrap_or(p).display().to_string();
            return self.set_error(format!("Debuggen geht nicht: Pfad {shown} ist kein UTF-8"));
        }
        let (rows, cols) = self.console_size();
        self.debug.console = Console::new(rows, cols);
        let (tty, tty_path) = match Proc::tty(rows, cols, self.waker.clone()) {
            Ok(t) => t,
            Err(e) => return self.set_error(format!("Debugger: kein Pseudo-Terminal ({e})")),
        };
        self.debug.console.attach(tty, false);
        let (tx, rx) = mpsc::channel();
        let waker = self.waker.clone();
        let sink = move |m: DapMsg| {
            let _ = tx.send(m);
            if let Some(w) = &waker {
                w();
            }
        };
        let gdb = gdb_command(&self.config.debugger.command);
        let mut argv = gdb_argv(&gdb, &tty_path);
        // gdb starts the program through $SHELL: /bin/sh, whose quoting `shellwords::join` writes
        // (fish or zsh would change some arguments); the program still sees the user's shell.
        let asan_set = std::env::var_os("ASAN_OPTIONS").is_some();
        let env = [self.config.run.env_pairs(), config.env_pairs()].concat();
        let env_lines = program_env(std::env::var("SHELL").ok(), asan_set, env);
        // Before `-i dap`; gdb takes `set environment` lines verbatim.
        let at = argv.len() - 2;
        let lines = env_lines.iter().flat_map(|e| ["-iex".to_string(), format!("set environment {e}")]);
        argv.splice(at..at, lines.collect::<Vec<_>>());
        // The program as gdb's own argument, not `launch.program`: gdb 15 runs `file <path>`
        // unquoted, so a path with quotes or spaces loaded nothing and the program never started.
        // gdb runs in `cwd`, which the program inherits.
        argv.push(program.to_string_lossy().into_owned());
        // The program starts through gdb's shell: there `< datei` redirects standard input.
        let mut args = myde_core::shellwords::join(&config.args);
        if !config.input.is_empty() {
            let input = myde_core::shellwords::join(std::slice::from_ref(&config.input));
            args = format!("{args} < {input}").trim_start().to_string();
        }
        let args = (!args.is_empty()).then_some(args);
        let (name, fix) = gdb_name(&gdb);
        let client = match DapClient::spawn(&argv, &cwd, &[("SHELL", "/bin/sh")], sink) {
            Ok(c) => c,
            Err(e) => return self.set_error(format!("{name}: {e} ({fix})")),
        };
        let shown = format!("{name} {}", program.strip_prefix(&self.root).unwrap_or(&program).display());
        self.debug.console.print(&format!("\x1b[90m$ {}\x1b[0m\n", shown.replace(|c: char| c.is_control(), "?")));
        self.debug.session = Some(Session {
            client,
            rx,
            pending: HashMap::new(),
            thread: 1,
            stops: 0,
            pid: None,
            exit_code: None,
            run_to: None,
            args,
            running_since: None,
            ending_since: None,
            answered: false,
            initialized: false,
        });
        self.debug.phase = Phase::Starting;
        self.debug.frames.clear();
        self.debug.vars.clear();
        self.debug.exec = None;
        // Like the Run window: the console has the keys, so input reaches the program.
        self.clear_bottom();
        self.debug.open = true;
        self.debug.focused = true;
        self.debug.view = View::Console;
        let args = json!({"adapterID": "gdb", "clientID": "myde", "linesStartAt1": true, "columnsStartAt1": true,
            "pathFormat": "path", "supportsRunInTerminalRequest": false, "supportsVariablePaging": true});
        self.debug_request("initialize", args, Pending::Initialize);
    }

    fn debug_request(&mut self, command: &str, args: Value, what: Pending) {
        let Some(s) = &mut self.debug.session else { return };
        let seq = s.client.request(command, args);
        s.pending.insert(seq, (what, Instant::now()));
    }

    // ---- messages ----

    /// Messages from gdb, program output, time limits (from `tick`).
    pub(crate) fn poll_debug(&mut self, now: Instant) {
        let _ = self.debug.console.poll(now);
        let Some(s) = &mut self.debug.session else { return };
        let msgs: Vec<DapMsg> = s.rx.try_iter().collect();
        for m in msgs {
            self.debug_message(m);
            if self.debug.session.is_none() {
                return;
            }
        }
        let Some(s) = &self.debug.session else { return };
        if s.ending_since.is_some_and(|t| now.saturating_duration_since(t) >= END_LIMIT) {
            return self.end_session(None);
        }
        let late: Vec<i64> = s
            .pending
            .iter()
            .filter(|(_, (p, t))| {
                matches!(p, Pending::Variables(..) | Pending::Target(..) | Pending::Members(..))
                    && now.saturating_duration_since(*t) >= ANSWER_LIMIT
            })
            .map(|(seq, _)| *seq)
            .collect();
        for seq in late {
            self.give_up_variables(seq, now);
        }
        let Some(s) = &self.debug.session else { return };
        let busy = s.pending.values().any(|(p, _)| matches!(p, Pending::Late));
        let limit = if busy { BUSY_LIMIT } else { ANSWER_LIMIT };
        let counts = |p: &Pending| !matches!(p, Pending::Late | Pending::Probe(_));
        if s.pending.values().any(|(p, t)| counts(p) && now.saturating_duration_since(*t) >= limit) {
            self.set_error("gdb antwortet nicht – Debugger beendet");
            return self.end_session(None);
        }
        // Still running: the program probably waits for input, so its console gets the keys.
        if self.debug.phase == Phase::Running
            && s.running_since.is_some_and(|t| now.saturating_duration_since(t) >= TO_CONSOLE)
        {
            let after_step = s.stops > 0;
            if let Some(s) = &mut self.debug.session {
                s.running_since = None;
            }
            self.clear_bottom();
            self.debug.open = true;
            self.debug.focused = true;
            self.debug.view = View::Console;
            // Or gdb could not do the step (`Cannot find bounds of current function`): it answers
            // before it tries and reports nothing afterwards.
            if after_step {
                self.request_stack(Pending::Probe(self.stop_no()));
            }
        }
    }

    fn request_stack(&mut self, what: Pending) {
        let thread = self.debug.session.as_ref().map_or(1, |s| s.thread);
        self.debug_request("stackTrace", json!({"threadId": thread, "startFrame": 0, "levels": 50}), what);
    }

    /// A slow `variables` answer must not end the session: the row closes again (Right retries),
    /// a reference row keeps showing the address, an evaluated value is not shown; the answer,
    /// when it comes, is dropped.
    fn give_up_variables(&mut self, seq: i64, now: Instant) {
        let Some(s) = &mut self.debug.session else { return };
        let Some((what, _)) = s.pending.insert(seq, (Pending::Late, now)) else { return };
        let current = |a: &App, stop: u64| stop == a.stop_no() && a.debug.phase == Phase::Stopped;
        match what {
            Pending::Variables(stop, reference, start) if current(self, stop) => {
                if let Some(at) = self.var_waiting(reference, start) {
                    self.debug.vars[at].expanded = false;
                }
                self.set_error("gdb antwortet zu langsam – Variablen nicht geladen");
            }
            Pending::Target(stop, _) if current(self, stop) => {
                self.set_error("gdb antwortet zu langsam – Ziel einer Referenz nicht geladen");
            }
            Pending::Members(expr, ..) => self.set_error(format!("gdb antwortet zu langsam – {expr} nicht geladen")),
            _ => {}
        }
    }

    /// The row whose children (from element `start` on) were asked for.
    fn var_waiting(&self, reference: i64, start: usize) -> Option<usize> {
        self.debug.vars.iter().position(|v| {
            v.reference == reference
                && !v.loaded
                && if start == 0 { v.more_from.is_none() } else { v.more_from == Some(start) }
        })
    }

    fn debug_message(&mut self, m: DapMsg) {
        match m {
            DapMsg::Response { request_seq, command, success, message, body } => {
                let what = self.debug.session.as_mut().and_then(|s| s.pending.remove(&request_seq)).map(|p| p.0);
                if let Some(what) = what {
                    self.debug_response(what, &command, success, &message, &body);
                }
            }
            DapMsg::Event { event, body } => self.debug_event(&event, &body),
            DapMsg::Request { seq, command, .. } => {
                if let Some(s) = &mut self.debug.session {
                    s.client.respond(seq, &command, false, "nicht unterstützt");
                }
            }
            DapMsg::Closed => {
                if self.debug.phase != Phase::Ending {
                    self.set_error("gdb wurde beendet");
                }
                self.end_session(None);
            }
        }
    }

    /// Breakpoints first, then `launch`: gdb 14 and 15 start the program right at `launch` (16 waits
    /// for `configurationDone`), so breakpoints sent after it could come too late for an early line.
    /// gdb keeps them pending until `launch` loads the program.
    fn launch_when_ready(&mut self) {
        let Some(s) = &self.debug.session else { return };
        if !(s.answered && s.initialized) {
            return;
        }
        // A string reaches the shell as it is (a list would be quoted word by word). Program and
        // folder are already gdb's (start_debugging).
        let args = json!({"args": s.args.as_deref().map_or(json!([]), |a| json!(a))});
        for (path, lines) in self.all_breakpoints() {
            self.send_breakpoints(&path, &lines);
        }
        self.debug_request("launch", args, Pending::Launch);
        self.debug_request("configurationDone", json!({}), Pending::Setup);
        self.debug.phase = Phase::Running;
        if let Some(s) = &mut self.debug.session {
            s.running_since = Some(Instant::now());
        }
    }

    fn debug_response(&mut self, what: Pending, command: &str, success: bool, message: &str, body: &Value) {
        if let Pending::Probe(n) = what {
            if !success || n != self.stop_no() || self.debug.phase != Phase::Running {
                return;
            }
            self.debug.phase = Phase::Stopped;
            self.debug.view = View::Frames;
            self.set_status("Hier geht kein Schritt (kein Quelltext) – Shift+F8 heraus · F9 weiter");
            return self.debug_response(Pending::StackTrace(n), command, success, message, body);
        }
        if let Pending::StackTrace(n)
        | Pending::Scopes(n)
        | Pending::Variables(n, ..)
        | Pending::Target(n, _)
        | Pending::Signal(n) = what
        {
            if n != self.stop_no() || self.debug.phase != Phase::Stopped {
                return;
            }
        }
        match what {
            Pending::Initialize if success => {
                let Some(s) = &mut self.debug.session else { return };
                s.answered = true;
                self.launch_when_ready();
            }
            Pending::Initialize | Pending::Launch if !success => {
                self.set_error(format!("gdb: {command}: {message}"));
                self.end_session(None);
            }
            Pending::StackTrace(_) if success => {
                let frames = body.get("stackFrames").and_then(Value::as_array).cloned().unwrap_or_default();
                self.debug.frames = frames
                    .iter()
                    .map(|f| Frame {
                        id: f.get("id").and_then(Value::as_i64).unwrap_or(0),
                        name: body_str(f, "name"),
                        path: f.get("source").and_then(|s| s.get("path")).and_then(Value::as_str).map(PathBuf::from),
                        line: f.get("line").and_then(Value::as_u64).unwrap_or(0) as usize,
                    })
                    .collect();
                // Into the first frame of the project's own code (not inside printf).
                let own = self.debug.frames.iter().position(|f| f.path.as_ref().is_some_and(|p| p.is_file()));
                self.select_frame(own.unwrap_or(0));
            }
            Pending::Scopes(_) if success => {
                self.debug.vars.clear();
                self.debug.var = 0;
                let scopes = body.get("scopes").and_then(Value::as_array).cloned().unwrap_or_default();
                for sc in scopes.iter().filter(|s| body_str(s, "presentationHint") != "registers") {
                    let name = body_str(sc, "name");
                    if name == "Registers" {
                        continue;
                    }
                    let reference = sc.get("variablesReference").and_then(Value::as_i64).unwrap_or(0);
                    self.debug.vars.push(Var {
                        depth: 0,
                        name,
                        value: String::new(),
                        reference,
                        expanded: true,
                        loaded: false,
                        indexed: 0,
                        more_from: None,
                    });
                    if reference > 0 {
                        self.request_vars(reference, 0, 0);
                    }
                }
            }
            Pending::Variables(_, reference, start) if success => {
                let Some(at) = self.var_waiting(reference, start) else { return };
                let list = body_list(body, "variables");
                let (depth, indexed, range) = if start == 0 {
                    let v = &mut self.debug.vars[at];
                    v.loaded = true;
                    (v.depth + 1, v.indexed, at + 1..at + 1)
                } else {
                    // The "more" row makes way for the page (and a new one after it).
                    let v = &self.debug.vars[at];
                    (v.depth, v.indexed, at..at + 1)
                };
                let mut children: Vec<Var> = list
                    .iter()
                    .map(|v| {
                        let (reference, indexed) = parts_of(v);
                        Var {
                            depth,
                            name: body_str(v, "name"),
                            value: value_text(v),
                            reference,
                            expanded: false,
                            loaded: false,
                            indexed,
                            more_from: None,
                        }
                    })
                    .collect();
                let next = start + children.len();
                if indexed > PAGE && !children.is_empty() && next < indexed {
                    children.push(Var {
                        depth,
                        name: format!("… weitere {}", indexed - next),
                        value: String::new(),
                        reference,
                        expanded: false,
                        loaded: false,
                        indexed,
                        more_from: Some(next),
                    });
                }
                let targets: Vec<i64> =
                    children.iter().filter(|v| is_cpp_reference(&v.value)).map(|v| v.reference).collect();
                self.debug.vars.splice(range, children);
                for r in targets.into_iter().filter(|r| *r > 0) {
                    self.request_parts(r, 0, 0, Pending::Target(self.stop_no(), r));
                }
            }
            Pending::Target(_, reference) => {
                let [target] = body_list(body, "variables") else { return };
                // Not one the user opened meanwhile: its children belong to the old reference.
                let row = self.debug.vars.iter_mut().find(|v| v.reference == reference && !v.expanded);
                if let Some(v) = row.filter(|_| success) {
                    v.value = value_text(target);
                    (v.reference, v.indexed) = parts_of(target);
                }
            }
            Pending::Evaluate(expr) if success => {
                let result = body_str(body, "result");
                let (reference, indexed) = parts_of(body);
                // A pointer is its address; structs, arrays and containers show what is inside.
                if reference > 0 && !result.contains("0x") || is_cpp_reference(&result) {
                    self.request_parts(reference, 0, indexed, Pending::Members(expr, result, indexed));
                } else {
                    self.overlay = Overlay::Message(format!("{expr} = {result}"));
                }
            }
            Pending::Members(expr, result, indexed) if success => {
                let list = body_list(body, "variables");
                let text = match list {
                    [target] if is_cpp_reference(&result) => {
                        let (reference, indexed) = parts_of(target);
                        let value = body_str(target, "value");
                        if reference > 0 && !value.contains("0x") {
                            let what = Pending::Members(expr, value, indexed);
                            return self.request_parts(reference, 0, indexed, what);
                        }
                        value
                    }
                    _ => format!("{result} {}", members_text(list, indexed)).trim_start().to_string(),
                };
                self.overlay = Overlay::Message(format!("{expr} = {text}"));
            }
            Pending::Evaluate(expr) | Pending::Members(expr, ..) => self.set_error(format!("{expr}: {message}")),
            Pending::Signal(_) => {
                let Ok(n) = body_str(body, "result").parse::<i32>() else { return };
                // ASan aborts (SIGABRT) right after its report: take what is still on its way.
                let asan = if n == 6 {
                    self.debug.console.drain(Duration::from_millis(20), Duration::from_millis(200));
                    self.debug.console.print("");
                    asan_summary(&self.debug.console.text(), &self.root)
                } else {
                    None
                };
                self.set_status(match asan {
                    Some(s) => format!("Debugger: Sanitizer-Fehler – {s} · Bericht in der Konsole"),
                    None => {
                        let name = build::signal_name(n);
                        format!("Debugger: Signal {n} ({name}) – F8 Schritt · F7 hinein · F9 weiter")
                    }
                });
            }
            Pending::Breakpoints(path, lines) if success => {
                self.report_unreachable(&path, &lines, body_list(body, "breakpoints"));
            }
            Pending::RunTo(path, line) => {
                let found = body_list(body, "breakpoints").last();
                let found = found.and_then(|b| b.get("verified")).and_then(Value::as_bool) == Some(true);
                if let Some(s) = &mut self.debug.session {
                    s.run_to = Some(path);
                }
                if found {
                    // Already on its way with F9 or a step: the next stop clears the breakpoint.
                    if self.debug.phase == Phase::Stopped {
                        self.debug_step("continue");
                    }
                    return;
                }
                self.clear_run_to();
                self.set_error(format!("Zeile {}: kein Programmcode – bis hierher geht nicht", line + 1));
            }
            Pending::Resume if !success => {
                // The step did not happen: the program did not stop where it was.
                self.debug.phase = Phase::Stopped;
                if let Some(s) = &mut self.debug.session {
                    s.running_since = None;
                }
                self.set_status(if message == "notStopped" {
                    "Das Programm läuft – erst an einem Haltepunkt anhalten".to_string()
                } else {
                    format!("gdb: {command}: {message}")
                });
                // Frames and variables were cleared for the step: show them again.
                self.request_stack(Pending::StackTrace(self.stop_no()));
            }
            Pending::Exit => {
                let status = body_str(body, "result");
                if let Some(s) = self.debug.session.as_mut().filter(|_| success) {
                    s.exit_code = status.parse().ok();
                }
                let text = match status.parse::<i32>() {
                    Ok(n) if n > SIGNALLED => build::exit_text(None, Some(n - SIGNALLED)).0,
                    Err(_) if status == "void" => "Programm startet nicht".to_string(),
                    _ => return self.end_session(None),
                };
                self.set_error(text.clone());
                self.end_session(Some(&text));
            }
            Pending::Disconnect => self.end_session(None),
            Pending::Late => {}
            _ if !success && !message.is_empty() => self.set_error(format!("gdb: {command}: {message}")),
            _ => {}
        }
    }

    fn debug_event(&mut self, event: &str, body: &Value) {
        match event {
            "initialized" => {
                let Some(s) = &mut self.debug.session else { return };
                s.initialized = true;
                self.launch_when_ready();
            }
            "stopped" => {
                self.debug.phase = Phase::Stopped;
                if let Some(s) = &mut self.debug.session {
                    s.stops += 1;
                    s.running_since = None;
                    s.thread = body.get("threadId").and_then(Value::as_i64).unwrap_or(s.thread);
                }
                if self.debug.view == View::Console {
                    self.debug.view = View::Frames;
                }
                let reason = body_str(body, "reason");
                let why = match reason.as_str() {
                    "breakpoint" => "Haltepunkt",
                    "step" => "Schritt",
                    "exception" | "signal" => "Signal/Fehler",
                    _ => "angehalten",
                };
                self.set_status(format!("Debugger: {why} – F8 Schritt · F7 hinein · F9 weiter"));
                self.clear_run_to();
                let stop = self.stop_no();
                if reason == "signal" {
                    let args = json!({"expression": "$_siginfo.si_signo", "context": "watch"});
                    self.debug_request("evaluate", args, Pending::Signal(stop));
                }
                self.request_stack(Pending::StackTrace(stop));
            }
            "continued" => self.debug_running(false),
            "process" => {
                if let Some(s) = &mut self.debug.session {
                    s.pid = body.get("systemProcessId").and_then(Value::as_i64).and_then(|p| i32::try_from(p).ok());
                }
            }
            "exited" => {
                // Killed by `disconnect` (Ctrl+F2): gdb calls that code 0.
                if let Some(s) = self.debug.session.as_mut().filter(|s| s.ending_since.is_none()) {
                    s.exit_code = Some(body.get("exitCode").and_then(Value::as_i64).unwrap_or(0));
                }
            }
            // Code 0 may mean a signal; `ending_since` limits the wait for the answer.
            "terminated" => match &mut self.debug.session {
                Some(s) if s.exit_code == Some(0) && s.ending_since.is_none() => {
                    s.ending_since = Some(Instant::now());
                    self.debug.phase = Phase::Ending;
                    let args = json!({"expression": EXIT_STATUS, "context": "watch"});
                    self.debug_request("evaluate", args, Pending::Exit);
                }
                _ => self.end_session(None),
            },
            "output" if body_str(body, "category") == "important" => self.set_status(body_str(body, "output").trim()),
            _ => {}
        }
    }

    fn stop_no(&self) -> u64 {
        self.debug.session.as_ref().map_or(0, |s| s.stops)
    }

    /// Takes the one-time breakpoint of Alt+F9 away: the file's own breakpoints stay.
    fn clear_run_to(&mut self) {
        let Some(path) = self.debug.session.as_mut().and_then(|s| s.run_to.take()) else { return };
        let lines = self.all_breakpoints().into_iter().find(|(p, _)| *p == path).map_or_else(Vec::new, |(_, l)| l);
        self.request_breakpoints(&path, &lines, Pending::Setup);
    }

    /// The program runs again: no stop line, frames and variables are stale.
    fn debug_running(&mut self, keep_line: bool) {
        self.debug.phase = Phase::Running;
        if !keep_line {
            self.debug.exec = None;
        }
        self.debug.frames.clear();
        self.debug.vars.clear();
        if let Some(s) = &mut self.debug.session {
            s.running_since = Some(Instant::now());
        }
    }

    /// Ends the session: gdb and the program go, the console stays readable.
    fn end_session(&mut self, why: Option<&str>) {
        let Some(s) = self.debug.session.take() else { return };
        let text = match (why, s.exit_code) {
            (Some(w), _) => w.to_string(),
            (None, Some(c)) => format!("Programm beendet (Code {c})"),
            (None, None) => "Debugger beendet".to_string(),
        };
        drop(s);
        self.debug.phase = Phase::Idle;
        self.debug.exec = None;
        self.debug.frames.clear();
        self.debug.vars.clear();
        self.debug.view = View::Console;
        // gdb reports the end over its own pipe: the program's last output (`fertig`) may still
        // be on its way through the terminal and has to show before the end line.
        self.debug.console.drain(Duration::from_millis(50), Duration::from_millis(500));
        self.debug.console.detach();
        self.debug.console.settle();
        self.debug.console.line_start();
        self.debug.console.print(&format!("\x1b[90m{text}\x1b[0m\n"));
        if !self.status.as_ref().is_some_and(|s| s.1) {
            self.set_status(text);
        }
    }

    // ---- commands ----

    /// `StepOver` (F8), `StepInto` (F7), `StepOut` (Shift+F8), `Resume` (F9).
    pub fn debug_step(&mut self, command: &str) {
        if self.debug.session.is_none() {
            return self.set_status("Kein Debugger aktiv – Shift+F9 startet ihn");
        }
        if self.debug.phase != Phase::Stopped {
            return self.set_status("Das Programm läuft – erst an einem Haltepunkt anhalten");
        }
        // Code without line information (libc after the end of main) has no next line, and gdb
        // would do nothing: out of it instead, back to the program's own code or to its end.
        let no_lines = self.debug.frames.len() > 1 && self.debug.frames[0].path.is_none();
        let command = if no_lines && command != "continue" { "stepOut" } else { command };
        let thread = self.debug.session.as_ref().map_or(1, |s| s.thread);
        self.debug_request(command, json!({"threadId": thread}), Pending::Resume);
        self.debug_running(command != "continue");
    }

    /// `RunToCursor` (Alt+F9): a one-time breakpoint at the caret line, then on.
    pub fn run_to_cursor(&mut self) {
        let Some(dv) = self.active_doc() else { return };
        let line = dv.doc.rope().char_to_line(dv.doc.sels().primary().head);
        let (path, mut lines) = (dv.doc.path.clone(), dv.doc.mark_lines());
        if self.debug.phase != Phase::Stopped {
            return self.debug_step("continue");
        }
        // Not gdb's `tbreak`: it would read parts of a path as commands or conditions.
        lines.retain(|l| *l != line);
        lines.push(line);
        self.request_breakpoints(&path, &lines, Pending::RunTo(path.clone(), line));
    }

    /// `EvaluateExpression` (Alt+F8): asks for an expression in the chosen frame.
    pub fn evaluate_prompt(&mut self) {
        if self.debug.phase != Phase::Stopped {
            return self.set_status("Ausdrücke gehen nur, wenn das Programm angehalten ist");
        }
        let mut f = TextField::default();
        if let Some(dv) = self.active_doc() {
            let rope = dv.doc.rope();
            let sel = dv.doc.sels().primary();
            let (a, b) = if sel.is_empty() { myde_core::text::word_at(rope, sel.head) } else { (sel.from(), sel.to()) };
            f.text = rope.slice(a..b).to_string();
            f.cursor = f.text.chars().count();
        }
        self.overlay = Overlay::Evaluate(f);
    }

    pub(crate) fn evaluate_key(&mut self, k: &KeyEvent) -> bool {
        let Overlay::Evaluate(f) = &mut self.overlay else { return false };
        match k.code {
            KeyCode::Esc => self.overlay = Overlay::None,
            KeyCode::Enter => {
                let expr = f.text.trim().to_string();
                self.overlay = Overlay::None;
                if !expr.is_empty() {
                    let frame = self.debug.frames.get(self.debug.frame).map_or(0, |f| f.id);
                    let args = json!({"expression": expr, "frameId": frame, "context": "watch"});
                    self.debug_request("evaluate", args, Pending::Evaluate(expr));
                }
            }
            _ => {
                if let Some(fk) = input::field_key(k) {
                    f.apply(fk);
                }
            }
        }
        true
    }

    /// `Stop` (Ctrl+F2) during a session: the program and gdb end.
    pub fn stop_debug(&mut self) {
        if self.debug.phase == Phase::Ending {
            return self.end_session(None);
        }
        self.debug.phase = Phase::Ending;
        self.debug_request("disconnect", json!({"terminateDebuggee": true}), Pending::Disconnect);
        if let Some(s) = &mut self.debug.session {
            s.ending_since = Some(Instant::now());
        }
    }

    /// Shows frame `k`: its line in the editor and its variables.
    fn select_frame(&mut self, k: usize) {
        let Some(f) = self.debug.frames.get(k) else { return };
        self.debug.frame = k;
        let (id, path, line) = (f.id, f.path.clone(), f.line);
        self.debug.vars.clear();
        self.debug.var = 0;
        let stop = self.stop_no();
        self.debug_request("scopes", json!({"frameId": id}), Pending::Scopes(stop));
        let Some(path) = path.filter(|p| p.is_file()) else {
            self.debug.exec = None;
            return;
        };
        let focus_window = self.debug.focused;
        // gdb names the real file; the tab may have it under a symlinked path.
        let real = std::fs::canonicalize(&path).ok();
        let open = self.docs.iter().position(|d| d.doc.path == path || std::fs::canonicalize(&d.doc.path).ok() == real);
        let path = match open {
            Some(i) => self.docs[i].doc.path.clone(),
            None => path,
        };
        self.open(&path);
        if let Some(i) = self.docs.iter().position(|d| d.doc.path == path) {
            let rope = self.docs[i].doc.rope();
            let l = line.saturating_sub(1).min(rope.len_lines().saturating_sub(1));
            let pos = rope.line_to_char(l);
            self.jump(i, pos);
            self.debug.exec = Some((path, l));
        }
        // Opening the file takes the focus; the Debug window keeps it when it had it.
        self.debug.focused = focus_window;
    }

    /// Children of `reference`; of an array with `indexed` elements one page from `start` on.
    fn request_vars(&mut self, reference: i64, start: usize, indexed: usize) {
        self.request_parts(reference, start, indexed, Pending::Variables(self.stop_no(), reference, start));
    }

    fn request_parts(&mut self, reference: i64, start: usize, indexed: usize, what: Pending) {
        let args = if indexed > PAGE {
            json!({"variablesReference": reference, "filter": "indexed", "start": start, "count": PAGE})
        } else {
            json!({"variablesReference": reference})
        };
        self.debug_request("variables", args, what);
    }

    /// Expands (`true`) or collapses the selected variable.
    fn expand_var(&mut self, open: bool) {
        let at = self.debug.var;
        let Some(v) = self.debug.vars.get(at) else { return };
        if open {
            if v.reference == 0 || v.expanded {
                return;
            }
            let (reference, loaded, indexed) = (v.reference, v.loaded, v.indexed);
            let start = v.more_from.unwrap_or(0);
            self.debug.vars[at].expanded = true;
            if !loaded {
                self.request_vars(reference, start, indexed);
            }
            return;
        }
        if !v.expanded {
            // On a child: to its parent.
            let depth = v.depth;
            if let Some(p) = self.debug.vars[..at].iter().rposition(|p| p.depth + 1 == depth) {
                self.debug.var = p;
            }
            return;
        }
        let depth = v.depth;
        let end = self.debug.vars[at + 1..]
            .iter()
            .position(|c| c.depth <= depth)
            .map_or(self.debug.vars.len(), |n| at + 1 + n);
        self.debug.vars.drain(at + 1..end);
        self.debug.vars[at].expanded = false;
        self.debug.vars[at].loaded = false;
    }

    // ---- the Debug window ----

    /// `ActivateDebugToolWindow` (Alt+5): open + focus, focus, or hide when focused.
    pub fn toggle_debug_window(&mut self) {
        if self.debug_focused() {
            self.debug.open = false;
            self.debug.focused = false;
            return;
        }
        self.clear_bottom();
        self.debug.open = true;
        self.debug.focused = true;
    }

    pub(crate) fn debug_key(&mut self, k: &KeyEvent) -> bool {
        if !self.debug_focused() {
            return false;
        }
        if k.code == KeyCode::Esc && k.modifiers.is_empty() {
            self.debug.focused = false;
            return true;
        }
        let ids: Vec<String> = input::candidates(k)
            .into_iter()
            .flat_map(|ks| match self.keymap.lookup(None, ks) {
                Lookup::Actions(v) => v,
                _ => Vec::new(),
            })
            .collect();
        if ids.iter().any(|id| DEBUG_GLOBAL.contains(&id.as_str())) {
            return false;
        }
        let plain = k.modifiers.is_empty();
        let shift_c = matches!(k.code, KeyCode::Char('c' | 'C'))
            && (k.modifiers.contains(KeyModifiers::CONTROL | KeyModifiers::SHIFT)
                || k.modifiers == KeyModifiers::ALT | KeyModifiers::SHIFT);
        // While the program has the keys, Ctrl+C is its own; like in the Run window.
        let typing = self.debug.view == View::Console && matches!(self.debug.phase, Phase::Running | Phase::Starting);
        if shift_c || !typing && ids.iter().any(|id| id == "$Copy") {
            self.copy_debug();
            return true;
        }
        // Only the console has something to show without a session.
        if k.code == KeyCode::Tab && plain && self.debug.session.is_some() {
            self.debug.view = match self.debug.view {
                View::Frames => View::Vars,
                View::Vars => View::Console,
                View::Console => View::Frames,
            };
            return true;
        }
        // A running program's console: like the Run window, every key goes to the program.
        if typing {
            if crate::bottom::page_key(&mut self.debug.console, k) {
                return true;
            }
            let ctrl_shift = k.modifiers.contains(KeyModifiers::CONTROL | KeyModifiers::SHIFT);
            match k.code {
                KeyCode::Char('v' | 'V') if ctrl_shift => self.debug_paste(&self.clipboard.get().0),
                KeyCode::Insert if k.modifiers == KeyModifiers::SHIFT => self.debug_paste(&self.clipboard.get().0),
                _ => {
                    let app_cursor = self.debug.console.screen().application_cursor();
                    self.debug.console.write(&termkeys::encode(k, app_cursor));
                }
            }
            return true;
        }
        let page = self.debug.console.size().0 as isize;
        match (self.debug.view, k.code) {
            (View::Console, KeyCode::PageUp) => self.debug.console.scroll(page),
            (View::Console, KeyCode::PageDown) => self.debug.console.scroll(-page),
            (View::Frames | View::Vars, KeyCode::Up | KeyCode::Down) if plain => {
                self.debug_select_next(k.code == KeyCode::Down)
            }
            (View::Frames, KeyCode::Right | KeyCode::Enter) if plain => self.debug.view = View::Vars,
            (View::Vars, KeyCode::Right | KeyCode::Enter) if plain => self.expand_var(true),
            (View::Vars, KeyCode::Left) if plain => self.expand_var(false),
            (_, KeyCode::Up | KeyCode::Down | KeyCode::Left | KeyCode::Right | KeyCode::Enter) if plain => {}
            // Other keys reach myDE (save, quit, tool windows); edits, caret moves and typing must not
            // land in the editor unseen.
            _ => {
                return ids.iter().any(|id| crate::actions::at_caret(id))
                    || (ids.is_empty() && input::typed_char(k).is_some());
            }
        }
        true
    }

    /// The row below or above the selected one in the call stack or the variables.
    fn debug_select_next(&mut self, down: bool) {
        let (at, len) = match self.debug.view {
            View::Frames => (self.debug.frame, self.debug.frames.len()),
            _ => (self.debug.var, self.debug.vars.len()),
        };
        let to = if down { (at + 1).min(len.saturating_sub(1)) } else { at.saturating_sub(1) };
        match self.debug.view {
            View::Frames if to != at => self.select_frame(to),
            View::Vars => self.debug.var = to,
            _ => {}
        }
    }

    /// Copies what the Debug window shows: the call stack, the selected variable or the console.
    fn copy_debug(&mut self) {
        let (text, what) = match self.debug.view {
            View::Console => (self.debug.console.text(), "Konsole"),
            View::Frames => (self.frame_rows().join("\n"), "Aufrufstapel"),
            View::Vars => {
                let text = self.debug.vars.get(self.debug.var).map(|v| match v.value.as_str() {
                    "" => v.name.clone(),
                    value => format!("{} = {value}", v.name),
                });
                (text.unwrap_or_default(), "Variable")
            }
        };
        self.copy_text(text, what);
    }

    /// Mouse press in the Debug window: focus; a row of a list is selected, the marker `▸` of a
    /// variable or a double click opens and closes it.
    pub(crate) fn debug_press(&mut self, x: u16, y: u16, clicks: u8) {
        self.tree.focused = false;
        self.notes.focused = false;
        self.debug.focused = true;
        let area = self.layout.console;
        if self.debug.view == View::Console || y <= area.y {
            return;
        }
        let (row, body) = (usize::from(y - area.y - 1), usize::from(area.height - 1));
        let split = area.x + debugwin::frames_width(area);
        if x < split {
            self.debug.view = View::Frames;
            let i = debugwin::first(self.debug.frame, body) + row;
            if i != self.debug.frame {
                self.select_frame(i);
            }
            return;
        }
        self.debug.view = View::Vars;
        let i = debugwin::first(self.debug.var, body) + row;
        let Some(v) = self.debug.vars.get(i) else { return };
        self.debug.var = i;
        if clicks == 2 || usize::from(x) == usize::from(split) + 2 + 2 * v.depth {
            self.expand_var(!v.expanded);
        }
    }

    /// The mouse wheel over the Debug window.
    pub(crate) fn debug_wheel(&mut self, down: bool, x: u16) {
        if self.debug.view == View::Console {
            return self.debug.console.wheel(down);
        }
        let area = self.layout.console;
        self.debug.view = if x < area.x + debugwin::frames_width(area) { View::Frames } else { View::Vars };
        self.debug_select_next(down);
    }

    /// Pasted text: to a running program, never into the editor behind the window.
    pub(crate) fn debug_paste(&mut self, text: &str) {
        if self.debug.session.is_some() && self.debug.phase != Phase::Ending {
            self.debug.console.paste(text);
        }
    }

    /// Draws the Debug window into the bottom slot; the cursor when the console has the keys.
    pub(crate) fn draw_debug(
        &mut self,
        buf: &mut ratatui::buffer::Buffer,
        panel: ratatui::layout::Rect,
    ) -> Option<(u16, u16)> {
        let title = self.debug_title();
        if self.debug.view == View::Console {
            self.debug.console.reflow(panel.height.saturating_sub(1).max(1), panel.width.max(1));
            let at = myde_tui::console::render_console(
                buf,
                panel,
                &title,
                self.debug.console.screen(),
                &[],
                None,
                self.debug.focused,
                &self.theme,
            );
            return (self.debug.focused && self.debug.phase == Phase::Running).then_some(at).flatten();
        }
        let frames = self.frame_rows();
        let vars: Vec<debugwin::VarRow> = self
            .debug
            .vars
            .iter()
            .map(|v| debugwin::VarRow {
                depth: v.depth,
                name: &v.name,
                value: &v.value,
                expandable: v.reference > 0,
                expanded: v.expanded,
            })
            .collect();
        let w = debugwin::DebugWin {
            title: &title,
            frames: &frames,
            frame: self.debug.frame,
            vars: &vars,
            var: self.debug.var,
            pane: self.debug_pane(),
            focused: self.debug.focused,
        };
        debugwin::render_debug(buf, panel, &w, &self.theme);
        None
    }

    /// The rows of the call stack.
    fn frame_rows(&self) -> Vec<String> {
        let row = |f: &Frame| match &f.path {
            Some(p) => {
                let name = p.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned());
                format!("{}  {name}:{}", f.name, f.line)
            }
            None => f.name.clone(),
        };
        self.debug.frames.iter().map(row).collect()
    }

    /// Header of the Debug window: state and keys.
    pub(crate) fn debug_title(&self) -> String {
        let state = match self.debug.phase {
            Phase::Idle => "beendet – Shift+F9 startet",
            Phase::Starting => "startet…",
            Phase::Running => "läuft",
            Phase::Stopped => "angehalten",
            Phase::Ending => "wird beendet…",
        };
        let view = match self.debug.view {
            View::Console => "Konsole",
            _ => "Debugger",
        };
        format!(
            " Debug: {state} · {view}   (Tab wechselt · F8 Schritt · F7 hinein · Shift+F8 heraus · F9 weiter · Ctrl+F2 Stopp)"
        )
    }

    pub(crate) fn debug_pane(&self) -> Pane {
        if self.debug.view == View::Vars { Pane::Vars } else { Pane::Frames }
    }
}

/// The default gdb is there and new enough for DAP; otherwise the message for the status bar.
pub fn gdb_check() -> Result<u32, String> {
    gdb_check_with(&[])
}

/// Like `gdb_check` for `[debugger] command` (its arguments come before `--version`).
pub fn gdb_check_with(configured: &[String]) -> Result<u32, String> {
    use std::process::Stdio;
    let command = gdb_command(configured);
    let (name, fix) = gdb_name(&command);
    let mut child = std::process::Command::new(name)
        .args(&command[1..])
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| format!("{name} fehlt – Debuggen braucht gdb ≥ {GDB_DAP} ({fix})"))?;
    // Read aside and give up after a few seconds: this runs on the UI thread.
    let reader = crate::clipboard::read_aside(child.stdout.take(), 1 << 20);
    if !crate::clipboard::wait_with_timeout(&mut child, std::time::Duration::from_secs(5)) {
        return Err(format!("{name} antwortet nicht auf --version"));
    }
    let text = reader.text();
    match gdb_major(&text) {
        Some(v) if v >= GDB_DAP => Ok(v),
        Some(v) => Err(format!("{name} {v} kann kein DAP – Debuggen braucht gdb ≥ {GDB_DAP}")),
        None => Err(format!("{name}: Version unbekannt")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn debug_flags_drop_optimization_and_keep_the_rest() {
        assert_eq!(
            debug_cflags(&v(&["-Wall", "-O3", "-g", "-fsanitize=address,undefined"])),
            v(&["-Wall", "-g", "-fsanitize=address,undefined", "-O0"])
        );
        assert_eq!(debug_cflags(&v(&["-Os"])), v(&["-O0", "-g"]));
        assert_eq!(debug_cflags(&v(&["-ggdb3"])), v(&["-ggdb3", "-O0"]));
    }

    #[test]
    fn gdb_versions() {
        assert_eq!(gdb_major("GNU gdb (GDB) 18.1\nCopyright"), Some(18));
        assert_eq!(gdb_major("GNU gdb (Debian 13.1-3) 13.1"), Some(13));
        assert_eq!(gdb_major("GNU gdb (Ubuntu 15.0.50.20240403-0ubuntu1) 15.0.50.20240403-git"), Some(15));
        assert_eq!(gdb_major(""), None);
    }

    #[test]
    fn non_ascii_arguments_reach_gdb_under_the_c_locale() {
        // DAP's `launch` sets them through Python (`Inferior.arguments`, gdb ≥ 15), which encodes
        // with gdb's host charset: ASCII under LANG=C unless the start options set UTF-8.
        if gdb_check().is_ok_and(|v| v < 15) || gdb_check().is_err() {
            return;
        }
        let argv = gdb_argv(&gdb_command(&[]), Path::new("/dev/null"));
        let out = std::process::Command::new("gdb")
            .args(&argv[1..argv.len() - 2])
            .args([
                "-batch",
                "-ex",
                "python gdb.selected_inferior().arguments = 'zwei W\u{f6}rter'",
                "-ex",
                "show args",
            ])
            .env("LC_ALL", "C")
            .env("LANG", "C")
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
        assert!(text.contains("\"zwei Wörter\""), "{text}");
    }

    #[test]
    fn asan_stops_unless_the_user_set_its_options() {
        let cfg = |pairs: &[(&str, &str)]| pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        let ours = "ASAN_OPTIONS=detect_leaks=0:abort_on_error=1".to_string();
        let env = program_env(Some("/bin/zsh".into()), false, cfg(&[("A", "1")]));
        assert_eq!(env, v(&["SHELL=/bin/zsh", "A=1", &ours]));
        assert_eq!(program_env(None, true, Vec::new()), Vec::<String>::new(), "the user's own");
        let own = cfg(&[("ASAN_OPTIONS", "detect_leaks=0")]);
        assert_eq!(program_env(None, false, own), v(&["ASAN_OPTIONS=detect_leaks=0"]), "the configuration's");
    }

    #[test]
    fn the_asan_summary_names_the_error_and_the_place() {
        let text = "x\n=================\n==1==ERROR: AddressSanitizer: heap-buffer-overflow\n    #0 main /p/a.c:4\n\
                    SUMMARY: AddressSanitizer: heap-buffer-overflow /p/a.c:4 in main\n==1==ABORTING";
        let s = asan_summary(text, Path::new("/p"));
        assert_eq!(s.as_deref(), Some("AddressSanitizer: heap-buffer-overflow a.c:4 in main"));
        assert_eq!(asan_summary("SUMMARY: UndefinedBehaviorSanitizer: x", Path::new("/p")), None);
        assert_eq!(asan_summary("abort", Path::new("/p")), None);
    }

    #[test]
    fn gdb_gets_the_terminal_and_dap() {
        let a = gdb_argv(&gdb_command(&[]), Path::new("/dev/pts/7"));
        assert!(a.contains(&"set inferior-tty /dev/pts/7".to_string()));
        assert_eq!(&a[a.len() - 2..], &["-i".to_string(), "dap".to_string()]);
        assert_eq!(&a[..3], &v(&["gdb", "-q", "-nx"]), "unchanged without [debugger]");
    }

    #[test]
    fn the_configured_gdb_starts_with_its_arguments_before_dap() {
        assert_eq!(gdb_command(&[]), v(&["gdb"]), "[] means plain gdb");
        assert_eq!(gdb_command(&v(&["", "-nx"])), v(&["gdb"]), "no program: plain gdb");
        assert_eq!(gdb_command(&v(&["  "])), v(&["gdb"]));
        let own = gdb_command(&v(&["gdb-multiarch", "-ex", "set print pretty on"]));
        let a = gdb_argv(&own, Path::new("/dev/pts/7"));
        assert_eq!(&a[..4], &v(&["gdb-multiarch", "-ex", "set print pretty on", "-q"]));
        assert_eq!(&a[a.len() - 2..], &v(&["-i", "dap"]));
        assert_eq!(gdb_name(&own), ("gdb-multiarch", "[debugger] command in config.toml"));
        assert_eq!(gdb_name(&v(&["gdb", "-nx"])), ("gdb", "apt: gdb"));
    }

    #[test]
    fn a_missing_configured_gdb_is_named() {
        let e = gdb_check_with(&v(&["myde-kein-gdb-da", "-nx"])).unwrap_err();
        assert_eq!(e, "myde-kein-gdb-da fehlt – Debuggen braucht gdb ≥ 14 ([debugger] command in config.toml)");
        // A program that is no gdb: its version cannot be read (`sh -c :` prints nothing).
        assert_eq!(gdb_check_with(&v(&["sh", "-c", ":"])).unwrap_err(), "sh: Version unbekannt");
        assert_eq!(gdb_check_with(&[]).is_ok(), gdb_check().is_ok());
    }

    #[test]
    fn the_global_environment_counts_like_the_run_configuration() {
        // [run] env first, then the run configuration: its value wins (set later).
        let env = vec![("A".to_string(), "global".to_string()), ("A".to_string(), "konfig".to_string())];
        let lines = program_env(None, false, env);
        assert_eq!(lines[..2], v(&["A=global", "A=konfig"]));
        // ASAN_OPTIONS of [run] env replaces myDE's default.
        let own = vec![("ASAN_OPTIONS".to_string(), "abort_on_error=0".to_string())];
        assert_eq!(program_env(None, false, own), v(&["ASAN_OPTIONS=abort_on_error=0"]));
    }
}

#[cfg(test)]
mod qa2_tests {
    use super::*;
    use crate::app::Options;

    /// A running session whose gdb never says anything by itself.
    fn session(name: &str) -> App {
        let d = std::env::temp_dir().join(format!("myde-qa2-dbg-{name}-{}", std::process::id()));
        let mut a = App::new(Options {
            files: Vec::new(),
            state_dir: d.join("state"),
            config_dir: d.join("config"),
            system_clipboard: false,
        });
        let (_, rx) = std::sync::mpsc::channel();
        let argv = ["sleep".to_string(), "20".to_string()];
        a.debug.session = Some(Session {
            client: DapClient::spawn(&argv, Path::new("/"), &[], |_| {}).unwrap(),
            rx,
            pending: HashMap::new(),
            thread: 1,
            stops: 0,
            pid: Some(1),
            exit_code: None,
            run_to: None,
            args: None,
            running_since: None,
            ending_since: None,
            answered: true,
            initialized: true,
        });
        a.debug.phase = Phase::Running;
        a
    }

    #[test]
    fn a_killed_program_did_not_end_with_code_0() {
        // gdb 15 and 16 report the kill before they answer `disconnect`; gdb 18 afterwards.
        let mut a = session("kill");
        a.stop_debug();
        a.debug_event("exited", &json!({"exitCode": 0}));
        a.debug_event("terminated", &Value::Null);
        let text = a.debug.console.text();
        assert!(text.contains("Debugger beendet") && !text.contains("Code"), "{text}");
    }

    #[test]
    fn run_to_cursor_answered_after_f9_is_no_error() {
        let mut a = session("runto");
        let what = Pending::RunTo(PathBuf::from("/a.c"), 4);
        a.debug_response(what, "setBreakpoints", true, "", &json!({"breakpoints": [{"verified": true}]}));
        assert_eq!((a.status(), a.debug.phase), (None, Phase::Running));
        assert!(a.debug.session.as_ref().unwrap().run_to.is_some(), "the next stop clears it");
    }
}
