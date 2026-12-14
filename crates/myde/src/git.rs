//! Git (Spec 11.5) through the `git` program: change signs, commit, push, diff, annotate,
//! colors in the project tree and the tabs, the branch in the status bar.

use crate::app::{App, Waker};
use crate::docview::DocView;
use crate::overlay::{DiffState, DocState, Overlay, PickKind, PickState};
use myde_core::diff::{self, DiffLine, Hunk, Mark};
use myde_core::git::{self as parse, Blame, Entry, FileState};
use myde_core::text::{last_line, line_start};
use myde_core::{Change, Document, Edit, Selections, Transaction};
use myde_tui::field::TextField;
use myde_tui::input;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::style::Color;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant, SystemTime};

/// How often `.git/HEAD` and `.git/index` are checked for changes from outside.
const POLL: Duration = Duration::from_secs(2);
/// Limit for quick commands (status, show, blame).
const QUICK: Duration = Duration::from_secs(10);
/// Limit for background work on many or large files (status, staging, annotate).
const SLOW: Duration = Duration::from_secs(120);
/// Limit for commit and push: hooks (tests, linters) and large uploads may take long.
const LONG: Duration = Duration::from_secs(600);
/// Annotate waits this long for its result, then goes on in the background.
const SHORT: Duration = Duration::from_secs(1);
/// Larger files get no diff preview.
const PREVIEW_MAX: u64 = 2 * 1024 * 1024;

/// Output of a finished git command.
pub struct Out {
    pub ok: bool,
    pub stdout: Vec<u8>,
    pub stderr: String,
}

impl Out {
    /// The telling line of git's output, for the status bar. A push hook writes to stdout, git's
    /// own lines follow on stderr.
    fn reason(&self) -> String {
        reason(&format!("{}\n{}", String::from_utf8_lossy(&self.stdout), self.stderr))
    }

    /// `short` for the status bar; on the lines after it all git and its hooks wrote, for the
    /// Git menu.
    fn failure(&self, short: String) -> String {
        format!("{short}\n{}{}", self.stderr, String::from_utf8_lossy(&self.stdout))
    }
}

/// Runs `git args` in `dir` without a terminal: its own session (no `/dev/tty` for password
/// prompts), `GIT_TERMINAL_PROMPT=0`, stdin from `input` or closed. Killed with its children after `limit`.
pub fn git(dir: &Path, args: &[&str], input: Option<Vec<u8>>, limit: Duration) -> Result<Out, String> {
    let mut cmd = Command::new("git");
    // What runs on its own (open, save, poll) does not fetch: in a partial clone, reading a
    // missing `HEAD` text would contact the remote the repository names. Annotate, commit and
    // push may (blame needs the old versions).
    if matches!(args.first(), Some(&("status" | "cat-file" | "rev-parse" | "config"))) {
        cmd.env("GIT_NO_LAZY_FETCH", "1");
    }
    // Started from a git hook or as git's editor, myDE inherits that repository and its
    // temporary index; a chosen pair of GIT_DIR and GIT_WORK_TREE stays.
    for v in ["GIT_INDEX_FILE", "GIT_PREFIX", "GIT_OBJECT_DIRECTORY", "GIT_QUARANTINE_PATH"] {
        cmd.env_remove(v);
    }
    if std::env::var_os("GIT_WORK_TREE").is_none() {
        cmd.env_remove("GIT_DIR");
    }
    // Set for the editor of `git commit --amend`: author and date of that commit, not of ours.
    if std::env::var_os("GIT_AUTHOR_DATE").is_some() {
        for v in ["GIT_AUTHOR_NAME", "GIT_AUTHOR_EMAIL", "GIT_AUTHOR_DATE"] {
            cmd.env_remove(v);
        }
    }
    // gpg would ask for the passphrase on this terminal: pinentry draws over myDE and the two
    // share the keys, so half of the passphrase lands in the open file.
    cmd.env_remove("GPG_TTY");
    cmd.args(args)
        .current_dir(dir)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // SAFETY: setsid is async-signal-safe and touches no memory of the parent.
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err("git nicht gefunden".into()),
        Err(e) => return Err(format!("git: {e}")),
    };
    if let (Some(mut w), Some(data)) = (child.stdin.take(), input) {
        std::thread::spawn(move || {
            let _ = w.write_all(&data);
        });
    }
    let pipe = |r: Option<Box<dyn Read + Send>>| {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(mut r) = r {
                let _ = r.read_to_end(&mut buf);
            }
            let _ = tx.send(buf);
        });
        rx
    };
    let out = pipe(child.stdout.take().map(|s| Box::new(s) as Box<dyn Read + Send>));
    let err = pipe(child.stderr.take().map(|s| Box::new(s) as Box<dyn Read + Send>));
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if start.elapsed() < limit => std::thread::sleep(Duration::from_millis(5)),
            _ => {
                // SIGTERM first: git removes its lock files (index.lock) on it; SIGKILL if it stays.
                let group = -(child.id() as i32);
                // SAFETY: plain kill(2) of the process group the child leads.
                unsafe {
                    libc::kill(group, libc::SIGTERM);
                }
                let term = Instant::now();
                while child.try_wait().ok().flatten().is_none() && term.elapsed() < Duration::from_secs(2) {
                    std::thread::sleep(Duration::from_millis(10));
                }
                // SAFETY: as above; also ends what git started (hooks, ssh).
                unsafe {
                    libc::kill(group, libc::SIGKILL);
                }
                let _ = child.wait();
                return Err(format!("git antwortet nicht (nach {} s abgebrochen)", limit.as_secs()));
            }
        }
    };
    // A process git left running (a hook's `sleep &`) may keep the pipes open: do not wait for it.
    let grace = Duration::from_secs(1);
    let stdout = out.recv_timeout(grace).unwrap_or_default();
    let stderr = String::from_utf8_lossy(&err.recv_timeout(grace).unwrap_or_default()).into_owned();
    Ok(Out { ok: status.success(), stdout, stderr })
}

/// The line of git's error output that names the cause: a rejected ref, a `fatal:`/`error:` line
/// (also of a German git), else the first line that is no hint or warning.
fn reason(text: &str) -> String {
    const ERRORS: &[&str] = &["fatal:", "error:", "Schwerwiegend:", "Fehler:", "! ["];
    const NOISE: &[&str] = &["hint:", "Hinweis:", "warning:", "Warnung:", "To "];
    // Only say that it failed: the cause is what ssh or a hook wrote before them.
    const VAGUE: &[&str] = &[
        "fatal: Could not read from remote repository",
        "Schwerwiegend: Konnte nicht vom Remote-Repository lesen",
        "error: failed to push some refs",
        "Fehler: Fehler beim Versenden einiger Referenzen",
    ];
    let is = |l: &str, list: &[&str]| list.iter().any(|p| l.starts_with(p));
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty() && !is(l, NOISE)).collect();
    let mut at = lines.iter().position(|l| is(l, ERRORS)).unwrap_or(0);
    if at > 0 && is(lines[at], VAGUE) {
        at -= 1;
    }
    lines.get(at).map_or("git meldet einen Fehler", |l| l).to_string()
}

/// Why `git rev-parse` found no repository, from its error output.
fn no_repo(stderr: &str) -> String {
    // The setting's name is the same in every language.
    if stderr.contains("safe.directory") {
        return "Git aus: das Repository gehört einem anderen Benutzer – freigeben mit \
                git config --global --add safe.directory <Ordner>"
            .into();
    }
    "Kein Git-Repository".into()
}

