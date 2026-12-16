//! Language servers (Spec 11.2): one server per command, started when a file of one of its
//! languages is open (clangd for C and C++, rust-analyzer for Rust, …). `Lsp` is the pool the app
//! talks to; requests go to the server of the file they name.

use crate::docview::DocView;
use crate::lspfiles::{RustProjects, Watch};
use myde_core::Lang;
use myde_core::textpos::Enc;
use myde_lsp::protocol::{initialize_params, path_to_uri, semantic_legend, uri_to_path};
use myde_lsp::serde_json::{Value, json};
use myde_lsp::{LspClient, LspEvent};
use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

pub type Waker = Arc<dyn Fn() + Send + Sync>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LspState {
    Off,
    Disabled,
    Starting,
    Ready,
    Restarting(Instant),
    Missing,
    /// Crashed again and again soon after starting: not restarted any more.
    Crashed,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Pending {
    Initialize,
    Completion,
    Signature,
    /// Caret place and version at request time; a late answer for another place is dropped.
    Hover {
        word: String,
        doc: PathBuf,
        head: usize,
        version: u64,
        /// Title of the number inspector's popup opened with it: the hover goes below that.
        inspected: Option<String>,
    },
    Definition {
        from: (PathBuf, usize),
    },
    TypeDefinition {
        from: (PathBuf, usize),
    },
    /// `workspace/executeCommand`; edits arrive as `workspace/applyEdit`.
    Command,
    References {
        word: String,
        from: (PathBuf, usize),
    },
    PrepareRename {
        word: String,
        from: (PathBuf, usize),
    },
    /// References for an in-place rename of `old`, asked at `from` in document `version`.
    InplaceRename {
        old: String,
        from: (PathBuf, usize),
        version: u64,
        /// C++: the references, while clangd's own rename is asked for further places.
        refs: Option<Value>,
    },
    /// Versions of all open documents when the rename was sent; any change makes the answer stale.
    /// Closed files: the stamps of those handed to the server, and the send time for the others.
    Rename {
        versions: Vec<(PathBuf, u64)>,
        stamps: Vec<(PathBuf, Stamp)>,
        sent: std::time::SystemTime,
    },
    CodeActions {
        from: (PathBuf, usize),
        version: u64,
    },
    /// Fixes for the unused includes of `doc` (Optimize Imports), asked in document `version`.
    Imports {
        doc: PathBuf,
        version: u64,
        count: usize,
    },
    /// Parameter name hints of `doc` in document `version`.
    Inlays {
        doc: PathBuf,
        version: u64,
    },
    /// One question before the Change Signature dialog.
    ChangeSig(Box<crate::signature::SigFlow>),
    /// One question of an Extract Function.
    ExtractFn(Box<crate::extract::ExtractFn>),
    /// `documentHighlight` for Inline Variable at `head`.
    Inline {
        doc: PathBuf,
        version: u64,
        head: usize,
    },
    /// The syntax tree of the function body for an Inline Variable.
    InlineAst(Box<crate::inline::Plan>),
    /// One of the three questions of a Safe Delete.
    SafeDelete(Box<crate::safedelete::SafeDelete>),
    /// `documentHighlight` at `head`; `pin`: Ctrl+Shift+F7.
    Highlight {
        doc: PathBuf,
        version: u64,
        head: usize,
        pin: bool,
    },
    /// Hover for Expression Type at `from` in document `version`.
    TypeInfo {
        from: (PathBuf, usize),
        version: u64,
    },
    /// `prepareCallHierarchy` at `from`.
    PrepareCalls {
        from: (PathBuf, usize),
    },
    /// Children of the call tree entry `item` (tree `generation`).
    Calls {
        incoming: bool,
        item: myde_lsp::serde_json::Value,
        generation: u64,
    },
    /// Code actions for Introduce Variable on the selection starting at `from`.
    Extract {
        from: (PathBuf, usize),
        version: u64,
    },
    Semantic {
        doc: PathBuf,
        version: u64,
    },
    SelectionRange {
        doc: PathBuf,
        version: u64,
        pos: usize,
    },
    /// A closed file was shown to clangd; its answer means the file is in clangd's index.
    ReadFile(PathBuf),
    /// `textDocument/documentSymbol` for Ctrl+F12, asked in document `version`.
    Structure {
        doc: PathBuf,
        version: u64,
    },
}

const STALL: Duration = Duration::from_secs(20);
/// An answer this late is no use any more: the request is forgotten (a server that talks but
/// never answers must not fill memory).
const FORGET: Duration = Duration::from_secs(600);
/// A server ready this long counts as stable: its earlier crashes are forgiven.
const STABLE: Duration = Duration::from_secs(60);
/// Crashes in a row without a stable phase before the server is given up.
const MAX_CRASHES: u32 = 5;

pub use crate::docview::lsp_doc;

/// When and how big a file was when the server read it.
pub type Stamp = (Option<std::time::SystemTime>, u64);

/// One server process (restarted on crashes) and the documents it knows.
struct Server {
    /// The server answers `textDocument/inlayHint` (Spec 13.5).
    inlays: bool,
    /// The server answers `textDocument/typeDefinition` (Ctrl+Shift+B).
    type_definition: bool,
    /// `renameProvider: true` without `prepareProvider` (pylsp): `prepareRename` is unknown there.
    no_prepare_rename: bool,
    /// Shown beside the name while ready: rust-analyzer without the standard library's sources.
    note: Arc<OnceLock<&'static str>>,
    /// What is wrong with a configured path (state `Missing`).
    fault: Option<String>,
    rust: RustProjects,
    watch: Watch,
    /// Languages (ids) this server's command is configured for.
    langs: Vec<&'static str>,
    /// How the server counts characters (from `initialize`).
    enc: Enc,
    state: LspState,
    /// Semantic token type and modifier names announced by the server.
    legend: (Vec<String>, Vec<String>),
    client: Option<LspClient>,
    cmd: Vec<String>,
    root: PathBuf,
    generation: u64,
    pending: HashMap<u64, (Pending, Instant)>,
    synced: HashMap<PathBuf, u64>,
    /// Folders opened through a symlink: (real path, path in the tabs). clangd answers with real
    /// paths; taken as they are, the same file would open twice and be edited twice.
    links: Vec<(PathBuf, PathBuf)>,
    /// Closed files clangd was shown (`read_files`).
    read: HashMap<PathBuf, Stamp>,
    /// Questions (id, method, params) that wait until clangd has read them.
    held: Vec<(u64, String, Value)>,
    /// Crashes since the server was last stable.
    restarts: u32,
    /// Last stderr line of the process that ended (shown when it is given up).
    reason: Option<String>,
    ready_since: Option<Instant>,
    last_rx: Instant,
    tx: Sender<(u64, LspEvent)>,
    rx: Receiver<(u64, LspEvent)>,
    waker: Arc<OnceLock<Waker>>,
}

impl Server {
    fn new(cmd: Vec<String>, langs: Vec<&'static str>, root: PathBuf, waker: Arc<OnceLock<Waker>>) -> Self {
        let (tx, rx) = mpsc::channel();
        let state = if cmd.is_empty() { LspState::Disabled } else { LspState::Off };
        Self {
            langs,
            enc: Enc::Utf32,
            state,
            legend: (Vec::new(), Vec::new()),
            inlays: false,
            type_definition: false,
            no_prepare_rename: false,
            note: Arc::default(),
            fault: None,
            rust: RustProjects::default(),
            watch: Watch::default(),
            client: None,
            cmd,
            root,
            generation: 0,
            pending: HashMap::new(),
            synced: HashMap::new(),
            links: Vec::new(),
            read: HashMap::new(),
            held: Vec::new(),
            restarts: 0,
            reason: None,
            ready_since: None,
            last_rx: Instant::now(),
            tx,
            rx,
            waker,
        }
    }

    /// One of this server's documents.
    fn owns(&self, dv: &DocView) -> bool {
        lsp_doc(dv) && self.langs.contains(&dv.doc.lang.id)
    }

    fn is_ready(&self) -> bool {
        self.state == LspState::Ready
    }

    /// Starts the server again on the next tick (e.g. after compile_flags.txt appeared).
    fn restart(&mut self) {
        if matches!(self.state, LspState::Disabled | LspState::Missing) {
            return;
        }
        // Asked for explicitly: a server given up gets another chance.
        if self.state == LspState::Crashed {
            self.restarts = 0;
        }
        self.ready_since = None;
        self.stop();
        self.pending.clear();
        self.synced.clear();
        self.state = LspState::Off;
    }

    /// Drops the server process. Its last events (the `Exited` of the kill) belong to an old
    /// generation then: they must not count as a crash of the next process.
    fn stop(&mut self) {
        self.client = None;
        self.read.clear();
        self.held.clear();
        self.generation += 1;
    }

    /// The command is the program `name` (also by its path).
    fn is(&self, name: &str) -> bool {
        self.cmd.first().is_some_and(|c| c.rsplit('/').next() == Some(name))
    }

    fn ensure_started(&mut self, docs: &[DocView]) {
        if self.is("rust-analyzer") {
            let mine: Vec<&DocView> = docs.iter().filter(|d| self.owns(d)).collect();
            let mut new = false;
            for dv in mine {
                new |= self.rust.add(&self.root, &dv.doc.path);
            }
            if new && matches!(self.state, LspState::Starting | LspState::Ready) {
                self.restart();
            }
        }
        if self.state == LspState::Off && docs.iter().any(|d| self.owns(d)) {
            self.start();
        }
    }

    fn start(&mut self) {
        // Without them it sees nothing inside `println!` & co.: usages there are missing, a
        // rename leaves them behind (Debian: apt install rust-src).
        // In a thread: a rustup proxy first downloads the toolchain the project asks for.
        if self.is("rust-analyzer") {
            self.note = Arc::default();
            let (note, root) = (Arc::clone(&self.note), self.root.clone());
            std::thread::spawn(move || {
                if rust_std_missing(&root) {
                    let _ = note.set("ohne rust-src");
                }
            });
        }
        self.watch = Watch::default();
        self.generation += 1;
        self.learn_link(&self.root.clone());
        let generation = self.generation;
        let tx = self.tx.clone();
        let waker = Arc::clone(&self.waker);
        let sink = move |ev: LspEvent| {
            let _ = tx.send((generation, ev));
            if let Some(w) = waker.get() {
                w();
            }
        };
        match LspClient::spawn(&self.cmd, &self.root, sink) {
            Ok(mut c) => {
                let mut params = initialize_params(&self.root);
                if let Some(opts) = init_options(&self.cmd, &self.root).or_else(|| self.rust.options(&self.root)) {
                    params["initializationOptions"] = opts;
                }
                let id = c.request("initialize", params);
                self.pending.insert(id, (Pending::Initialize, Instant::now()));
                self.client = Some(c);
                self.state = LspState::Starting;
                self.last_rx = Instant::now();
            }
            Err(e) if matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::PermissionDenied) => {
                self.state = LspState::Missing;
                let path = self.cmd.first().filter(|c| c.contains('/'));
                self.fault = match (path, e.kind()) {
                    (Some(p), io::ErrorKind::NotFound) => Some(format!("{p} gibt es nicht")),
                    (Some(p), _) => Some(format!("{p} ist nicht ausführbar")),
                    _ => None,
                };
            }
            Err(e) => {
                self.reason = Some(e.to_string());
                self.schedule_restart(Instant::now());
            }
        }
    }

    fn schedule_restart(&mut self, now: Instant) {
        let tail = self.client.as_ref().map(LspClient::stderr_tail).unwrap_or_default();
        self.stop();
        self.pending.clear();
        self.synced.clear();
        if let Some(last) = tail.last() {
            self.reason = Some(last.clone());
        }
        // A rustup proxy without its component ("rust-analyzer" installed by rustup, but not
        // `rustup component add rust-analyzer`): no crash, the program is missing.
        if tail.iter().any(|l| myde_core::paths::rustup_missing(l)) {
            self.state = LspState::Missing;
            return;
        }
        self.forgive(now);
        self.ready_since = None;
        self.restarts += 1;
        if self.restarts >= MAX_CRASHES {
            self.state = LspState::Crashed;
            return;
        }
        let secs = (1u64 << self.restarts.min(5)).min(30);
        self.state = LspState::Restarting(now + Duration::from_secs(secs));
    }

    /// Resets the crash count once the server has been ready for `STABLE`.
    fn forgive(&mut self, now: Instant) {
        if self.ready_since.is_some_and(|t| now.saturating_duration_since(t) >= STABLE) {
            self.restarts = 0;
        }
    }

    /// Next event of the current server process; events of replaced processes are dropped.
    fn poll(&mut self) -> Option<LspEvent> {
        loop {
            let (generation, ev) = self.rx.try_recv().ok()?;
            if generation == self.generation {
                self.last_rx = Instant::now();
                return Some(ev);
            }
        }
    }

    /// Protocol housekeeping. Returns responses the app has to act on.
    fn handle(&mut self, ev: LspEvent, docs: &[DocView]) -> Option<(u64, Pending, Result<Value, String>)> {
        match ev {
            LspEvent::Response { id, mut result } => {
                let (p, _) = self.pending.remove(&id)?;
                if let Pending::ReadFile(path) = &p {
                    self.file_read(path);
                    return None;
                }
                if let Ok(v) = &mut result {
                    self.tab_uris(v);
                }
                if p != Pending::Initialize {
                    return Some((id, p, result));
                }
                match &result {
                    Ok(v) => {
                        self.legend = semantic_legend(v);
                        let hints = &v["capabilities"]["inlayHintProvider"];
                        self.inlays = !hints.is_null() && hints != &json!(false);
                        let types = &v["capabilities"]["typeDefinitionProvider"];
                        self.type_definition = !types.is_null() && types != &json!(false);
                        self.no_prepare_rename = v["capabilities"]["renameProvider"] == json!(true);
                        let enc = v["capabilities"]["positionEncoding"].as_str();
                        // pylsp names none (UTF-16 then), but counts Python's characters.
                        self.enc = if enc.is_none() && self.is("pylsp") { Enc::Utf32 } else { Enc::from_name(enc) };
                    }
                    Err(e) => {
                        // Refused to start (typescript-language-server without TypeScript): the
                        // reason is in the answer, not on stderr.
                        self.reason = Some(e.clone());
                        self.schedule_restart(Instant::now());
                        return None;
                    }
                }
                if let Some(c) = &self.client {
                    c.notify("initialized", json!({}));
                }
                self.state = LspState::Ready;
                self.reason = None;
                self.ready_since = Some(Instant::now());
                self.sync(docs);
                None
            }
            LspEvent::Request { id, method, params } => {
                let result = if method == "workspace/configuration" {
                    Value::Array(vec![Value::Null; params["items"].as_array().map_or(0, Vec::len)])
                } else {
                    Value::Null
                };
                if let Some(c) = &self.client {
                    c.respond(id, result);
                }
                None
            }
            LspEvent::Exited => {
                self.schedule_restart(Instant::now());
                None
            }
            LspEvent::Notification { .. } => None,
        }
    }

    fn request(&mut self, method: &str, params: Value, kind: Pending) -> Option<u64> {
        if !self.is_ready() {
            return None;
        }
        let id = self.client.as_mut()?.request(method, params);
        self.pending.insert(id, (kind, Instant::now()));
        Some(id)
    }

    fn notify(&self, method: &str, params: Value) {
        if let Some(c) = &self.client {
            c.notify(method, params);
        }
    }

    /// Answers a request the server sent.
    fn respond(&self, id: Value, result: Value) {
        if let Some(c) = &self.client {
            c.respond(id, result);
        }
    }

    /// `path` was written to disk: servers that check on save (rust-analyzer runs `cargo check`,
    /// clangd rebuilds files including it) look again. Only for a document this server knows.
    fn saved(&self, path: &Path) {
        if self.is_ready() && self.synced.contains_key(path) {
            self.notify("textDocument/didSave", json!({"textDocument": {"uri": path_to_uri(path)}}));
        }
    }

    /// Sends opened, changed and closed documents of this server's languages (full text).
    fn sync(&mut self, docs: &[DocView]) {
        if !self.is_ready() {
            return;
        }
        let mine: Vec<&DocView> = docs.iter().filter(|d| self.owns(d)).collect();
        for dv in &mine {
            if let Some(dir) = dv.doc.path.parent().filter(|_| !self.synced.contains_key(&dv.doc.path)) {
                self.learn_link(dir);
            }
        }
        let Some(c) = &self.client else { return };
        let mut open = Vec::new();
        for dv in mine {
            let path = dv.doc.path.clone();
            let v = dv.doc.version();
            let uri = path_to_uri(&path);
            match self.synced.get(&path) {
                None => self.did_open(&path, language_id(&path, dv.doc.lang), v, dv.doc.rope().to_string()),
                Some(&old) if old != v => c.notify(
                    "textDocument/didChange",
                    json!({"textDocument": {"uri": uri, "version": v}, "contentChanges": [{"text": dv.doc.rope().to_string()}]}),
                ),
                _ => {}
            }
            self.synced.insert(path.clone(), v);
            open.push(path);
        }
        let closed: Vec<PathBuf> = self.synced.keys().filter(|p| !open.contains(p)).cloned().collect();
        for p in closed {
            c.notify("textDocument/didClose", json!({"textDocument": {"uri": path_to_uri(&p)}}));
            self.synced.remove(&p);
            // clangd keeps what it knew: a later change on disk has to be shown to it.
            self.read.insert(p, (None, u64::MAX));
        }
    }

    fn did_open(&self, path: &Path, lang: &str, version: u64, text: String) {
        let uri = path_to_uri(path);
        // clangd takes a lone `.h` for Objective-C++: false errors, and the functions declared
        // there are others than those of the C files (a rename would leave the header behind).
        // A name `[files] associations` made C or C++ (`*.inc`): clangd goes by the extension and
        // would find no compile job at all.
        let mode = if !self.is_clangd() {
            None
        } else if is_lone_c_header(path) {
            Some("-xc-header")
        } else {
            foreign_c_name(path, lang)
        };
        if let Some(mode) = mode {
            let shown = path.to_string_lossy();
            let dir = path.parent().unwrap_or(&self.root).to_string_lossy();
            let cmd = json!({"workingDirectory": dir, "compilationCommand": ["clang", mode, shown]});
            let changes = json!({"compilationDatabaseChanges": {shown: cmd}});
            self.notify("workspace/didChangeConfiguration", json!({"settings": changes}));
        }
        self.notify(
            "textDocument/didOpen",
            json!({"textDocument": {"uri": uri, "languageId": lang, "version": version, "text": text}}),
        );
    }

    fn is_clangd(&self) -> bool {
        self.cmd.first().is_some_and(|c| c.rsplit('/').next().is_some_and(|n| n.starts_with("clangd")))
    }

    /// Shows clangd closed files for a moment: without a compile_commands.json it knows only what
    /// was open once, and keeps that. Questions of `request_held` wait until it is done.
    fn read_files(&mut self, files: Vec<(PathBuf, String, Stamp)>) {
        for (path, text, stamp) in files {
            if !self.is_ready() || self.synced.contains_key(&path) {
                continue;
            }
            self.did_open(&path, language_id(&path, Lang::from_path(&path)), 0, text);
            let params = json!({"textDocument": {"uri": path_to_uri(&path)}});
            self.request("textDocument/documentSymbol", params, Pending::ReadFile(path.clone()));
            self.read.insert(path, stamp);
        }
    }

    /// clangd has read `path`: closed again unless it became a tab; after the last one the held
    /// questions go out.
    fn file_read(&mut self, path: &Path) {
        if !self.synced.contains_key(path) {
            self.notify("textDocument/didClose", json!({"textDocument": {"uri": path_to_uri(path)}}));
        }
        if self.reading() {
            return;
        }
        for (id, method, params) in std::mem::take(&mut self.held) {
            if let Some(c) = self.client.as_ref().filter(|_| self.pending.contains_key(&id)) {
                c.send_request(id, &method, params);
            }
        }
    }

    fn reading(&self) -> bool {
        self.pending.values().any(|(p, _)| matches!(p, Pending::ReadFile(_)))
    }

    /// Like `request`, but after the files clangd is still reading.
    fn request_held(&mut self, method: &str, params: Value, kind: Pending) -> Option<u64> {
        if !self.is_ready() || !self.reading() {
            return self.request(method, params, kind);
        }
        let id = self.client.as_mut()?.reserve_id();
        self.pending.insert(id, (kind, Instant::now()));
        self.held.push((id, method.to_string(), params));
        Some(id)
    }

    /// Remembers `dir` if it is reached through a symlink.
    fn learn_link(&mut self, dir: &Path) {
        let Ok(real) = std::fs::canonicalize(dir) else { return };
        if real != dir && !self.links.iter().any(|l| l.0 == real) {
            self.links.push((real, dir.to_path_buf()));
            // The longest real path first: it fits best.
            self.links.sort_by_key(|l| std::cmp::Reverse(l.0.as_os_str().len()));
        }
    }

    /// Names every file in `v` as the tabs do (see `links`).
    pub fn tab_uris(&self, v: &mut Value) {
        if self.links.is_empty() {
            return;
        }
        match v {
            Value::String(s) => {
                if let Some(uri) = self.tab_uri(s) {
                    *s = uri;
                }
            }
            Value::Array(list) => {
                list.iter_mut().for_each(|x| self.tab_uris(x));
                drop_repeated(list);
            }
            Value::Object(map) => {
                map.values_mut().for_each(|x| self.tab_uris(x));
                // `changes` of a WorkspaceEdit: the files are the keys.
                let renamed: Vec<(String, String)> =
                    map.keys().filter_map(|k| Some((k.clone(), self.tab_uri(k)?))).collect();
                for (old, new) in renamed {
                    match (map.remove(&old), map.get_mut(&new)) {
                        (Some(Value::Array(more)), Some(Value::Array(list))) => {
                            list.extend(more);
                            drop_repeated(list);
                        }
                        (Some(x), _) => drop(map.insert(new, x)),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }

    fn tab_uri(&self, uri: &str) -> Option<String> {
        let path = uri.starts_with("file:").then(|| uri_to_path(uri)).flatten()?;
        if self.synced.contains_key(&path) {
            return None;
        }
        self.links.iter().find_map(|(real, shown)| Some(path_to_uri(&shown.join(path.strip_prefix(real).ok()?))))
    }

    fn tick(&mut self, now: Instant) {
        match self.state {
            LspState::Restarting(at) if now >= at => self.start(),
            LspState::Starting | LspState::Ready => {
                self.forgive(now);
                self.pending.retain(|_, (_, t)| now.saturating_duration_since(*t) < FORGET);
                let waiting = self.pending.values().any(|(_, t)| now.saturating_duration_since(*t) > STALL);
                let silent = now.saturating_duration_since(self.last_rx) > STALL;
                let dead = self.client.as_ref().is_some_and(|c| !c.is_alive());
                if (waiting && silent) || dead {
                    self.schedule_restart(now);
                } else if self.is_ready() && self.is("gopls") {
                    let changes = self.watch.tick(&self.root, now);
                    if !changes.is_empty() {
                        self.notify("workspace/didChangeWatchedFiles", json!({"changes": changes}));
                    }
                }
            }
            _ => {}
        }
    }

    /// Status bar text: name of the program and its state.
    fn label(&self) -> Option<String> {
        let name = self.cmd.first().map_or("", |c| c.rsplit('/').next().unwrap_or(c));
        match self.state {
            LspState::Off | LspState::Disabled => None,
            LspState::Starting => Some(format!("{name} startet…")),
            LspState::Ready => Some(match self.note.get() {
                Some(n) => format!("{name} {n}"),
                None => name.to_string(),
            }),
            LspState::Restarting(_) => Some(format!("{name} startet neu…")),
            // Without clangd, gcc checks C files (Spec 15.2).
            LspState::Missing if name == "clangd" => Some("ohne clangd: Fehler von gcc".to_string()),
            LspState::Missing if self.fault.is_some() => self.fault.clone(),
            LspState::Missing => Some(format!("{name} fehlt ({})", install_hint(name))),
            // The action first: the status bar cuts long labels at the end.
            LspState::Crashed => Some(match &self.reason {
                Some(why) => format!("{name} abgestürzt (Sprachserver neu starten): {why}"),
                None => format!("{name} abgestürzt (Sprachserver neu starten)"),
            }),
        }
    }
}

/// The language as the protocol names it: JSX is a language of its own there (as `typescript`
/// every tag would be an error).
fn language_id(path: &Path, lang: Lang) -> &'static str {
    match path.extension().and_then(|e| e.to_str()) {
        Some("tsx") => "typescriptreact",
        Some("jsx") => "javascriptreact",
        _ => lang.id,
    }
}

/// clangd lists a file it knows under two paths twice: entries that became equal stay once. Only
/// objects; numbers repeat (semantic tokens).
fn drop_repeated(list: &mut Vec<Value>) {
    let mut seen = std::collections::HashSet::new();
    list.retain(|x| !x.is_object() || seen.insert(x.to_string()));
}

/// clangd's `-x` for a C or C++ file whose extension clangd does not read as one (the language
/// came from `[files] associations`); `None` for every built-in name.
fn foreign_c_name(path: &Path, lang: &str) -> Option<&'static str> {
    let mode = match lang {
        "c" => "-xc",
        "cpp" => "-xc++",
        _ => return None,
    };
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    let native = ["c", "h", "cpp", "cc", "cxx", "c++", "hpp", "hh", "hxx", "ipp", "tpp", "C", "H", "inl"];
    (!native.contains(&ext)).then_some(mode)
}

/// A `.h` file no compile database speaks for, beside C files and no C++ ones.
fn is_lone_c_header(path: &Path) -> bool {
    let databases = ["compile_flags.txt", "compile_commands.json", "build/compile_commands.json"];
    if path.extension().is_none_or(|e| e != "h")
        || path.ancestors().skip(1).any(|d| databases.iter().any(|f| d.join(f).exists()))
    {
        return false;
    }
    let Some(entries) = path.parent().and_then(|d| std::fs::read_dir(d).ok()) else { return false };
    let (mut c, mut cpp) = (false, false);
    for p in entries.flatten().map(|e| e.path()) {
        let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("");
        c |= ext == "c";
        cpp |= matches!(ext, "cpp" | "cc" | "cxx" | "hpp" | "hh" | "hxx");
    }
    c && !cpp
}

/// `initializationOptions` a server needs from us. typescript-language-server finds TypeScript
/// only in the project's `node_modules`; a global one (npm -g beside the server, Debian's
/// node-typescript) is named as `tsserver.path`.
fn init_options(cmd: &[String], root: &Path) -> Option<Value> {
    let prog = cmd.first()?;
    // TypeScript 7 in the project has no tsserver.js: the server would refuse to start with it.
    let own = root.join("node_modules/typescript/lib/tsserver.js");
    if prog.rsplit('/').next() != Some("typescript-language-server") || own.is_file() {
        return None;
    }
    // Every `tsc` in PATH: TypeScript 7 (npm's newest) has no tsserver.js and may hide Debian's.
    let progs = std::iter::once(PathBuf::from(prog)).chain(on_path_all("tsc"));
    let found = progs.filter_map(|p| tsserver_near(&p)).next();
    let path = found.or_else(|| Some(PathBuf::from(DEBIAN_TSSERVER)).filter(|p| p.is_file()))?;
    Some(json!({"tsserver": {"path": path.to_string_lossy()}}))
}

/// The toolchain of `dir` has no sources of the standard library (`rustc --print sysroot`, then
/// `lib/rustlib/src/rust/library`). False when that cannot be told (no rustc).
pub fn rust_std_missing(dir: &Path) -> bool {
    let out = std::process::Command::new("rustc")
        .args(["--print", "sysroot"])
        .current_dir(dir)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output();
    match out {
        Ok(o) if o.status.success() => {
            let root = String::from_utf8_lossy(&o.stdout).trim().to_string();
            !Path::new(&root).join("lib/rustlib/src/rust/library").is_dir()
        }
        _ => false,
    }
}

/// Debian's node-typescript.
const DEBIAN_TSSERVER: &str = "/usr/share/nodejs/typescript/lib/tsserver.js";

/// Every `name` in PATH, in order.
fn on_path_all(name: &str) -> Vec<PathBuf> {
    let Some(path) = std::env::var_os("PATH") else { return Vec::new() };
    std::env::split_paths(&path).map(|d| d.join(name)).filter(|p| p.is_file()).collect()
}

/// `typescript/lib/tsserver.js` beside or above the real file of `prog` (an npm `node_modules`
/// folder, or the `typescript` package itself).
fn tsserver_near(prog: &Path) -> Option<PathBuf> {
    let prog = if prog.is_absolute() { prog.to_path_buf() } else { which(prog)? };
    let real = std::fs::canonicalize(prog).ok()?;
    real.ancestors().skip(1).find_map(|d| {
        [d.join("typescript/lib/tsserver.js"), d.join("lib/tsserver.js")]
            .into_iter()
            .find(|f| f.is_file() && f.ancestors().nth(2).is_some_and(|t| t.ends_with("typescript")))
    })
}

/// `prog` in PATH.
fn which(prog: &Path) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).map(|d| d.join(prog)).find(|p| p.is_file())
}

