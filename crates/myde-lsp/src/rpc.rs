//! JSON-RPC framing with `Content-Length` headers (LSP base protocol).

use serde_json::Value;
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
        if let Some((k, v)) = l.split_once(':')
            && k.trim().eq_ignore_ascii_case("content-length")
        {
            len = v.trim().parse().ok();
        }
    }
    let len = len.filter(|n| *n <= MAX_MESSAGE).ok_or_else(|| invalid("ungültige Content-Length"))?;
    let mut buf = vec![0; len];
    r.read_exact(&mut buf)?;
    serde_json::from_slice(&buf).map(Some).map_err(|e| invalid(&e.to_string()))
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
        assert!(read_message(&mut Cursor::new("Content-Length: 2\r\n\r\nxx")).is_err());
    }
}