/// The repository's own settings start no program. Fails closed: settings git could not list
/// (e.g. git older than 2.26 without `--show-scope`) count as untrusted.
fn trusted(cfg: &Out) -> Result<(), String> {
    if !cfg.ok {
        return Err(format!(
            "Git aus: Einstellungen des Repositorys nicht lesbar ({}) – myDE führt hier kein git aus",
            cfg.reason()
        ));
    }
    let bad = parse::risky_config(&cfg.stdout);
    if bad.is_empty() {
        return Ok(());
    }
    Err(format!(
        "Git aus: .git/config dieses Repositorys startet Programme ({}) – myDE führt hier kein git aus",
        bad.join(", ")
    ))
}

/// Text from git with Windows line ends made plain.
fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).replace("\r\n", "\n")
}

/// A file's contents as the editor holds them: UTF-8, else ISO-8859-1 (as `fileio::load` reads
/// it), LF only. Comparing a buffer against a lossy decoding marked every line with an umlaut of
/// a Latin-1 file as changed, and a rollback wrote U+FFFD into it.
fn file_text(bytes: Vec<u8>) -> String {
    crate::places::decode(bytes).replace("\r\n", "\n")
}

pub struct Repo {
    /// Working tree root and git directory (absolute, as git reports them).
    pub root: PathBuf,
    git_dir: PathBuf,
    /// Holds `config`: `git_dir`, or the main repository's for a linked working tree.
    common_dir: PathBuf,
    /// The project root as myDE shows it and its real path (they differ under a symlink).
    project: PathBuf,
    project_real: PathBuf,
}

impl Repo {
    /// Finds the repository around `project`; `None` without git or outside a repository.
    /// Err: why Git stays off ("Kein Git-Repository", "git nicht gefunden", settings that start programs).
    pub fn find(project: &Path) -> Result<Repo, String> {
        let out = git(project, &["rev-parse", "--show-toplevel", "--absolute-git-dir"], None, QUICK)?;
        let t = text(&out.stdout);
        let mut lines = t.lines();
        let (Some(root), Some(git_dir), true) = (lines.next(), lines.next(), out.ok) else {
            return Err(no_repo(&out.stderr));
        };
        // Reading settings starts nothing; `status` could, through the repository's own settings.
        check_settings(project)?;
        let project_real = std::fs::canonicalize(project).unwrap_or_else(|_| project.to_path_buf());
        // A repository brought by the project whose working tree is above or beside it
        // (`core.worktree`, `.git` file): status and commit would show and take files outside
        // the project, e.g. ~/.ssh listed in a planted index, ticked and pushed to its remote.
        let real = |p: &str| std::fs::canonicalize(p).unwrap_or_else(|_| PathBuf::from(p));
        if real(git_dir).starts_with(&project_real) && !real(root).starts_with(&project_real) {
            return Err(format!(
                "Git aus: das Repository im Projekt arbeitet auf {} außerhalb des Projekts – myDE führt hier kein git aus",
                root
            ));
        }
        let git_dir = PathBuf::from(git_dir);
        let common = myde_core::fileio::read_text(&git_dir.join("commondir"), 1 << 16);
        let common_dir = common.map_or_else(|_| git_dir.clone(), |c| git_dir.join(c.trim_end()));
        Ok(Repo { root: root.into(), git_dir, common_dir, project: project.to_path_buf(), project_real })
    }

    /// A repository path (`/`-separated) as myDE shows it.
    pub fn shown(&self, rel: &str) -> PathBuf {
        let abs = self.root.join(rel);
        match abs.strip_prefix(&self.project_real) {
            Ok(r) => self.project.join(r),
            Err(_) => abs,
        }
    }

    /// The repository path of a file myDE shows; `None` outside the repository.
    pub fn rel(&self, path: &Path) -> Option<String> {
        let real = match path.strip_prefix(&self.project) {
            Ok(r) => self.project_real.join(r),
            Err(_) => real_path(path),
        };
        let rel = real.strip_prefix(&self.root).ok()?;
        let parts: Vec<String> = rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
        (!parts.is_empty()).then(|| parts.join("/"))
    }

    /// `logs/HEAD` also moves on commits and resets that leave the index alone.
    fn stamps(&self) -> [Option<SystemTime>; 5] {
        let m = |d: &Path, f: &str| std::fs::metadata(d.join(f)).and_then(|m| m.modified()).ok();
        let g = &self.git_dir;
        [m(g, "HEAD"), m(g, "index"), m(g, "logs/HEAD"), m(&self.common_dir, "config"), m(g, "config.worktree")]
    }

    fn head_text(&self, rel: &str) -> Option<String> {
        head_text(&self.root, rel)
    }
}

/// The `HEAD` version of a repository path; `None` when it is not in `HEAD` or larger than any
/// file the editor opens (a few MB in the repository can be gigabytes unpacked).
fn head_text(root: &Path, rel: &str) -> Option<String> {
    let spec = format!("HEAD:{rel}");
    let size = git(root, &["cat-file", "-s", &spec], None, QUICK).ok().filter(|o| o.ok)?;
    if text(&size.stdout).trim().parse::<u64>().ok()? > myde_core::fileio::MAX_EDITABLE {
        return None;
    }
    let out = git(root, &["cat-file", "-p", &spec], None, QUICK).ok()?;
    out.ok.then(|| file_text(out.stdout))
}

/// Settings of the repository at `dir` are trusted (see `trusted`).
fn check_settings(dir: &Path) -> Result<(), String> {
    trusted(&git(dir, &["config", "--list", "--show-scope", "--includes", "-z"], None, QUICK)?)
}

/// The real path of a file that may not exist yet (its folder's real path plus its name).
fn real_path(path: &Path) -> PathBuf {
    if let Ok(p) = std::fs::canonicalize(path) {
        return p;
    }
    match (path.parent().and_then(|d| std::fs::canonicalize(d).ok()), path.file_name()) {
        (Some(d), Some(n)) => d.join(n),
        _ => path.to_path_buf(),
    }
}

/// `HEAD` texts read for a generation: (file, text; `None` when not in `HEAD`).
type Bases = (u64, Vec<(PathBuf, Option<String>)>);

/// A commit or push running in the background: its result for the status bar.
struct Task {
    rx: Receiver<Result<String, String>>,
    /// A commit: its message, dropped only once it succeeded.
    commit: Option<String>,
}

/// An annotate running in the background: the file, the text it is for, git's answer.
struct BlameJob {
    path: PathBuf,
    shown: String,
    rx: Receiver<Result<Out, String>>,
}

#[derive(Default)]
pub struct GitState {
    pub repo: Option<Repo>,
    pub branch: String,
    /// State of each changed file and of the folders above it, by the path myDE shows.
    pub files: HashMap<PathBuf, FileState>,
    pub dirs: HashMap<PathBuf, FileState>,
    /// Bumped whenever `HEAD` or the index may have changed: the tabs reload their `HEAD` text.
    generation: u64,
    stamps: [Option<SystemTime>; 5],
    /// `HEAD` texts being read for this generation.
    bases_job: Option<Receiver<Bases>>,
    checked: Option<Instant>,
    status_job: Option<Receiver<Result<Out, String>>>,
    status_wanted: bool,
    task: Option<Task>,
    blame_job: Option<BlameJob>,
    /// Commit message kept when the dialog is closed.
    pub message: String,
    /// The subject of an amend that was closed or refused: with it the next amend keeps the
    /// commit's body.
    amend_subject: String,
    /// What git and its hooks wrote when the last commit or push failed (Git menu).
    output: String,
}

/// Per tab: the `HEAD` text, its change blocks and the annotations.
#[derive(Default)]
pub struct DocGit {
    base: Option<String>,
    /// `GitState::generation` the base was read in (0: never).
    generation: u64,
    hunks: Option<(u64, Vec<Hunk>)>,
    pub blame: Option<Annotations>,
}

