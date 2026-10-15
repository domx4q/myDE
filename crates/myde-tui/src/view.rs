//! Scroll state of one editor view.

use myde_core::Rope;
use myde_core::text::{char_cols, last_line, line_end, line_start, pos_at_col, visual_col};
use std::cell::RefCell;
use std::rc::Rc;

/// Screen rows of recently asked lines: a very long line is laid out once per call, not once per
/// step. Valid only within one public call (the text may change between calls), so each public
/// method that walks rows starts from a fresh memo.
#[derive(Clone, Default)]
pub(crate) struct RowMemo(RefCell<Vec<(usize, Rows)>>);

/// Screen rows of one line: start offset and start column each.
type Rows = Rc<Vec<(usize, usize)>>;

impl PartialEq for RowMemo {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Eq for RowMemo {}

impl std::fmt::Debug for RowMemo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RowMemo")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ViewState {
    pub top: usize,
    /// First visible visual column.
    pub left: usize,
    pub height: usize,
    pub width: usize,
    /// Scroll to the primary caret on next render.
    pub follow: bool,
    /// Soft wrap: long lines continue on the next screen rows, no horizontal scrolling.
    pub wrap: bool,
    /// With `wrap`: first visible screen row of line `top`.
    pub top_sub: usize,
    /// Tab width of the last render (scrolling by screen rows needs it).
    pub tab: usize,
    pub(crate) memo: RowMemo,
}

impl Default for ViewState {
    fn default() -> Self {
        Self {
            top: 0,
            left: 0,
            height: 20,
            width: 80,
            follow: true,
            wrap: false,
            top_sub: 0,
            tab: 4,
            memo: RowMemo::default(),
        }
    }
}

/// Char offsets (from the line start) where the screen rows of `line` begin when wrapped at
/// `width` columns: after the last space that fits, else hard. Always starts with 0.
pub fn wrap_starts(rope: &Rope, line: usize, width: usize, tab: usize) -> Vec<usize> {
    wrap_rows(rope, line, width, tab).into_iter().map(|r| r.0).collect()
}

/// `wrap_starts` with the visual column each screen row begins at.
pub fn wrap_rows(rope: &Rope, line: usize, width: usize, tab: usize) -> Vec<(usize, usize)> {
    let mut starts = vec![(0, 0)];
    if width == 0 {
        return starts;
    }
    let (ls, le) = (line_start(rope, line), line_end(rope, line));
    let (mut col, mut row_col) = (0, 0);
    // Index and column right after the last space of the current row.
    let mut space: Option<(usize, usize)> = None;
    for (i, c) in rope.slice(ls..le).chars().enumerate() {
        let w = char_cols(c, col, tab);
        while col + w - row_col > width && i > starts.last().map_or(0, |s| s.0) {
            let row = space.take().filter(|s| s.0 > starts.last().map_or(0, |s| s.0)).unwrap_or((i, col));
            starts.push(row);
            row_col = row.1;
        }
        col += w;
        if c == ' ' || c == '\t' {
            space = Some((i + 1, col));
        }
    }
    starts
}

/// A screen row: logical line and row within it.
type Row = (usize, usize);

const H_MARGIN: usize = 4;

impl ViewState {
    fn rows(&self, rope: &Rope, line: usize) -> Rows {
        let mut memo = self.memo.0.borrow_mut();
        if let Some((_, r)) = memo.iter().find(|(l, _)| *l == line) {
            return r.clone();
        }
        if memo.len() >= 64 {
            memo.clear();
        }
        let r = Rc::new(wrap_rows(rope, line, self.width, self.tab));
        memo.push((line, r.clone()));
        r
    }

    /// A copy for one call: tab width `tab`, empty memo.
    fn fresh(&self, tab: usize) -> ViewState {
        ViewState { tab, memo: RowMemo::default(), ..self.clone() }
    }

    /// The screen row holding `pos` (a position on a row start belongs to that row).
    fn row_of(&self, rope: &Rope, pos: usize) -> Row {
        let line = rope.char_to_line(pos);
        let off = pos - line_start(rope, line);
        let sub = self.rows(rope, line).iter().rposition(|&s| s.0 <= off).unwrap_or(0);
        (line, sub)
    }

    fn next_row(&self, rope: &Rope, (line, sub): Row) -> Option<Row> {
        if sub + 1 < self.rows(rope, line).len() {
            Some((line, sub + 1))
        } else {
            (line < last_line(rope)).then_some((line + 1, 0))
        }
    }

    fn prev_row(&self, rope: &Rope, (line, sub): Row) -> Option<Row> {
        match (sub, line) {
            (0, 0) => None,
            (0, _) => Some((line - 1, self.rows(rope, line - 1).len() - 1)),
            _ => Some((line, sub - 1)),
        }
    }

    /// First char of a screen row and its visual column.
    fn row_start(&self, rope: &Rope, (line, sub): Row) -> (usize, usize) {
        let (off, col) = self.rows(rope, line).get(sub).copied().unwrap_or((0, 0));
        (line_start(rope, line) + off, col)
    }

