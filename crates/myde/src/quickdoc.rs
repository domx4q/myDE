//! Quick documentation (Ctrl+Q): the number inspector for a literal or a marked value
//! (myde_core::numinfo), the language server's hover and man pages, sections by language
//! (`[doc]` in config.toml). „Handbuch öffnen…“ asks for a page. Without a server (or the `lsp`
//! feature) inspector and man page alone. Part of the core.

use crate::app::App;
use crate::clipboard::wait_with_timeout;
use crate::overlay::{DocState, Overlay};
use myde_core::text::word_at;
use myde_core::{Rope, Selection, hexdump, manpage, numinfo};
use myde_tui::field::TextField;
use myde_tui::input;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// How long all `man` calls of one lookup may take together.
const MAN_TIMEOUT: Duration = Duration::from_secs(2);
/// Lines of a page shown at most.
const MAN_LINES: usize = 500;
/// Lines of the `man -k` list shown at most.
const APROPOS_LINES: usize = 40;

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

/// `cmd args…` with `MANWIDTH`: its output if it ended well before `deadline` and printed something.
fn run_man(cmd: &[String], args: &[&str], width: u16, deadline: Instant) -> Option<String> {
    let (program, first) = cmd.split_first()?;
    let left = deadline.checked_duration_since(Instant::now())?;
    let mut child = Command::new(program)
        .args(first)
        .args(args)
        .env("MANWIDTH", width.to_string())
        .env("MAN_KEEP_FORMATTING", "")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let reader = crate::clipboard::read_aside(child.stdout.take(), 8 << 20);
    if !wait_with_timeout(&mut child, left) {
        return None;
    }
    let text = strip_overstrike(&reader.text());
    (!text.trim().is_empty()).then_some(text)
}

/// The page of `word` from the first of `sections` that has one, then (`any`) from wherever man
/// finds it: the section the page names and its lines. None for anything that is no page name.
pub fn man_page(
    cmd: &[String],
    sections: &[String],
    any: bool,
    word: &str,
    width: u16,
) -> Option<(String, Vec<String>)> {
    if !manpage::valid_name(word) {
        return None;
    }
    let deadline = Instant::now() + MAN_TIMEOUT;
    let tries = sections.iter().map(|s| Some(s.as_str())).chain(any.then_some(None));
    for section in tries {
        let mut args = vec!["-P", "cat"];
        args.extend(section);
        args.push(word);
        if let Some(text) = run_man(cmd, &args, width, deadline) {
            let named = manpage::section_of(&text).or(section.map(str::to_string)).unwrap_or_default();
            return Some((named, text.lines().take(MAN_LINES).map(str::to_string).collect()));
        }
    }
    None
}

fn man_header(section: &str, word: &str) -> String {
    if section.is_empty() { format!("── man {word} ──") } else { format!("── man {section} {word} ──") }
}

/// What Ctrl+Q inspects: the literal at the caret or the marked value; a marked name (Ctrl+W on
/// `printf`) still asks for its documentation, and in source code (`code`) so does any marked text
/// that is no value (`ptr->read`): its bytes only in Markdown and text files.
fn inspect_here(rope: &Rope, sel: Selection, code: bool) -> Option<numinfo::Info> {
    let (from, to) = (sel.from(), sel.to());
    if from < to && to - from <= 128 {
        let marked = rope.slice(from..to).to_string();
        if marked.starts_with(|c: char| c.is_alphabetic() || c == '_') && manpage::valid_name(&marked) {
            return None;
        }
    }
    numinfo::inspect(rope, from, to).filter(|i| !(code && i.dump))
}

/// Hex view row: a dump line with its break.
const HEX_ROW: usize = hexdump::LINE + 1;

/// Column `col` of a hex-view row: the first byte of the row at or after it, and how many bytes of
/// the row lie at or before it (offset, hex pairs, ASCII column; the `" |"` gap starts the ASCII).
fn hex_cut(col: usize) -> (usize, usize) {
    let pair = |k: usize| 10 + 3 * k + usize::from(k >= 8);
    match col {
        0..10 => (0, 0),
        10..59 => ((0..16).filter(|&k| pair(k) + 1 < col).count(), (0..16).filter(|&k| pair(k) <= col).count()),
        59..61 => (0, 16),
        61..77 => (col - 61, col - 60),
        _ => (16, 16),
    }
}

