//! Character selection over plain lines (doc popup, Run window): positions are (line, char column).

/// Anchor and head; `head` is where the mouse or Shift+arrow is. Columns may lie past the line end
/// (a drag right of the text): they count as the line end.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TextSel {
    pub anchor: (usize, usize),
    pub head: (usize, usize),
}

fn len(lines: &[String], l: usize) -> usize {
    lines.get(l).map_or(0, |s| s.chars().count())
}

impl TextSel {
    pub fn caret(p: (usize, usize)) -> Self {
        Self { anchor: p, head: p }
    }

    /// Everything.
    pub fn all(lines: &[String]) -> Self {
        let last = lines.len().saturating_sub(1);
        Self { anchor: (0, 0), head: (last, len(lines, last)) }
    }

    /// Start and end, start first; columns clamped to the line length.
    pub fn ordered(&self, lines: &[String]) -> ((usize, usize), (usize, usize)) {
        let clamp = |(l, c): (usize, usize)| (l, c.min(len(lines, l)));
        let (a, b) = (clamp(self.anchor), clamp(self.head));
        if a <= b { (a, b) } else { (b, a) }
    }

    pub fn is_empty(&self, lines: &[String]) -> bool {
        let (a, b) = self.ordered(lines);
        a == b
    }

    /// Selected columns `from..to` of line `l` (to = usize::MAX: through the line end, newline included).
    pub fn cols_in(&self, lines: &[String], l: usize) -> Option<(usize, usize)> {
        let ((al, ac), (bl, bc)) = self.ordered(lines);
        if l < al || l > bl || (al, ac) == (bl, bc) {
            return None;
        }
        let from = if l == al { ac } else { 0 };
        let to = if l == bl { bc } else { usize::MAX };
        (from < to).then_some((from, to))
    }

    /// Like `cols_in` without the lines (screen cells: past the text counts as well).
    pub fn cells_in(&self, l: usize) -> Option<(usize, usize)> {
        let (a, b) = if self.anchor <= self.head { (self.anchor, self.head) } else { (self.head, self.anchor) };
        if l < a.0 || l > b.0 || a == b {
            return None;
        }
        let from = if l == a.0 { a.1 } else { 0 };
        let to = if l == b.0 { b.1 } else { usize::MAX };
        (from < to).then_some((from, to))
    }

    /// The selected text, lines joined with `\n`.
    pub fn text(&self, lines: &[String]) -> String {
        let ((al, ac), (bl, bc)) = self.ordered(lines);
        let mut out = String::new();
        for (l, line) in lines.iter().enumerate().take(bl + 1).skip(al) {
            let chars = line.chars();
            let from = if l == al { ac } else { 0 };
            if l == bl {
                out.extend(chars.skip(from).take(bc.saturating_sub(from)));
            } else {
                out.extend(chars.skip(from));
                out.push('\n');
            }
        }
        out
    }

    /// Shift+←/→: the head one character on, across line ends.
    pub fn step_char(&mut self, lines: &[String], forward: bool) {
        let (l, c) = (self.head.0, self.head.1.min(len(lines, self.head.0)));
        self.head = if forward {
            if c < len(lines, l) {
                (l, c + 1)
            } else if l + 1 < lines.len() {
                (l + 1, 0)
            } else {
                (l, c)
            }
        } else if c > 0 {
            (l, c - 1)
        } else if l > 0 {
            (l - 1, len(lines, l - 1))
        } else {
            (0, 0)
        };
    }

    /// Shift+↑/↓/PgUp/PgDn: the head `delta` lines on, same column.
    pub fn step_line(&mut self, lines: &[String], delta: isize) {
        let last = lines.len().saturating_sub(1) as isize;
        let l = (self.head.0 as isize + delta).clamp(0, last) as usize;
        self.head = (l, self.head.1);
    }

    /// Whole lines from the anchor's line to the head's line (Shift+↑/↓ in the Run window).
    pub fn step_whole_lines(&mut self, lines: &[String], delta: isize) {
        self.step_line(lines, delta);
        if self.head.0 >= self.anchor.0 {
            self.anchor.1 = 0;
            self.head.1 = len(lines, self.head.0);
        } else {
            self.anchor.1 = len(lines, self.anchor.0);
            self.head.1 = 0;
        }
    }
}

