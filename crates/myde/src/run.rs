//! Build and run (Spec 7.3): Ctrl+F9, Shift+F10, Ctrl+F5, Ctrl+F2 and the Run window (Alt+4)
//! with clickable places (Enter, click, Ctrl+Alt+↓/↑).

use crate::actions;
use crate::app::App;
use crate::bottom::{DEFAULT_SIZE, marked_text};
use crate::health::Part;
use crate::overlay::{ConfirmKind, ConfirmState, Overlay, PickKind, PickState};
use crate::runconfig::{self, RunConfig};
use myde_core::Lang;
use myde_core::build::{self, CMakeState, Choice, Kind, Launch, MakeUse};
use myde_core::locations::{self, Loc, Severity};
use myde_core::shellwords;
use myde_core::symbols::SymKind;
use myde_core::textpos::Enc;
use myde_core::textsel::{self, TextSel};
use myde_term::console::Console;
use myde_term::proc::{Proc, Spec};
use myde_tui::console::Mark;
use myde_tui::{input, termkeys};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::collections::{HashMap, VecDeque};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::ExitStatus;
use std::time::Instant;

/// Version of the installed Node, asked once (TypeScript runs differently before 23.6).
fn node_version() -> Option<(u32, u32)> {
    static V: std::sync::OnceLock<Option<(u32, u32)>> = std::sync::OnceLock::new();
    *V.get_or_init(|| {
        use std::process::Stdio;
        // On the UI thread: a hanging `node` (or wrapper) must not stop myDE.
        let mut child = std::process::Command::new("node")
            .arg("--version")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
            .ok()?;
        let out = crate::clipboard::read_aside(child.stdout.take(), 1 << 16);
        crate::clipboard::wait_with_timeout(&mut child, std::time::Duration::from_secs(5));
        build::node_version(&out.text())
    })
}

/// Files scanned for the `undefined reference` hint.
const MAX_FILES: usize = 20_000;
pub(crate) use myde_core::build::{BYTE_COLUMNS, with_byte_columns};

/// Keys that reach myDE while a program runs in the focused Run window (and Esc).
const RUN_GLOBAL: &[&str] = &[
    "ActivateRunToolWindow",
    "ActivateDebugToolWindow",
    "ActivateTerminalToolWindow",
    "ActivateProjectToolWindow",
    "ActivateBookmarksToolWindow",
    "ActivateFindToolWindow",
    "ActivateProblemsViewToolWindow",
    "HideActiveWindow",
    "Stop",
    "Run",
    "Rerun",
];

#[derive(Clone, Debug)]
pub struct Step {
    pub argv: Vec<String>,
    pub cwd: PathBuf,
}

/// What Shift+F10 builds and starts; Ctrl+F5 repeats the last one.
#[derive(Clone, Debug)]
pub struct Target {
    /// File Shift+F10 was pressed in; Ctrl+F5 plans again from it.
    pub file: PathBuf,
    pub kind: Kind,
    /// Build commands in order.
    pub steps: Vec<Step>,
    /// Program to start; make/CMake: found after the build.
    pub program: Option<PathBuf>,
    /// Command to start instead of a program (interpreter, `cargo run`, `go run`).
    pub command: Option<Vec<String>>,
    /// File name without extension where Shift+F10 was pressed (`aufgabe1.c` → `aufgabe1`).
    pub stem: Option<String>,
    /// Working directory of the program.
    pub cwd: PathBuf,
    /// Files of the automatic build.
    pub sources: Vec<PathBuf>,
    /// Run configuration (Spec 14.1): arguments, input, environment; `cwd` already applied.
    pub config: Option<RunConfig>,
    /// Built "as in the exercise" (`myDE.RunPlain`): Ctrl+F5 builds it that way again.
    pub plain: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    #[default]
    Idle,
    Building,
    Running,
}

pub struct RunState {
    pub console: Console,
    pub open: bool,
    pub focused: bool,
    pub phase: Phase,
    pub target: Option<Target>,
    /// Absolute console row of the selected place.
    pub selected: Option<usize>,
    pending: VecDeque<Step>,
    run_after: bool,
    stopped: bool,
    /// Absolute row where the program's output starts.
    program_from: usize,
    /// When the program was started: pictures it wrote are newer.
    program_started: Option<std::time::SystemTime>,
    /// Program picked for make/CMake projects (this session).
    pub chosen: Option<PathBuf>,
    /// compile_flags.txt was offered (this session).
    pub flags_asked: bool,
    /// The build is for the debugger (Shift+F9): the program starts under gdb.
    pub debug_after: bool,
    /// Chosen run configuration per main file (`choice_key` → name), this session.
    pub config_choice: HashMap<String, String>,
    /// Target waiting for the compile_flags.txt answer.
    pending_target: Option<Target>,
    /// Marked text (absolute rows, screen columns): mouse drag or Shift+↑/↓; Ctrl+C copies it.
    pub sel: Option<TextSel>,
    /// Mouse press in the console (absolute row, column) and whether it was dragged since.
    press: Option<(usize, usize)>,
    dragged: bool,
    /// Folders of a recursive make by absolute row (`build::make_dirs`), once the build ended.
    make_dirs: Vec<(usize, Option<PathBuf>)>,
    /// The Run window shows this own action (`[tools.<name>]`): Ctrl+F5 runs it again.
    pub(crate) tool: Option<String>,
    /// Plan without `[run.<id>]` of config.toml: Ctrl+F9 and Shift+F9 build as always.
    pub(crate) automatic: bool,
    /// Workspace folder of each cargo step of the target (`cargo_workspace`), found once per
    /// start: the places are looked up on every frame.
    workspaces: Vec<Option<PathBuf>>,
    /// List of the programs myDE's automatic build wrote (`build::record_auto_build`), in the
    /// state folder per project: after make/CMake an unchanged one is none of theirs.
    pub(crate) auto_builds: PathBuf,
    /// compile_flags.txt / compile_commands.json the build may write, as they were at its start.
    compile_dbs: Vec<(PathBuf, Option<FileStamp>)>,
}

/// What tells a file apart after a write: size, change time and inode (`mv x.neu x` too).
type FileStamp = (u64, i64, i64, u64);

fn file_stamp(p: &Path) -> Option<FileStamp> {
    use std::os::unix::fs::MetadataExt;
    let m = std::fs::metadata(p).ok()?;
    Some((m.len(), m.mtime(), m.mtime_nsec(), m.ino()))
}

/// The compile databases of build root `root` (the Makefile's or CMakeLists' folder, where
/// gengtk's Makefile and CMake write them), each with its stamp.
fn compile_dbs(root: &Path) -> Vec<(PathBuf, Option<FileStamp>)> {
    ["compile_flags.txt", "compile_commands.json", "build/compile_commands.json"]
        .map(|n| root.join(n))
        .into_iter()
        .map(|p| {
            let stamp = file_stamp(&p);
            (p, stamp)
        })
        .collect()
}

impl RunState {
    /// After an internal error in the window's keys or clicks (crate::health): marking, selected
    /// place and scrolling start anew and the keys go back to the editor; the program keeps running.
    pub(crate) fn reset_view(&mut self) {
        (self.selected, self.sel, self.press, self.dragged, self.focused) = (None, None, None, false, false);
        self.console.scroll(isize::MIN);
    }
}

impl Default for RunState {
    fn default() -> Self {
        Self {
            console: Console::new(DEFAULT_SIZE.0, DEFAULT_SIZE.1),
            open: false,
            focused: false,
            phase: Phase::Idle,
            target: None,
            selected: None,
            pending: VecDeque::new(),
            run_after: false,
            stopped: false,
            program_from: 0,
            program_started: None,
            chosen: None,
            flags_asked: false,
            debug_after: false,
            config_choice: HashMap::new(),
            pending_target: None,
            sel: None,
            press: None,
            dragged: false,
            make_dirs: Vec::new(),
            tool: None,
            automatic: false,
            workspaces: Vec::new(),
            auto_builds: PathBuf::new(),
            compile_dbs: Vec::new(),
        }
    }
}

/// The text of the last sanitizer summary in `text` (`SUMMARY: AddressSanitizer: …`, also for
/// leaks, `LeakSanitizer`, `UndefinedBehaviorSanitizer`), without `SUMMARY: `.
pub(crate) fn sanitizer_summary(text: &str) -> Option<&str> {
    text.lines()
        .rev()
        .filter_map(|l| l.trim().strip_prefix("SUMMARY: "))
        .find(|l| l.split(' ').next().is_some_and(|w| w.ends_with("Sanitizer:")))
}

/// A program's output `lines` hold a sanitizer report: a summary, or a place UBSan reports
/// (`main.c:7:9: runtime error: …`; gcc's UBSan prints no summary).
fn sanitizer_report(lines: &[String]) -> bool {
    sanitizer_summary(&lines.join("\n")).is_some()
        || lines.iter().any(|l| l.contains(": runtime error: ") && myde_core::locations::find(l).is_some())
}

/// Names of the PBM/PGM/PPM files in `dir` written since `since` (by the program that ran),
/// sorted, at most three; a folder of more than 10000 entries is looked at only so far. 10 ms
/// earlier count too: coarse file-system timestamps date a file up to a tick before the start.
#[cfg(feature = "media")]
fn written_pictures(dir: &Path, since: std::time::SystemTime) -> Vec<String> {
    let since = since.checked_sub(std::time::Duration::from_millis(10)).unwrap_or(since);
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut names: Vec<String> = entries
        .take(10_000)
        .flatten()
        .filter(|e| {
            let name = e.file_name().to_string_lossy().to_ascii_lowercase();
            [".pbm", ".pgm", ".ppm"].iter().any(|x| name.ends_with(x))
        })
        .filter(|e| e.metadata().is_ok_and(|m| m.is_file() && m.modified().is_ok_and(|t| t >= since)))
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names.truncate(3);
    names
}

