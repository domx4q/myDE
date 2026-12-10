//! Runs a language server process and talks JSON-RPC over its stdin/stdout.

use crate::rpc::{encode, read_message};
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Clone, Debug, PartialEq)]
pub enum LspEvent {
    Response {
        id: u64,
        result: Result<Value, String>,
    },
    Notification {
        method: String,
        params: Value,
    },
    /// A request from the server that expects a reply.
    Request {
        id: Value,
        method: String,
        params: Value,
    },
    Exited,
}

pub fn classify(msg: Value) -> LspEvent {
    let method = msg.get("method").and_then(Value::as_str).map(str::to_string);
    let params = msg.get("params").cloned().unwrap_or(Value::Null);
    match (msg.get("id"), method) {
        (Some(id), Some(method)) => LspEvent::Request { id: id.clone(), method, params },
        (Some(id), None) => {
            // `"error": null` beside a result is no error.
            let result = match msg.get("error").filter(|e| !e.is_null()) {
                Some(e) => Err(e.get("message").and_then(Value::as_str).unwrap_or("Fehler").to_string()),
                None => Ok(msg.get("result").cloned().unwrap_or(Value::Null)),
            };
            LspEvent::Response { id: id.as_u64().unwrap_or(0), result }
        }
        (None, Some(method)) => LspEvent::Notification { method, params },
        (None, None) => LspEvent::Notification { method: String::new(), params },
    }
}

pub struct LspClient {
    out: Sender<Vec<u8>>,
    child: Child,
    next_id: u64,
    alive: Arc<AtomicBool>,
    /// The last lines the server wrote to stderr (why it ended, e.g. a rustup proxy without
    /// the component).
    stderr: Arc<Mutex<VecDeque<String>>>,
}

/// stderr lines kept, and their length: enough for the reason of a crash, bounded for chatty
/// servers.
const STDERR_LINES: usize = 8;
const STDERR_LINE_LEN: usize = 300;

/// Reads stderr to its end (a full pipe would block the server) and keeps the last lines.
fn keep_stderr(err: impl Read, tail: &Mutex<VecDeque<String>>) {
    let mut r = BufReader::new(err);
    let mut line = Vec::new();
    loop {
        line.clear();
        // Long lines are cut, never held whole: a server may write megabytes without a newline.
        match (&mut r).take(64 * 1024).read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        let text = String::from_utf8_lossy(&line);
        let text: String = text.trim_end().chars().take(STDERR_LINE_LEN).collect();
        if text.trim().is_empty() {
            continue;
        }
        let Ok(mut t) = tail.lock() else { break };
        if t.len() == STDERR_LINES {
            t.pop_front();
        }
        t.push_back(text);
    }
}

impl LspClient {
    /// Starts `cmd` in `cwd`. `sink` is called on a background thread for every message and
    /// once with `Exited` when the server's output ends.
    pub fn spawn(cmd: &[String], cwd: &Path, sink: impl Fn(LspEvent) + Send + 'static) -> io::Result<Self> {
        let (prog, args) =
            cmd.split_first().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "leerer Befehl"))?;
        let mut child = Command::new(myde_core::paths::program(prog))
            .args(args)
            .current_dir(cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let mut stdin = child.stdin.take().expect("stdin is piped");
        let stdout = child.stdout.take().expect("stdout is piped");
        let err = child.stderr.take().expect("stderr is piped");
        let stderr = Arc::new(Mutex::new(VecDeque::new()));
        let (err_done, err_rx) = mpsc::channel::<()>();
        let tail = Arc::clone(&stderr);
        std::thread::spawn(move || {
            keep_stderr(err, &tail);
            let _ = err_done.send(());
        });
        let (out, rx) = mpsc::channel::<Vec<u8>>();
        std::thread::spawn(move || {
            for buf in rx {
                if stdin.write_all(&buf).and_then(|()| stdin.flush()).is_err() {
                    break;
                }
            }
        });
        let alive = Arc::new(AtomicBool::new(true));
        let flag = Arc::clone(&alive);
        std::thread::spawn(move || {
            let mut r = BufReader::new(stdout);
            while let Ok(Some(msg)) = read_message(&mut r) {
                sink(classify(msg));
            }
            // The last words on stderr arrive on their own pipe: wait a moment for them, so
            // `stderr_tail` names the reason when `Exited` is handled. A grandchild that keeps
            // stderr open must not delay the end for long.
            let _ = err_rx.recv_timeout(Duration::from_millis(300));
            flag.store(false, Ordering::SeqCst);
            sink(LspEvent::Exited);
        });
        Ok(Self { out, child, next_id: 1, alive, stderr })
    }

    /// The last lines the server wrote to stderr, oldest first.
    pub fn stderr_tail(&self) -> Vec<String> {
        self.stderr.lock().map(|t| t.iter().cloned().collect()).unwrap_or_default()
    }

    pub fn request(&mut self, method: &str, params: Value) -> u64 {
        let id = self.reserve_id();
        self.send_request(id, method, params);
        id
    }

    /// The id of a request that goes out later (`send_request`).
    pub fn reserve_id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id - 1
    }

    pub fn send_request(&self, id: u64, method: &str, params: Value) {
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
    }

    pub fn notify(&self, method: &str, params: Value) {
        self.send(&json!({"jsonrpc": "2.0", "method": method, "params": params}));
    }

    pub fn respond(&self, id: Value, result: Value) {
        self.send(&json!({"jsonrpc": "2.0", "id": id, "result": result}));
    }

    fn send(&self, v: &Value) {
        let _ = self.out.send(encode(v));
    }

    pub fn is_alive(&self) -> bool {
        self.alive.load(Ordering::SeqCst)
    }
}