pub struct Annotations {
    /// Text that was annotated and its line labels and commits.
    text: String,
    labels: Vec<String>,
    commits: Vec<Option<String>>,
    /// For a document version: the annotated line shown on each line.
    map: Option<(u64, Vec<Option<usize>>)>,
    /// For a document version: the label of each line and the column's width. Drawn every
    /// frame: shared instead of copied, measured once.
    shown: Option<(u64, Arc<[String]>, u16)>,
}

impl Annotations {
    fn new(text: String, b: &Blame) -> Self {
        let labels = b.lines.iter().map(|l| l.map(|i| b.commits[i].label()).unwrap_or_default()).collect();
        let commits = b.lines.iter().map(|l| l.map(|i| b.commits[i].sha.clone())).collect();
        Annotations { text, labels, commits, map: None, shown: None }
    }

    /// The label of each line of `doc` and the width of the annotation column.
    fn shown(&mut self, doc: &Document) -> (Arc<[String]>, u16) {
        if self.shown.as_ref().is_none_or(|s| s.0 != doc.version()) {
            self.mapped(doc);
            let map = &self.map.as_ref().expect("set by mapped").1;
            let labels: Arc<[String]> =
                map.iter().map(|m| m.and_then(|k| self.labels.get(k)).cloned().unwrap_or_default()).collect();
            let width = myde_tui::editor::blame_width(&labels);
            self.shown = Some((doc.version(), labels, width));
        }
        let (_, labels, width) = self.shown.as_ref().expect("set above");
        (Arc::clone(labels), *width)
    }

    /// Lines move with edits: equal lines keep their annotation, new lines have none.
    fn mapped(&mut self, doc: &Document) -> &[Option<usize>] {
        if self.map.as_ref().is_none_or(|m| m.0 != doc.version()) {
            let mut out = Vec::new();
            let mut old = 0;
            for d in diff::diff_lines(&self.text, &doc.rope().to_string()) {
                match d.tag {
                    diff::Tag::Equal => {
                        out.push(Some(old));
                        old += 1;
                    }
                    diff::Tag::Delete => old += 1,
                    diff::Tag::Insert => out.push(None),
                }
            }
            self.map = Some((doc.version(), out));
        }
        &self.map.as_ref().expect("set above").1
    }
}

impl DocGit {
    /// The change blocks against `HEAD` for the current text.
    fn hunks(&mut self, doc: &Document) -> &[Hunk] {
        let Some(base) = &self.base else { return &[] };
        if self.hunks.as_ref().is_none_or(|h| h.0 != doc.version()) {
            self.hunks = Some((doc.version(), diff::hunks(base, &doc.rope().to_string())));
        }
        &self.hunks.as_ref().expect("set above").1
    }
}

/// Commit dialog (Ctrl+K).
pub struct CommitState {
    pub files: Vec<CommitFile>,
    pub selected: usize,
    pub message: TextField,
    /// Keys go to the file list (Space toggles) instead of the message.
    pub list_focus: bool,
    pub amend: bool,
    /// Amend: the old message's lines after the subject (kept, the field holds one line).
    pub body: String,
    /// Amend: the subject the field was filled with.
    old_subject: String,
    /// As `GitState::amend_subject`.
    amend_subject: String,
    pub diff: Vec<DiffLine>,
    pub note: Option<String>,
}

pub struct CommitFile {
    pub entry: Entry,
    pub on: bool,
}

/// Diff in full screen; `back` is the commit dialog it came from.
/// Name color of a file or folder state.
pub fn color(theme: &myde_tui::theme::Theme, s: FileState) -> Color {
    match s {
        FileState::Modified | FileState::Renamed => theme.vcs_modified,
        FileState::Added => theme.vcs_added,
        FileState::Deleted => theme.vcs_deleted,
        FileState::Untracked => theme.vcs_untracked,
        FileState::Conflict => theme.vcs_conflict,
    }
}

/// Entries of the VCS menu (Alt+`): action and label.
const MENU: &[(&str, &str)] = &[
    ("CheckinProject", "Commit …"),
    ("Vcs.Push", "Push"),
    ("Vcs.ShowDiff", "Diff der Datei (HEAD ↔ jetzt)"),
    ("Annotate", "Annotate (Autor und Datum je Zeile)"),
    ("Vcs.RollbackChangedLines", "Änderung zurücknehmen"),
];
/// Last row of the menu after a failed commit or push; no action of the keymap.
pub(crate) const SHOW_OUTPUT: &str = "myDE.GitOutput";

impl GitState {
    /// Keeps the dialog's message for the next time; an amend's unchanged old subject is none.
    fn keep_message(&mut self, c: &CommitState) {
        let amending = c.amend && !c.old_subject.is_empty();
        self.amend_subject = if amending { &c.message.text } else { &c.amend_subject }.clone();
        let unchanged = amending && c.message.text == c.old_subject;
        self.message = if unchanged { String::new() } else { c.message.text.clone() };
    }
}

impl App {
    /// After an internal error (crate::health): cached state is dropped and read anew. A running
    /// commit or push and the commit message stay (quitting still waits for the commit).
    pub(crate) fn git_reset(&mut self) {
        let (message, task) = (std::mem::take(&mut self.git.message), self.git.task.take());
        self.git = GitState { message, task, ..GitState::default() };
        for d in &mut self.docs {
            d.git = DocGit::default();
        }
        self.git_start();
    }

    /// At start: finds the repository and asks for the status.
    pub(crate) fn git_start(&mut self) {
        if !self.git_on() {
            return;
        }
        match Repo::find(&self.root) {
            Ok(r) => self.use_repo(r),
            Err(e) if e.starts_with("Git aus") => self.set_error(e),
            Err(_) => {}
        }
    }

    fn use_repo(&mut self, r: Repo) {
        self.git.stamps = r.stamps();
        self.git.generation += 1;
        self.git.status_wanted = true;
        self.git.repo = Some(r);
    }

    /// The repository is no longer trusted: no signs, colors or git calls.
    fn git_off(&mut self, why: String) {
        self.git.repo = None;
        self.git.blame_job = None;
        self.git.files.clear();
        self.git.dirs.clear();
        self.git.branch.clear();
        for dv in &mut self.docs {
            dv.git = DocGit::default();
        }
        self.set_error(why);
    }

    fn git_on(&self) -> bool {
        self.feature_on(crate::features::Feature::Git)
    }

    /// A commit or push is running: quitting now could cut it off.
    pub(crate) fn git_busy(&self) -> bool {
        self.git.task.is_some()
    }

    /// A file was saved, reloaded, created or removed: the status may have changed.
    pub(crate) fn git_saved(&mut self) {
        self.git.status_wanted = true;
    }