/// What to do about a failed psql run (its output lines; English and German messages).
pub(crate) fn psql_hint(lines: &[String]) -> Option<&'static str> {
    let has = |a: &[&str], b: &[&str]| {
        lines.iter().any(|l| a.iter().any(|x| l.contains(x)) && b.iter().any(|x| l.contains(x)))
    };
    let missing = ["does not exist", "existiert nicht"];
    if has(&["role \"", "Rolle »"], &missing) {
        Some("PostgreSQL kennt diesen Benutzer nicht: sudo -u postgres createuser -s $USER")
    } else if has(&["database \"", "Datenbank »"], &missing) {
        Some("Datenbank anlegen: createdb <name> – oder [sql] database / „-- postgres: <name>“ anpassen")
    } else if has(
        &["socket", "Socket", "server", "Server"],
        &["No such file", "nicht gefunden", "Connection refused", "verweigert"],
    ) {
        Some("Kein PostgreSQL-Server erreichbar: sudo systemctl start postgresql (Server-Paket: postgresql)")
    } else if has(&["password", "Passwort"], &["failed", "fehlgeschlagen", "no password", "kein Passwort"]) {
        Some("Passwort: in ~/.pgpass eintragen oder PGPASSWORD=… als Umgebung einer Run-Konfiguration")
    } else {
        None
    }
}

/// sqlite3 stopped at PostgreSQL syntax: a parse error (`syntax error`, `unrecognized token`)
/// whose statement, as sqlite3 prints it below the error (from 3.38 on), contains one of `words`
/// as whole words (`[sql] postgres_words`); a word starting with `\` matches a statement that
/// starts with it (psql meta commands like `\restrict` of pg_dump).
pub(crate) fn sqlite_pg_hint(lines: &[String], words: &[String]) -> Option<&'static str> {
    let tokens = |s: &str| -> Vec<String> {
        s.split(|c: char| !(c.is_alphanumeric() || c == '_')).filter(|w| !w.is_empty()).map(str::to_uppercase).collect()
    };
    let hit = |statement: &str| {
        let have = tokens(&sql_code_only(statement));
        words.iter().any(|w| {
            if w.starts_with('\\') {
                return statement.trim_start().starts_with(w.as_str());
            }
            let want = tokens(w);
            !want.is_empty() && have.windows(want.len()).any(|x| x == want.as_slice())
        })
    };
    // sqlite3 prints the statement right under the error, a few (joined) rows at most.
    const STATEMENT_ROWS: usize = 50;
    let found = lines.iter().enumerate().any(|(i, l)| {
        let parse =
            locations::sqlite_line(l).is_some() && (l.contains("syntax error") || l.contains("unrecognized token"));
        if !parse {
            return false;
        }
        // The statement: the lines up to sqlite3's `^--- error here` marker.
        let rest = &lines[i + 1..lines.len().min(i + 1 + STATEMENT_ROWS)];
        let statement = rest.iter().position(|s| s.contains("error here")).map(|n| rest[..n].join(" "));
        statement.is_some_and(|s| hit(&s))
    });
    found.then_some("PostgreSQL-Syntax – für psql „-- postgres: <datenbank>“ in die ersten Zeilen schreiben")
}

/// `statement` without its data: '…' strings (`''` inside), "…" names, `-- …` and `/* … */`
/// comments become a space each; an unclosed one runs to the end.
fn sql_code_only(statement: &str) -> String {
    let mut out = String::new();
    let mut it = statement.chars().peekable();
    while let Some(c) = it.next() {
        let end: &[char] = match (c, it.peek()) {
            ('\'', _) => &['\''],
            ('"', _) => &['"'],
            ('-', Some('-')) => &['\n'],
            ('/', Some('*')) => {
                it.next();
                &['*', '/']
            }
            _ => {
                out.push(c);
                continue;
            }
        };
        // Skip to `end`; a doubled quote ('it''s') is just the next string.
        let mut last = None;
        for x in it.by_ref() {
            if end.len() == 1 && x == end[0] || end.len() == 2 && last == Some(end[0]) && x == end[1] {
                break;
            }
            last = Some(x);
        }
        out.push(' ');
    }
    out
}

fn warnings_text(n: usize) -> String {
    if n == 1 { "1 Warnung".into() } else { format!("{n} Warnungen") }
}

/// "2 Fehler" or "2 Fehler, 1 Warnung".
fn problems_text(errors: usize, warnings: usize) -> String {
    if warnings == 0 { format!("{errors} Fehler") } else { format!("{errors} Fehler, {}", warnings_text(warnings)) }
}

/// Names and paths for myDE's own lines on the screen: control characters (escape sequences
/// in a file name) become `?`.
fn printable(s: &str) -> String {
    s.chars().map(|c| if c.is_control() { '?' } else { c }).collect()
}

/// Screen column of each char of visible row `row` as `Screen::rows` writes it (blanks between
/// contents count, wide continuations not): a place's char offsets as columns, also behind wide
/// or combining characters.
fn char_cols(console: &Console, row: u16) -> Vec<u16> {
    let mut out = Vec::new();
    let mut col = 0;
    while let Some(cell) = console.screen().cell(row, col) {
        out.extend(std::iter::repeat_n(col, cell.contents().chars().count().max(1)));
        col += if cell.is_wide() { 2 } else { 1 };
    }
    out
}

/// Key of `path` in `config_choice`: the whole path (two subprojects may both have a main.c).
pub(crate) fn choice_key(path: &Path) -> String {
    path.display().to_string()
}

/// The file a place names: absolute, or relative to one of `dirs` (the first that has it).
fn resolve(path: &str, dirs: &[PathBuf]) -> Option<PathBuf> {
    dirs.iter().map(|d| d.join(path)).find(|c| c.is_file())
}

/// The folder above the package in `dir` whose `Cargo.toml` holds its workspace, up to `root`:
/// rustc names files relative to it.
fn cargo_workspace(dir: &Path, root: &Path) -> Option<PathBuf> {
    let has_table = |d: &Path| {
        myde_core::fileio::read_text(&d.join("Cargo.toml"), 1 << 20)
            .is_ok_and(|t| t.lines().any(|l| l.trim_start().starts_with("[workspace")))
    };
    dir.ancestors().take_while(|d| d.starts_with(root)).find(|d| has_table(d)).map(Path::to_path_buf)
}

impl App {
    pub fn run_focused(&self) -> bool {
        self.run.open && self.run.focused
    }

    /// `ActivateRunToolWindow` (Alt+4): open + focus, focus, or hide when focused.
    pub fn toggle_run(&mut self) {
        if self.run_focused() {
            self.run.open = false;
            self.run.focused = false;
            return;
        }
        self.show_run(true);
    }

    pub(crate) fn show_run(&mut self, focus: bool) {
        self.clear_bottom();
        self.run.open = true;
        self.run.focused = focus;
    }

    /// `CompileDirty` (Ctrl+F9, `run` false), `Run` (Shift+F10), `Rerun` (Ctrl+F5).
    pub fn build_and_run(&mut self, run: bool, rerun: bool) {
        if let Some(name) = self.run.tool.clone().filter(|_| rerun) {
            self.run_tool(&name);
            return;
        }
        self.run.debug_after = false;
        self.run.automatic = !run;
        self.finish_inplace_renames();
        if !self.save_all() {
            return self.set_error("Nicht alle Dateien gespeichert – nichts gebaut");
        }
        // Only Ctrl+F5 repeats „wie in der Aufgabe“; from a helper file the last program builds as usual.
        if !rerun {
            if let Some(t) = self.run.target.as_mut() {
                t.plain = false;
            }
        }
        // Rerun before anything ran starts the current file (Shift+F10 is taken by some terminals).
        let target = if rerun {
            self.replan_last().or_else(|| self.plan_target())
        } else {
            self.plan_target().or_else(|| self.replan_last())
        };
        let Some(target) = target else {
            let lang = self.active_doc().map(|d| d.doc.lang);
            return self.set_status(match lang {
                Some(l) if l != Lang::C && l.id != "cpp" => format!("{}-Dateien kann myDE nicht ausführen", l.name),
                _ => "Keine main()-Funktion in dieser Datei".to_string(),
            });
        };
        self.start_or_ask(target, run);
    }

    /// Saves, plans with `plan` and starts the program; `missing`: message when there is nothing.
    pub(crate) fn run_planned(&mut self, missing: String, plan: impl FnOnce(&mut App) -> Option<Target>) {
        self.run.debug_after = false;
        self.run.automatic = false;
        self.finish_inplace_renames();
        if !self.save_all() {
            return self.set_error("Nicht alle Dateien gespeichert – nichts gebaut");
        }
        match plan(self) {
            Some(t) => self.start_or_ask(t, true),
            None => self.set_status(missing),
        }
    }

    /// Starts `target`, after asking for compile_flags.txt the first time in an automatic build.
    pub(crate) fn start_or_ask(&mut self, target: Target, run: bool) {
        if !run && target.steps.is_empty() {
            return self.set_status(format!(
                "{}: nichts zu bauen – Shift+F10 startet die Datei",
                self.lang_of(&target.file).name
            ));
        }
        let c_file = self.lang_of(&target.file) == Lang::C;
        let scratch = self.is_scratch(&target.file);
        if target.kind == Kind::Auto
            && c_file
            && !scratch
            && !self.run.flags_asked
            && !self.has_compile_db(&target.file)
        {
            self.run.flags_asked = true;
            self.run.pending_target = Some(target);
            self.overlay = Overlay::Confirm(ConfirmState {
                text:
                    "compile_flags.txt anlegen, damit clangd dieselben Warnungen zeigt?\n\nEnter: anlegen · Esc: nein"
                        .into(),
                kind: ConfirmKind::CompileFlags { run },
            });
            return;
        }
        self.start_target(target, run);
    }

    /// Target for the active file: make, CMake, or the automatic build of its `main()`.
    fn plan_target(&mut self) -> Option<Target> {
        let path = self.active_doc()?.doc.path.clone();
        self.plan_configured(&path)
    }

    /// Target for `path` with its chosen (else first) run configuration.
    pub(crate) fn plan_configured(&mut self, path: &Path) -> Option<Target> {
        let mut config = self.config_of(path);
        let t = self.own_or_plan(path, config.is_some())?;
        // make/CMake build the project from any file: without a configuration of its own, the
        // last start's configuration stays (as in an automatic build from a helper file).
        let last = self
            .run
            .target
            .as_ref()
            .filter(|l| l.kind == t.kind && self.config_root(&l.file) == self.config_root(path));
        if config.is_none()
            && matches!(t.kind, Kind::Make | Kind::CMake)
            && !self.run.config_choice.contains_key(&choice_key(path))
        {
            let name = last.and_then(|l| l.config.as_ref()).map(|c| c.name.clone());
            config = name.and_then(|n| self.run_configs(path).into_iter().find(|c| c.name == n));
        }
        Some(self.with_config(t, config))
    }