/// Word around column `col` of `line` (double click): letters, digits and `_`, else the single char.
pub fn word_at(line: &str, col: usize) -> (usize, usize) {
    let chars: Vec<char> = line.chars().collect();
    if col >= chars.len() {
        return (chars.len(), chars.len());
    }
    let word = |c: char| c.is_alphanumeric() || c == '_';
    if !word(chars[col]) {
        return (col, col + 1);
    }
    let from = (0..col).rev().take_while(|&i| word(chars[i])).last().unwrap_or(col);
    let to = (col..chars.len()).find(|&i| !word(chars[i])).unwrap_or(chars.len());
    (from, to)
}

/// Screen cells `ch` takes in a console.
fn cells(ch: char) -> usize {
    unicode_width::UnicodeWidthChar::width(ch).unwrap_or(1)
}

/// The part of a console row in screen cells `from..to`: wide characters take two cells, combining
/// ones none (they stay with their base character).
pub fn cell_slice(line: &str, from: usize, to: usize) -> String {
    let mut end = 0;
    let mut inside = false;
    line.chars()
        .filter(|&ch| {
            if cells(ch) > 0 {
                let start = end;
                end += cells(ch);
                inside = end > from && start < to;
            }
            inside
        })
        .collect()
}

/// `word_at` in screen cells: the cells of the word that covers `cell`.
pub fn word_cells(line: &str, cell: usize) -> (usize, usize) {
    let ends = line.chars().scan(0, |end, ch| {
        *end += cells(ch);
        Some(*end)
    });
    let (a, b) = word_at(line, ends.take_while(|&end| end <= cell).count());
    let width = |n: usize| line.chars().take(n).map(cells).sum();
    (width(a), width(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(s: &str) -> Vec<String> {
        s.lines().map(str::to_string).collect()
    }

    #[test]
    fn text_across_lines_and_backwards() {
        let l = lines("hello world\nzweite Zeile\nende");
        let s = TextSel { anchor: (0, 6), head: (1, 6) };
        assert_eq!(s.text(&l), "world\nzweite");
        let back = TextSel { anchor: (1, 6), head: (0, 6) };
        assert_eq!(back.text(&l), "world\nzweite");
        assert_eq!(TextSel::all(&l).text(&l), "hello world\nzweite Zeile\nende");
        assert_eq!(TextSel { anchor: (0, 6), head: (0, 99) }.text(&l), "world", "past the end = line end");
        assert!(TextSel::caret((1, 3)).is_empty(&l));
    }

    #[test]
    fn cols_per_line() {
        let l = lines("abc\ndef\nghi");
        let s = TextSel { anchor: (0, 1), head: (2, 2) };
        assert_eq!(s.cols_in(&l, 0), Some((1, usize::MAX)));
        assert_eq!(s.cols_in(&l, 1), Some((0, usize::MAX)));
        assert_eq!(s.cols_in(&l, 2), Some((0, 2)));
        assert_eq!(TextSel::caret((1, 1)).cols_in(&l, 1), None);
        assert_eq!(TextSel { anchor: (1, 9), head: (0, 2) }.cells_in(1), Some((0, 9)));
    }

    #[test]
    fn steps_and_umlauts() {
        let l = lines("äb\ncd");
        let mut s = TextSel::caret((0, 1));
        s.step_char(&l, true);
        s.step_char(&l, true);
        assert_eq!(s.head, (1, 0));
        assert_eq!(s.text(&l), "b\n");
        for _ in 0..3 {
            s.step_char(&l, false);
        }
        assert_eq!((s.head, s.text(&l).as_str()), ((0, 0), "ä"), "backwards selection");
        let mut w = TextSel::caret((0, 1));
        w.step_whole_lines(&l, 1);
        assert_eq!(w.text(&l), "äb\ncd");
        w.step_whole_lines(&l, -1);
        assert_eq!(w.text(&l), "äb");
    }

    #[test]
    fn words() {
        assert_eq!(word_at("a.c:3: undeclared_x here", 10), (7, 19));
        assert_eq!(word_at("a.c", 1), (1, 2));
        assert_eq!(word_at("ab", 5), (2, 2));
    }
}