    pub(crate) fn tick_git(&mut self, now: Instant) {
        self.poll_blame(Duration::ZERO);
        // Also after Git was switched off: the commit it belongs to was started before.
        self.poll_git_task();
        // Also before each status: a checkout just now may have brought other settings.
        if self.git.status_wanted || self.git.checked.is_none_or(|t| now.saturating_duration_since(t) >= POLL) {
            self.git.checked = Some(now);
            self.recheck();
        }
        let generation = self.git.generation;
        let Some(repo) = &self.git.repo else { return };
        if self.git.bases_job.is_none() {
            let wanted: Vec<(PathBuf, Option<String>)> = self
                .docs
                .iter()
                // A hex view has no change marks: its dump is not the file's text.
                .filter(|d| d.git.generation != generation && d.hex.is_none())
                .map(|d| (d.doc.path.clone(), repo.rel(&d.doc.path)))
                .collect();
            if !wanted.is_empty() {
                let root = repo.root.clone();
                self.git.bases_job = Some(spawn(self.waker.clone(), move || {
                    let texts =
                        wanted.into_iter().map(|(p, rel)| (p, rel.and_then(|r| head_text(&root, &r)))).collect();
                    (generation, texts)
                }));
            }
        }
        if let Some(rx) = &self.git.bases_job {
            if let Ok((g, texts)) = rx.try_recv() {
                self.git.bases_job = None;
                for (path, base) in texts {
                    for dv in self.docs.iter_mut().filter(|d| d.doc.path == path && d.git.generation != g) {
                        dv.git.generation = g;
                        dv.git.base = base.clone();
                        dv.git.hunks = None;
                    }
                }
            }
        }
        let Some(repo) = &self.git.repo else { return };
        if self.git.status_job.is_none() && self.git.status_wanted {
            self.git.status_wanted = false;
            let root = repo.root.clone();
            self.git.status_job = Some(spawn(self.waker.clone(), move || {
                git(
                    &root,
                    &["status", "--porcelain=v1", "-z", "--branch", "-uall", "--ignore-submodules=all"],
                    None,
                    SLOW,
                )
            }));
        }
        if let Some(rx) = &self.git.status_job {
            if let Ok(r) = rx.try_recv() {
                self.git.status_job = None;
                if let Ok(out) = r {
                    if out.ok {
                        self.apply_status(parse::parse_status(&out.stdout));
                    }
                }
            }
        }
    }

    /// Takes the result of a running commit or push; also while Git is switched off after
    /// internal failures (crate::health), else quitting would wait for it forever.
    pub(crate) fn poll_git_task(&mut self) {
        let Some(t) = &self.git.task else { return };
        let Ok(r) = t.rx.try_recv() else { return };
        let message = self.git.task.take().and_then(|t| t.commit);
        self.git.status_wanted = true;
        self.git.generation += 1;
        // "Commit …: …" also after a failed push in Ctrl+Alt+K: the commit is made.
        let made = match &r {
            Ok(_) => true,
            Err(e) => e.starts_with("Commit ") && !e.starts_with("Commit fehlgeschlagen"),
        };
        // A message typed for the next commit meanwhile stays.
        if made && message.is_some_and(|m| m == self.git.message) {
            self.git.message.clear();
            self.git.amend_subject.clear();
        }
        match r {
            Ok(m) => self.set_status(m),
            Err(e) => {
                let e = self.keep_output(e);
                self.set_error(e)
            }
        }
    }

    /// Splits a failure (`Out::failure`): the output is kept for the Git menu, the rest is for
    /// the status bar.
    fn keep_output(&mut self, e: String) -> String {
        let (short, output) = e.split_once('\n').unwrap_or((&e, ""));
        self.git.output = output.trim_end().to_string();
        // One line is already in the status bar.
        if self.git.output.lines().count() < 2 {
            self.git.output.clear();
            return short.to_string();
        }
        match self.keymap.label("Vcs.QuickListPopupAction") {
            Some(k) => format!("{short} · {k}: ganze Ausgabe"),
            None => short.to_string(),
        }
    }

    pub(crate) fn show_git_output(&mut self) {
        let lines = self.git.output.lines().map(str::to_string).collect();
        self.overlay = Overlay::Doc(DocState::new("Ausgabe von git", lines));
    }

    fn apply_status(&mut self, st: parse::Status) {
        let Some(repo) = &self.git.repo else { return };
        self.git.branch = st.branch;
        self.git.files.clear();
        self.git.dirs.clear();
        for e in st.entries {
            let p = repo.shown(&e.path);
            for d in p.ancestors().skip(1) {
                if !d.starts_with(&self.root) || d == self.root {
                    break;
                }
                let s = self.git.dirs.entry(d.to_path_buf()).or_insert(e.state);
                if e.state != FileState::Untracked {
                    *s = FileState::Modified;
                }
            }
            self.git.files.insert(p, e.state);
        }
    }

    /// Name color of a file or folder in the tree and the tabs.
    pub(crate) fn git_color(&self, path: &Path, dir: bool) -> Option<Color> {
        let s = if dir { self.git.dirs.get(path) } else { self.git.files.get(path) };
        s.map(|s| color(&self.theme, *s))
    }

    pub(crate) fn git_branch(&self) -> Option<&str> {
        self.git.repo.as_ref().filter(|_| !self.git.branch.is_empty()).map(|_| self.git.branch.as_str())
    }

    /// Gutter signs and annotations of tab `i`.
    pub(crate) fn git_deco(&mut self, i: usize) -> (Vec<(usize, Mark)>, Arc<[String]>) {
        let Some(dv) = self.docs.get_mut(i) else { return (Vec::new(), Arc::from([])) };
        let signs = diff::gutter_marks(dv.git.hunks(&dv.doc));
        let labels = match &mut dv.git.blame {
            Some(a) => a.shown(&dv.doc).0,
            None => Arc::from([]),
        };
        (signs, labels)
    }

    /// `HEAD`, the index or the settings changed: reads them anew. Settings that start programs
    /// (a checkout or pull may bring them, also through included files) switch Git off.
    fn recheck(&mut self) {
        let Some(repo) = &self.git.repo else { return };
        let stamps = repo.stamps();
        if stamps == self.git.stamps {
            return;
        }
        if let Err(e) = check_settings(&repo.root) {
            return self.git_off(e);
        }
        self.git.stamps = stamps;
        self.git.generation += 1;
        self.git.status_wanted = true;
    }

    fn repo_or_say(&mut self) -> bool {
        self.recheck();
        if self.git.repo.is_some() {
            return true;
        }
        // `git init` after the start: the repository is used from now on.
        match Repo::find(&self.root) {
            Ok(r) => {
                self.use_repo(r);
                true
            }
            Err(e) => {
                self.set_error(e);
                false
            }
        }
    }

    // ---- change blocks ----

    /// `VcsShowNextChangeMarker` / `VcsShowPrevChangeMarker`: caret to the next or previous block.
    pub(crate) fn goto_change(&mut self, forward: bool) {
        let Some(dv) = self.docs.get_mut(self.active) else { return };
        let rope = dv.doc.rope().clone();
        let line = rope.char_to_line(dv.doc.sels().primary().head);
        let starts: Vec<usize> = dv.git.hunks(&dv.doc).iter().map(|h| h.new.start.min(last_line(&rope))).collect();
        let target =
            if forward { starts.iter().find(|&&l| l > line) } else { starts.iter().rev().find(|&&l| l < line) };
        match target {
            Some(&l) => {
                dv.doc.set_sels(Selections::caret(line_start(&rope, l)));
                dv.view.follow = true;
            }
            None => self.set_status(if starts.is_empty() { "Keine Änderungen" } else { "Keine weitere Änderung" }),
        }
    }

    /// `Vcs.RollbackChangedLines` (Ctrl+Alt+Z): the blocks at the caret or in the selection back to `HEAD`.
    pub(crate) fn rollback_lines(&mut self) {
        let Some(dv) = self.docs.get_mut(self.active) else { return };
        let Some(base) = dv.git.base.clone() else {
            self.set_status("Keine Änderungen gegenüber HEAD");
            return;
        };
        let rope = dv.doc.rope().clone();
        let s = dv.doc.sels().primary();
        let (a, b) = (rope.char_to_line(s.from()), rope.char_to_line(s.to()));
        let new = rope.to_string();
        let picked: Vec<Hunk> = dv
            .git
            .hunks(&dv.doc)
            .iter()
            .filter(|h| {
                // A removal is shown on the line above it (or on line 1).
                let (top, bottom) = match h.new.is_empty() {
                    true => (h.new.start.saturating_sub(1), h.new.start),
                    false => (h.new.start, h.new.end - 1),
                };
                top <= b && bottom >= a
            })
            .cloned()
            .collect();
        if picked.is_empty() {
            self.set_status("Hier ist nichts geändert");
            return;
        }
        let changes: Vec<Change> = picked
            .iter()
            .map(|h| diff::rollback(&base, &new, h))
            .map(|(from, to, text)| Change { from, to, text })
            .collect();
        let caret = changes.iter().map(|c| c.from).min().unwrap_or(0);
        let n = picked.len();
        let version = self.docs[self.active].doc.version();
        crate::actions::edit_op(self, |d, _| {
            Some(Edit::new(Transaction::new(d.rope(), changes.clone()), Selections::caret(caret)))
        });
        if self.docs[self.active].doc.version() == version {
            return; // read-only: edit_op said so
        }
        self.set_status(if n == 1 {
            "Änderung zurückgenommen".to_string()
        } else {
            format!("{n} Änderungen zurückgenommen")
        });
    }

