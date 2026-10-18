//! Single-line text input for dialogs.

/// Longest text a paste puts into a field (a find query or file name, not a document).
pub const MAX_CHARS: usize = 10_000;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TextField {
    pub text: String,
    /// Cursor as char index.
    pub cursor: usize,
    /// `sel_from..cursor` is selected: typing replaces it, an arrow key keeps it.
    pub selected: bool,
    /// Start of the selection (char index); meaningful while `selected`.
    pub sel_from: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldKey {
    Left,
    Right,
    Home,
    End,
    Backspace,
    Delete,
    WordBackspace,
    Char(char),
}

impl TextField {
    pub fn new(text: &str) -> Self {
        Self { text: text.into(), cursor: text.chars().count(), selected: false, sel_from: 0 }
    }

    /// Like `new`, with the whole text selected.
    pub fn selected(text: &str) -> Self {
        Self::with_selection(text, 0, text.chars().count())
    }

    /// `from..to` (chars) selected, cursor at `to`.
    pub fn with_selection(text: &str, from: usize, to: usize) -> Self {
        let to = to.min(text.chars().count());
        let from = from.min(to);
        Self { text: text.into(), cursor: to, selected: from < to, sel_from: from }
    }

    fn byte(&self, ci: usize) -> usize {
        self.text.char_indices().nth(ci).map_or(self.text.len(), |(b, _)| b)
    }

    /// Inserts the first line of `text` in one step (replacing a selection); returns true when the
    /// text changed. Line breaks may be LF or CR (terminals paste CR).
    pub fn paste(&mut self, text: &str) -> bool {
        let line = text.split(['\n', '\r']).next().unwrap_or("");
        let mut changed = false;
        if std::mem::take(&mut self.selected) {
            let (a, b) = (self.byte(self.sel_from), self.byte(self.cursor));
            changed = a < b;
            self.text.replace_range(a..b, "");
            self.cursor = self.sel_from;
        }
        let room = MAX_CHARS.saturating_sub(self.text.chars().count());
        let cut = line.char_indices().nth(room).map_or(line.len(), |(b, _)| b);
        let line = &line[..cut];
        let at = self.byte(self.cursor);
        self.text.insert_str(at, line);
        self.cursor += line.chars().count();
        changed || !line.is_empty()
    }

    /// What a field `room` cells wide shows: the text from char `skip` on (scrolled so the cursor
    /// stays visible) and the cursor's cell offset. Widths count cells (CJK = 2).
    pub fn view(&self, room: usize) -> (String, usize, usize) {
        use unicode_width::UnicodeWidthChar;
        let w = |c: char| c.width().unwrap_or(0);
        let chars: Vec<char> = self.text.chars().collect();
        let cursor = self.cursor.min(chars.len());
        let mut skip = 0;
        // Leave one cell for the cursor behind the last char. `before`: cells of `skip..cursor`
        // (kept as a sum: a long pasted query is drawn every frame).
        let mut before: usize = chars[..cursor].iter().map(|&c| w(c)).sum();
        while skip < cursor && before + 1 > room {
            before -= w(chars[skip]);
            skip += 1;
        }
        let mut shown = String::new();
        let mut used = 0;
        for &c in &chars[skip..] {
            if used + w(c) > room {
                break;
            }
            used += w(c);
            shown.push(c);
        }
        (shown, skip, before)
    }

    /// Applies a key; returns true when the text changed.
    pub fn apply(&mut self, k: FieldKey) -> bool {
        if std::mem::take(&mut self.selected) {
            let (a, b) = (self.sel_from, self.cursor);
            match k {
                FieldKey::Home => self.cursor = 0,
                FieldKey::Left => self.cursor = a,
                FieldKey::Right => self.cursor = b,
                FieldKey::End => self.cursor = self.text.chars().count(),
                FieldKey::Backspace | FieldKey::Delete | FieldKey::WordBackspace | FieldKey::Char(_) => {
                    let (ba, bb) = (self.byte(a), self.byte(b));
                    let changed = ba < bb;
                    self.text.replace_range(ba..bb, "");
                    self.cursor = a;
                    return match k {
                        FieldKey::Char(_) => self.apply(k),
                        _ => changed,
                    };
                }
            }
            return false;
        }
        let n = self.text.chars().count();
        match k {
            FieldKey::Left => self.cursor = self.cursor.saturating_sub(1),
            FieldKey::Right => self.cursor = (self.cursor + 1).min(n),
            FieldKey::Home => self.cursor = 0,
            FieldKey::End => self.cursor = n,
            FieldKey::Backspace => {
                if self.cursor == 0 {
                    return false;
                }
                let b = self.byte(self.cursor - 1);
                self.text.remove(b);
                self.cursor -= 1;
                return true;
            }
            FieldKey::Delete => {
                if self.cursor >= n {
                    return false;
                }
                let b = self.byte(self.cursor);
                self.text.remove(b);
                return true;
            }
            FieldKey::WordBackspace => {
                let chars: Vec<char> = self.text.chars().collect();
                let mut p = self.cursor;
                while p > 0 && chars[p - 1] == ' ' {
                    p -= 1;
                }
                while p > 0 && chars[p - 1] != ' ' {
                    p -= 1;
                }
                if p == self.cursor {
                    return false;
                }
                let (a, b) = (self.byte(p), self.byte(self.cursor));
                self.text.replace_range(a..b, "");
                self.cursor = p;
                return true;
            }
            FieldKey::Char(c) => {
                let b = self.byte(self.cursor);
                self.text.insert(b, c);
                self.cursor += 1;
                return true;
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paste_takes_the_first_line_and_is_capped() {
        let mut f = TextField::with_selection("list.c", 0, 4);
        assert!(f.paste("ab\rcd\nef"));
        assert_eq!((f.text.as_str(), f.cursor, f.selected), ("ab.c", 2, false));
        // A huge one-line paste: one insertion, cut at the limit (no quadratic per-char inserts).
        let mut f = TextField::default();
        let t = std::time::Instant::now();
        f.paste(&"ä".repeat(2_000_000));
        assert!(t.elapsed().as_millis() < 500);
        assert_eq!((f.text.chars().count(), f.cursor), (MAX_CHARS, MAX_CHARS));
    }

    #[test]
    fn view_scrolls_to_the_cursor_and_counts_cells() {
        let f = TextField::new("abcdefghij");
        assert_eq!(f.view(5), ("ghij".to_string(), 6, 4));
        let mut f = TextField::new("abcdefghij");
        f.apply(FieldKey::Home);
        assert_eq!(f.view(5), ("abcde".to_string(), 0, 0));
        let f = TextField::new("日本語");
        assert_eq!(f.view(10), ("日本語".to_string(), 0, 6));
        assert_eq!(f.view(4).2, 2);
        // A field full to the limit is drawn in a few milliseconds, not hundreds per frame.
        let f = TextField::new(&"日".repeat(MAX_CHARS));
        let t = std::time::Instant::now();
        for _ in 0..10 {
            assert_eq!(f.view(40), ("日".repeat(19), MAX_CHARS - 19, 38));
        }
        assert!(t.elapsed().as_millis() < 300, "{:?}", t.elapsed());
    }

    #[test]
    fn editing() {
        let mut f = TextField::new("äb");
        assert!(f.apply(FieldKey::Char('c')));
        assert_eq!((f.text.as_str(), f.cursor), ("äbc", 3));
        f.apply(FieldKey::Home);
        assert!(!f.apply(FieldKey::Backspace));
        assert!(f.apply(FieldKey::Delete));
        assert_eq!(f.text, "bc");
        f.apply(FieldKey::End);
        f.apply(FieldKey::Char(' '));
        f.apply(FieldKey::Char('x'));
        assert!(f.apply(FieldKey::WordBackspace));
        assert_eq!(f.text, "bc ");
    }

    #[test]
    fn selected_text_is_replaced_by_typing() {
        let mut f = TextField::selected("total");
        assert!(f.selected);
        assert!(f.apply(FieldKey::Char('s')));
        assert_eq!((f.text.as_str(), f.cursor, f.selected), ("s", 1, false));
        let mut f = TextField::selected("total");
        assert!(f.apply(FieldKey::Backspace));
        assert_eq!((f.text.as_str(), f.cursor, f.selected), ("", 0, false));
        let mut f = TextField::selected("total");
        assert!(f.apply(FieldKey::WordBackspace));
        assert_eq!(f.text, "");
    }

    #[test]
    fn arrows_end_the_selection_without_changing_the_text() {
        let mut f = TextField::selected("total");
        assert!(!f.apply(FieldKey::Right));
        assert_eq!((f.text.as_str(), f.cursor, f.selected), ("total", 5, false));
        f.apply(FieldKey::Char('2'));
        assert_eq!(f.text, "total2");
        let mut f = TextField::selected("total");
        f.apply(FieldKey::Left);
        assert_eq!((f.cursor, f.selected), (0, false));
        f.apply(FieldKey::Char('_'));
        assert_eq!(f.text, "_total");
    }

    #[test]
    fn partial_selection_replaces_only_the_selected_part() {
        let mut f = TextField::with_selection("list.c", 0, 4);
        assert!(f.apply(FieldKey::Char('q')));
        assert_eq!((f.text.as_str(), f.cursor, f.selected), ("q.c", 1, false));
        let mut f = TextField::with_selection("list.c", 0, 4);
        f.apply(FieldKey::Left);
        assert_eq!((f.cursor, f.selected), (0, false));
        let mut f = TextField::with_selection("list.c", 0, 4);
        f.apply(FieldKey::Right);
        assert_eq!((f.cursor, f.selected), (4, false));
        let mut f = TextField::with_selection("list.c", 0, 4);
        assert!(f.apply(FieldKey::Backspace));
        assert_eq!(f.text, ".c");
    }
}