/// What Ctrl+Q and „Wert untersuchen“ read in the hex view (`rope` is the dump of `bytes`): the
/// byte or offset under the caret, the bytes of the mark (also when it takes in offset or ASCII
/// columns); never the dump's text.
fn hex_value(bytes: &[u8], rope: &Rope, from: usize, to: usize) -> Option<numinfo::Info> {
    let (row, col) = (from / HEX_ROW, from % HEX_ROW);
    if from == to {
        if col < 8 {
            let start = row.checked_mul(HEX_ROW)?;
            let offset = rope.get_slice(start..start.checked_add(8)?.min(rope.len_chars()))?.to_string();
            return numinfo::literal(&format!("0x{offset}"));
        }
        // Between the hex pairs and the ASCII column (`" |"`) is no byte.
        if (59..=60).contains(&col) {
            return None;
        }
        let at = row.checked_mul(16)?.checked_add(hex_cut(col).1.checked_sub(1)?)?;
        let b = *bytes.get(at)?;
        let mut i = numinfo::literal(&format!("0x{b:02X}"))?;
        i.title = format!("Byte 0x{at:x}: 0x{b:02X}");
        return Some(i);
    }
    let last = to.checked_sub(1)?;
    let a = row.checked_mul(16)?.checked_add(hex_cut(col).0)?;
    let b = (last / HEX_ROW).checked_mul(16)?.checked_add(hex_cut(last % HEX_ROW).1)?.min(bytes.len());
    match bytes.get(a..b)? {
        [] => None,
        [one] => numinfo::literal(&format!("0x{one:02X}")),
        many => Some(numinfo::bytes(many)),
    }
}

impl App {
    pub fn quick_doc(&mut self) {
        let Some(dv) = self.active_doc() else { return };
        let rope = dv.doc.rope();
        let sel = dv.doc.sels().primary();
        let head = sel.head;
        let code = !matches!(dv.doc.lang.id, "plaintext" | "markdown");
        let inspected = match &dv.hex {
            Some(h) => hex_value(&h.bytes, rope, sel.from(), sel.to()),
            None if self.config.doc.inspect_numbers => inspect_here(rope, sel, code),
            None => None,
        };
        // The hex view: the server forgot the file and the positions are the dump's; no man either.
        if dv.hex.is_some() {
            return match inspected {
                Some(i) => self.overlay = Overlay::Doc(DocState::new(i.title, i.lines)),
                None => self.set_status("Kein Byte an der Schreibmarke (Hex-Ansicht)"),
            };
        }
        // C names are identifiers (`ptr->read`); elsewhere commands like `iptables-save`.
        let word = if matches!(dv.doc.lang.id, "c" | "cpp") {
            let (a, b) = word_at(rope, head);
            rope.slice(a..b).to_string()
        } else {
            manpage::word_at(rope, head).unwrap_or_default()
        };
        #[cfg(feature = "lsp")]
        let request = {
            use myde_core::textpos::to_lsp_in;
            use myde_lsp::protocol::{path_to_uri, pos_json};
            let params = myde_lsp::serde_json::json!({"textDocument": {"uri": path_to_uri(&dv.doc.path)}, "position": pos_json(to_lsp_in(rope, head, self.lsp.enc_of(&dv.doc.path)))});
            let pending = crate::lsp::Pending::Hover {
                word: word.clone(),
                doc: dv.doc.path.clone(),
                head,
                version: dv.doc.version(),
                inspected: inspected.as_ref().map(|i| i.title.clone()),
            };
            (params, pending)
        };
        // The inspector first, at once; a server's hover goes below it when it answers.
        let shown = inspected.is_some();
        if let Some(info) = inspected {
            self.overlay = Overlay::Doc(DocState::new(info.title, info.lines));
        }
        #[cfg(feature = "lsp")]
        {
            let (params, pending) = request;
            self.lsp.sync(&self.docs);
            if self.lsp.request("textDocument/hover", params, pending).is_some() {
                return;
            }
        }
        if !shown {
            self.show_doc(None, &word);
        }
    }