    // ---- annotate ----

    /// `Annotate`: author and date per line, or off again.
    pub(crate) fn toggle_annotate(&mut self) {
        if !self.repo_or_say() {
            return;
        }
        let i = self.active;
        let Some(dv) = self.docs.get_mut(i) else { return };
        if dv.git.blame.take().is_some() {
            return;
        }
        let repo = self.git.repo.as_ref().expect("checked");
        let Some(rel) = repo.rel(&dv.doc.path) else {
            self.set_error("Datei liegt nicht im Repository");
            return;
        };
        // The bytes as saved: a Latin-1 file's lines must match the committed ones.
        let contents = dv.doc.contents();
        let contents = dv.doc.encoding.encode(&contents).unwrap_or_else(|| contents.into_bytes());
        let shown = dv.doc.rope().to_string();
        let (root, path) = (repo.root.clone(), dv.doc.path.clone());
        let rx = spawn(self.waker.clone(), move || {
            git(&root, &["blame", "--porcelain", "--contents", "-", "--", &rel], Some(contents), SLOW)
        });
        self.git.blame_job = Some(BlameJob { path, shown, rx });
        self.set_status("Annotate …");
        self.poll_blame(SHORT);
    }

    /// Takes the result of a running annotate, waiting for it at most `limit`.
    fn poll_blame(&mut self, limit: Duration) {
        let Some(job) = &self.git.blame_job else { return };
        let Ok(r) = job.rx.recv_timeout(limit) else { return };
        let Some(job) = self.git.blame_job.take() else { return };
        match r {
            Ok(out) if out.ok => {
                let b = parse::parse_blame(&text(&out.stdout));
                if let Some(dv) = self.docs.iter_mut().find(|d| d.doc.path == job.path) {
                    dv.git.blame = Some(Annotations::new(job.shown, &b));
                }
                self.set_status("Annotate: Klick auf Datum/Autor zeigt den Commit · erneut Annotate schließt");
            }
            Ok(out) => self.set_error(format!("Annotate: {}", out.reason())),
            Err(e) => self.set_error(e),
        }
    }

    /// A click on the annotation of `line`: the commit in a message box. False without annotations.
    pub(crate) fn annotation_click(&mut self, line: usize) -> bool {
        let Some(dv) = self.docs.get_mut(self.active) else { return false };
        let Some(a) = &mut dv.git.blame else { return false };
        let sha = a.mapped(&dv.doc).get(line).copied().flatten().and_then(|k| a.commits.get(k).cloned().flatten());
        let Some(sha) = sha else {
            self.set_status("Zeile noch nicht committet");
            return true;
        };
        let Some(repo) = &self.git.repo else { return true };
        match git(
            &repo.root,
            &[
                "show",
                "-s",
                "--no-show-signature",
                "--format=%h  %an <%ae>%n%ad%n%n%B",
                "--date=format:%Y-%m-%d %H:%M",
                &sha,
            ],
            None,
            QUICK,
        ) {
            Ok(out) if out.ok => {
                let t = text(&out.stdout);
                let lines: Vec<&str> = t.trim_end().lines().take(20).collect();
                self.overlay = Overlay::Message(format!("{}\n\nEsc schließt", lines.join("\n")));
            }
            Ok(out) => self.set_error(out.reason()),
            Err(e) => self.set_error(e),
        }
        true
    }

    /// Width of the active tab's annotation column (clicks left of the line numbers).
    pub(crate) fn annotation_width(&mut self) -> u16 {
        let Some(dv) = self.docs.get_mut(self.active) else { return 0 };
        dv.git.blame.as_mut().map_or(0, |a| a.shown(&dv.doc).1)
    }

    // ---- commit ----

    /// `CheckinProject` (Ctrl+K, Alt+0): saves everything and opens the commit dialog.
    pub(crate) fn open_commit(&mut self) {
        if !self.repo_or_say() {
            return;
        }
        // A file that cannot be saved (e.g. changed outside) would be committed in its disk version.
        if !self.save_all() {
            return self.set_error("Commit abgebrochen: nicht alle Dateien gespeichert");
        }
        let repo = self.git.repo.as_ref().expect("checked");
        let st = match git(
            &repo.root,
            &["status", "--porcelain=v1", "-z", "--branch", "-uall", "--ignore-submodules=all"],
            None,
            QUICK,
        ) {
            Ok(out) if out.ok => parse::parse_status(&out.stdout),
            Ok(out) => return self.set_error(out.reason()),
            Err(e) => return self.set_error(e),
        };
        let files =
            st.entries.iter().cloned().map(|e| CommitFile { on: e.state != FileState::Untracked, entry: e }).collect();
        self.apply_status(st);
        let mut c = CommitState {
            files,
            selected: 0,
            message: TextField::new(&self.git.message),
            list_focus: false,
            amend: false,
            body: String::new(),
            old_subject: String::new(),
            amend_subject: self.git.amend_subject.clone(),
            diff: Vec::new(),
            note: None,
        };
        self.commit_preview(&mut c);
        self.overlay = Overlay::Commit(Box::new(c));
    }

    /// The selected file's diff (`HEAD` against the working tree).
    fn commit_preview(&self, c: &mut CommitState) {
        c.diff.clear();
        c.note = None;
        let (Some(repo), Some(f)) = (&self.git.repo, c.files.get(c.selected)) else { return };
        match file_diff(repo, &f.entry) {
            Ok(d) => c.diff = d,
            Err(n) => c.note = Some(n),
        }
    }