impl Drop for LspClient {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    #[test]
    fn classify_messages() {
        assert_eq!(classify(json!({"id": 3, "result": [1]})), LspEvent::Response { id: 3, result: Ok(json!([1])) });
        assert_eq!(
            classify(json!({"id": 4, "error": {"code": -1, "message": "nope"}})),
            LspEvent::Response { id: 4, result: Err("nope".into()) }
        );
        assert_eq!(
            classify(json!({"method": "m", "params": {"a": 1}})),
            LspEvent::Notification { method: "m".into(), params: json!({"a": 1}) }
        );
        assert!(matches!(classify(json!({"id": "x", "method": "r"})), LspEvent::Request { .. }));
    }

    #[test]
    fn exited_event_when_server_ends() {
        let (tx, rx) = mpsc::channel();
        let _c = LspClient::spawn(&["true".into()], Path::new("/"), move |e| {
            let _ = tx.send(e);
        })
        .unwrap();
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), LspEvent::Exited);
    }

    #[test]
    fn last_stderr_lines_are_kept_when_the_server_ends() {
        let (tx, rx) = mpsc::channel();
        let script = "for i in $(seq 1 20); do echo \"log $i\" >&2; done; echo >&2; \
                      printf 'error: Unknown binary %s\\n' \"$(head -c 1000 /dev/zero | tr '\\0' x)\" >&2";
        let c = LspClient::spawn(&["sh".into(), "-c".into(), script.into()], Path::new("/"), move |e| {
            let _ = tx.send(e);
        })
        .unwrap();
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), LspEvent::Exited);
        let tail = c.stderr_tail();
        assert_eq!(tail.len(), STDERR_LINES, "{tail:?}");
        assert_eq!(tail[0], "log 14", "oldest kept line; blank lines skipped");
        assert!(tail[STDERR_LINES - 1].starts_with("error: Unknown binary xxx"));
        assert_eq!(tail[STDERR_LINES - 1].chars().count(), STDERR_LINE_LEN, "long lines cut");
    }

    #[test]
    fn missing_binary_is_not_found() {
        let r = LspClient::spawn(&["myde-no-such-server".into()], Path::new("/"), |_| {});
        assert_eq!(r.err().unwrap().kind(), io::ErrorKind::NotFound);
        assert!(LspClient::spawn(&[], Path::new("/"), |_| {}).is_err());
    }

    #[test]
    fn drop_kills_a_waiting_server() {
        let (tx, rx) = mpsc::channel();
        let c = LspClient::spawn(&["cat".into()], Path::new("/"), move |e| {
            let _ = tx.send(e);
        })
        .unwrap();
        assert!(c.is_alive());
        drop(c);
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), LspEvent::Exited);
    }
}