    /// `myDE.InspectValue`: the inspector alone, also when Ctrl+Q leaves numbers to the hover.
    pub fn inspect_value(&mut self) {
        let info = self.active_doc().and_then(|dv| {
            let s = dv.doc.sels().primary();
            match &dv.hex {
                Some(h) => hex_value(&h.bytes, dv.doc.rope(), s.from(), s.to()),
                None => numinfo::inspect(dv.doc.rope(), s.from(), s.to()),
            }
        });
        match info {
            Some(i) => self.overlay = Overlay::Doc(DocState::new(i.title, i.lines)),
            None => self.set_status("Kein Wert an der Schreibmarke (Zahl, Zeichen, IP-Adresse) und nichts markiert"),
        }
    }

    pub(crate) fn show_doc(&mut self, hover: Option<String>, word: &str) {
        let wants_man = hover.as_deref().is_none_or(|h| h.contains("provided by <"));
        let mut lines: Vec<String> =
            hover.as_deref().map(|h| h.lines().map(str::to_string).collect()).unwrap_or_default();
        if wants_man {
            let lang = self.active_doc().map_or("default", |d| d.doc.lang.id);
            let sections = self.config.doc.man_sections(lang);
            let cmd = self.config.doc.man_program().filter(|_| !sections.is_empty());
            if let Some((section, man)) = cmd.and_then(|c| man_page(&c, &sections, true, word, self.man_width())) {
                if !lines.is_empty() {
                    lines.push(String::new());
                }
                lines.push(man_header(&section, word));
                lines.extend(man);
            }
        }
        if lines.is_empty() {
            self.set_status("Keine Dokumentation gefunden");
            return;
        }
        self.overlay = Overlay::Doc(DocState::new(word, lines));
    }

    /// A late hover for the inspector's popup (`title`): below it, if that popup is still open.
    #[cfg(feature = "lsp")]
    pub(crate) fn hover_below_inspector(&mut self, hover: Option<String>, title: &str) {
        if let (Overlay::Doc(d), Some(h)) = (&mut self.overlay, hover) {
            // Ctrl+Q pressed twice before a slow server answered: one hover is enough.
            let shown = d.lines.iter().any(|l| l == "── Sprachserver ──");
            if d.title == title && !h.trim().is_empty() && !shown {
                d.lines.push(String::new());
                d.lines.push("── Sprachserver ──".into());
                d.lines.extend(h.lines().map(str::to_string));
            }
        }
    }

    /// `MANWIDTH`: the Doc popup's text width (80 % of the screen minus border and margin).
    fn man_width(&self) -> u16 {
        match self.layout.screen.width {
            0 => 80,
            w => ((u32::from(w) * 80 / 100) as u16).saturating_sub(3).clamp(20, 250),
        }
    }

    /// `myDE.ManPage` („Handbuch öffnen…“): asks for a page name.
    pub fn open_man_prompt(&mut self) {
        self.overlay = Overlay::ManPage(TextField::default());
    }

    pub(crate) fn man_prompt_key(&mut self, k: &KeyEvent) -> bool {
        let Overlay::ManPage(f) = &mut self.overlay else { return false };
        match k.code {
            KeyCode::Esc => self.overlay = Overlay::None,
            KeyCode::Enter => {
                let t = f.text.clone();
                self.overlay = Overlay::None;
                self.open_man_page(&t);
            }
            _ => {
                if let Some(fk) = input::field_key(k) {
                    f.apply(fk);
                }
            }
        }
        true
    }

