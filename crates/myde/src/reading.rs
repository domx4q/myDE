//! Reading view of Markdown notes (Spec 7.5): line cursor, line selection, copying.

use crate::app::App;
use crate::notes::NOTE_RO;
use myde_core::markdown::{Rendered, render};
use myde_core::{Document, Rope};

#[derive(Default)]
pub struct Reading {
    pub out: Rendered,
    /// Width and document version the lines were made for.
    pub width: usize,
    pub version: Option<u64>,
    pub cursor: usize,
    /// Other end of a line selection.
    pub anchor: Option<usize>,
    pub top: usize,
    /// Rows of the last frame.
    pub height: usize,
    /// Line under a mouse press; a drag from it selects.
    pub press: Option<usize>,
    /// Text of a Find in Path hit and how many times it occurs in the note before the hit: the
    /// cursor goes to the line showing that occurrence (else the first one).
    pub goto_text: Option<(String, usize)>,
    /// Start of the hit F3 went to last, until the cursor moves: the next F3 goes on from there.
    found: Option<usize>,
}

impl Reading {
    pub fn width(&self) -> usize {
        self.width
    }

    /// After a jump from a search hit: show the `nth` occurrence of `text` (next frame).
    pub fn set_goto_text(&mut self, text: String, nth: usize) {
        self.goto_text = Some((text, nth));
    }

    /// Moves to the first match from the cursor line on; returns its index.
    pub fn jump_to_match(&mut self, matches: &[(usize, usize)]) -> Option<usize> {
        let i = myde_core::search::next_index(matches, self.line_start(self.cursor), true)?;
        self.move_to(self.line_of(matches[i].0), false);
        self.found = Some(matches[i].0);
        Some(i)
    }

    pub fn new() -> Reading {
        Reading::default()
    }

    /// Lays the text out again when the width or the document changed.
    pub fn sync(&mut self, doc: &Document, width: usize) {
        let version = doc.version();
        if self.version != Some(version) || self.width != width {
            self.out = render(&doc.contents(), width);
            self.width = width;
            self.version = Some(version);
            self.found = None;
            let last = self.last();
            self.cursor = self.cursor.min(last);
            self.anchor = self.anchor.map(|a| a.min(last));
            self.top = self.top.min(last);
        }
        if let Some((t, nth)) = self.goto_text.take() {
            if !t.is_empty() {
                let texts = self.out.texts();
                let mut seen = 0;
                let mut first = None;
                for (i, l) in texts.iter().enumerate() {
                    let n = l.matches(t.as_str()).count();
                    if n > 0 {
                        first.get_or_insert(i);
                    }
                    if seen + n > nth {
                        first = Some(i);
                        break;
                    }
                    seen += n;
                }
                if let Some(line) = first {
                    self.move_to(line, false);
                }
            }
        }
    }

    /// What the view shows, lines joined with `\n`, for searching.
    pub fn search_text(&self) -> Rope {
        Rope::from_str(&self.out.texts().join("\n"))
    }

    /// Char offset of `line` in `search_text`.
    pub fn line_start(&self, line: usize) -> usize {
        self.out
            .lines
            .iter()
            .take(line)
            .map(|l| l.spans.iter().map(|(t, _)| t.chars().count()).sum::<usize>() + 1)
            .sum()
    }

    /// Line of char offset `pos` in `search_text`.
    pub fn line_of(&self, pos: usize) -> usize {
        let mut start = 0;
        for (i, l) in self.out.lines.iter().enumerate() {
            let end = start + l.spans.iter().map(|(t, _)| t.chars().count()).sum::<usize>();
            if pos <= end {
                return i;
            }
            start = end + 1;
        }
        self.last()
    }

    /// Search matches (char ranges in `search_text`, sorted) as line, first and end column.
    /// One pass over lines and matches: big notes have thousands of hits per frame.
    pub fn hits(&self, matches: &[(usize, usize)]) -> Vec<(usize, usize, usize)> {
        let mut out = Vec::with_capacity(matches.len());
        let mut line = 0;
        let mut start = 0;
        let len = |l: &myde_core::markdown::Line| l.spans.iter().map(|(t, _)| t.chars().count()).sum::<usize>();
        for &(a, b) in matches {
            while line < self.last() && a > start + len(&self.out.lines[line]) {
                start += len(&self.out.lines[line]) + 1;
                line += 1;
            }
            out.push((line, a.saturating_sub(start), b.saturating_sub(start)));
        }
        out
    }

    pub fn last(&self) -> usize {
        self.out.lines.len().saturating_sub(1)
    }

    pub fn sel(&self) -> Option<(usize, usize)> {
        self.anchor.map(|a| (a.min(self.cursor), a.max(self.cursor)))
    }

    pub fn move_to(&mut self, line: usize, extend: bool) {
        if extend {
            self.anchor.get_or_insert(self.cursor);
        } else {
            self.anchor = None;
        }
        self.cursor = line.min(self.last());
        self.found = None;
        self.top = myde_tui::reading::visible_top(self.top, self.cursor, self.height);
    }

    pub fn scroll(&mut self, delta: isize) {
        let max_top = self.out.lines.len().saturating_sub(self.height.max(1));
        self.top = self.top.saturating_add_signed(delta).min(max_top);
        let bottom = self.top + self.height.max(1) - 1;
        let cursor = self.cursor.clamp(self.top, bottom.min(self.last()));
        if cursor != self.cursor {
            self.cursor = cursor;
            self.found = None;
        }
    }

