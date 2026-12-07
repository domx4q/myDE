//! JSON-RPC framing with `Content-Length` headers (LSP base protocol).

use serde_json::{Value, json};
use std::io::{self, BufRead, Read};

const MAX_MESSAGE: usize = 64 * 1024 * 1024;
/// Per header line: a server printing without line breaks must not fill memory.
const MAX_HEADER_LINE: u64 = 8 * 1024;

pub fn encode(msg: &Value) -> Vec<u8> {
    let body = msg.to_string();
    let mut out = format!("Content-Length: {}\r\n\r\n", body.len()).into_bytes();
    out.extend_from_slice(body.as_bytes());
    out
}

fn invalid(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.to_string())
}

/// Reads one message; `Ok(None)` at a clean end of the stream.
pub fn read_message(r: &mut impl BufRead) -> io::Result<Option<Value>> {
    let mut len: Option<usize> = None;
    let mut saw_header = false;
    let mut line = Vec::new();
    loop {
        line.clear();
        if r.by_ref().take(MAX_HEADER_LINE).read_until(b'\n', &mut line)? == 0 {
            return if saw_header { Err(invalid("Header unvollständig")) } else { Ok(None) };
        }
        if line.len() as u64 == MAX_HEADER_LINE && !line.ends_with(b"\n") {
            return Err(invalid("Header-Zeile zu lang"));
        }
        let line = String::from_utf8_lossy(&line);
        let l = line.trim_end();
        if l.is_empty() {
            if saw_header {
                break;
            }
            continue;
        }
        saw_header = true;
        if let Some((k, v)) = l.split_once(':') {
            if k.trim().eq_ignore_ascii_case("content-length") {
                len = v.trim().parse().ok();
            }
        }
    }
    let len = len.filter(|n| *n <= MAX_MESSAGE).ok_or_else(|| invalid("ungültige Content-Length"))?;
    let mut buf = vec![0; len];
    r.read_exact(&mut buf)?;
    match serde_json::from_slice(&buf) {
        Ok(v) => Ok(Some(v)),
        // The whole message came, so the stream is still in step: a response that does not parse
        // (serde_json stops at 128 levels, clangd's syntax trees go deeper) fails its request,
        // anything else is skipped. The connection stays.
        Err(e) => Ok(Some(match response_id(&buf) {
            Some(id) => json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32700, "message": e.to_string()}}),
            None => json!({}),
        })),
    }
}

/// The `id` of a response, found without parsing all of it; `None` for a request or
/// notification (it has a `method`) or when there is none.
fn response_id(buf: &[u8]) -> Option<Value> {
    let mut depth = 0usize;
    let mut id = None;
    let mut i = 0;
    while i < buf.len() {
        match buf[i] {
            b'"' => {
                let start = i + 1;
                i += 1;
                while i < buf.len() && buf[i] != b'"' {
                    i += if buf[i] == b'\\' { 2 } else { 1 };
                }
                let key = buf.get(start..i)?;
                let rest = buf.get(i + 1..)?;
                let colon = rest.iter().position(|c| !c.is_ascii_whitespace()).filter(|&p| rest[p] == b':');
                if depth == 1 {
                    if let Some(c) = colon {
                        if key == b"method" {
                            return None;
                        }
                        if key == b"id" {
                            let v = &rest[c + 1..];
                            let end = v.iter().position(|c| matches!(c, b',' | b'}')).unwrap_or(v.len());
                            id =
                                serde_json::from_slice::<Value>(&v[..end]).ok().filter(|v| v.is_u64() || v.is_string());
                        }
                    }
                }
            }
            b'{' | b'[' => depth += 1,
            b'}' | b']' => depth = depth.saturating_sub(1),
            _ => {}
        }
        i += 1;
    }
    id
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::Cursor;

    #[test]
    fn roundtrip_two_messages_with_umlauts() {
        let mut data = encode(&json!({"a": "ä"}));
        data.extend(encode(&json!({"b": 2})));
        let mut r = Cursor::new(data);
        assert_eq!(read_message(&mut r).unwrap(), Some(json!({"a": "ä"})));
        assert_eq!(read_message(&mut r).unwrap(), Some(json!({"b": 2})));
        assert_eq!(read_message(&mut r).unwrap(), None);
    }

    #[test]
    fn header_is_case_insensitive_and_extra_headers_ignored() {
        let body = r#"{"x":1}"#;
        let raw = format!("content-length: {}\r\nContent-Type: application/vscode-jsonrpc\r\n\r\n{body}", body.len());
        assert_eq!(read_message(&mut Cursor::new(raw)).unwrap(), Some(json!({"x": 1})));
    }

    #[test]
    fn endless_header_line_is_an_error_without_reading_it_all() {
        let mut raw = vec![b'x'; 64 * 1024];
        raw.extend_from_slice(b"\r\nContent-Length: 2\r\n\r\n{}");
        let mut r = Cursor::new(raw);
        let e = read_message(&mut r).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::InvalidData);
        assert!(r.position() <= 8 * 1024, "read {} bytes", r.position());
    }

    #[test]
    fn broken_input_is_an_error() {
        assert!(read_message(&mut Cursor::new("Content-Length: 5\r\n\r\n{")).is_err());
        assert!(read_message(&mut Cursor::new("X: 1\r\n\r\n{}")).is_err());
    }

    #[test]
    fn a_message_that_does_not_parse_keeps_the_connection() {
        let frame = |body: &str| format!("Content-Length: {}\r\n\r\n{body}", body.len());
        let deep = |head: &str| format!("{{{head}{}{}}}", "[".repeat(200), "]".repeat(200));
        assert_eq!(read_message(&mut Cursor::new(frame("xx"))).unwrap(), Some(json!({})));
        // Deeper than serde_json allows: the request gets an error, the next message still comes.
        let mut r = Cursor::new(frame(&deep(r#""id": 7, "jsonrpc": "2.0", "result": "#)) + &frame(r#"{"id":8}"#));
        let first = read_message(&mut r).unwrap().unwrap();
        assert_eq!(first["id"], 7);
        assert!(first["error"]["message"].is_string(), "{first}");
        assert_eq!(read_message(&mut r).unwrap(), Some(json!({"id": 8})));
        let req = frame(&deep(r#""id": 3, "method": "x", "params": "#));
        assert_eq!(read_message(&mut Cursor::new(req)).unwrap(), Some(json!({})), "no made-up response");
        let inner = frame(&deep(r#""result": {"id": 5}, "x": "#));
        assert_eq!(read_message(&mut Cursor::new(inner)).unwrap(), Some(json!({})), "only a top-level id");
    }
}