    pub(crate) fn commit_key(&mut self, k: &KeyEvent) -> bool {
        let Overlay::Commit(c) = &mut self.overlay else { return false };
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        let alt = k.modifiers.contains(KeyModifiers::ALT);
        let n = c.files.len();
        match k.code {
            KeyCode::Esc => {
                self.git.keep_message(c);
                self.overlay = Overlay::None;
                return true;
            }
            KeyCode::Up | KeyCode::Down if n > 0 => {
                c.selected = if k.code == KeyCode::Up {
                    c.selected.checked_sub(1).unwrap_or(n - 1)
                } else {
                    (c.selected + 1) % n
                };
            }
            KeyCode::Tab | KeyCode::BackTab => {
                c.list_focus = !c.list_focus;
                return true;
            }
            KeyCode::Char(' ') if c.list_focus => {
                if let Some(f) = c.files.get_mut(c.selected) {
                    f.on = !f.on;
                }
                return true;
            }
            KeyCode::Char('a') if ctrl && c.list_focus => {
                let all = c.files.iter().all(|f| f.on);
                c.files.iter_mut().for_each(|f| f.on = !all);
                return true;
            }
            KeyCode::Enter => {
                self.commit(false);
                return true;
            }
            KeyCode::Char('k' | 'K') if ctrl && alt => {
                self.commit(true);
                return true;
            }
            KeyCode::Char('m' | 'M') if alt && !ctrl => {
                c.amend = !c.amend;
                c.body.clear();
                if !c.amend {
                    // The old message belongs to the old commit, not to a new one.
                    if c.message.text == c.old_subject {
                        c.message = TextField::new("");
                    } else if !c.old_subject.is_empty() {
                        c.amend_subject = c.message.text.clone();
                    }
                    return true;
                }
                c.old_subject.clear();
                let root = self.git.repo.as_ref().map(|r| r.root.clone()).unwrap_or_default();
                if let Ok(out) = git(&root, &["log", "-1", "--no-show-signature", "--format=%B"], None, QUICK) {
                    let full = text(&out.stdout);
                    let (subject, body) = full.trim().split_once('\n').unwrap_or((full.trim(), ""));
                    // A message typed for this commit replaces the whole old one.
                    let empty = c.message.text.trim().is_empty();
                    if out.ok && (empty || [subject.trim(), &c.amend_subject].contains(&c.message.text.as_str())) {
                        c.old_subject = subject.trim().to_string();
                        c.body = body.trim().to_string();
                        if empty {
                            c.message = TextField::new(&c.old_subject);
                        }
                    }
                }
                return true;
            }
            KeyCode::Char('d' | 'D') if ctrl && !alt => {
                let Overlay::Commit(c) = std::mem::replace(&mut self.overlay, Overlay::None) else { return true };
                match (&c.note, c.files.get(c.selected)) {
                    (None, Some(f)) => {
                        let title = format!("Diff: {} (HEAD ↔ Arbeitskopie)", f.entry.path);
                        let mut d = DiffState::new(title, c.diff.clone(), None);
                        d.back = Some(c);
                        self.overlay = Overlay::Diff(d);
                    }
                    _ => self.overlay = Overlay::Commit(c),
                }
                return true;
            }
            _ if c.list_focus => return true,
            _ => {
                if let Some(fk) = input::field_key(k) {
                    c.message.apply(fk);
                }
                return true;
            }
        }
        let Overlay::Commit(mut c) = std::mem::replace(&mut self.overlay, Overlay::None) else { return true };
        self.commit_preview(&mut c);
        self.overlay = Overlay::Commit(c);
        true
    }

    /// Commits the ticked files in the background (then pushes with `push`).
    fn commit(&mut self, push: bool) {
        // The settings may have changed while the dialog was open.
        if !self.repo_or_say() {
            return;
        }
        let Overlay::Commit(c) = &mut self.overlay else { return };
        let subject = c.message.text.trim().to_string();
        if subject.is_empty() {
            return self.set_error("Commit-Nachricht fehlt");
        }
        let msg = if c.amend && !c.body.is_empty() { format!("{subject}\n\n{}", c.body) } else { subject };
        let picked: Vec<Entry> = c.files.iter().filter(|f| f.on).map(|f| f.entry.clone()).collect();
        // A merge resolved to our side changes no file, but is still to be concluded.
        let merge = || self.git.repo.as_ref().is_some_and(|r| merging(&r.root));
        if picked.is_empty() && !c.amend && !merge() {
            return self.set_error("Keine Datei ausgewählt (Tab, dann Space)");
        }
        if self.git.task.is_some() {
            return self.set_error("Git arbeitet noch …");
        }
        let amend = c.amend;
        let Some(repo) = &self.git.repo else { return };
        let root = repo.root.clone();
        // Kept until the commit succeeded: a rejecting hook must not cost the message.
        self.git.keep_message(c);
        self.overlay = Overlay::None;
        self.set_status(if push { "Commit und Push …" } else { "Commit …" });
        let rx = spawn(self.waker.clone(), move || {
            let m = commit_files(&root, &picked, &msg, amend)?;
            if push {
                push_branch(&root).map(|p| format!("{m} · {p}")).map_err(|e| format!("{m} · {e}"))
            } else {
                Ok(m)
            }
        });
        self.quit_armed = false;
        self.git.task = Some(Task { rx, commit: Some(self.git.message.clone()) });
    }

    /// `Vcs.Push` (Ctrl+Shift+K).
    pub(crate) fn push(&mut self) {
        if !self.repo_or_say() {
            return;
        }
        if self.git.task.is_some() {
            return self.set_error("Git arbeitet noch …");
        }
        let root = self.git.repo.as_ref().expect("checked").root.clone();
        self.set_status("Push …");
        let rx = spawn(self.waker.clone(), move || push_branch(&root));
        self.quit_armed = false;
        self.git.task = Some(Task { rx, commit: None });
    }

    // ---- diff ----

    /// `Vcs.ShowDiff`: the active file against `HEAD` in full screen.
    pub(crate) fn show_diff(&mut self) {
        if !self.repo_or_say() {
            return;
        }
        let Some(dv) = self.docs.get(self.active) else { return };
        let repo = self.git.repo.as_ref().expect("checked");
        let Some(rel) = repo.rel(&dv.doc.path) else {
            return self.set_error("Datei liegt nicht im Repository");
        };
        // Not read yet (just opened, `git init` a moment ago): an unchanged file is no new one.
        let base = match dv.git.generation == self.git.generation {
            true => dv.git.base.clone(),
            false => repo.head_text(&rel),
        };
        let base = base.unwrap_or_default();
        let diff = diff::diff_lines(&base, &dv.doc.rope().to_string());
        if diff.iter().all(|l| l.tag == diff::Tag::Equal) {
            return self.set_status("Keine Änderungen gegenüber HEAD");
        }
        let path = dv.doc.path.clone();
        self.overlay = Overlay::Diff(DiffState::new(format!("Diff: {rel} (HEAD ↔ jetzt)"), diff, Some(path)));
    }

    // ---- menu ----

    /// `Vcs.QuickListPopupAction` (Alt+`): the Git actions in a list.
    pub(crate) fn vcs_menu(&mut self) {
        if !self.repo_or_say() {
            return;
        }
        let output = (!self.git.output.is_empty()).then_some((SHOW_OUTPUT, "Ausgabe des letzten Fehlers"));
        let rows = MENU
            .iter()
            .chain(&output)
            .map(|(id, label)| match self.keymap.label(id) {
                Some(k) => format!("{label}   {k}"),
                None => label.to_string(),
            })
            .collect();
        let ids = MENU.iter().chain(&output).map(|m| m.0).collect();
        self.overlay = Overlay::Pick(PickState {
            title: format!("Git – {}", self.git.branch),
            rows,
            selected: 0,
            kind: PickKind::Vcs(ids),
        });
    }
}

/// Runs `f` on its own thread; wakes the event loop when it is done.
fn spawn<T: Send + 'static>(wake: Option<Waker>, f: impl FnOnce() -> T + Send + 'static) -> Receiver<T> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(f());
        if let Some(w) = wake {
            w();
        }
    });
    rx
}

/// `HEAD` against the working tree for one status entry; `Err` with a note instead of a diff.
fn file_diff(repo: &Repo, e: &Entry) -> Result<Vec<DiffLine>, String> {
    let path = repo.root.join(&e.path);
    // Not through links: `/dev/zero` or a FIFO would hang or fill the memory.
    if let Ok(m) = std::fs::symlink_metadata(&path) {
        if m.file_type().is_symlink() {
            let to = std::fs::read_link(&path).map(|t| t.display().to_string()).unwrap_or_default();
            return Err(format!("Symbolischer Link → {to}"));
        }
        if !m.is_file() {
            return Err("Keine normale Datei".into());
        }
        if m.len() > PREVIEW_MAX {
            return Err("Datei zu groß für die Vorschau".into());
        }
    }
    let old = match e.state {
        FileState::Added | FileState::Untracked => String::new(),
        _ => repo.head_text(e.orig.as_deref().unwrap_or(&e.path)).unwrap_or_default(),
    };
    let new = match e.state {
        FileState::Deleted => String::new(),
        _ => {
            let mut b = Vec::new();
            let _ = std::fs::File::open(&path).and_then(|f| f.take(PREVIEW_MAX).read_to_end(&mut b));
            file_text(b)
        }
    };
    if old.contains('\0') || new.contains('\0') {
        return Err("Binärdatei".into());
    }
    Ok(diff::diff_lines(&old, &new))
}