    /// Text for Ctrl+C and a status message.
    fn copy(&self) -> (String, Option<String>) {
        if let Some((a, b)) = self.sel() {
            return (self.out.copy(a, b), None);
        }
        match self.out.lines.get(self.cursor).and_then(|l| l.block) {
            Some(k) => {
                let code = self.out.blocks[k].clone();
                let n = code.lines().count().max(1);
                (code, Some(format!("Codeblock kopiert ({n} Zeilen)")))
            }
            None => (self.out.copy(self.cursor, self.cursor), None),
        }
    }
}

impl App {
    pub(crate) fn reading_active(&self) -> bool {
        self.active_doc().is_some_and(|d| d.reading.is_some())
    }

    fn reading_mut(&mut self) -> Option<&mut Reading> {
        let i = self.active;
        self.docs.get_mut(i).and_then(|d| d.reading.as_mut())
    }

    /// Actions in the reading view. None when the active tab has none or the action is not its own.
    pub(crate) fn reading_dispatch(&mut self, id: &str) -> Option<bool> {
        if !self.reading_active() {
            return None;
        }
        let (base, extend) = match id.strip_suffix("WithSelection") {
            Some(b) => (b, true),
            None => (id, false),
        };
        let r = self.reading_mut()?;
        let page = r.height.saturating_sub(1).max(1);
        let (cur, last) = (r.cursor, r.last());
        match base {
            "EditorUp" => r.move_to(cur.saturating_sub(1), extend),
            "EditorDown" => r.move_to(cur + 1, extend),
            // The view goes along, not only the cursor to its edge.
            "EditorPageUp" => {
                r.top = r.top.saturating_sub(page);
                r.move_to(cur.saturating_sub(page), extend);
            }
            "EditorPageDown" => {
                let max_top = r.out.lines.len().saturating_sub(r.height.max(1));
                r.top = (r.top + page).min(max_top);
                r.move_to(cur + page, extend);
            }
            "EditorTextStart" => r.move_to(0, extend),
            "EditorTextEnd" => r.move_to(last, extend),
            // Esc clears a selection; without one it does what it does elsewhere.
            "EditorEscape" => {
                r.anchor.take()?;
            }
            "$Copy" => {
                let (text, msg) = r.copy();
                self.clipboard.set(text, false);
                if let Some(m) = msg {
                    self.set_status(m);
                }
            }
            _ if crate::actions::is_mutating(base) => self.set_status(format!("Schreibgeschützt: {NOTE_RO}")),
            _ => return None,
        }
        Some(true)
    }

    /// F3/Shift+F3/Enter: next or previous hit after the current one (or the cursor line).
    pub(crate) fn reading_find_step(&mut self, matches: &[(usize, usize)], forward: bool) {
        let current = match &self.overlay {
            crate::overlay::Overlay::Find(fs) => fs.current,
            _ => None,
        };
        let Some(r) = self.reading_mut() else { return };
        let pos = match current.and_then(|i| matches.get(i)).map(|m| m.0).or(r.found) {
            Some(at) if forward => at + 1,
            Some(at) => at,
            None => r.line_start(r.cursor),
        };
        let Some(i) = myde_core::search::next_index(matches, pos, forward) else {
            return self.set_status("Keine Treffer");
        };
        let line = r.line_of(matches[i].0);
        r.move_to(line, false);
        r.found = Some(matches[i].0);
        if let crate::overlay::Overlay::Find(fs) = &mut self.overlay {
            fs.current = Some(i);
        }
    }

    /// Mouse down in the reading view at row `row` of the view.
    pub(crate) fn reading_press(&mut self, row: usize) {
        if let Some(r) = self.reading_mut() {
            let line = (r.top + row).min(r.last());
            r.move_to(line, false);
            r.press = Some(line);
        }
    }

    pub(crate) fn reading_drag(&mut self, row: usize) {
        if let Some(r) = self.reading_mut() {
            if let Some(p) = r.press {
                let line = (r.top + row).min(r.last());
                r.anchor = (line != p).then_some(p);
                r.cursor = line;
                r.top = myde_tui::reading::visible_top(r.top, r.cursor, r.height);
            }
        }
    }

    pub(crate) fn reading_release(&mut self) {
        if let Some(r) = self.reading_mut() {
            r.press = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hits_of_a_large_note_are_fast() {
        let src: String = (0..2000).map(|i| format!("Zeile {i} mit etwas Text, der viele e enthält.\n\n")).collect();
        let mut r = Reading::new();
        r.sync(&Document::new("x.md".into(), &src), 80);
        let re = myde_core::search::Regex::new("e").unwrap();
        let matches = myde_core::search::find_all(&r.search_text(), &re);
        assert!(matches.len() >= 10_000, "{}", matches.len());
        let t = std::time::Instant::now();
        let hits = r.hits(&matches);
        assert!(t.elapsed() < std::time::Duration::from_millis(100), "{:?}", t.elapsed());
        assert_eq!(hits.len(), matches.len());
        assert_eq!(hits[0], (0, 1, 2), "first `e` of `Zeile 0`");
        for k in [0, 1, 777, 5000, matches.len() - 1] {
            let (a, b) = matches[k];
            let line = r.line_of(a);
            let start = r.line_start(line);
            assert_eq!(hits[k], (line, a - start, b - start), "hit {k}");
        }
    }
}