    /// The chosen (else first) configuration of `path`; `None` when chosen to run without.
    fn config_of(&mut self, path: &Path) -> Option<RunConfig> {
        let rel = path.strip_prefix(self.config_root(path)).unwrap_or(path).display().to_string();
        let mut list: Vec<RunConfig> = self.run_configs(path).into_iter().filter(|c| c.file == rel).collect();
        // "": chosen to run without a configuration.
        match self.run.config_choice.get(&choice_key(path)).map(String::as_str) {
            Some("") => None,
            Some(n) => {
                let at = list.iter().position(|c| c.name == n);
                (!list.is_empty()).then(|| list.swap_remove(at.unwrap_or(0)))
            }
            None => (!list.is_empty()).then(|| list.swap_remove(0)),
        }
    }

    /// Target planned again for the file it came from (Ctrl+F5, Shift+F10 without `main()`):
    /// includes, flags, the build kind and its run configuration may have changed since.
    pub(crate) fn replan_last(&mut self) -> Option<Target> {
        let last = self.run.target.as_ref()?;
        let (file, name, plain) = (last.file.clone(), last.config.as_ref().map(|c| c.name.clone()), last.plain);
        // Renamed since: the file's chosen configuration.
        let config = match name.and_then(|n| self.run_configs(&file).into_iter().find(|c| c.name == n)) {
            Some(c) => Some(c),
            None => self.config_of(&file),
        };
        // "As in the exercise" never takes `[run.<id>] command`.
        let t = if plain { self.plan_for(&file)? } else { self.own_or_plan(&file, config.is_some())? };
        let t = self.with_config(t, config);
        Some(if plain { self.as_exercise(t) } else { t })
    }

    /// `myDE.RunPlain`: the C/C++ file built like the exercise does (`gcc -Wall datei.c`:
    /// `[build] plain_cflags`, the project's `-m32`/`-std=`/`-D`/`-I`, its explicit `-O…`
    /// (`plain_optimization`), the linker flags) without myDE's sanitizers and `-O3`, then started
    /// like Shift+F10; Ctrl+F5 repeats it.
    pub fn run_plain(&mut self) {
        let lang = self.active_doc().map(|d| d.doc.lang);
        if lang.is_some_and(|l| l != Lang::C && l.id != "cpp") {
            return self.set_status("Ausführen wie in der Aufgabe: nur für C und C++ – sonst Shift+F10");
        }
        self.run_planned("Keine main()-Funktion in dieser Datei".into(), |app| {
            // Like the debugger: never `[run.<id>] command`.
            app.run.automatic = true;
            let path = app.active_doc()?.doc.path.clone();
            let t = app.plan_configured(&path).or_else(|| app.replan_last())?;
            Some(app.as_exercise(t))
        });
    }

    /// `t` built as in the exercise; make, CMake and other languages keep their own build.
    fn as_exercise(&mut self, mut t: Target) -> Target {
        let lang = Lang::from_path(&t.file);
        if t.kind != Kind::Auto || (lang != Lang::C && lang.id != "cpp") {
            if matches!(t.kind, Kind::Make | Kind::CMake) {
                self.set_status("Makefile/CMake: baut wie Shift+F10 mit den Flags des Projekts");
            }
            return t;
        }
        // `cflags` with the project's additions: of them only what changes the program.
        let o = self.build_options_for(&t.file);
        let b = o.apply(&self.config.build);
        let mut cflags = self.config.build.plain_cflags.clone();
        cflags.extend(build::exercise_flags(&b.cflags));
        // `-O` named for this project (`gcc -Wall -O2 -m32`), never the global `-O3`.
        if self.config.build.plain_optimization {
            cflags.extend(o.optimisation());
        }
        let root = self.build_root(&t.file);
        let cc = if lang.id == "cpp" { &b.cxx } else { &b.cc };
        let (mut argv, out) = build::auto_command(cc, &cflags, &b.ldflags, &t.sources, &root);
        // Its own folder: never mixed up with the sanitizer build, nor with `foo-plain.c`'s
        // program; hidden, so no exercise (`plain.c` → `build/plain`) has its name.
        let plain = out.with_file_name(".plain").join(out.file_name().unwrap_or_default());
        if let Some(o) = argv.iter().position(|a| a == "-o").and_then(|i| argv.get_mut(i + 1)) {
            *o = plain.strip_prefix(&root).unwrap_or(&plain).display().to_string();
        }
        t.steps = vec![Step { argv: with_byte_columns(argv), cwd: root }];
        t.program = Some(plain);
        t.plain = true;
        t
    }

    /// Folder whose `.myde/run.toml` holds the run configurations of `path`: its subproject.
    pub(crate) fn config_root(&self, path: &Path) -> PathBuf {
        build::subproject(path, &self.root)
    }

    /// The run configurations of `path`'s subproject; a broken file is reported.
    pub(crate) fn run_configs(&mut self, path: &Path) -> Vec<RunConfig> {
        self.run_configs_in(&self.config_root(path))
    }

    /// The run configurations in `root/.myde/run.toml`; a broken file is reported.
    pub(crate) fn run_configs_in(&mut self, root: &Path) -> Vec<RunConfig> {
        let (list, err) = runconfig::load(root);
        if let Some(e) = err {
            self.set_error(e);
        }
        list
    }

    pub(crate) fn with_config(&self, mut t: Target, config: Option<RunConfig>) -> Target {
        // `cargo run` and `go run .` need their own folder: the configured one does not apply.
        let module = t
            .command
            .as_ref()
            .is_some_and(|c| c.first().is_some_and(|p| p == "cargo") || c.get(2).is_some_and(|a| a == "."));
        if let Some(c) = config.as_ref().filter(|_| !module) {
            t.cwd = c.cwd_in(&self.config_root(&t.file), &t.cwd);
        }
        let classpath =
            config.as_ref().and_then(|c| c.env_pairs().into_iter().find(|(k, v)| k == "CLASSPATH" && !v.is_empty()));
        if let Some((_, cp)) = classpath.filter(|_| t.kind == Kind::Script) {
            t.command
                .iter_mut()
                .chain(t.steps.iter_mut().map(|s| &mut s.argv))
                .for_each(|a| build::add_java_classpath(a, &cp));
        }
        t.config = config;
        t
    }

    /// The tab's text, else the file's as the editor reads it (ISO-8859-1 too: its includes and
    /// `main()` count).
    fn read_text(&self, p: &Path) -> Option<String> {
        // A hex view holds a dump, not the file's text.
        self.docs
            .iter()
            .find(|d| d.doc.path == p && d.hex.is_none())
            .map(|d| d.doc.rope().to_string())
            .or_else(|| crate::places::file_text(p, myde_core::fileio::MAX_EDITABLE))
    }

    /// Language of `path`: the open tab's, else from the name and the first line.
    fn lang_of(&self, path: &Path) -> Lang {
        match self.docs.iter().find(|d| d.doc.path == path && d.hex.is_none()) {
            Some(d) => d.doc.lang,
            None => Lang::detect(path, self.read_text(path).as_deref().and_then(|t| t.lines().next()).unwrap_or("")),
        }
    }

    /// Target for `path`: `[run.<id>] command` of config.toml when it applies, else `plan_for`.
    /// Precedence: a run configuration (`configured`), then make/CMake of a C/C++ project, then
    /// the own command, then the automatic run.
    fn own_or_plan(&mut self, path: &Path, configured: bool) -> Option<Target> {
        let own = if configured || self.run.automatic { None } else { self.own_target(path) };
        own.or_else(|| self.plan_for(path))
    }

    /// `[run.<id>] command` for `path`: started in the file's folder without building. C and C++
    /// only without make/CMake and for a source with `main()` (from a helper file the last program
    /// runs, as always).
    fn own_target(&mut self, path: &Path) -> Option<Target> {
        let lang = self.lang_of(path);
        let command = self.config.run.command_of(lang.id)?.to_vec();
        let root = self.build_root(path);
        let text = self.read_text(path).unwrap_or_default();
        let cpp = lang.id == "cpp";
        if lang == Lang::C || cpp {
            // As the automatic build counts sources.
            let source = path.extension().is_some_and(|e| if cpp { e != "h" && e != "hpp" } else { e == "c" });
            let project = !self.is_scratch(path) && self.project_kind(path, &root).0 != Kind::Auto;
            if project || !source || !build::has_main(&text) {
                return None;
            }
        }
        let plan = build::own_plan(lang.id, &command, path, &root, &text)?;
        let Launch::Command(command) = plan.launch else { return None };
        Some(Target {
            file: path.to_path_buf(),
            kind: Kind::Script,
            steps: Vec::new(),
            program: None,
            command: Some(command),
            stem: path.file_stem().map(|s| s.to_string_lossy().into_owned()),
            cwd: plan.cwd,
            sources: Vec::new(),
            config: None,
            plain: false,
        })
    }

    /// How C/C++ file `path` in subproject `root` builds (`[build] makefile`), and what a Makefile
    /// there means for it; other files (the Makefile itself, a text) build the project as before.
    pub(crate) fn project_kind(&self, path: &Path, root: &Path) -> (Kind, Option<MakeUse>) {
        let lang = self.lang_of(path);
        if lang != Lang::C && lang.id != "cpp" {
            return (build::detect(root), None);
        }
        let own_main = build::has_main(&self.read_text(path).unwrap_or_default());
        let mode = build::MakeMode::parse(&self.config.build.makefile).unwrap_or(build::MakeMode::Auto);
        // Lossy: only names and commands count; at most 1 MB (a FIFO or device: make as before).
        let read =
            |m: &Path| myde_core::fileio::read_bytes(m, 1 << 20).ok().map(|b| String::from_utf8_lossy(&b).into_owned());
        build::detect_for(root, path, own_main, mode, &self.config.build.upload_tools, &read)
    }