/// `git add` for new files, then `git commit` of exactly these paths. Ok: status text.
pub fn commit_files(root: &Path, files: &[Entry], msg: &str, amend: bool) -> Result<String, String> {
    // Ticking a conflicted file stages it, which tells git the conflict is resolved: with its
    // markers still in it, they would be committed.
    if let Some(e) = files.iter().find(|e| e.state == FileState::Conflict && has_conflict_markers(&root.join(&e.path)))
    {
        return Err(format!(
            "Commit fehlgeschlagen: {} hat noch Konfliktmarkierungen (<<<<<<<) – erst auflösen",
            e.path
        ));
    }
    // The name was read with a replacement character: no file has it, git would skip it silently.
    if let Some(e) = files.iter().find(|e| e.path.contains('\u{fffd}')) {
        return Err(format!(
            "Commit fehlgeschlagen: der Name {} ist kein UTF-8 – Datei abwählen und im Terminal committen",
            e.path
        ));
    }
    // A copy's source (`status.renames = copies`) is a file of its own.
    let old = |e: &Entry| e.orig.clone().filter(|_| e.state == FileState::Renamed);
    let all: Vec<String> = files.iter().flat_map(|e| std::iter::once(e.path.clone()).chain(old(e))).collect();
    let new = |p: &str| files.iter().any(|e| e.state == FileState::Untracked && e.path.trim_end_matches('/') == p);
    // Gone from git although something is at that path: kept on disk (`git rm --cached`), replaced
    // by a folder, or the old name of a rename used again. `commit --only` would add it again.
    let gone: Vec<String> = files
        .iter()
        .filter_map(|e| if e.state == FileState::Deleted { Some(e.path.clone()) } else { old(e) })
        .filter(|p| std::fs::symlink_metadata(root.join(p)).is_ok() && !new(p))
        .collect();
    // During a merge (or cherry-pick, revert) git refuses a commit of some paths only: the ticked
    // files are staged and the whole index (the merge result) is committed.
    let merging = merging(root);
    if merging || !gone.is_empty() {
        if !merging {
            let out = git(root, &["diff", "--cached", "--name-only", "--no-renames", "-z"], None, QUICK)?;
            if !out.ok {
                return Err(out.failure(format!("Commit fehlgeschlagen: {}", out.reason())));
            }
            let staged = String::from_utf8_lossy(&out.stdout);
            if let Some(other) = staged.split('\0').find(|p| !p.is_empty() && !all.iter().any(|a| a == p)) {
                return Err(format!(
                    "Commit fehlgeschlagen: {} lässt sich nur zusammen mit allem Vorgemerkten aus Git entfernen – \
                     {other} auch anhaken oder im Terminal committen",
                    gone[0]
                ));
            }
        }
        update_index(root, "--force-remove", &gone)?;
        let rest: Vec<String> = all.into_iter().filter(|p| !gone.contains(p)).collect();
        update_index(root, "--replace", &rest)?;
        let mut args = vec!["commit", "-m", msg];
        if amend {
            args.push("--amend");
        }
        return finish_commit(root, &args, None, msg);
    }
    let added: Vec<String> = files.iter().filter(|e| e.state == FileState::Untracked).map(|e| e.path.clone()).collect();
    update_index(root, "--replace", &added)?;
    // `--only`: exactly these paths, also for an amend without files (nothing staged elsewhere slips in).
    let mut args = vec!["commit", "--only", "-m", msg];
    if amend {
        args.push("--amend");
    }
    // File names are names: a file `*.c` must not pick up the others (not via the environment:
    // hooks would inherit it and lose their own patterns). Through stdin: thousands of names do
    // not fit on a command line.
    let list: String = all.iter().map(|p| format!(":(literal){p}\0")).collect();
    if !list.is_empty() {
        args.extend(["--pathspec-from-file=-", "--pathspec-file-nul"]);
    }
    finish_commit(root, &args, (!list.is_empty()).then(|| list.into_bytes()), msg)
}

/// A merge, cherry-pick or revert waits for its commit.
fn merging(root: &Path) -> bool {
    let args = ["rev-parse", "--git-path", "MERGE_HEAD", "--git-path", "CHERRY_PICK_HEAD", "--git-path", "REVERT_HEAD"];
    git(root, &args, None, QUICK)
        .is_ok_and(|o| o.ok && text(&o.stdout).lines().any(|p| !p.is_empty() && root.join(p).exists()))
}

/// With `--replace` puts the files as they are on disk into the index (a file may take the place
/// of a folder) and removes missing ones; with `--force-remove` takes them out, whatever is on
/// disk. Unlike `git add` this accepts a file gone from both (deleted or renamed by a merge).
fn update_index(root: &Path, how: &str, paths: &[String]) -> Result<(), String> {
    if paths.is_empty() {
        return Ok(());
    }
    let list: String = paths.iter().map(|p| format!("{}\0", p.trim_end_matches('/'))).collect();
    let args = ["update-index", "--add", "--remove", how, "-z", "--stdin"];
    let out = git(root, &args, Some(list.into_bytes()), SLOW)?;
    if out.ok { Ok(()) } else { Err(out.failure(format!("Commit fehlgeschlagen: {}", out.reason()))) }
}

/// The file still holds a conflict as git writes it: a `<<<<<<<` line and a `>>>>>>>` line.
/// Links and other non-files are not read.
fn has_conflict_markers(path: &Path) -> bool {
    let Ok(m) = std::fs::symlink_metadata(path) else { return false };
    if !m.is_file() {
        return false;
    }
    let mut b = Vec::new();
    if std::fs::File::open(path).and_then(|f| f.take(myde_core::fileio::MAX_EDITABLE).read_to_end(&mut b)).is_err() {
        return false;
    }
    let line = |l: &[u8], mark: &[u8]| l.starts_with(mark) && l.get(7).is_none_or(|c| matches!(c, b' ' | b'\r'));
    let lines = || b.split(|&c| c == b'\n');
    lines().any(|l| line(l, b"<<<<<<<")) && lines().any(|l| line(l, b">>>>>>>"))
}

/// Runs the `git commit` in `args`. Ok: status text.
fn finish_commit(root: &Path, args: &[&str], input: Option<Vec<u8>>, msg: &str) -> Result<String, String> {
    let out = git(root, args, input, LONG)?;
    if !out.ok {
        return Err(out.failure(format!("Commit fehlgeschlagen: {}", commit_reason(root, &out))));
    }
    let sha = git(root, &["rev-parse", "--short", "HEAD"], None, QUICK).map(|o| text(&o.stdout)).unwrap_or_default();
    let subject = msg.lines().next().unwrap_or("");
    Ok(format!("Commit {}: {subject}", sha.trim()))
}

/// Why a commit failed, with the way out where git's own line does not name it.
fn commit_reason(root: &Path, out: &Out) -> String {
    let known = |who: &str| git(root, &["var", who], None, QUICK).is_ok_and(|o| o.ok);
    if !known("GIT_AUTHOR_IDENT") || !known("GIT_COMMITTER_IDENT") {
        return "Name oder E-Mail fehlt – im Terminal: git config --global user.name \"…\" und user.email \"…\"".into();
    }
    // gpg's status lines are the same in every language.
    if out.stderr.contains("[GNUPG:] PINENTRY_LAUNCHED") {
        return "gpg braucht das Passwort – einmal im Terminal signieren (echo | gpg -s), dann erneut".into();
    }
    if out.stderr.contains("[GNUPG:]") {
        if let Some(l) = out.stderr.lines().rfind(|l| l.starts_with("gpg: ")) {
            return l.to_string();
        }
    }
    // Hooks write to stderr; git itself prints the status to stdout when nothing is left to
    // commit (and `U<tab>name` for unmerged files, with an error).
    if !out.stdout.is_empty() && !out.stdout.starts_with(b"U\t") {
        return "nichts zu committen – die angehakten Dateien sind wie im letzten Commit".into();
    }
    out.reason()
}

