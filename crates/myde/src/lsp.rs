//! Language server lifecycle and document sync. One server (clangd) for C files.

use crate::docview::DocView;
use myde_core::Lang;
use myde_lsp::protocol::{initialize_params, path_to_uri, semantic_legend};
use myde_lsp::serde_json::{Value, json};
use myde_lsp::{LspClient, LspEvent};
use std::collections::HashMap;
use std::io;
use std::path::PathBuf;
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
    },
    Definition {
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
    },
    /// Versions of all open documents when the rename was sent; any change makes the answer stale.
    Rename {
        versions: Vec<(PathBuf, u64)>,
    },
    CodeActions {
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
    /// `textDocument/documentSymbol` for Ctrl+F12, asked in document `version`.
    Structure {
        doc: PathBuf,
        version: u64,
    },
}

const STALL: Duration = Duration::from_secs(20);

pub fn lsp_doc(dv: &DocView) -> bool {
    if dv.note.is_some() {
        return false;
    }
    dv.doc.lang == Lang::C
}

pub struct Lsp {
    pub state: LspState,
    /// Semantic token type and modifier names announced by the server.
    pub legend: (Vec<String>, Vec<String>),
    client: Option<LspClient>,
    cmd: Vec<String>,
    root: PathBuf,
    generation: u64,
    pending: HashMap<u64, (Pending, Instant)>,
    synced: HashMap<PathBuf, u64>,
    restarts: u32,
    last_rx: Instant,
    tx: Sender<(u64, LspEvent)>,
    rx: Receiver<(u64, LspEvent)>,
    waker: Arc<OnceLock<Waker>>,
}

impl Lsp {
    pub fn new(cmd: Vec<String>, root: PathBuf) -> Self {
        let (tx, rx) = mpsc::channel();
        let state = if cmd.is_empty() { LspState::Disabled } else { LspState::Off };
        Self {
            state,
            legend: (Vec::new(), Vec::new()),
            client: None,
            cmd,
            root,
            generation: 0,
            pending: HashMap::new(),
            synced: HashMap::new(),
            restarts: 0,
            last_rx: Instant::now(),
            tx,
            rx,
            waker: Arc::new(OnceLock::new()),
        }
    }

    /// Called from server threads after each message so the event loop wakes up.
    pub fn set_waker(&self, w: Waker) {
        let _ = self.waker.set(w);
    }

    pub fn is_ready(&self) -> bool {
        self.state == LspState::Ready
    }

    /// Starts the server again on the next tick (e.g. after compile_flags.txt appeared).
    pub fn restart(&mut self) {
        if matches!(self.state, LspState::Disabled | LspState::Missing) {
            return;
        }
        self.client = None;
        self.pending.clear();
        self.synced.clear();
        self.state = LspState::Off;
    }

    pub fn ensure_started(&mut self, docs: &[DocView]) {
        if self.state == LspState::Off && docs.iter().any(lsp_doc) {
            self.start();
        }
    }

    fn start(&mut self) {
        self.generation += 1;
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
                let id = c.request("initialize", initialize_params(&self.root));
                self.pending.insert(id, (Pending::Initialize, Instant::now()));
                self.client = Some(c);
                self.state = LspState::Starting;
                self.last_rx = Instant::now();
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => self.state = LspState::Missing,
            Err(_) => self.schedule_restart(Instant::now()),
        }
    }

    fn schedule_restart(&mut self, now: Instant) {
        self.client = None;
        self.pending.clear();
        self.synced.clear();
        self.restarts += 1;
        let secs = (1u64 << self.restarts.min(5)).min(30);
        self.state = LspState::Restarting(now + Duration::from_secs(secs));
    }

    /// Next event of the current server process; events of replaced processes are dropped.
    pub fn poll(&mut self) -> Option<LspEvent> {
        loop {
            let (generation, ev) = self.rx.try_recv().ok()?;
            if generation == self.generation {
                self.last_rx = Instant::now();
                return Some(ev);
            }
        }
    }

    /// Protocol housekeeping. Returns responses the app has to act on.
    pub fn handle(&mut self, ev: LspEvent, docs: &[DocView]) -> Option<(u64, Pending, Result<Value, String>)> {
        match ev {
            LspEvent::Response { id, result } => {
                let (p, _) = self.pending.remove(&id)?;
                if p != Pending::Initialize {
                    return Some((id, p, result));
                }
                match &result {
                    Ok(v) => self.legend = semantic_legend(v),
                    Err(_) => {
                        self.schedule_restart(Instant::now());
                        return None;
                    }
                }
                if let Some(c) = &self.client {
                    c.notify("initialized", json!({}));
                }
                self.state = LspState::Ready;
                self.restarts = 0;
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

    pub fn request(&mut self, method: &str, params: Value, kind: Pending) -> Option<u64> {
        if !self.is_ready() {
            return None;
        }
        let id = self.client.as_mut()?.request(method, params);
        self.pending.insert(id, (kind, Instant::now()));
        Some(id)
    }

    pub fn notify(&self, method: &str, params: Value) {
        if let Some(c) = &self.client {
            c.notify(method, params);
        }
    }

    /// Answers a request the server sent.
    pub fn respond(&self, id: Value, result: Value) {
        if let Some(c) = &self.client {
            c.respond(id, result);
        }
    }

    /// Sends opened, changed and closed C documents (full text).
    pub fn sync(&mut self, docs: &[DocView]) {
        if !self.is_ready() {
            return;
        }
        let Some(c) = &self.client else { return };
        let mut open = Vec::new();
        for dv in docs.iter().filter(|d| lsp_doc(d)) {
            let path = dv.doc.path.clone();
            let v = dv.doc.version();
            let uri = path_to_uri(&path);
            match self.synced.get(&path) {
                None => c.notify(
                    "textDocument/didOpen",
                    json!({"textDocument": {"uri": uri, "languageId": "c", "version": v, "text": dv.doc.rope().to_string()}}),
                ),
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
        }
    }

    pub fn tick(&mut self, now: Instant) {
        match self.state {
            LspState::Restarting(at) if now >= at => self.start(),
            LspState::Starting | LspState::Ready => {
                let waiting = self.pending.values().any(|(_, t)| now.saturating_duration_since(*t) > STALL);
                let silent = now.saturating_duration_since(self.last_rx) > STALL;
                let dead = self.client.as_ref().is_some_and(|c| !c.is_alive());
                if (waiting && silent) || dead {
                    self.schedule_restart(now);
                }
            }
            _ => {}
        }
    }

    pub fn label(&self) -> Option<&'static str> {
        match self.state {
            LspState::Off | LspState::Disabled => None,
            LspState::Starting => Some("clangd startet…"),
            LspState::Ready => Some("clangd"),
            LspState::Restarting(_) => Some("clangd startet neu…"),
            LspState::Missing => Some("clangd fehlt (apt install clangd)"),
        }
    }
}