    /// Target for `path` with the project as it is now.
    pub(crate) fn plan_for(&mut self, path: &Path) -> Option<Target> {
        let path = path.to_path_buf();
        // A scratch file builds on its own, beside itself (Spec 14.3).
        let scratch = self.is_scratch(&path);
        let root = self.build_root(&path);
        let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned());
        let lang = self.lang_of(&path);
        let cpp = lang.id == "cpp";
        // Other languages run with their own command; everything else (a Makefile, a text file
        // in a C project) builds the project as before.
        let text = if lang != Lang::C && !cpp { self.read_text(&path).unwrap_or_default() } else { String::new() };
        let plan = (lang != Lang::C && !cpp)
            .then(|| match lang.id {
                "sql" => {
                    let engine = build::sql_engine(&path, &text, &self.config.sql.engine, &self.config.sql.database);
                    Some(build::sql_plan(&path, &root, &engine))
                }
                "typescript" => Some(build::typescript_plan(&path, node_version(), myde_core::paths::on_path("tsc"))),
                id => build::language_plan(id, &path, &root, text.lines().next().unwrap_or("")),
            })
            .flatten();
        if let Some(plan) = plan {
            let (program, command, cwd) = match plan.launch {
                Launch::Program(p) => (Some(p), None, path.parent().unwrap_or(&root).to_path_buf()),
                Launch::Command(c) => (None, Some(c), plan.cwd.clone()),
            };
            return Some(Target {
                kind: Kind::Script,
                steps: plan.steps.into_iter().map(|argv| Step { argv, cwd: plan.cwd.clone() }).collect(),
                program,
                command,
                stem,
                cwd,
                file: path,
                sources: Vec::new(),
                config: None,
                plain: false,
            });
        }
        let (kind, make) = if scratch { (Kind::Auto, None) } else { self.project_kind(&path, &root) };
        match kind {
            Kind::Make => Some(Target {
                file: path,
                kind: Kind::Make,
                steps: vec![Step {
                    argv: match make {
                        Some(MakeUse::Target(t)) => vec!["make".into(), t],
                        _ => vec!["make".into()],
                    },
                    cwd: root.clone(),
                }],
                program: None,
                command: None,
                stem,
                cwd: root.clone(),
                sources: Vec::new(),
                config: None,
                plain: false,
            }),
            Kind::CMake => {
                let mut steps = Vec::new();
                let state = build::cmake_state(&root);
                if state == CMakeState::Elsewhere {
                    let argv = ["cmake", "-E", "rm", "-rf", "build/CMakeCache.txt", "build/CMakeFiles"];
                    steps.push(Step { argv: argv.map(String::from).to_vec(), cwd: root.clone() });
                }
                if state != CMakeState::Ready {
                    let argv = [
                        "cmake",
                        "-S",
                        ".",
                        "-B",
                        "build",
                        "-DCMAKE_BUILD_TYPE=Debug",
                        "-DCMAKE_EXPORT_COMPILE_COMMANDS=ON",
                    ];
                    steps.push(Step { argv: argv.map(String::from).to_vec(), cwd: root.clone() });
                }
                steps.push(Step { argv: ["cmake", "--build", "build"].map(String::from).to_vec(), cwd: root.clone() });
                Some(Target {
                    file: path,
                    kind: Kind::CMake,
                    steps,
                    program: None,
                    command: None,
                    stem,
                    cwd: root.clone(),
                    sources: Vec::new(),
                    config: None,
                    plain: false,
                })
            }
            Kind::Auto | Kind::Script => {
                let text = self.read_text(&path).unwrap_or_default();
                let source = path.extension().is_some_and(|e| if cpp { e != "h" && e != "hpp" } else { e == "c" });
                if !source || !build::has_main(&text) {
                    return None;
                }
                let read = |p: &Path| self.read_text(p);
                let exts = if cpp { build::CPP_SOURCES } else { build::C_SOURCES };
                let src = build::auto_sources_ext(&path, &root, &read, exts);
                let b = self.build_config_for(&path);
                let cc = if cpp { &b.cxx } else { &b.cc };
                let (argv, out) = build::auto_command(cc, &b.cflags, &b.ldflags, &src.files, &root);
                Some(Target {
                    kind: Kind::Auto,
                    steps: vec![Step { argv: with_byte_columns(argv), cwd: root.clone() }],
                    program: Some(out),
                    command: None,
                    stem,
                    cwd: path.parent().unwrap_or(&root).to_path_buf(),
                    file: path,
                    sources: src.files,
                    config: None,
                    plain: false,
                })
            }
        }
    }

    pub(crate) fn start_target(&mut self, target: Target, run: bool) {
        // Also reached from dialogs opened before the Run window was switched off (crate::health).
        if let Some(msg) = self.health_blocks("Run") {
            return self.set_error(msg);
        }
        let (rows, cols) = self.console_size();
        // A fresh screen; the old one and its process (killed on drop) go away.
        self.run.console = Console::new(rows, cols);
        self.run.sel = None;
        self.run.press = None;
        self.run.phase = Phase::Building;
        self.run.pending = target.steps.iter().cloned().collect();
        self.run.run_after = run;
        self.run.stopped = false;
        self.run.selected = None;
        self.run.make_dirs.clear();
        self.run.tool = None;
        // The automatic build and rustc write to build/ (Spec 7.3: created when needed).
        let out = self.build_root(&target.file).join("build");
        let auto =
            target.program.as_ref().filter(|p| p.starts_with(&out)).and_then(|p| p.parent()).map(Path::to_path_buf);
        let cargo = |s: &&Step| s.argv.first().is_some_and(|c| c == "cargo");
        self.run.workspaces = target
            .steps
            .iter()
            .map(|s| Some(s).filter(cargo).and_then(|s| cargo_workspace(&s.cwd, &self.root)))
            .collect();
        // A Makefile that does not build the file: say why the automatic build runs.
        let skipped = match self.is_scratch(&target.file) {
            false if matches!(target.kind, Kind::Auto | Kind::CMake) => {
                self.project_kind(&target.file, &self.build_root(&target.file)).1
            }
            _ => None,
        };
        self.run.compile_dbs = compile_dbs(&self.build_root(&target.file));
        self.run.target = Some(target);
        self.show_run(run);
        if self.run.target.as_ref().is_some_and(|t| t.plain) {
            self.run.console.print(
                "\x1b[90mWie in der Aufgabe: ohne Sanitizer und ohne -O aus cflags ([build] plain_cflags)\x1b[0m\n",
            );
        }
        if let Some(MakeUse::Skip(why)) = skipped {
            self.run.console.print(&format!("\x1b[90m{}\x1b[0m\n", printable(&why)));
            self.set_status(why);
        }
        if let Some(out) = auto {
            if let Err(e) = std::fs::create_dir_all(&out) {
                self.run.console.print(&format!("\x1b[31mbuild/: {e}\x1b[0m\n"));
                return self.build_failed(None);
            }
        }
        self.next_step();
    }

    /// Starts the next build step, or the program when the build is done.
    fn next_step(&mut self) {
        let Some(step) = self.run.pending.pop_front() else { return self.build_done() };
        self.run.console.line_start();
        self.run.console.print(&format!("\x1b[90m$ {}\x1b[0m\n", printable(&shellwords::join(&step.argv))));
        // English messages, but the character set stays (javac reads file names with it).
        let all = std::env::var("LC_ALL").unwrap_or_default();
        // `[run] env` too (cargo builds again when RUSTFLAGS differ from `cargo run`'s), but the
        // messages stay English: myDE reads places and counts errors in them.
        let own = self.config.run.env_pairs();
        let mut env: Vec<(&str, &str)> = own
            .iter()
            .filter(|(k, _)| k != "LC_ALL" && k != "LC_MESSAGES")
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        env.push(("LC_MESSAGES", "C"));
        if !all.is_empty() {
            env.push(("LC_CTYPE", &all));
        }
        let spec = Spec { argv: &step.argv, cwd: &step.cwd, env: &env, env_remove: &["LC_ALL"], stdin: None };
        match Proc::pipe(&spec, self.waker.clone()) {
            Ok(p) => self.run.console.attach(p, true),
            Err(e) => {
                let cmd = step.argv.first().map_or("", String::as_str);
                let msg = if e.kind() == std::io::ErrorKind::NotFound {
                    build::missing_tool(cmd)
                } else {
                    format!("{cmd}: {e}")
                };
                self.run.console.print(&format!("\x1b[31m{}\x1b[0m\n", printable(&msg)));
                self.build_failed(None);
            }
        }
    }

    /// Feeds Run output to the screen and moves on when a step or the program ended.
    pub(crate) fn poll_run(&mut self, now: Instant) {
        let Some(status) = self.run.console.poll(now) else { return };
        match self.run.phase {
            Phase::Building if status.success() && !self.run.stopped => self.next_step(),
            Phase::Building => self.build_failed(status.code()),
            Phase::Running => self.program_ended(status),
            Phase::Idle => {}
        }
    }

    /// The output of the ended build as it was printed, without the breaks at the window edge.
    fn build_output(&mut self) -> Vec<String> {
        let printed = self.run.console.printed();
        self.run.make_dirs = build::make_dirs(printed.iter().map(|(i, l)| (*i, l.as_str())));
        printed.into_iter().map(|l| l.1).collect()
    }

    /// After a build (also a failed or stopped one: gengtk's Makefile writes compile_flags.txt
    /// before it compiles): changed compile flags reach clangd and the gcc check at once, not
    /// only after the next edit.
    fn compile_dbs_check(&mut self) {
        let before = std::mem::take(&mut self.run.compile_dbs);
        if before.iter().any(|(p, stamp)| file_stamp(p) != *stamp) {
            self.isolate(Part::Lsp, |a| a.lsp.compile_db_changed());
            self.recheck_c_files();
        }
    }

    fn build_failed(&mut self, code: Option<i32>) {
        self.compile_dbs_check();
        self.run.phase = Phase::Idle;
        self.run.pending.clear();
        self.run.console.line_start();
        if self.run.stopped {
            self.run.console.print("\x1b[90mAbgebrochen\x1b[0m\n");
            return;
        }
        let lines = self.build_output();
        let (errors, warnings) = locations::count(&lines);
        // -m32 without the 32-bit libraries: gcc's message does not say what is missing.
        let asked = lines.iter().any(|l| l.contains("-m32"));
        let m32 = lines.iter().any(|l| {
            l.contains("bits/libc-header-start.h")
                || l.contains("gnu/stubs-32.h")
                || (asked
                    && l.contains("cannot find")
                    && (l.contains("-lasan") || l.contains("-lubsan") || l.contains("-lgcc")))
                || l.contains("skipping incompatible")
        });
        if m32 {
            let h = "-m32 braucht die 32-Bit-Bibliotheken: sudo apt install gcc-multilib";
            self.run.console.print(&format!("\x1b[33m{h}\x1b[0m\n"));
        }
        if let Some(tool) = lines.iter().find_map(|l| build::missing_in_make(l)) {
            self.run.console.print(&format!("\x1b[33m{}\x1b[0m\n", build::missing_tool(tool)));
        }
        for h in self.undefined_hints(&lines) {
            // Names a file of the project: no escape sequences from its name.
            self.run.console.print(&format!("\x1b[33m{}\x1b[0m\n", printable(&h)));
        }
        let msg = if errors > 0 {
            format!("Bauen fehlgeschlagen: {}", problems_text(errors, warnings))
        } else {
            format!("Bauen fehlgeschlagen (Code {})", code.map_or_else(|| "?".into(), |c| c.to_string()))
        };
        self.run.console.print(&format!("\x1b[31m{msg}\x1b[0m\n"));
        self.set_error(msg);
        self.show_run(true);
        self.run.selected = self.places().into_iter().find(|p| p.1.severity == Severity::Error).map(|p| p.0);
        if let Some(r) = self.run.selected {
            self.run.console.show_row(r);
        }
    }

    fn build_done(&mut self) {
        self.compile_dbs_check();
        // The automatic build (also „wie in der Aufgabe“) wrote its program: noted with its stamp.
        if let Some(p) = self.run.target.as_ref().filter(|t| t.kind == Kind::Auto).and_then(|t| t.program.as_ref()) {
            build::record_auto_build(&self.run.auto_builds, p);
        }
        let lines = self.build_output();
        let (_, warnings) = locations::count(&lines);
        if !self.run.run_after {
            self.run.phase = Phase::Idle;
            let msg = if warnings > 0 { format!("Gebaut: {}", warnings_text(warnings)) } else { "Gebaut".into() };
            self.run.console.line_start();
            self.run.console.print(&format!("\x1b[90m{msg}\x1b[0m\n"));
            return self.set_status(msg);
        }
        let Some(t) = self.run.target.clone() else { return };
        if let Some(cmd) = t.command.clone() {
            self.run.phase = Phase::Idle;
            return self.launch_argv(cmd, true);
        }
        let program = match t.program.clone() {
            Some(p) => Some(p),
            None => self.find_program(&t),
        };
        self.run.phase = Phase::Idle;
        if let Some(p) = program {
            self.launch(p);
        }
    }

    fn has_compile_db(&self, file: &Path) -> bool {
        let root = self.build_root(file);
        ["compile_commands.json", "compile_flags.txt", "build/compile_commands.json"]
            .iter()
            .any(|f| root.join(f).is_file())
    }

    /// Answer to the compile_flags.txt question; the build runs either way.
    pub(crate) fn compile_flags_answer(&mut self, create: bool, run: bool) {
        if create {
            // Beside the file: its folder becomes a subproject of its own (with its build/).
            let dir = self.run.pending_target.as_ref().and_then(|t| t.file.parent()).unwrap_or(&self.root);
            // Only a new file: never through a (planted) link, never over one made meanwhile.
            let made = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(dir.join("compile_flags.txt"))
                .and_then(|mut f| std::io::Write::write_all(&mut f, b"-Wall\n-Wextra\n-I.\n"));
            match made {
                Ok(()) => {
                    self.isolate(Part::Lsp, |a| a.lsp.restart());
                }
                Err(e) => return self.set_error(format!("compile_flags.txt: {e}")),
            }
            // Planned for the old subproject: build/ and the run configuration move along.
            if let Some(t) = self.run.pending_target.take() {
                let again = self.plan_configured(&t.file).map(|n| if t.plain { self.as_exercise(n) } else { n });
                self.run.pending_target = again.or(Some(t));
            }
        }
        match self.run.pending_target.take() {
            Some(t) => self.start_target(t, run),
            None => self.build_and_run(run, false),
        }
    }

    /// The program to start after a make/CMake build, or `None` (question asked or none found).
    fn find_program(&mut self, t: &Target) -> Option<PathBuf> {
        let root = self.build_root(&t.file);
        // A program myDE's automatic build left unchanged is none of make's or CMake's; after
        // CMake, in its build/ only its targets.
        let list = self.run.auto_builds.clone();
        let cmake = t.kind == Kind::CMake;
        // A program the Makefile names as a target is make's, even one myDE wrote first.
        let owned = match t.kind {
            Kind::Make => build::makefile_in(&root)
                .and_then(|m| myde_core::fileio::read_bytes(&m, 1 << 20).ok())
                .map(|b| build::makefile_targets(&String::from_utf8_lossy(&b), &root))
                .unwrap_or_default(),
            _ => Vec::new(),
        };
        let made = |found: Vec<PathBuf>| {
            let found = build::without_auto_builds(found, &list, &owned);
            if cmake { build::cmake_targets(found, &root) } else { found }
        };
        let mut found = if t.kind == Kind::CMake { made(build::programs(&root.join("build"), 3)) } else { Vec::new() };
        // CMake may be told to put programs elsewhere (`CMAKE_RUNTIME_OUTPUT_DIRECTORY`).
        if found.is_empty() {
            found = made(build::programs(&root, 3));
        }
        match build::choose(found, t.stem.as_deref()) {
            Choice::One(p) => Some(p),
            Choice::Ask(list) => {
                if let Some(c) = self.run.chosen.clone().filter(|c| list.contains(c)) {
                    return Some(c);
                }
                // The build ended while another dialog is open (a commit message, a form): never
                // replace it and lose what was typed there. The find bar is no dialog.
                if !matches!(self.overlay, Overlay::None | Overlay::Find(_)) {
                    let key = self.key_hint("Run", "Shift+F10");
                    self.set_status(format!("Mehrere Programme gebaut – {key} nach dem Dialog: auswählen"));
                    return None;
                }
                let rows = list.iter().map(|p| p.strip_prefix(&self.root).unwrap_or(p).display().to_string()).collect();
                self.overlay = Overlay::Pick(PickState {
                    title: "Welches Programm starten?".into(),
                    rows,
                    selected: 0,
                    kind: PickKind::Program(list),
                });
                None
            }
            Choice::Nothing => {
                self.run.console.print("\x1b[31mKein Programm gefunden\x1b[0m\n");
                self.set_error("Kein Programm gefunden");
                None
            }
        }
    }

    /// The program chosen in the list; it stays the choice for this session.
    pub(crate) fn program_chosen(&mut self, p: PathBuf) {
        self.run.chosen = Some(p.clone());
        self.launch(p);
    }

    /// Hints for `undefined reference to `foo'` in the automatic build: the file defining `foo`.
    fn undefined_hints(&mut self, out: &[String]) -> Vec<String> {
        let Some(t) = self.run.target.clone().filter(|t| t.kind == Kind::Auto) else { return Vec::new() };
        let mut names: Vec<String> =
            out.iter().filter_map(|l| locations::undefined_reference(l)).map(String::from).collect();
        names.sort();
        names.dedup();
        if names.is_empty() {
            return Vec::new();
        }
        let root = self.build_root(&t.file);
        let list = myde_core::project::list_files(&root, MAX_FILES);
        let files: Vec<PathBuf> = list
            .files
            .iter()
            .map(|r| root.join(r))
            .filter(|p| p.extension().is_some_and(|e| e == "c") && !t.sources.contains(p))
            .collect();
        let docs = &self.docs;
        let open =
            |p: &Path| docs.iter().find(|d| d.doc.path == p && d.hex.is_none()).map(|d| d.doc.rope().to_string());
        let syms = self.symbols.collect(&files, &open);
        names
            .iter()
            .filter_map(|n| {
                let (p, _) = syms.iter().find(|(_, s)| s.name == *n && s.kind == SymKind::Function)?;
                let rel = p.strip_prefix(&self.root).unwrap_or(p).display().to_string();
                let header = Path::new(p.file_name()?).with_extension("h");
                Some(format!(
                    "`{n}` steht in {rel}, die nicht mitgebaut wurde – fehlt #include \"{}\"?",
                    header.display()
                ))
            })
            .collect()
    }

    /// Starts `program` on a pseudo terminal in the Run window.
    pub(crate) fn launch(&mut self, program: PathBuf) {
        #[cfg(feature = "debugger")]
        if std::mem::take(&mut self.run.debug_after) {
            return self.launch_debug(program);
        }
        self.launch_argv(vec![program.display().to_string()], false);
    }

    /// Starts `argv` on a pseudo terminal in the Run window; paths below the project show short.
    /// `tool`: `argv[0]` is a command to install (interpreter, cargo), not a built program.
    fn launch_argv(&mut self, mut argv: Vec<String>, tool: bool) {
        let cwd = self.run.target.as_ref().map_or_else(|| self.root.clone(), |t| t.cwd.clone());
        let config = self.run.target.as_ref().and_then(|t| t.config.clone()).unwrap_or_default();
        let short =
            |a: &String| Path::new(a).strip_prefix(&self.root).map_or_else(|_| a.clone(), |p| p.display().to_string());
        let mut shown = shellwords::join(&argv.iter().map(short).collect::<Vec<_>>());
        if !config.args.is_empty() {
            // `cargo run` passes on what follows `--`.
            if argv.first().is_some_and(|a| a == "cargo") {
                argv.push("--".into());
            }
            argv.extend(config.args.iter().cloned());
            shown = format!("{shown} {}", shellwords::join(&config.args));
        }
        if !config.input.is_empty() {
            shown = format!("{shown} < {}", shellwords::join(std::slice::from_ref(&config.input)));
        }
        let shown = printable(&shown);
        self.run.console.line_start();
        self.run.console.print(&format!("\x1b[90m$ {shown}\x1b[0m\n"));
        self.run.program_from = self.run.console.cursor_row();
        let input = (!config.input.is_empty()).then(|| cwd.join(&config.input));
        // `spawn` reports a missing folder as `NotFound`, like a missing program.
        let missing = if !cwd.is_dir() {
            Some(format!("Arbeitsordner {} gibt es nicht", cwd.strip_prefix(&self.root).unwrap_or(&cwd).display()))
        } else if input.as_ref().is_some_and(|p| !p.is_file()) {
            Some(format!("Eingabedatei {} gibt es nicht", config.input))
        } else {
            None
        };
        if let Some(msg) = missing {
            self.run.phase = Phase::Idle;
            self.run.console.print(&format!("\x1b[31m{}\x1b[0m\n", printable(&msg)));
            return self.set_error(msg);
        }
        // `[run] env` first: the run configuration's value of a variable wins (set later).
        let pairs = [self.config.run.env_pairs(), config.env_pairs()].concat();
        let env: Vec<(&str, &str)> = pairs.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        let (rows, cols) = self.run.console.size();
        let spec = Spec { argv: &argv, cwd: &cwd, env: &env, env_remove: &[], stdin: input.as_deref() };
        self.run.program_started = Some(std::time::SystemTime::now());
        match Proc::program(&spec, rows, cols, self.waker.clone()) {
            Ok(p) => {
                self.run.console.attach(p, false);
                self.run.phase = Phase::Running;
            }
            Err(e) => {
                self.run.phase = Phase::Idle;
                let msg = if tool && e.kind() == std::io::ErrorKind::NotFound {
                    build::missing_tool(argv.first().map_or("", String::as_str))
                } else {
                    format!("{shown}: {e}")
                };
                self.run.console.print(&format!("\x1b[31m{}\x1b[0m\n", printable(&msg)));
                if tool {
                    self.set_error(msg);
                }
            }
        }
    }

    fn program_ended(&mut self, status: ExitStatus) {
        self.run.phase = Phase::Idle;
        let (mut text, error) = build::exit_text(status.code(), status.signal());
        // Stop after the program itself had ended: its own status, but the rest was cut short.
        if self.run.stopped && status.signal().is_none() {
            text.push_str(" (abgebrochen)");
        }
        self.run.console.settle();
        self.run.console.line_start();
        self.run.console.print(&format!("{}{text}\x1b[0m\n", if error { "\x1b[31m" } else { "\x1b[90m" }));
        let program = self.run.target.as_ref().and_then(|t| t.command.as_ref()).and_then(|c| c.first()).cloned();
        let (psql, sqlite) = (program.as_deref() == Some("psql"), program.as_deref() == Some("sqlite3"));
        if error && (psql || sqlite) {
            // Line by line: `COPY … FROM` a missing file says "No such file" in one and "server" in
            // the next.
            let from = self.run.program_from;
            let own: Vec<String> =
                self.run.console.printed().into_iter().filter(|l| l.0 >= from).map(|l| l.1).collect();
            let hint = if psql { psql_hint(&own) } else { sqlite_pg_hint(&own, &self.config.sql.postgres_words) };
            if let Some(h) = hint {
                self.run.console.print(&format!("\x1b[33m{h}\x1b[0m\n"));
            }
        }
        // Node's own message does not say what to install.
        let script = self.run.target.as_ref().is_some_and(|t| {
            self.lang_of(&t.file).id == "typescript"
                && t.command.as_ref().is_some_and(|c| c.len() == 2 && c[0] == "node")
        });
        if error && script && node_version().is_some_and(|v| v < build::NODE_STRIPS_WITH_FLAG) {
            let h = format!("Dieses Node kennt kein TypeScript: {}", build::missing_tool("tsc"));
            self.run.console.print(&format!("\x1b[33m{h}\x1b[0m\n"));
            // No place chosen: it would scroll the hint away, and the file is fine.
            return self.set_error(h);
        }
        if error {
            self.set_error(text);
        } else {
            self.set_status(text);
        }
        if self.sanitizer_hint_applies() {
            let from = self.run.program_from;
            let own: Vec<String> =
                self.run.console.printed().into_iter().filter(|l| l.0 >= from).map(|l| l.1).collect();
            if sanitizer_report(&own) {
                let h = "Ohne Sanitizer wie in der Aufgabe: Ctrl+Shift+A „Ausführen wie in der Aufgabe“";
                self.run.console.print(&format!("\x1b[33m{h}\x1b[0m\n"));
            }
        }
        #[cfg(feature = "media")]
        if self.config.media.preview {
            let (dir, since) = (self.run.target.as_ref().map(|t| t.cwd.clone()), self.run.program_started);
            for name in dir.zip(since).map(|(d, s)| written_pictures(&d, s)).unwrap_or_default() {
                let h = format!("{name} geschrieben – Bildvorschau: Ctrl+Shift+A „Bildvorschau“");
                self.run.console.print(&format!("\x1b[33m{}\x1b[0m\n", printable(&h)));
            }
        }
        // Sanitizer reports: the first place in the project's own files. `cargo run` repeats the
        // compiler's warnings (`--> src/main.rs:3:9`) before the program's output: no reason to
        // scroll the output away.
        let from = self.run.program_from;
        let root = self.root.clone();
        let lines = self.run.console.lines();
        let compiler = |r: usize| lines.get(r).is_some_and(|l| l.trim_start().starts_with("-->"));
        let place = self
            .places()
            .into_iter()
            .find(|(r, l, p)| *r >= from && p.starts_with(&root) && l.severity != Severity::Note && !compiler(*r));
        if let Some((row, ..)) = place {
            self.run.selected = Some(row);
            self.run.console.show_row(row);
        }
    }

    /// `[run] sanitizer_hint` for the program that ended: myDE's automatic build of a C/C++ file
    /// (with the sanitizers of `cflags`), not the plain build, make or CMake.
    fn sanitizer_hint_applies(&self) -> bool {
        let Some(t) = self.run.target.as_ref() else { return false };
        let lang = Lang::from_path(&t.file);
        self.config.run.sanitizer_hint
            && t.kind == Kind::Auto
            && !t.plain
            && t.command.is_none()
            && (lang == Lang::C || lang.id == "cpp")
    }

    /// New size of the Run window: the output is laid out anew, remembered rows move with it.
    pub(crate) fn resize_run(&mut self, rows: u16, cols: u16) {
        let Some(moved) = self.run.console.reflow(rows, cols) else { return };
        let to = |row: usize| moved.iter().rev().find(|m| m.0 <= row).map(|m| m.1);
        self.run.selected = self.run.selected.and_then(to);
        self.run.program_from = to(self.run.program_from).unwrap_or(0);
        self.run.make_dirs.retain_mut(|d| to(d.0).map(|r| d.0 = r).is_some());
        (self.run.sel, self.run.press) = (None, None);
    }

    /// `Stop` (Ctrl+F2).
    pub fn stop_run(&mut self) -> bool {
        if !self.run.console.running() {
            self.set_status("Es läuft nichts");
            return true;
        }
        self.run.stopped = true;
        self.run.console.stop();
        true
    }

    /// Folders a relative place may start from, best first: the build steps' (gcc names files
    /// relative to the subproject it runs in, and so do the sanitizer reports of the program it
    /// built), the program's, the project's and the started file's (Java names no folder).
    fn place_dirs(&self) -> Vec<PathBuf> {
        let mut dirs = Vec::new();
        if let Some(t) = &self.run.target {
            for (i, s) in t.steps.iter().enumerate() {
                dirs.extend(self.run.workspaces.get(i).cloned().flatten());
                dirs.push(s.cwd.clone());
            }
            dirs.push(t.cwd.clone());
        }
        dirs.push(self.root.clone());
        dirs.extend(self.run.target.as_ref().and_then(|t| t.file.parent()).map(Path::to_path_buf));
        dirs
    }

    /// The place in `line` (from absolute row `row` on) whose file exists; `header`: see
    /// `locations::find_next`.
    fn place_in(&self, row: usize, line: &str, header: &mut Severity, dirs: &[PathBuf]) -> Option<(Loc, PathBuf)> {
        if let Some(loc) = locations::find_next(line, header) {
            let make = self.run.make_dirs.iter().rev().find(|d| d.0 <= row).and_then(|d| d.1.as_ref());
            let in_make = |p: &str| make.map(|d| d.join(p)).filter(|f| f.is_file());
            return locations::resolve(line, loc, &|p| in_make(p).or_else(|| resolve(p, dirs)));
        }
        let t = self.run.target.as_ref()?;
        let sqlite = t.command.as_ref().is_some_and(|c| c.first().is_some_and(|p| p == "sqlite3"));
        let n = locations::sqlite_line(line).filter(|_| sqlite)?;
        let end = line.find(&format!("line {n}"))? + format!("line {n}").len();
        let loc = Loc { start: 0, end, path: String::new(), line: n.max(1), col: 1, severity: Severity::Error };
        Some((loc, t.file.clone()))
    }

    /// Places in the Run window whose file exists: (absolute row its line starts in, place, file).
    pub fn places(&mut self) -> Vec<(usize, Loc, PathBuf)> {
        let dirs = self.place_dirs();
        let mut header = Severity::Other;
        let lines = self.run.console.printed();
        lines
            .iter()
            .filter_map(|(i, l)| self.place_in(*i, l, &mut header, &dirs).map(|(loc, p)| (*i, loc, p)))
            .collect()
    }

    /// The printed line that absolute row `row` belongs to, with its first row.
    fn line_at(&mut self, row: usize) -> (usize, String) {
        self.run.console.printed().into_iter().rev().find(|l| l.0 <= row).unwrap_or_default()
    }

    /// Selects the next/previous place; `open`: shows it in the editor too.
    fn select_place(&mut self, down: bool, open: bool) {
        let rows: Vec<usize> = self.places().into_iter().map(|p| p.0).collect();
        let cur = self.run.selected;
        let next = if down {
            rows.iter().copied().find(|&r| cur.is_none_or(|c| r > c))
        } else {
            rows.iter().rev().copied().find(|&r| cur.is_none_or(|c| r < c))
        };
        let Some(r) = next else { return self.set_status("Keine weitere Fundstelle") };
        self.run.selected = Some(r);
        self.run.console.show_row(r);
        if open {
            self.open_place(r);
        }
    }

    /// `NextOccurence` / `PreviousOccurence` (Ctrl+Alt+↓/↑) from anywhere.
    pub fn next_place(&mut self, down: bool) {
        if !self.run.open {
            self.show_run(false);
        }
        self.select_place(down, true);
    }

    /// Opens the place in `row`; the line's text goes to the status bar.
    pub(crate) fn open_place(&mut self, row: usize) {
        let Some((_, loc, path)) = self.places().into_iter().find(|p| p.0 == row) else { return };
        let text = self.line_at(row).1.trim().to_string();
        self.run.focused = false;
        // The automatic build's gcc counts bytes; other tools are taken to count chars.
        let bytes =
            self.run.target.as_ref().is_some_and(|t| t.steps.iter().any(|s| s.argv.iter().any(|a| a == BYTE_COLUMNS)));
        let enc = if bytes { Enc::Utf8 } else { Enc::Utf32 };
        self.go_to_place_in(path, ((loc.line - 1) as u32, (loc.col - 1) as u32), enc);
        if loc.severity == Severity::Error {
            self.set_error(text);
        } else {
            self.set_status(text);
        }
    }

    /// Keys while the Run window has the focus. A running program gets all keys except Esc
    /// and `RUN_GLOBAL`; otherwise ↑/↓ choose places, Enter opens one.
    pub(crate) fn run_key(&mut self, k: &KeyEvent) -> bool {
        if !self.run_focused() {
            return false;
        }
        if k.code == KeyCode::Esc && k.modifiers.is_empty() {
            // First Esc drops a mark, the next one leaves the window.
            if self.run.sel.take().is_none() {
                self.run.focused = false;
            }
            return true;
        }
        let ids = self.key_actions(k);
        if self.run.phase == Phase::Running {
            if ids.iter().any(|id| RUN_GLOBAL.contains(&id.as_str())) {
                return false;
            }
            if crate::bottom::page_key(&mut self.run.console, k) {
                return true;
            }
            let ctrl_shift = k.modifiers.contains(KeyModifiers::CONTROL | KeyModifiers::SHIFT);
            match k.code {
                KeyCode::Char('v' | 'V') if ctrl_shift => {
                    let text = self.clipboard.get().0;
                    self.run.console.paste(&text);
                }
                KeyCode::Insert if k.modifiers == KeyModifiers::SHIFT => {
                    let text = self.clipboard.get().0;
                    self.run.console.paste(&text);
                }
                KeyCode::Char('c' | 'C') if ctrl_shift || k.modifiers == KeyModifiers::ALT | KeyModifiers::SHIFT => {
                    self.copy_run_output()
                }
                _ => {
                    let app_cursor = self.run.console.screen().application_cursor();
                    self.run.console.write(&termkeys::encode(k, app_cursor));
                }
            }
            return true;
        }
        let plain = k.modifiers.is_empty();
        let shift = k.modifiers == KeyModifiers::SHIFT;
        let page = self.run.console.size().0 as isize;
        match k.code {
            KeyCode::Up if shift => self.run_mark_rows(-1),
            KeyCode::Down if shift => self.run_mark_rows(1),
            KeyCode::PageUp if shift => self.run_mark_rows(-page),
            KeyCode::PageDown if shift => self.run_mark_rows(page),
            _ if ids.iter().any(|id| id == "$SelectAll") => {
                let last = self.run.console.lines().len().saturating_sub(1);
                self.run.sel = Some(TextSel { anchor: (0, 0), head: (last, usize::MAX) });
            }
            KeyCode::Up if plain => self.select_place(false, false),
            KeyCode::Down if plain => self.select_place(true, false),
            KeyCode::PageUp => self.run.console.scroll(page),
            KeyCode::PageDown => self.run.console.scroll(-page),
            KeyCode::Enter => {
                if let Some(r) = self.run.selected {
                    self.open_place(r);
                }
            }
            _ if ids.iter().any(|id| id == "EditSource") => {
                if let Some(r) = self.run.selected {
                    self.open_place(r);
                }
            }
            _ if ids.iter().any(|id| id == "$Copy") => self.copy_run_output(),
            _ => {
                return ids.iter().any(|id| actions::at_caret(id))
                    || (ids.is_empty() && input::typed_char(k).is_some());
            }
        }
        true
    }

    /// Ctrl+C in the Run window (Ctrl+Shift+C while a program runs): the marked text, else the
    /// whole output.
    fn copy_run_output(&mut self) {
        if let Some(s) = &self.run.sel {
            let text = marked_text(&mut self.run.console, s);
            if !text.is_empty() {
                return self.copy_text(text, "Markierung");
            }
        }
        let text = self.run.console.text();
        let n = text.lines().count();
        self.copy_text(text, &format!("Ausgabe ({n} {})", if n == 1 { "Zeile" } else { "Zeilen" }));
    }

    /// Absolute console row and column under screen cell (x, y); above or below the text: its
    /// first or last visible row.
    fn run_cell(&mut self, x: u16, y: u16) -> (usize, usize) {
        let area = self.layout.console;
        let body = area.height.saturating_sub(1).max(1);
        let r = y.saturating_sub(area.y + 1).min(body - 1);
        (self.run.console.top_row() + usize::from(r), usize::from(x.saturating_sub(area.x)))
    }

    /// Mouse press in the console: focus, start of a mark. A double click marks the word, a
    /// triple click the row. A place opens on release, unless the mouse was dragged.
    pub(crate) fn run_press(&mut self, x: u16, y: u16, clicks: u8) {
        self.tree.focused = false;
        self.notes.focused = false;
        self.run.focused = true;
        let (row, col) = self.run_cell(x, y);
        let header = y <= self.layout.console.y;
        self.run.sel = None;
        self.run.dragged = false;
        self.run.press = (!header).then_some((row, col));
        if header || clicks < 2 {
            return;
        }
        let line = self.run.console.lines().get(row).cloned().unwrap_or_default();
        let (a, b) = if clicks == 2 { textsel::word_cells(&line, col) } else { (0, usize::MAX) };
        self.run.sel = Some(TextSel { anchor: (row, a), head: (row, b) });
        self.run.dragged = true;
    }

    /// Mouse drag after a press in the console: marks; beyond the top or bottom it scrolls.
    pub(crate) fn run_drag(&mut self, x: u16, y: u16) -> bool {
        let Some(start) = self.run.press else { return false };
        let area = self.layout.console;
        if y <= area.y {
            self.run.console.scroll(1);
        } else if y >= area.bottom() {
            self.run.console.scroll(-1);
        }
        let head = self.run_cell(x, y);
        let s = self.run.sel.get_or_insert(TextSel::caret(start));
        s.head = head;
        self.run.dragged |= head != start;
        true
    }

    /// Mouse release: a plain click on a place opens it.
    pub(crate) fn run_release(&mut self) {
        let Some((row, _)) = self.run.press.take() else { return };
        if std::mem::take(&mut self.run.dragged) {
            return;
        }
        self.run.sel = None;
        let row = self.line_at(row).0;
        if self.places().iter().any(|p| p.0 == row) {
            self.run.selected = Some(row);
            self.open_place(row);
        }
    }

    /// Shift+↑/↓/PgUp/PgDn: whole rows marked from the selected place (else the last row) on.
    fn run_mark_rows(&mut self, delta: isize) {
        let lines = self.run.console.lines();
        let start = self.run.selected.unwrap_or_else(|| lines.iter().rposition(|l| !l.trim().is_empty()).unwrap_or(0));
        let s = self.run.sel.get_or_insert(TextSel::caret((start, 0)));
        s.step_whole_lines(&lines, delta);
        // The end in screen cells: wide characters take two.
        for end in [&mut s.anchor.1, &mut s.head.1] {
            *end = if *end > 0 { usize::MAX } else { 0 };
        }
        let head = s.head.0;
        self.run.console.show_row(head);
    }

    /// Underlines for the visible rows.
    pub(crate) fn run_marks(&mut self) -> Vec<Mark> {
        let top = self.run.console.top_row();
        let cols = self.run.console.size().1;
        let screen = self.run.console.screen();
        let rows: Vec<(String, bool)> =
            screen.rows(0, cols).zip(0u16..).map(|(t, r)| (t, screen.row_wrapped(r))).collect();
        let dirs = self.place_dirs();
        let mut header = Severity::Other;
        let mut out = Vec::new();
        let mut first = 0;
        while first < rows.len() {
            // A line wrapped at the edge is one line; its cells in all its rows.
            let last = (first..rows.len()).find(|r| !rows[*r].1).unwrap_or(rows.len() - 1);
            let mut line = String::new();
            let mut cells: Vec<(u16, u16)> = Vec::new();
            for (r, (text, _)) in rows.iter().enumerate().take(last + 1).skip(first) {
                line.push_str(text);
                let at = char_cols(&self.run.console, r as u16);
                cells.extend(at.iter().take(text.chars().count()).map(|c| (r as u16, *c)));
            }
            if let Some((loc, _)) = self.place_in(top + first, &line, &mut header, &dirs) {
                let color = match loc.severity {
                    Severity::Error => self.theme.error,
                    Severity::Warning => self.theme.warning,
                    _ => self.theme.fg,
                };
                let selected = self.run.selected == Some(top + first);
                for row in first as u16..=last as u16 {
                    let hit = |i: &usize| cells.get(*i).filter(|c| c.0 == row).map(|c| c.1);
                    let Some(from) = (loc.start..loc.end).find_map(|i| hit(&i)) else { continue };
                    // The column behind the last one: a wide last character takes two.
                    let to = hit(&loc.end).unwrap_or_else(|| {
                        (loc.start..loc.end).rev().find_map(|i| hit(&i)).map_or(cols, |c| (c + 1).min(cols))
                    });
                    out.push(Mark { row, from, to, color, selected });
                }
            }
            first = last + 1;
        }
        out
    }

    pub(crate) fn run_title(&self) -> String {
        let name = self
            .run
            .target
            .as_ref()
            .and_then(|t| {
                t.program
                    .as_ref()
                    .and_then(|p| p.file_name())
                    .map(|n| n.to_string_lossy().into_owned())
                    .or(t.stem.clone())
            })
            .unwrap_or_default();
        let state = match self.run.phase {
            Phase::Building => " – baut …",
            Phase::Running => " – läuft",
            Phase::Idle => "",
        };
        let copy = if self.run.phase == Phase::Running { self.console_copy_key() } else { "Ctrl+C" };
        format!(" Run: {name}{state}   (Alt+4 · {copy} kopiert · Ctrl+F2 stoppt · Shift+Esc schließen)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// File systems with coarse timestamps can date a file written right after the start a tick
    /// earlier: a few milliseconds before the start still count, a second before does not.
    #[cfg(feature = "media")]
    #[test]
    fn written_pictures_allow_a_coarse_timestamp() {
        let d = std::env::temp_dir().join(format!("myde-run-written-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let start = std::time::SystemTime::now();
        for (name, before) in [("neu.pbm", 5), ("alt.ppm", 1000)] {
            let f = std::fs::File::create(d.join(name)).unwrap();
            f.set_modified(start - std::time::Duration::from_millis(before)).unwrap();
        }
        assert_eq!(written_pictures(&d, start), ["neu.pbm"]);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn sanitizer_reports_are_summaries_or_ubsan_places() {
        let r = |t: &[&str]| sanitizer_report(&t.iter().map(|l| l.to_string()).collect::<Vec<_>>());
        assert!(r(&[
            "==1==ERROR: AddressSanitizer: x",
            "SUMMARY: AddressSanitizer: heap-buffer-overflow /p/a.c:4 in main"
        ]));
        assert!(r(&["SUMMARY: AddressSanitizer: 7 byte(s) leaked in 1 allocation(s)."]));
        assert!(r(&["SUMMARY: UndefinedBehaviorSanitizer: undefined-behavior a.c:3:5 in"]));
        assert!(r(&["a.c:3:45: runtime error: signed integer overflow: 2147483647 + 1"]));
        assert!(r(&["Übung 1/main.c:7:9: runtime error: shift exponent 32"]));
        assert!(!r(&["SUMMARY: 3 tests passed", "runtime error: nothing", "hallo"]));
        assert!(!r(&[]));
        assert_eq!(
            sanitizer_summary("SUMMARY: LeakSanitizer: 9 byte(s) leaked\nSUMMARY: ok"),
            Some("LeakSanitizer: 9 byte(s) leaked")
        );
    }

    #[test]
    fn psql_failures_get_a_hint_in_english_and_german() {
        let h = |l: &str| psql_hint(&[l.to_string()]);
        assert!(h("psql: error: connection to server on socket \"/var/run/postgresql/.s.PGSQL.5432\" failed: FATAL:  role \"anna\" does not exist").unwrap().contains("createuser"));
        assert!(h("psql: Fehler: Verbindung zum Server auf Socket »/var/run/postgresql/.s.PGSQL.5432« fehlgeschlagen: FATAL:  Rolle »anna« existiert nicht").unwrap().contains("createuser"));
        assert!(h("FATAL:  database \"uni\" does not exist").unwrap().contains("createdb"));
        assert!(h("psql: error: connection to server on socket \"/var/run/postgresql/.s.PGSQL.5432\" failed: No such file or directory").unwrap().contains("systemctl"));
        assert!(h("FATAL:  password authentication failed for user \"x\"").unwrap().contains("pgpass"));
        assert_eq!(h("ERROR:  relation \"kunde\" does not exist"), None, "a mistake in the SQL itself");
        let copy = [
            "psql:/p/b.sql:3: ERROR:  could not open file \"/p/x.csv\" for reading: No such file or directory",
            "HINT:  COPY FROM instructs the PostgreSQL server process to read a file.",
        ];
        assert_eq!(psql_hint(&copy.map(String::from)), None, "the server runs");
    }

    /// Real sqlite3 output: 3.46 (Debian 13) and from 3.50 on (`near line N of <file>:`).
    #[test]
    fn sqlite_parse_errors_on_postgres_syntax_get_a_hint() {
        let words = crate::config::SqlConfig::default().postgres_words;
        let h = |out: &str| sqlite_pg_hint(&out.lines().map(String::from).collect::<Vec<_>>(), &words);
        let function = "Parse error near line 2: near \"FUNCTION\": syntax error\n  CREATE FUNCTION f(a integer) RETURNS integer AS $$   SELECT a + 1;\n         ^--- error here";
        assert!(h(function).is_some_and(|t| t.contains("-- postgres: <datenbank>")));
        let new = "Parse error near line 5 of /p/a b.sql: near \"OR\": syntax error\n  CREATE OR REPLACE   FUNCTION f() RETURNS trigger AS $$ BEGIN   RETURN NEW;\n         ^--- error here";
        assert!(h(new).is_some());
        let trigger = "Parse error near line 2: near \"EXECUTE\": syntax error\n  CREATE TRIGGER tr AFTER INSERT ON t FOR EACH ROW EXECUTE FUNCTION f();\n                                     error here ---^";
        assert!(h(trigger).is_some());
        let procedure = "Parse error near line 1: near \"PROCEDURE\": syntax error\n  CREATE PROCEDURE p() LANGUAGE sql AS $$ SELECT 1 $$;\n         ^--- error here";
        assert!(h(procedure).is_some());
        let meta = "Parse error near line 1: unrecognized token: \"\\\"\n  \\restrict abc SELECT 1;\n  ^--- error here";
        assert!(h(meta).is_some(), "a psql meta command");
        // Errors in the SQL itself, and words that only look alike.
        let typo = "Parse error near line 2: near \"id\": syntax error\n  SELECT 1 FROM t WHRE id = 1;\n                       ^--- error here";
        assert_eq!(h(typo), None);
        assert_eq!(h("Parse error near line 1: no such table: create_function"), None);
        let column = "Parse error near line 1: near \"x\": syntax error\n  SELECT language_plpgsql x x FROM t;\n         ^--- error here";
        assert_eq!(h(column), None, "words, not parts of names");
        // Keywords outside the failing statement (the program's own output) do not count.
        let printed = "CREATE FUNCTION\nParse error near line 3: near \"id\": syntax error\n  SELECT 1 FROM t WHRE id = 1;\n                       ^--- error here";
        assert_eq!(h(printed), None);
        assert_eq!(h("Parse error near line 2: near \"FUNCTION\": syntax error"), None, "old sqlite3: no statement");
        assert_eq!(sqlite_pg_hint(&function.lines().map(String::from).collect::<Vec<_>>(), &[]), None, "switched off");
        let own = ["ILIKE".to_string()];
        let ilike = "Parse error near line 1: near \"ilike\": syntax error\n  select * from t where n ilike 'a%';\n                          ^--- error here";
        assert!(sqlite_pg_hint(&ilike.lines().map(String::from).collect::<Vec<_>>(), &own).is_some(), "own words");
    }

    /// Words inside string literals, quoted names and comments are data, not syntax.
    #[test]
    fn sqlite_hint_ignores_words_in_strings_and_comments() {
        let words = crate::config::SqlConfig::default().postgres_words;
        let h = |statement: &str| {
            let out =
                format!("Parse error near line 2: near \"x\": syntax error\n  {statement}\n         ^--- error here");
            sqlite_pg_hint(&out.lines().map(String::from).collect::<Vec<_>>(), &words)
        };
        assert_eq!(h("INSERT INTO log VALUES ('create function failed') x;"), None);
        assert_eq!(h("INSERT INTO log VALUES ('it''s create function') x;"), None, "'' inside a string");
        assert_eq!(h("SELECT \"create function\" x FROM t;"), None, "a quoted name");
        assert_eq!(h("SELECT 1 /* create function */ x;"), None);
        assert_eq!(h("SELECT 1 x; -- create function"), None);
        assert_eq!(h("INSERT INTO log VALUES ('create function"), None, "an unclosed string");
        // The words outside still count.
        assert!(h("CREATE FUNCTION f() RETURNS text AS $$ SELECT 'x' $$ LANGUAGE sql;").is_some());
        assert!(h("INSERT INTO t VALUES ('a'); CREATE PROCEDURE p() LANGUAGE sql AS $$ $$;").is_some());
        assert!(h("/* Kopf */ CREATE OR REPLACE VIEW v AS SELECT 1;").is_some());
    }

    /// Thousands of output rows before the error: the search stays linear (it once joined the rest
    /// of the output for every row and froze the UI for seconds).
    #[test]
    fn sqlite_hint_after_long_output_is_fast() {
        let words = crate::config::SqlConfig::default().postgres_words;
        let mut lines: Vec<String> = (0..6000).map(|i| format!("{i:070}")).collect();
        lines.push("Parse error near line 2: near \"SELEC\": syntax error".into());
        lines.push("  SELEC 1;".into());
        lines.push("  ^--- error here".into());
        let start = std::time::Instant::now();
        assert_eq!(sqlite_pg_hint(&lines, &words), None);
        assert!(start.elapsed() < std::time::Duration::from_millis(200), "{:?}", start.elapsed());
        // A marker far away belongs to no statement of this error.
        let mut far = vec!["Parse error near line 1: near \"FUNCTION\": syntax error".to_string()];
        far.extend((0..100).map(|_| "  CREATE FUNCTION".to_string()));
        far.push("  ^--- error here".into());
        assert_eq!(sqlite_pg_hint(&far, &words), None);
    }

    #[test]
    fn printed_names_cannot_carry_escape_sequences() {
        assert_eq!(printable("a\x1b[31mb\nc"), "a?[31mb?c");
        assert_eq!(problems_text(2, 1), "2 Fehler, 1 Warnung");
        assert_eq!(problems_text(1, 0), "1 Fehler");
    }

    #[test]
    fn place_offsets_become_screen_columns() {
        let mut c = Console::new(3, 20);
        // Wide, combining (U+0308), a gap.
        c.print("你  x.c:1\na\u{308}b x.c:2");
        let rows: Vec<String> = c.screen().rows(0, 20).collect();
        assert_eq!(rows[..2], ["你  x.c:1", "a\u{308}b x.c:2"]);
        assert_eq!(&char_cols(&c, 0)[..9], [0, 2, 3, 4, 5, 6, 7, 8, 9]);
        assert_eq!(&char_cols(&c, 1)[..9], [0, 0, 1, 2, 3, 4, 5, 6, 7]);
        for (r, want) in [(0, (4, 9)), (1, (3, 8))] {
            let loc = locations::find(&rows[r]).unwrap();
            let at = char_cols(&c, r as u16);
            assert_eq!((at[loc.start], at[loc.end]), want, "row {r}: the place's screen columns");
        }
    }
}
