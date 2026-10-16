//! Debug Adapter Protocol client (Spec 11.4): the same Content-Length framing as LSP, with
//! `{seq, type, command, arguments}` requests, responses matched by `request_seq`, and events.

use crate::rpc::{encode, read_message};
use serde_json::{Value, json};
use std::io::{self, BufReader, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Sender};

#[derive(Clone, Debug, PartialEq)]
pub enum DapMsg {
    Response {
        request_seq: i64,
        command: String,
        success: bool,
        message: String,
        body: Value,
    },
    Event {
        event: String,
        body: Value,
    },
    /// A request from the adapter (e.g. `runInTerminal`).
    Request {
        seq: i64,
        command: String,
        arguments: Value,
    },
    /// The adapter's output ended.
    Closed,
}

pub fn classify(msg: &Value) -> DapMsg {
    let s = |k: &str| msg.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
    let n = |k: &str| msg.get(k).and_then(Value::as_i64).unwrap_or(0);
    let body = || msg.get("body").cloned().unwrap_or(Value::Null);
    match msg.get("type").and_then(Value::as_str) {
        Some("response") => DapMsg::Response {
            request_seq: n("request_seq"),
            command: s("command"),
            success: msg.get("success").and_then(Value::as_bool).unwrap_or(false),
            message: s("message"),
            body: body(),
        },
        Some("request") => DapMsg::Request {
            seq: n("seq"),
            command: s("command"),
            arguments: msg.get("arguments").cloned().unwrap_or(Value::Null),
        },
        _ => DapMsg::Event { event: s("event"), body: body() },
    }
}

pub struct DapClient {
    out: Sender<Vec<u8>>,
    child: Child,
    next_seq: i64,
}

impl DapClient {
    /// Starts the adapter `cmd` in `cwd` with `env` added; `sink` gets every message on a
    /// background thread and `Closed` once its output ends.
    pub fn spawn(
        cmd: &[String],
        cwd: &Path,
        env: &[(&str, &str)],
        sink: impl Fn(DapMsg) + Send + 'static,
    ) -> io::Result<Self> {
        let (prog, args) =
            cmd.split_first().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "leerer Befehl"))?;
        let mut child = Command::new(prog)
            .args(args)
            .envs(env.iter().copied())
            .current_dir(cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let mut stdin = child.stdin.take().expect("stdin is piped");
        let stdout = child.stdout.take().expect("stdout is piped");
        let (out, rx) = mpsc::channel::<Vec<u8>>();
        std::thread::spawn(move || {
            for buf in rx {
                if stdin.write_all(&buf).and_then(|()| stdin.flush()).is_err() {
                    break;
                }
            }
        });
        std::thread::spawn(move || {
            let mut r = BufReader::new(stdout);
            while let Ok(Some(msg)) = read_message(&mut r) {
                sink(classify(&msg));
            }
            sink(DapMsg::Closed);
        });
        Ok(Self { out, child, next_seq: 1 })
    }

    /// Sends `command`; the response carries the returned number as `request_seq`.
    pub fn request(&mut self, command: &str, arguments: Value) -> i64 {
        let seq = self.next_seq;
        self.next_seq += 1;
        let _ =
            self.out.send(encode(&json!({"seq": seq, "type": "request", "command": command, "arguments": arguments})));
        seq
    }

    /// Answers a request of the adapter.
    pub fn respond(&mut self, request_seq: i64, command: &str, success: bool, message: &str) {
        let seq = self.next_seq;
        self.next_seq += 1;
        let _ = self.out.send(encode(&json!({
            "seq": seq, "type": "response", "request_seq": request_seq,
            "command": command, "success": success, "message": message,
        })));
    }

    pub fn id(&self) -> u32 {
        self.child.id()
    }
}

impl Drop for DapClient {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn classify_responses_events_and_requests() {
        let r = json!({"seq": 9, "type": "response", "request_seq": 3, "command": "next", "success": false,
            "message": "notStopped"});
        assert_eq!(
            classify(&r),
            DapMsg::Response {
                request_seq: 3,
                command: "next".into(),
                success: false,
                message: "notStopped".into(),
                body: Value::Null
            }
        );
        let e = json!({"seq": 4, "type": "event", "event": "stopped", "body": {"threadId": 1}});
        assert_eq!(classify(&e), DapMsg::Event { event: "stopped".into(), body: json!({"threadId": 1}) });
        let q = json!({"seq": 5, "type": "request", "command": "runInTerminal", "arguments": {"a": 1}});
        assert!(matches!(classify(&q), DapMsg::Request { seq: 5, .. }));
    }

    #[test]
    fn requests_are_framed_and_numbered() {
        // `cat` sends every request straight back.
        let (tx, rx) = mpsc::channel();
        let mut c = DapClient::spawn(&["cat".to_string()], Path::new("/"), &[], move |m| {
            let _ = tx.send(m);
        })
        .unwrap();
        assert_eq!(c.request("initialize", json!({"adapterID": "gdb"})), 1);
        assert_eq!(c.request("threads", json!({})), 2);
        let first = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(
            first,
            DapMsg::Request { seq: 1, command: "initialize".into(), arguments: json!({"adapterID": "gdb"}) }
        );
        assert!(matches!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), DapMsg::Request { seq: 2, .. }));
        drop(c);
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), DapMsg::Closed);
    }
}
