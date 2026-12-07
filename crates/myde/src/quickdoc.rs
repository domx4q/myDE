//! Quick documentation (Ctrl+Q): the language server's hover plus `man 3` for library functions.
//! Without a server (or the `lsp` feature) the man page alone. Part of the core.

use crate::app::App;
use crate::clipboard::wait_with_timeout;
use crate::overlay::{DocState, Overlay};
use myde_core::text::word_at;
use std::io::Read;
use std::process::{Command, Stdio};
use std::time::Duration;

/// Removes `x\bx` overstrike pairs and ANSI escapes from man output.
pub fn strip_overstrike(s: &str) -> String {
    let mut out: Vec<char> = Vec::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\u{8}' => {
                out.pop();
            }
            '\u{1b}' => {
                if chars.peek() == Some(&'[') {
                    chars.next();
                    for d in chars.by_ref() {
                        if d.is_ascii_alphabetic() {
                            break;
                        }
                    }
                }
            }
            _ => out.push(c),
        }
    }
    out.into_iter().collect()
}

/// `man 3 <word>` as plain lines (libc reference); None if missing or not an identifier.
pub fn man_page(word: &str) -> Option<Vec<String>> {
    if word.is_empty() || !word.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return None;
    }
    let mut child = Command::new("man")
        .args(["-P", "cat", "3", word])
        .env("MANWIDTH", "80")
        .env("MAN_KEEP_FORMATTING", "")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = stdout.read_to_string(&mut s);
        s
    });
    if !wait_with_timeout(&mut child, Duration::from_secs(2)) {
        return None;
    }
    let text = strip_overstrike(&reader.join().ok()?);
    let lines: Vec<String> = text.lines().take(500).map(str::to_string).collect();
    (!lines.is_empty()).then_some(lines)
}

impl App {
    pub fn quick_doc(&mut self) {
        let Some(dv) = self.active_doc() else { return };
        let rope = dv.doc.rope();
        let head = dv.doc.sels().primary().head;
        let (a, b) = word_at(rope, head);
        let word = rope.slice(a..b).to_string();
        #[cfg(feature = "lsp")]
        {
            use myde_core::textpos::to_lsp_in;
            use myde_lsp::protocol::{path_to_uri, pos_json};
            let params = myde_lsp::serde_json::json!({"textDocument": {"uri": path_to_uri(&dv.doc.path)}, "position": pos_json(to_lsp_in(rope, head, self.lsp.enc_of(&dv.doc.path)))});
            let pending = crate::lsp::Pending::Hover {
                word: word.clone(),
                doc: dv.doc.path.clone(),
                head,
                version: dv.doc.version(),
            };
            self.lsp.sync(&self.docs);
            if self.lsp.request("textDocument/hover", params, pending).is_some() {
                return;
            }
        }
        #[cfg(not(feature = "lsp"))]
        let _ = head;
        self.show_doc(None, &word);
    }

    pub(crate) fn show_doc(&mut self, hover: Option<String>, word: &str) {
        let wants_man = hover.as_deref().is_none_or(|h| h.contains("provided by <"));
        let mut lines: Vec<String> =
            hover.as_deref().map(|h| h.lines().map(str::to_string).collect()).unwrap_or_default();
        if wants_man {
            if let Some(man) = man_page(word) {
                if !lines.is_empty() {
                    lines.push(String::new());
                }
                lines.push(format!("── man 3 {word} ──"));
                lines.extend(man);
            }
        }
        if lines.is_empty() {
            self.set_status("Keine Dokumentation gefunden");
            return;
        }
        self.overlay = Overlay::Doc(DocState::new(word, lines));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overstrike_and_ansi_removed() {
        assert_eq!(strip_overstrike("p\u{8}pr\u{8}ri\u{8}i"), "pri");
        assert_eq!(strip_overstrike("_\u{8}a\u{1b}[1mb\u{1b}[0m"), "ab");
    }

    #[test]
    fn man_page_for_printf_when_available() {
        if std::process::Command::new("man")
            .arg("-w")
            .arg("3")
            .arg("printf")
            .output()
            .map_or(true, |o| !o.status.success())
        {
            eprintln!("man 3 printf fehlt – Test übersprungen");
            return;
        }
        let lines = man_page("printf").unwrap();
        assert!(lines.iter().any(|l| l.contains("printf")));
        assert!(man_page("rm -rf").is_none(), "only identifiers are passed to man");
    }
}