/// Where a missing language server comes from.
fn install_hint(name: &str) -> String {
    match name {
        "clangd" => "apt install clangd".into(),
        "pylsp" => "apt install python3-pylsp python3-pyflakes".into(),
        "gopls" => "apt install gopls".into(),
        // Debian has no rustup: there it is a package.
        "rust-analyzer" if !myde_core::paths::on_path("rustup") => "apt install rust-analyzer rust-src".into(),
        "rust-analyzer" => "rustup component add rust-analyzer".into(),
        "typescript-language-server" | "bash-language-server" => format!("npm install -g {name}"),
        "jdtls" => "Eclipse JDT Language Server".into(),
        other => format!("{other} installieren"),
    }
}

/// Ids are unique across servers: the server's index sits in the upper bits.
const ID_SHIFT: u32 = 48;

/// The language servers of all open files.
pub struct Lsp {
    /// Language id → command (empty: switched off).
    cmds: Vec<(&'static str, Vec<String>)>,
    /// Languages whose default server may run project code and was not switched on.
    gated: Vec<&'static str>,
    servers: Vec<Server>,
    root: PathBuf,
    waker: Arc<OnceLock<Waker>>,
    /// Server of the event being handled (answers to server requests go there).
    current: usize,
    /// Next server `poll` looks at first (no server starves the others).
    next_poll: usize,
}

impl Lsp {
    /// `cmds`: the command for each language id that has a server.
    pub fn new(cmds: Vec<(&'static str, Vec<String>)>, gated: Vec<&'static str>, root: PathBuf) -> Self {
        Self { cmds, gated, servers: Vec::new(), root, waker: Arc::new(OnceLock::new()), current: 0, next_poll: 0 }
    }

    /// Called from server threads after each message so the event loop wakes up.
    pub fn set_waker(&self, w: Waker) {
        let _ = self.waker.set(w);
    }

    fn cmd_of(&self, lang: &str) -> Option<&Vec<String>> {
        self.cmds.iter().find(|(l, _)| *l == lang).map(|(_, c)| c).filter(|c| c.first().is_some_and(|p| !p.is_empty()))
    }

    /// The server for language `lang`, created on first use.
    fn server_for(&mut self, lang: &'static str) -> Option<usize> {
        let cmd = self.cmd_of(lang)?.clone();
        if let Some(i) = self.servers.iter().position(|s| s.cmd == cmd) {
            return Some(i);
        }
        let langs = self.cmds.iter().filter(|(_, c)| *c == cmd).map(|(l, _)| *l).collect();
        self.servers.push(Server::new(cmd, langs, self.root.clone(), Arc::clone(&self.waker)));
        Some(self.servers.len() - 1)
    }

    /// The server of `path`: the one it was sent to, else the one for its language.
    fn server_of(&self, path: &Path) -> Option<usize> {
        self.servers.iter().position(|s| s.synced.contains_key(path)).or_else(|| {
            let cmd = self.cmd_of(Lang::from_path(path).id)?;
            self.servers.iter().position(|s| s.cmd == *cmd)
        })
    }

    fn server_of_params(&self, params: &Value) -> Option<usize> {
        let uri = params["textDocument"]["uri"].as_str()?;
        self.server_of(&uri_to_path(uri)?)
    }

    /// Some server is ready.
    pub fn is_ready(&self) -> bool {
        self.servers.iter().any(Server::is_ready)
    }

    /// No server will look at `path`: none configured, not installed, or given up after crashes.
    pub fn lacks_server(&self, path: &Path) -> bool {
        self.server_of(path)
            .is_none_or(|i| matches!(self.servers[i].state, LspState::Disabled | LspState::Missing | LspState::Crashed))
    }

    /// The ready server of `path` answers `textDocument/typeDefinition`; `None` without one.
    pub fn type_definition_for(&self, path: &Path) -> Option<bool> {
        self.server_of(path).map(|i| &self.servers[i]).filter(|s| s.is_ready()).map(|s| s.type_definition)
    }

    pub fn is_ready_for(&self, path: &Path) -> bool {
        self.server_of(path).is_some_and(|i| self.servers[i].is_ready())
    }

    /// How the server of `path` counts characters (UTF-32 when there is none).
    pub fn enc_of(&self, path: &Path) -> Enc {
        self.server_of(path).map_or(Enc::Utf32, |i| self.servers[i].enc)
    }

    /// The server of `path` answers `prepareRename` (as far as it said).
    pub fn has_prepare_rename(&self, path: &Path) -> bool {
        self.server_of(path).is_none_or(|i| !self.servers[i].no_prepare_rename)
    }

    /// The server of `path` offers inlay hints.
    pub fn has_inlays(&self, path: &Path) -> bool {
        self.server_of(path).is_some_and(|i| self.servers[i].inlays)
    }

    /// Semantic token names of the server of `path`.
    pub fn legend_of(&self, path: &Path) -> Option<&(Vec<String>, Vec<String>)> {
        self.server_of(path).map(|i| &self.servers[i].legend).filter(|l| !l.0.is_empty())
    }

    /// Program name of the server for `path` ("clangd", "rust-analyzer"), for messages.
    pub fn name_for(&self, path: &Path) -> String {
        let lang = Lang::from_path(path);
        // Switched off or none: the language's usual server ("clangd nicht bereit").
        let name = self.cmd_of(lang.id).and_then(|c| c.first()).map(String::as_str).or(lang.server.first().copied());
        name.map_or_else(|| "Sprachserver".into(), |c| c.rsplit('/').next().unwrap_or(c).to_string())
    }

    /// Status bar text for a document: its server's name and state.
    pub fn label_for(&self, dv: &DocView) -> Option<String> {
        if !lsp_doc(dv) {
            return None;
        }
        let lang = dv.doc.lang;
        if self.gated.contains(&lang.id) {
            let name = lang.server.first().copied().unwrap_or("");
            return Some(format!(
                "Server aus: [lsp.{}] command = [\"{name}\"…] in config.toml schaltet ihn ein (kann Projektcode ausführen)",
                lang.id
            ));
        }
        let cmd = self.cmd_of(lang.id)?;
        self.servers.iter().find(|s| s.cmd == *cmd)?.label()
    }

    /// Starts the servers again on the next tick (e.g. after compile_flags.txt appeared).
    pub fn restart(&mut self) {
        for s in &mut self.servers {
            s.restart();
        }
    }

    /// A build changed compile_flags.txt or compile_commands.json (gengtk's Makefile writes one):
    /// clangd starts again and checks the open files with the new flags. A server given up after
    /// its crashes stays given up; only „Sprachserver neu starten“ brings it back.
    pub fn compile_db_changed(&mut self) {
        for s in self.servers.iter_mut().filter(|s| s.is_clangd() && s.state != LspState::Crashed) {
            s.restart();
        }
    }

    /// Soft-fail reset (crate::health): like `restart`, but a server given up after its crashes
    /// stays given up with its count; only „Sprachserver neu starten“ brings it back.
    pub fn reset(&mut self) {
        for s in self.servers.iter_mut().filter(|s| s.state != LspState::Crashed) {
            s.restart();
        }
    }

    /// Action „Sprachserver neu starten“: the server of language `lang` starts again on the next
    /// tick, with a new count of crashes. Its program name; `None` without a server for `lang`.
    pub fn restart_lang(&mut self, lang: &'static str) -> Option<String> {
        let i = self.server_for(lang)?;
        let s = &mut self.servers[i];
        // Installed meanwhile? A missing program is looked for again.
        if s.state == LspState::Missing {
            s.state = LspState::Off;
        }
        s.restart();
        s.restarts = 0;
        let name = s.cmd.first().map_or("", |c| c.rsplit('/').next().unwrap_or(c));
        Some(name.to_string())
    }

    pub fn ensure_started(&mut self, docs: &[DocView]) {
        for dv in docs.iter().filter(|d| lsp_doc(d)) {
            if let Some(i) = self.server_for(dv.doc.lang.id) {
                self.servers[i].ensure_started(docs);
            }
        }
    }

    pub fn sync(&mut self, docs: &[DocView]) {
        for s in &mut self.servers {
            s.sync(docs);
        }
    }

    /// `path` was saved: the servers get the text it was saved with, then `didSave`.
    pub fn saved(&mut self, path: &Path, docs: &[DocView]) {
        // Open files keep the old flags until they are edited, a lone header its stand-in.
        if path.file_name().is_some_and(|n| n == "compile_flags.txt" || n == "compile_commands.json") {
            self.servers.iter_mut().filter(|s| s.is_clangd()).for_each(Server::restart);
        }
        self.sync(docs);
        for s in &self.servers {
            s.saved(path);
        }
    }

    pub fn tick(&mut self, now: Instant) {
        for s in &mut self.servers {
            s.tick(now);
        }
    }

    /// Next event of any server; `handle` and `respond` then refer to that server.
    pub fn poll(&mut self) -> Option<LspEvent> {
        let n = self.servers.len();
        for k in 0..n {
            let i = (self.next_poll + k) % n;
            if let Some(ev) = self.servers[i].poll() {
                self.current = i;
                self.next_poll = (i + 1) % n;
                return Some(ev);
            }
        }
        None
    }

    /// Protocol housekeeping for the event `poll` returned; ids come back pool-wide.
    pub fn handle(&mut self, ev: LspEvent, docs: &[DocView]) -> Option<(u64, Pending, Result<Value, String>)> {
        let i = self.current;
        let (id, p, r) = self.servers.get_mut(i)?.handle(ev, docs)?;
        Some((((i as u64) << ID_SHIFT) | id, p, r))
    }

    /// Sends a request to the server of the document in `params`; none when that file has no
    /// server. Params without a document go to the server last heard from.
    pub fn request(&mut self, method: &str, params: Value, kind: Pending) -> Option<u64> {
        let i = if params["textDocument"]["uri"].is_string() { self.server_of_params(&params)? } else { self.current };
        let id = self.servers.get_mut(i)?.request(method, params, kind)?;
        Some(((i as u64) << ID_SHIFT) | id)
    }

    /// The closed files clangd was shown; `None` if another server (or none yet) answers for `path`.
    pub fn read_by(&self, path: &Path) -> Option<HashMap<PathBuf, Stamp>> {
        let s = self.servers.get(self.server_of(path)?)?;
        (s.is_ready() && s.is_clangd()).then(|| s.read.clone())
    }

    /// Like `request_for`, after the server has read `files` (closed ones it may not know).
    pub fn request_reading(
        &mut self,
        path: &Path,
        files: Vec<(PathBuf, String, Stamp)>,
        method: &str,
        params: Value,
        kind: Pending,
    ) -> Option<u64> {
        let i = self.server_of(path)?;
        let s = self.servers.get_mut(i)?;
        s.read_files(files);
        let id = s.request_held(method, params, kind)?;
        Some(((i as u64) << ID_SHIFT) | id)
    }

    /// Names the files in a message of the current event's server as the tabs do.
    pub fn tab_uris(&self, v: &mut Value) {
        if let Some(s) = self.servers.get(self.current) {
            s.tab_uris(v);
        }
    }

    /// Sends a request whose params name no document (`workspace/executeCommand`) to the server
    /// of `path`.
    pub fn request_for(&mut self, path: &Path, method: &str, params: Value, kind: Pending) -> Option<u64> {
        let i = self.server_of(path)?;
        let id = self.servers.get_mut(i)?.request(method, params, kind)?;
        Some(((i as u64) << ID_SHIFT) | id)
    }

    pub fn notify(&self, method: &str, params: Value) {
        let i = if params["textDocument"]["uri"].is_string() {
            let Some(i) = self.server_of_params(&params) else { return };
            i
        } else {
            self.current
        };
        if let Some(s) = self.servers.get(i) {
            s.notify(method, params);
        }
    }

    /// Answers a request the server of the current event sent.
    pub fn respond(&self, id: Value, result: Value) {
        if let Some(s) = self.servers.get(self.current) {
            s.respond(id, result);
        }
    }

    /// The request `id` (as `request` returned it) still waits for its answer: false once it was
    /// answered, forgotten, or its server crashed or restarted.
    pub fn is_pending(&self, id: u64) -> bool {
        let i = (id >> ID_SHIFT) as usize;
        self.servers.get(i).is_some_and(|s| s.pending.contains_key(&(id & ((1 << ID_SHIFT) - 1))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn associated_names_get_their_language_for_clangd() {
        assert_eq!(foreign_c_name(Path::new("/p/b.inc"), "c"), Some("-xc"));
        assert_eq!(foreign_c_name(Path::new("/p/Rezept"), "cpp"), Some("-xc++"));
        for f in ["a.c", "a.h", "a.cpp", "a.hpp", "a.cc"] {
            assert_eq!(foreign_c_name(&Path::new("/p").join(f), "c"), None, "{f}");
        }
        assert_eq!(foreign_c_name(Path::new("/p/a.inc"), "python"), None);
    }

    #[test]
    fn unanswered_requests_are_forgotten_while_the_server_talks() {
        let mut s = Server::new(vec!["true".into()], vec!["c"], PathBuf::from("/"), Arc::new(OnceLock::new()));
        let t0 = Instant::now();
        s.state = LspState::Ready;
        s.pending.insert(1, (Pending::Completion, t0));
        let later = t0 + FORGET;
        s.pending.insert(2, (Pending::Signature, later));
        // Notifications keep coming: no restart, but the old question goes.
        s.last_rx = later;
        s.tick(later);
        assert_eq!(s.state, LspState::Ready);
        assert_eq!(s.pending.keys().copied().collect::<Vec<_>>(), vec![2]);
    }

    #[test]
    fn a_global_typescript_is_found_for_typescript_language_server() {
        let d = std::env::temp_dir().join(format!("myde-tsserver-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        // npm -g: the server and typescript side by side in node_modules.
        let npm = d.join("lib/node_modules");
        let cli = npm.join("typescript-language-server/lib/cli.mjs");
        let ts = npm.join("typescript/lib/tsserver.js");
        // Debian's node-typescript: /usr/bin/tsc -> /usr/share/nodejs/typescript/bin/tsc.
        let deb_tsc = d.join("share/nodejs/typescript/bin/tsc");
        let deb_ts = d.join("share/nodejs/typescript/lib/tsserver.js");
        for f in [&cli, &ts, &deb_tsc, &deb_ts] {
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, "").unwrap();
        }
        assert_eq!(tsserver_near(&cli), Some(std::fs::canonicalize(&ts).unwrap()));
        assert_eq!(tsserver_near(&deb_tsc), Some(std::fs::canonicalize(&deb_ts).unwrap()));
        assert_eq!(tsserver_near(&d.join("nothing/here")), None);
        // As npm links it: bin/typescript-language-server -> ../lib/node_modules/…/cli.mjs.
        let bin = d.join("bin/typescript-language-server");
        std::fs::create_dir_all(bin.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&cli, &bin).unwrap();
        let cmd = vec![bin.display().to_string(), "--stdio".into()];
        let opts = init_options(&cmd, &d).expect("options");
        assert_eq!(opts["tsserver"]["path"], json!(std::fs::canonicalize(&ts).unwrap().to_string_lossy()));
        // The project brings its own TypeScript: the server takes that one.
        std::fs::create_dir_all(d.join("node_modules/typescript/lib")).unwrap();
        std::fs::write(d.join("node_modules/typescript/lib/tsserver.js"), "").unwrap();
        assert_eq!(init_options(&cmd, &d), None);
        assert_eq!(init_options(&["clangd".to_string()], Path::new("/")), None);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_end_of_a_dropped_process_is_no_crash() {
        let mut s = Server::new(vec!["cat".into()], vec!["c"], PathBuf::from("/"), Arc::new(OnceLock::new()));
        for _ in 0..MAX_CRASHES {
            s.start();
            let generation = s.generation;
            // Asked for (compile_flags.txt appeared): the old process is killed.
            s.restart();
            loop {
                let (g, ev) = s.rx.recv_timeout(Duration::from_secs(5)).expect("Exited");
                if ev == LspEvent::Exited {
                    assert_eq!(g, generation);
                    s.tx.send((g, ev)).unwrap();
                    break;
                }
            }
            while let Some(ev) = s.poll() {
                s.handle(ev, &[]);
            }
            assert_eq!((s.state, s.restarts), (LspState::Off, 0), "started at once, not counted as a crash");
        }
    }

    #[test]
    fn files_known_under_two_paths_are_listed_once() {
        let mut s = Server::new(vec!["clangd".into()], vec!["c"], PathBuf::from("/link"), Arc::new(OnceLock::new()));
        s.links = vec![(PathBuf::from("/real"), PathBuf::from("/link"))];
        let (one, two) = (json!({"newText": "a"}), json!({"newText": "b"}));
        let mut v = json!({"changes": {"file:///real/a.c": [one, two], "file:///link/a.c": [one]},
                           "list": [{"uri": "file:///real/a.c"}, {"uri": "file:///link/a.c"}], "data": [0, 0, 1]});
        s.tab_uris(&mut v);
        assert_eq!(
            v,
            json!({"changes": {"file:///link/a.c": [one, two]}, "list": [{"uri": "file:///link/a.c"}], "data": [0, 0, 1]})
        );
    }
}
