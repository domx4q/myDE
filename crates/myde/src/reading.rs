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
    /// Text of a Find in Path hit: the cursor goes to the first line showing it.
    pub goto_text: Option<String>,
}

impl Reading {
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
            let last = self.last();
            self.cursor = self.cursor.min(last);
            self.anchor = self.anchor.map(|a| a.min(last));
            self.top = self.top.min(last);
        }
        if let Some(t) = self.goto_text.take()
            && let Some(line) = self.out.texts().iter().position(|l| l.contains(t.as_str()))
        {
            self.move_to(line, false);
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

    /// Search matches (char ranges in `search_text`) as line, first and end column.
    pub fn hits(&self, matches: &[(usize, usize)]) -> Vec<(usize, usize, usize)> {
        matches
            .iter()
            .map(|&(a, b)| {
                let line = self.line_of(a);
                let start = self.line_start(line);
                (line, a - start, b - start)
            })
            .collect()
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
        self.top = myde_tui::reading::visible_top(self.top, self.cursor, self.height);
    }

    pub fn scroll(&mut self, delta: isize) {
        let max_top = self.out.lines.len().saturating_sub(self.height.max(1));
        self.top = self.top.saturating_add_signed(delta).min(max_top);
        let bottom = self.top + self.height.max(1) - 1;
        self.cursor = self.cursor.clamp(self.top, bottom.min(self.last()));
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
            "EditorPageUp" => r.move_to(cur.saturating_sub(page), extend),
            "EditorPageDown" => r.move_to(cur + page, extend),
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
        let pos = match current.and_then(|i| matches.get(i)) {
            Some(m) if forward => m.0 + 1,
            Some(m) => m.0,
            None => r.line_start(r.cursor),
        };
        let Some(i) = myde_core::search::next_index(matches, pos, forward) else {
            return self.set_status("Keine Treffer");
        };
        let line = r.line_of(matches[i].0);
        r.move_to(line, false);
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
        if let Some(r) = self.reading_mut()
            && let Some(p) = r.press
        {
            let line = (r.top + row).min(r.last());
            r.anchor = (line != p).then_some(p);
            r.cursor = line;
            r.top = myde_tui::reading::visible_top(r.top, r.cursor, r.height);
        }
    }

    pub(crate) fn reading_release(&mut self) {
        if let Some(r) = self.reading_mut() {
            r.press = None;
        }
    }

    pub(crate) fn reading_wheel(&mut self, down: bool) -> bool {
        match self.reading_mut() {
            Some(r) => {
                r.scroll(if down { 3 } else { -3 });
                true
            }
            None => false,
        }
    }
}