    /// `pos` at column `x` of a screen row, never past the row's end.
    fn pos_in_row(&self, rope: &Rope, row: Row, x: usize) -> usize {
        let (_, col0) = self.row_start(rope, row);
        let pos = pos_at_col(rope, row.0, col0 + x, self.tab);
        match self.rows(rope, row.0).get(row.1 + 1) {
            Some(&(next, _)) => pos.min(line_start(rope, row.0) + next - 1),
            None => pos,
        }
    }

    /// Column of `pos` within its screen row (wrap mode).
    pub fn x_of(&self, rope: &Rope, pos: usize, tab: usize) -> usize {
        let v = self.fresh(tab);
        let (_, col0) = v.row_start(rope, v.row_of(rope, pos));
        visual_col(rope, pos, tab) - col0
    }

    /// One screen row up (`delta` < 0) or down from `pos`, at column `x` of that row (wrap mode).
    pub fn row_step(&self, rope: &Rope, pos: usize, delta: isize, x: usize, tab: usize) -> usize {
        self.rows_step(rope, pos, delta.signum(), x, tab)
    }

    /// `n` screen rows up (< 0) or down from `pos` at column `x` (wrap mode; stops at the ends).
    pub fn rows_step(&self, rope: &Rope, pos: usize, n: isize, x: usize, tab: usize) -> usize {
        let v = self.fresh(tab);
        let mut row = v.row_of(rope, pos);
        for _ in 0..n.unsigned_abs() {
            match if n < 0 { v.prev_row(rope, row) } else { v.next_row(rope, row) } {
                Some(r) => row = r,
                None => break,
            }
        }
        if row == v.row_of(rope, pos) { pos } else { v.pos_in_row(rope, row, x) }
    }

    /// Scrolls so that the screen row of `pos` is in the middle (wrap mode).
    pub fn center_on(&mut self, rope: &Rope, pos: usize, tab: usize) {
        self.tab = tab;
        self.memo = RowMemo::default();
        let mut r = self.row_of(rope, pos.min(rope.len_chars()));
        for _ in 0..self.height / 2 {
            match self.prev_row(rope, r) {
                Some(p) => r = p,
                None => break,
            }
        }
        (self.top, self.top_sub) = r;
        self.follow = false;
        self.memo = RowMemo::default();
    }

    fn ensure_visible_wrapped(&mut self, rope: &Rope, pos: usize) {
        self.left = 0;
        let caret = self.row_of(rope, pos);
        self.top_sub = self.top_sub.min(self.rows(rope, self.top.min(last_line(rope))).len() - 1);
        if caret < (self.top, self.top_sub) {
            (self.top, self.top_sub) = caret;
            return;
        }
        let h = self.height.max(1);
        let mut r = (self.top, self.top_sub);
        for _ in 1..h {
            if r == caret {
                return;
            }
            match self.next_row(rope, r) {
                Some(n) => r = n,
                None => return,
            }
        }
        if r == caret {
            return;
        }
        // The caret's row becomes the last visible one.
        let mut t = caret;
        for _ in 1..h {
            match self.prev_row(rope, t) {
                Some(p) => t = p,
                None => break,
            }
        }
        (self.top, self.top_sub) = t;
    }

    pub fn ensure_visible(&mut self, rope: &Rope, pos: usize, tab: usize) {
        let pos = pos.min(rope.len_chars());
        if self.wrap {
            self.tab = tab;
            self.memo = RowMemo::default();
            self.ensure_visible_wrapped(rope, pos);
            // Not kept in the stored view: the rows of a huge line would stay in memory.
            self.memo = RowMemo::default();
            return;
        }
        let line = rope.char_to_line(pos);
        let h = self.height.max(1);
        if line < self.top {
            self.top = line;
        } else if line >= self.top + h {
            self.top = line + 1 - h;
        }
        let col = visual_col(rope, pos, tab);
        let w = self.width.max(1);
        if col < self.left {
            self.left = col.saturating_sub(H_MARGIN);
        } else if col >= self.left + w {
            self.left = (col + 1 + H_MARGIN).saturating_sub(w);
        }
    }

    pub fn scroll(&mut self, delta: isize, rope: &Rope) {
        if self.wrap {
            self.memo = RowMemo::default();
            let mut r = (self.top.min(last_line(rope)), self.top_sub);
            for _ in 0..delta.unsigned_abs() {
                let n = if delta < 0 { self.prev_row(rope, r) } else { self.next_row(rope, r) };
                match n {
                    Some(n) => r = n,
                    None => break,
                }
            }
            (self.top, self.top_sub) = r;
            self.follow = false;
            self.memo = RowMemo::default();
            return;
        }
        let max = last_line(rope) as isize;
        self.top = (self.top as isize + delta).clamp(0, max) as usize;
        self.follow = false;
    }