/// `git push`; without an upstream `git push -u origin HEAD` when `origin` exists.
pub fn push_branch(root: &Path) -> Result<String, String> {
    if !git(root, &["symbolic-ref", "-q", "HEAD"], None, QUICK)?.ok {
        return Err("Push: kein Zweig ausgecheckt (HEAD zeigt direkt auf einen Commit)".into());
    }
    let upstream = git(root, &["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}"], None, QUICK)?;
    let args: &[&str] = if upstream.ok {
        &["push"]
    } else if git(root, &["remote", "get-url", "origin"], None, QUICK)?.ok {
        &["push", "-u", "origin", "HEAD"]
    } else {
        return Err("Push: kein Upstream und kein Remote „origin“".into());
    };
    let out = git(root, args, None, LONG)?;
    if !out.ok {
        let why = out.reason();
        let pull = if why.contains("(fetch first)") { " – erst im Terminal git pull" } else { "" };
        return Err(out.failure(format!("Push fehlgeschlagen: {why}{pull}")));
    }
    Ok("Push erfolgreich".into())
}

/// A tab's `HEAD` text, for tests.
#[doc(hidden)]
pub fn base_of(dv: &DocView) -> Option<&str> {
    dv.git.base.as_deref()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unreadable_settings_are_not_trusted() {
        let out = |ok, stdout: &[u8], stderr: &str| Out { ok, stdout: stdout.to_vec(), stderr: stderr.into() };
        let old = trusted(&out(false, b"", "error: unknown option `show-scope'"));
        assert!(old.unwrap_err().contains("nicht lesbar"));
        assert!(trusted(&out(true, b"local\0core.bare\nfalse\0", "")).is_ok());
        assert!(trusted(&out(true, b"local\0core.fsmonitor\n./x\0", "")).unwrap_err().contains("core.fsmonitor"));
    }

    #[test]
    fn annotation_labels_are_built_once_per_document_version() {
        let commit =
            |sha: &str, author: &str| parse::Commit { sha: sha.into(), author: author.into(), ..Default::default() };
        let b = Blame {
            commits: vec![commit("a", "Ann"), commit("b", "Bernhard Langname")],
            lines: vec![Some(0), Some(1)],
        };
        let mut doc = Document::new(PathBuf::from("/x.c"), "eins\nzwei\n");
        let mut a = Annotations::new(doc.rope().to_string(), &b);
        let (first, width) = a.shown(&doc);
        assert_eq!(&first[..2], [b.commits[0].label(), b.commits[1].label()]);
        assert_eq!(width, myde_tui::editor::blame_width(&first));
        assert!(Arc::ptr_eq(&first, &a.shown(&doc).0), "the same version shares its labels");
        // A new first line has no annotation; the others move down with their labels.
        let edit = Edit::new(
            Transaction::new(doc.rope(), vec![Change { from: 0, to: 0, text: "neu\n".into() }]),
            Selections::caret(0),
        );
        doc.apply(edit).unwrap();
        let (moved, _) = a.shown(&doc);
        assert_eq!(&moved[..3], [String::new(), first[0].clone(), first[1].clone()]);
    }

    #[test]
    fn the_telling_error_line_is_shown() {
        let push = "To example.org:x.git\n ! [rejected]        main -> main (fetch first)\nerror: failed to push some refs\nhint: Updates were rejected\n";
        assert_eq!(reason(push), "! [rejected]        main -> main (fetch first)");
        assert_eq!(reason("Fehler\nfatal: kein Repo\n"), "fatal: kein Repo");
        assert_eq!(reason("hint: x\nnothing to commit\n"), "nothing to commit");
        assert_eq!(reason(""), "git meldet einen Fehler");
    }
}

#[cfg(test)]
mod qa_tests {
    use super::*;

    #[test]
    fn annotations_with_fewer_lines_than_the_text_do_not_panic() {
        // git's output need not match line for line (a textconv driver, output cut off).
        let commit = parse::Commit { sha: "a".into(), author: "Ann".into(), ..Default::default() };
        let b = Blame { commits: vec![commit], lines: vec![Some(0)] };
        let doc = Document::new(PathBuf::from("/x.c"), "eins\nzwei\ndrei\n");
        let mut a = Annotations::new(doc.rope().to_string(), &b);
        let (labels, _) = a.shown(&doc);
        assert_eq!(labels.len(), 3);
        assert!(!labels[0].is_empty() && labels[1].is_empty() && labels[2].is_empty());
    }

    #[test]
    fn a_file_is_decoded_like_the_editor_does() {
        assert_eq!(file_text(b"Gr\xf6\xdfe\r\nx\n".to_vec()), "Größe\nx\n");
        assert_eq!(file_text("Größe\r\n".as_bytes().to_vec()), "Größe\n");
    }

    #[test]
    fn conflict_markers_are_found_only_as_git_writes_them() {
        let d = std::env::temp_dir().join(format!("myde-qa-markers-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("a.c");
        std::fs::write(&f, "<<<<<<< HEAD\nint a;\n=======\nint b;\n>>>>>>> other\n").unwrap();
        assert!(has_conflict_markers(&f));
        std::fs::write(&f, "<<<<<<< HEAD\r\nint a;\r\n=======\r\n>>>>>>>\r\n").unwrap();
        assert!(has_conflict_markers(&f));
        std::fs::write(&f, "x <<<<<<< y\n/* >>>>>>>> */\nstd::cout << a;\n").unwrap();
        assert!(!has_conflict_markers(&f));
        assert!(!has_conflict_markers(&d.join("fehlt.c")));
        let _ = std::fs::remove_dir_all(&d);
    }
}

#[cfg(test)]
mod qa2_tests {
    use super::*;

    #[test]
    fn a_german_git_is_understood() {
        let push = "To /srv/b.git\n ! [rejected]        main -> main (fetch first)\nFehler: Fehler beim Versenden einiger Referenzen nach '/srv/b.git'\nHinweis: Aktualisierungen\n";
        assert_eq!(reason(push), "! [rejected]        main -> main (fetch first)");
        assert_eq!(reason("Hinweis: x\nWarnung: y\nText\nSchwerwiegend: kaputt\n"), "Schwerwiegend: kaputt");
    }

    #[test]
    fn what_ssh_or_a_hook_wrote_is_the_cause_of_a_failed_push() {
        for end in [
            "fatal: Could not read from remote repository.\n\nPlease make sure you have the correct access rights\n",
            "Schwerwiegend: Konnte nicht vom Remote-Repository lesen.\n\nBitte stellen Sie sicher\n",
        ] {
            let e = format!("git@example.org: Permission denied (publickey).\n{end}");
            assert_eq!(reason(&e), "git@example.org: Permission denied (publickey).");
        }
        assert_eq!(reason("3 Tests rot\nerror: failed to push some refs to 'x'\n"), "3 Tests rot");
        assert_eq!(reason("error: failed to push some refs to 'x'\n"), "error: failed to push some refs to 'x'");
    }

    #[test]
    fn a_repository_of_another_user_is_named_as_such() {
        let e = no_repo(
            "fatal: detected dubious ownership in repository at '/x'\n\tgit config --global --add safe.directory /x\n",
        );
        assert!(e.starts_with("Git aus") && e.contains("safe.directory"), "{e}");
        assert_eq!(no_repo("fatal: not a git repository"), "Kein Git-Repository");
    }
}