    /// `iptables`, `8 iptables`, `iptables(8)`: the page in the Doc popup; none → `man -k` list.
    pub fn open_man_page(&mut self, query: &str) {
        let (section, name) = match manpage::parse_query(query) {
            Ok(q) => q,
            Err(e) => return self.set_error(e),
        };
        let Some(cmd) = self.config.doc.man_program() else {
            return self.set_error("Handbuchseiten sind abgeschaltet ([doc] man_command = [])");
        };
        let width = self.man_width();
        // Page and `man -k` list share one budget: the prompt never freezes longer than Ctrl+Q.
        let deadline = Instant::now() + MAN_TIMEOUT;
        let (sections, any) = match section {
            Some(s) => (vec![s], false),
            None => (self.config.doc.man_sections(self.active_doc().map_or("default", |d| d.doc.lang.id)), true),
        };
        if let Some((found, page)) = man_page(&cmd, &sections, any, &name, width) {
            let mut lines = vec![man_header(&found, &name)];
            lines.extend(page);
            self.overlay = Overlay::Doc(DocState::new(name, lines));
            return;
        }
        let similar = run_man(&cmd, &["-k", &name], width, deadline).unwrap_or_default();
        let similar: Vec<&str> = similar.lines().filter(|l| !l.trim().is_empty()).collect();
        if similar.is_empty() {
            return self.set_error(format!("Keine Handbuchseite „{name}“ gefunden"));
        }
        let mut lines = vec![format!("Keine Seite „{name}“ – ähnliche Seiten:"), String::new()];
        lines.extend(similar.iter().take(APROPOS_LINES).map(|l| l.to_string()));
        if similar.len() > APROPOS_LINES {
            lines.push(format!("… {} weitere: man -k {name} im Terminal", similar.len() - APROPOS_LINES));
        }
        self.overlay = Overlay::Doc(DocState::new(format!("man -k {name}"), lines));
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
        let man = ["man".to_string()];
        let (section, lines) = man_page(&man, &["3".into()], false, "printf", 80).unwrap();
        assert_eq!(section, "3");
        assert!(lines.iter().any(|l| l.contains("printf")));
        assert!(man_page(&man, &["3".into()], true, "rm -rf", 80).is_none(), "only page names are passed to man");
        assert!(man_page(&man, &["3".into()], true, "-k", 80).is_none());
    }

    #[test]
    fn a_missing_man_program_or_page_gives_nothing() {
        let none = ["/nonexistent/man".to_string()];
        assert!(man_page(&none, &["1".into()], true, "ls", 80).is_none());
        assert!(man_page(&[], &["1".into()], true, "ls", 80).is_none());
        assert_eq!(man_header("8", "iptables"), "── man 8 iptables ──");
        assert_eq!(man_header("", "x"), "── man x ──");
    }

    #[test]
    fn a_marked_name_is_no_value_but_a_marked_number_is() {
        let r = Rope::from_str("printf 42 0x41 cafe a->b");
        assert!(inspect_here(&r, Selection::new(0, 6), false).is_none());
        assert!(inspect_here(&r, Selection::new(10, 14), true).is_some());
        assert!(inspect_here(&r, Selection::new(15, 19), false).is_none(), "a marked word asks for documentation");
        assert!(inspect_here(&r, Selection::caret(8), true).is_some());
        // Marked text that is no value: its bytes in a text file, the documentation in code.
        assert!(inspect_here(&r, Selection::new(20, 24), false).is_some());
        assert!(inspect_here(&r, Selection::new(20, 24), true).is_none());
    }

    #[test]
    fn hex_value_reads_every_place_of_the_dump_without_panic() {
        let bytes: Vec<u8> = (0..=255u8).cycle().skip(30).take(37).collect();
        let r = Rope::from_str(&hexdump::dump(&bytes));
        let n = r.len_chars();
        for from in 0..=n + 2 {
            for to in [from, from + 1, from + 80, n, usize::MAX] {
                let _ = hex_value(&bytes, &r, from, to.max(from));
            }
        }
        // Each pair under the caret is its byte, each ASCII char too.
        for (k, b) in bytes.iter().enumerate() {
            let i = hex_value(&bytes, &r, hexdump::pos_of_byte(k), hexdump::pos_of_byte(k)).unwrap();
            assert!(i.title.ends_with(&format!("0x{b:02X}")), "{k}: {}", i.title);
            let ascii = k / 16 * HEX_ROW + 61 + k % 16;
            assert!(hex_value(&bytes, &r, ascii, ascii).unwrap().title.ends_with(&format!("0x{b:02X}")));
        }
        // Marked across the groups' gap: bytes 7 and 8.
        let (a, z) = (hexdump::pos_of_byte(7), hexdump::pos_of_byte(8) + 2);
        assert_eq!(hex_value(&bytes, &r, a, z).unwrap().title, "2 Bytes");
        assert!(hex_value(&[], &Rope::from_str(&hexdump::dump(&[])), 0, 0).is_some(), "offset 0");
    }
}