    pub fn pos_at(&self, rope: &Rope, x: usize, y: usize, tab: usize) -> usize {
        if self.wrap {
            let v = self.fresh(tab);
            let mut r = (self.top.min(last_line(rope)), self.top_sub);
            for _ in 0..y {
                match v.next_row(rope, r) {
                    Some(n) => r = n,
                    // Below the text: the last row, at the clicked column (as without wrap).
                    None => break,
                }
            }
            return v.pos_in_row(rope, r, x);
        }
        let line = (self.top + y).min(last_line(rope));
        pos_at_col(rope, line, self.left + x, tab)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ensure_visible_scrolls_both_axes() {
        let rope = Rope::from_str(&"x\n".repeat(100));
        let mut v = ViewState { height: 10, width: 20, ..Default::default() };
        v.ensure_visible(&rope, rope.line_to_char(50), 4);
        assert_eq!(v.top, 41);
        v.ensure_visible(&rope, 0, 4);
        assert_eq!(v.top, 0);
        let long = Rope::from_str(&"a".repeat(100));
        v.ensure_visible(&long, 60, 4);
        assert_eq!(v.left, 45);
        assert_eq!(v.pos_at(&long, 0, 0, 4), 45);
    }

    fn wv(width: usize, height: usize) -> ViewState {
        ViewState { wrap: true, width, height, ..Default::default() }
    }

    #[test]
    fn wrap_breaks_after_spaces_else_hard() {
        let r = Rope::from_str("aaa bbb ccc\nxxxxxxxxxx\n\na\tb");
        assert_eq!(wrap_starts(&r, 0, 8, 4), [0, 8], "after the space before ccc");
        assert_eq!(wrap_starts(&r, 0, 5, 4), [0, 4, 8]);
        assert_eq!(wrap_starts(&r, 1, 4, 4), [0, 4, 8], "no space: hard");
        assert_eq!(wrap_starts(&r, 2, 4, 4), [0], "empty line: one row");
        assert_eq!(wrap_starts(&r, 3, 4, 4), [0, 2], "the tab fills up to column 4");
        assert_eq!(wrap_starts(&Rope::from_str("日本語"), 0, 1, 4), [0, 1, 2], "wide chars never loop");
        assert_eq!(wrap_starts(&r, 0, 0, 4), [0], "no width: one row");
    }

    #[test]
    fn wrapped_rows_follow_the_caret_and_scroll() {
        // 10 lines of 30 chars, 10 columns wide: 3 rows each.
        let r = Rope::from_str(&format!("{}\n", "x".repeat(30)).repeat(10));
        let mut v = wv(10, 4);
        v.ensure_visible(&r, r.line_to_char(1) + 25, 4);
        assert_eq!((v.top, v.top_sub, v.left), (0, 2, 0), "the caret's row becomes the last visible one");
        v.ensure_visible(&r, 5, 4);
        assert_eq!((v.top, v.top_sub), (0, 0));
        v.scroll(4, &r);
        assert_eq!((v.top, v.top_sub), (1, 1), "the wheel moves screen rows");
        v.scroll(-2, &r);
        assert_eq!((v.top, v.top_sub), (0, 2));
        v.scroll(-100, &r);
        assert_eq!((v.top, v.top_sub), (0, 0));
    }

    #[test]
    fn a_line_taller_than_the_screen_scrolls_to_the_caret() {
        let r = Rope::from_str(&"y".repeat(100));
        let mut v = wv(10, 3);
        v.ensure_visible(&r, 95, 4);
        assert_eq!((v.top, v.top_sub), (0, 7), "row 9 is the last of 3 visible");
    }

    #[test]
    fn clicks_and_vertical_steps_use_screen_rows() {
        let r = Rope::from_str("aaa bbb ccc\nz");
        let v = wv(8, 5);
        assert_eq!(v.pos_at(&r, 1, 1, 4), 9, "second row of line 0: c at index 9");
        assert_eq!(v.pos_at(&r, 7, 0, 4), 7, "past the row end: before the break");
        assert_eq!(v.pos_at(&r, 0, 2, 4), 12, "next logical line");
        assert_eq!(v.pos_at(&r, 0, 5, 4), 12, "below the text: last row at the clicked column");
        assert_eq!(v.row_step(&r, 1, 1, 1, 4), 9);
        assert_eq!(v.row_step(&r, 9, 1, 1, 4), 13, "x clamped to the short line");
        assert_eq!(v.row_step(&r, 12, -1, 0, 4), 8);
        assert_eq!(v.row_step(&r, 1, -1, 1, 4), 1, "first row: stays");
        assert_eq!(v.x_of(&r, 9, 4), 1);
    }

    #[test]
    fn scroll_clamps() {
        let rope = Rope::from_str("a\nb\nc");
        let mut v = ViewState::default();
        v.scroll(10, &rope);
        assert_eq!(v.top, 2);
        assert!(!v.follow);
        v.scroll(-10, &rope);
        assert_eq!(v.top, 0);
    }
}
