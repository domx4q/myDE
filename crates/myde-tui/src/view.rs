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
    /// Folded lines: inclusive ranges, sorted, never line 0, never overlapping (Spec 12.2).
    pub hidden: Vec<(usize, usize)>,
    /// Text shown before a char that is not part of the document (parameter name hints,
    /// Spec 13.5): position and width in columns, sorted by position.
    pub inlays: Vec<(usize, usize)>,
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
            hidden: Vec::new(),
            inlays: Vec::new(),
            memo: RowMemo::default(),
        }
    }
}

/// One screen row of the editor: chars `from..to` of `line`, shown from visual column `col`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VisRow {
    pub line: usize,
    /// Row within the line (wrap).
    pub sub: usize,
    pub from: usize,
    pub to: usize,
    /// First visual column shown: the row start with wrap, the scroll column without.
    pub col: usize,
    /// The line's last row.
    pub last: bool,
}

/// Char offsets (from the line start) where the screen rows of `line` begin when wrapped at
/// `width` columns: after the last space that fits, else hard. Always starts with 0.
pub fn wrap_starts(rope: &Rope, line: usize, width: usize, tab: usize) -> Vec<usize> {
    wrap_rows(rope, line, width, tab).into_iter().map(|r| r.0).collect()
}

/// `wrap_starts` with the visual column each screen row begins at.
pub fn wrap_rows(rope: &Rope, line: usize, width: usize, tab: usize) -> Vec<(usize, usize)> {
    wrap_rows_in(rope, line, width, tab, &[])
}

/// Width of the hints `inlays` (sorted) at positions `from..=to`.
pub(crate) fn inlay_width(inlays: &[(usize, usize)], from: usize, to: usize) -> usize {
    let i = inlays.partition_point(|h| h.0 < from);
    inlays[i..].iter().take_while(|h| h.0 <= to).map(|h| h.1).sum()
}

/// `wrap_rows` with hints shown before chars (their columns count, tabs keep their stops).
fn wrap_rows_in(rope: &Rope, line: usize, width: usize, tab: usize, inlays: &[(usize, usize)]) -> Vec<(usize, usize)> {
    let mut starts = vec![(0, 0)];
    if width == 0 {
        return starts;
    }
    let (ls, le) = (line_start(rope, line), line_end(rope, line));
    // `pure`: the text's own column (tab stops); `col`: with the hints before it.
    let (mut pure, mut col, mut row_col) = (0, 0, 0);
    // Index and column right after the last space of the current row.
    let mut space: Option<(usize, usize)> = None;
    // The hints of this line in order: walked along with the chars instead of searched for each
    // char, which made long wrapped lines several times slower to draw.
    let mut hints = inlays[inlays.partition_point(|h| h.0 < ls)..].iter().peekable();
    for (i, c) in rope.slice(ls..le).chars().enumerate() {
        let own = char_cols(c, pure, tab);
        let mut w = own;
        while let Some(h) = hints.next_if(|h| h.0 <= ls + i) {
            w += h.1;
        }
        while col + w - row_col > width && i > starts.last().map_or(0, |s| s.0) {
            let row = space.take().filter(|s| s.0 > starts.last().map_or(0, |s| s.0)).unwrap_or((i, col));
            starts.push(row);
            row_col = row.1;
        }
        pure += own;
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

/// Columns the char at the caret takes on screen: 2 for a wide char (CJK, emoji), else 1 (a tab
/// or the line end shows blank cells, the caret fits on its first one).
fn caret_cols(rope: &Rope, pos: usize) -> usize {
    match rope.get_char(pos) {
        Some(c) if c != '\t' && unicode_width::UnicodeWidthChar::width(c) == Some(2) => 2,
        _ => 1,
    }
}

/// The columns kept beside the caret when scrolling sideways: fewer in a narrow view, so the
/// caret itself always fits.
fn h_margin(width: usize) -> usize {
    H_MARGIN.min(width.saturating_sub(1) / 2)
}

// The one mapping of lines to screen rows (Spec 12.2): soft wrap splits a line into rows, folded
// lines have none. Everything that walks rows (drawing, arrows, paging, clicks, scrolling) goes
// through `next_row`/`prev_row`.
impl ViewState {
    fn rows(&self, rope: &Rope, line: usize) -> Rows {
        let mut memo = self.memo.0.borrow_mut();
        if let Some((_, r)) = memo.iter().find(|(l, _)| *l == line) {
            return r.clone();
        }
        if memo.len() >= 64 {
            memo.clear();
        }
        let r = Rc::new(wrap_rows_in(rope, line, self.width, self.tab, &self.inlays));
        memo.push((line, r.clone()));
        r
    }

    /// Number of screen rows of `line` (1 without wrap).
    fn row_count(&self, rope: &Rope, line: usize) -> usize {
        if self.wrap { self.rows(rope, line).len() } else { 1 }
    }

    /// The folded range `line` lies in.
    fn hidden_range(&self, line: usize) -> Option<(usize, usize)> {
        let i = self.hidden.partition_point(|h| h.1 < line);
        self.hidden.get(i).copied().filter(|h| h.0 <= line)
    }

    /// `line`, or the visible line its fold hangs from.
    pub fn visible_line(&self, line: usize) -> usize {
        self.hidden_range(line).map_or(line, |h| h.0.saturating_sub(1))
    }

    /// The next visible line above or below `line` (folds skipped); `None` past `last`.
    pub fn step_line(&self, line: usize, down: bool, last: usize) -> Option<usize> {
        if !down {
            return line.checked_sub(1).map(|p| self.visible_line(p));
        }
        let next = self.hidden_range(line + 1).map_or(line + 1, |h| h.1 + 1);
        (next <= last).then_some(next)
    }

    /// A copy for one call: tab width `tab`, empty memo.
    fn fresh(&self, tab: usize) -> ViewState {
        ViewState { tab, memo: RowMemo::default(), ..self.clone() }
    }

    /// The first visible row: `top`, moved out of a fold and into the text.
    fn top_row(&self, rope: &Rope) -> Row {
        let line = self.visible_line(self.top.min(last_line(rope)));
        let sub = if line == self.top { self.top_sub.min(self.row_count(rope, line) - 1) } else { 0 };
        (line, sub)
    }

    /// The screen row holding `pos` (a position on a row start belongs to that row); a position
    /// in folded lines belongs to the fold's last visible row.
    fn row_of(&self, rope: &Rope, pos: usize) -> Row {
        let line = rope.char_to_line(pos);
        let shown = self.visible_line(line);
        if shown != line {
            return (shown, self.row_count(rope, shown) - 1);
        }
        if !self.wrap {
            return (line, 0);
        }
        let off = pos - line_start(rope, line);
        let sub = self.rows(rope, line).iter().rposition(|&s| s.0 <= off).unwrap_or(0);
        (line, sub)
    }

    fn next_row(&self, rope: &Rope, (line, sub): Row) -> Option<Row> {
        if sub + 1 < self.row_count(rope, line) {
            return Some((line, sub + 1));
        }
        let next = match self.hidden_range(line + 1) {
            Some(h) => h.1 + 1,
            None => line + 1,
        };
        (next <= last_line(rope)).then_some((next, 0))
    }

    fn prev_row(&self, rope: &Rope, (line, sub): Row) -> Option<Row> {
        if sub > 0 {
            return Some((line, sub - 1));
        }
        let prev = self.visible_line(line.checked_sub(1)?);
        Some((prev, self.row_count(rope, prev) - 1))
    }

    /// First char of a screen row and its visual column.
    fn row_start(&self, rope: &Rope, (line, sub): Row) -> (usize, usize) {
        if !self.wrap {
            return (line_start(rope, line), 0);
        }
        let (off, col) = self.rows(rope, line).get(sub).copied().unwrap_or((0, 0));
        (line_start(rope, line) + off, col)
    }

    /// Screen rows or columns differ from lines and text columns (wrap, folds or hints): moving
    /// by rows must go through this mapping.
    pub fn rows_differ(&self) -> bool {
        self.wrap || !self.hidden.is_empty() || !self.inlays.is_empty()
    }

    /// Number of screen rows of `line` (hints and wrap counted).
    pub fn line_rows(&self, rope: &Rope, line: usize, tab: usize) -> usize {
        self.fresh(tab).row_count(rope, line)
    }

    /// Column of `pos` on screen: its visual column plus the hints before it on its line (a
    /// hint at `pos` itself too: the caret stands after it).
    pub fn display_col(&self, rope: &Rope, pos: usize, tab: usize) -> usize {
        let ls = line_start(rope, rope.char_to_line(pos));
        visual_col(rope, pos, tab) + inlay_width(&self.inlays, ls, pos)
    }

    /// The char of `line` shown at screen column `col` (a hint's columns belong to the char
    /// after it); past the end: the line end.
    fn pos_at_display(&self, rope: &Rope, line: usize, col: usize) -> usize {
        if self.inlays.is_empty() {
            return pos_at_col(rope, line, col, self.tab);
        }
        let (ls, le) = (line_start(rope, line), line_end(rope, line));
        let (mut pure, mut at) = (0, 0);
        for (i, c) in rope.slice(ls..le).chars().enumerate() {
            let w = char_cols(c, pure, self.tab);
            at += inlay_width(&self.inlays, ls + i, ls + i) + w;
            if col < at {
                return ls + i;
            }
            pure += w;
        }
        le
    }

    /// `pos` at column `x` of a screen row (counted from the row start), never past the row's end.
    fn pos_in_row(&self, rope: &Rope, row: Row, x: usize) -> usize {
        let (_, col0) = self.row_start(rope, row);
        // `x` may be `usize::MAX` (Vim's goal after `$`): the row's end.
        let pos = self.pos_at_display(rope, row.0, col0.saturating_add(x));
        match self.wrap.then(|| self.rows(rope, row.0).get(row.1 + 1).copied()).flatten() {
            Some((next, _)) => pos.min(line_start(rope, row.0) + next - 1),
            None => pos,
        }
    }

    /// Column of `pos` within its screen row (the visual column without wrap).
    pub fn x_of(&self, rope: &Rope, pos: usize, tab: usize) -> usize {
        let v = self.fresh(tab);
        let (_, col0) = v.row_start(rope, v.row_of(rope, pos));
        v.display_col(rope, pos, tab).saturating_sub(col0)
    }

    /// One screen row up (`delta` < 0) or down from `pos`, at column `x` of that row.
    pub fn row_step(&self, rope: &Rope, pos: usize, delta: isize, x: usize, tab: usize) -> usize {
        self.rows_step(rope, pos, delta.signum(), x, tab)
    }

    /// `n` screen rows up (< 0) or down from `pos` at column `x` (stops at the ends).
    pub fn rows_step(&self, rope: &Rope, pos: usize, n: isize, x: usize, tab: usize) -> usize {
        let v = self.fresh(tab);
        let start = v.row_of(rope, pos);
        let mut row = start;
        for _ in 0..n.unsigned_abs() {
            match if n < 0 { v.prev_row(rope, row) } else { v.next_row(rope, row) } {
                Some(r) => row = r,
                None => break,
            }
        }
        let inside = v.visible_line(rope.char_to_line(pos)) == rope.char_to_line(pos);
        if row == start && inside { pos } else { v.pos_in_row(rope, row, x) }
    }

    /// Scrolls so that the screen row of `pos` is in the middle.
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

    fn ensure_visible_rows(&mut self, rope: &Rope, pos: usize) {
        let caret = self.row_of(rope, pos);
        let top = self.top_row(rope);
        if caret < top {
            (self.top, self.top_sub) = caret;
            return;
        }
        (self.top, self.top_sub) = top;
        let h = self.height.max(1);
        let mut r = top;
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
        self.tab = tab;
        self.memo = RowMemo::default();
        self.ensure_visible_rows(rope, pos);
        // Not kept in the stored view: the rows of a huge line would stay in memory.
        self.memo = RowMemo::default();
        if self.wrap {
            self.left = 0;
            return;
        }
        let col = self.display_col(rope, pos, tab);
        let w = self.width.max(1);
        let cw = caret_cols(rope, pos).min(w);
        if col < self.left {
            self.left = col.saturating_sub(h_margin(w));
        } else if col + cw > self.left + w {
            self.left = (col + cw + h_margin(w)).saturating_sub(w);
        }
    }

    /// New text width. Without wrap a wider view scrolls no further right than the caret at `pos`
    /// needs: a window made wider shows the line starts again, not empty columns.
    pub fn set_width(&mut self, width: usize, rope: &Rope, pos: usize, tab: usize) {
        if width > self.width && !self.wrap {
            let pos = pos.min(rope.len_chars());
            let col = self.display_col(rope, pos, tab);
            let cw = caret_cols(rope, pos).min(width.max(1));
            self.left = self.left.min((col + cw + h_margin(width)).saturating_sub(width));
        }
        self.width = width;
    }

    /// The caret at `pos` is on screen (its row drawn and, without wrap, its column).
    pub fn shows(&self, rope: &Rope, pos: usize, tab: usize) -> bool {
        let v = self.fresh(tab);
        let pos = pos.min(rope.len_chars());
        let caret = v.row_of(rope, pos);
        let mut r = Some(v.top_row(rope));
        for _ in 0..self.height {
            match r {
                Some(row) if row == caret => {
                    let col = self.display_col(rope, pos, tab);
                    let (w, cw) = (self.width.max(1), caret_cols(rope, pos).min(self.width.max(1)));
                    return self.wrap || (col >= self.left && col + cw <= self.left + w);
                }
                Some(row) => r = v.next_row(rope, row),
                None => return false,
            }
        }
        false
    }

    /// Moves the view by `delta` screen rows.
    pub fn scroll(&mut self, delta: isize, rope: &Rope) {
        self.memo = RowMemo::default();
        let mut r = self.top_row(rope);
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
    }

    /// The screen row `y` (from the top of the view); `None` below the text.
    fn row_at(&self, rope: &Rope, y: usize) -> Option<Row> {
        let mut r = self.top_row(rope);
        for _ in 0..y {
            r = self.next_row(rope, r)?;
        }
        Some(r)
    }

    /// The line on screen row `y`; `None` below the text.
    pub fn line_at_row(&self, rope: &Rope, y: usize) -> Option<usize> {
        self.fresh(self.tab).row_at(rope, y).map(|r| r.0)
    }

    /// `pos` at column `x` of screen row `y` counted from the row start (not the screen: without
    /// wrap the scroll column is not added).
    pub fn pos_in_screen_row(&self, rope: &Rope, x: usize, y: usize, tab: usize) -> usize {
        let v = self.fresh(tab);
        let mut r = v.top_row(rope);
        for _ in 0..y {
            match v.next_row(rope, r) {
                Some(n) => r = n,
                None => break,
            }
        }
        v.pos_in_row(rope, r, x)
    }

    /// The char under screen cell (`x`, `y`); below the text: the last row at that column.
    pub fn pos_at(&self, rope: &Rope, x: usize, y: usize, tab: usize) -> usize {
        let v = self.fresh(tab);
        let mut r = v.top_row(rope);
        for _ in 0..y {
            match v.next_row(rope, r) {
                Some(n) => r = n,
                None => break,
            }
        }
        let x = if self.wrap { x } else { self.left.saturating_add(x) };
        v.pos_in_row(rope, r, x)
    }

    /// The rows the editor shows, from the top, at most `height`.
    pub fn visible_rows(&self, rope: &Rope, tab: usize) -> Vec<VisRow> {
        let v = self.fresh(tab);
        let mut out = Vec::with_capacity(self.height);
        let mut r = Some(v.top_row(rope));
        while let Some(row) = r {
            if out.len() >= self.height {
                break;
            }
            let (line, sub) = row;
            let (ls, le) = (line_start(rope, line), line_end(rope, line));
            let n = v.row_count(rope, line);
            let last = sub + 1 >= n;
            let (from, col) = v.row_start(rope, row);
            let to = if last { le } else { v.row_start(rope, (line, sub + 1)).0 };
            out.push(VisRow { line, sub, from: from.max(ls), to, col: if self.wrap { col } else { self.left }, last });
            r = v.next_row(rope, row);
        }
        out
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
    fn a_goal_past_every_column_means_the_row_end() {
        let r = Rope::from_str("aaa bbb ccc\nddd eee fff\n");
        let v = wv(8, 5);
        assert_eq!(v.rows_step(&r, 0, 1, usize::MAX, 4), 11, "the end of line 0's second row");
        assert_eq!(v.rows_step(&r, 1, 2, usize::MAX, 4), 19, "before the break of line 1");
        assert_eq!(v.pos_in_screen_row(&r, usize::MAX, 0, 4), 7);
        let flat = ViewState { left: 3, hidden: vec![(5, 6)], ..wv(8, 5) };
        assert_eq!(ViewState { wrap: false, ..flat }.pos_at(&r, usize::MAX, 0, 4), 11);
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

    /// Lines 2–4 hidden (folded under line 1).
    fn folded(height: usize, wrap: bool) -> ViewState {
        ViewState { height, width: 20, wrap, hidden: vec![(2, 4)], ..Default::default() }
    }

    #[test]
    fn hidden_lines_are_skipped() {
        let r = Rope::from_str("l0\nl1\nl2\nl3\nl4\nl5\nl6\n");
        for wrap in [false, true] {
            let mut v = folded(3, wrap);
            let at = |l: usize| r.line_to_char(l);
            assert_eq!(v.row_step(&r, at(1), 1, 0, 4), at(5), "wrap {wrap}");
            assert_eq!(v.row_step(&r, at(5) + 1, -1, 1, 4), at(1) + 1);
            assert_eq!(v.rows_step(&r, at(0), 3, 0, 4), at(6));
            let lines: Vec<usize> = v.visible_rows(&r, 4).iter().map(|x| x.line).collect();
            assert_eq!(lines, [0, 1, 5]);
            assert_eq!(v.pos_at(&r, 0, 2, 4), at(5));
            assert_eq!(v.line_at_row(&r, 2), Some(5));
            assert_eq!(v.line_at_row(&r, 9), None, "below the text");
            v.ensure_visible(&r, at(6), 4);
            assert_eq!((v.top, v.top_sub), (1, 0), "rows 1, 5, 6");
            v.scroll(1, &r);
            assert_eq!(v.top, 5);
            v.scroll(-1, &r);
            assert_eq!(v.top, 1);
            v.center_on(&r, at(5), 4);
            assert_eq!(v.top, 1, "one row above line 5 is line 1");
            // A position inside the hidden lines counts as the header's row.
            assert_eq!(v.row_step(&r, at(3), 1, 0, 4), at(5));
            // The top line itself hidden: the view starts at the header.
            v.top = 3;
            assert_eq!(v.visible_rows(&r, 4)[0].line, 1);
        }
    }

    #[test]
    fn visible_rows_without_wrap_start_at_the_scroll_column() {
        let r = Rope::from_str("abcdef\nxy");
        let v = ViewState { height: 5, width: 3, left: 2, ..Default::default() };
        let rows = v.visible_rows(&r, 4);
        assert_eq!(rows.len(), 2);
        assert_eq!((rows[0].line, rows[0].from, rows[0].to, rows[0].col, rows[0].last), (0, 0, 6, 2, true));
        assert_eq!(v.pos_at(&r, 1, 0, 4), 3, "left 2 + x 1");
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

    #[test]
    fn inlay_hints_shift_columns_and_clicks() {
        let r = Rope::from_str("f(1, 2)\nx\n");
        let v = ViewState { height: 5, width: 40, inlays: vec![(2, 3), (5, 3)], ..Default::default() };
        assert_eq!(v.x_of(&r, 2, 4), 5, "the caret stands after the hint");
        assert_eq!(v.x_of(&r, 3, 4), 6);
        assert_eq!(v.x_of(&r, 5, 4), 11);
        assert_eq!(v.x_of(&r, 7, 4), 13, "line end");
        assert_eq!(v.pos_at(&r, 3, 0, 4), 2, "a click on the hint: before the argument");
        assert_eq!(v.pos_at(&r, 5, 0, 4), 2);
        assert_eq!(v.pos_at(&r, 6, 0, 4), 3);
        assert_eq!(v.pos_at(&r, 12, 0, 4), 6);
        assert_eq!(v.pos_at(&r, 30, 0, 4), 7, "past the end");
        assert_eq!(v.pos_at(&r, 0, 1, 4), 8, "other lines unchanged");
    }

    #[test]
    fn inlay_hints_count_for_wrap_and_scrolling() {
        let r = Rope::from_str("ab cd ef\n");
        let v = ViewState { height: 5, width: 6, wrap: true, inlays: vec![(3, 3)], ..Default::default() };
        // `ab ` then `xx:cd ` would be 9 columns: the row breaks after `ab `.
        let rows: Vec<(usize, usize)> = v.visible_rows(&r, 4).iter().map(|x| (x.from, x.to)).collect();
        assert_eq!(rows, [(0, 3), (3, 6), (6, 8), (9, 9)]);
        let mut h = ViewState { height: 5, width: 10, inlays: vec![(1, 20)], ..Default::default() };
        h.ensure_visible(&r, 2, 4);
        assert!(h.left > 0, "the hint pushes the caret past the right edge: {}", h.left);
    }

    /// Random texts (wide chars, tabs, accents, long lines), folds, hints, wrap and sizes: the
    /// mapping never panics, rows stay in order and outside folds, a caret made visible is shown.
    #[test]
    fn random_views_keep_their_invariants() {
        let mut seed: u64 = 0x9e37_79b9_7f4a_7c15;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed as usize
        };
        let parts = ["a", "bc ", "日本", "\t", "e\u{301}", "👍", " ", "\n", "\n\n", "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxx"];
        let runs = std::env::var("MYDE_FUZZ_STEPS").ok().and_then(|v| v.parse().ok()).unwrap_or(400);
        for _ in 0..runs {
            let text: String = (0..next() % 60).map(|_| parts[next() % parts.len()]).collect();
            let rope = Rope::from_str(&text);
            let (len, last) = (rope.len_chars(), last_line(&rope));
            let mut hidden = Vec::new();
            let mut l = 1;
            while l < last {
                let a = l + next() % 3;
                let b = a + next() % 3;
                if b <= last && next() % 2 == 0 {
                    hidden.push((a, b));
                }
                l = b + 2;
            }
            let mut inlays: Vec<(usize, usize)> =
                (0..next() % 4).map(|_| (next() % (len + 1), 1 + next() % 6)).collect();
            inlays.sort_unstable();
            inlays.dedup_by_key(|h| h.0);
            let tab = 1 + next() % 8;
            let mut v = ViewState {
                height: next() % 6,
                width: next() % 12,
                wrap: next() % 2 == 0,
                hidden,
                inlays,
                top: next() % (last + 2),
                top_sub: next() % 4,
                left: next() % 20,
                ..Default::default()
            };
            for _ in 0..20 {
                let pos = next() % (len + 1);
                match next() % 6 {
                    0 => v.ensure_visible(&rope, pos, tab),
                    1 => v.scroll(next() as isize % 7 - 3, &rope),
                    2 => v.center_on(&rope, pos, tab),
                    3 => assert!(v.rows_step(&rope, pos, next() as isize % 9 - 4, next() % 30, tab) <= len),
                    4 => assert!(v.pos_at(&rope, next() % 30, next() % 8, tab) <= len),
                    _ => {
                        let w = next() % 12;
                        v.set_width(w, &rope, pos, tab);
                    }
                }
                let rows = v.visible_rows(&rope, tab);
                assert!(rows.len() <= v.height);
                for w in rows.windows(2) {
                    assert!((w[0].line, w[0].sub) < (w[1].line, w[1].sub), "rows in order: {rows:?}");
                }
                for r in &rows {
                    assert!(r.from <= r.to && r.to <= len && v.visible_line(r.line) == r.line, "{r:?} in {v:?}");
                }
                let _ = (v.x_of(&rope, pos, tab), v.line_at_row(&rope, next() % 8), v.shows(&rope, pos, tab));
                if v.height > 0 && next() % 3 == 0 {
                    v.ensure_visible(&rope, pos, tab);
                    assert!(v.shows(&rope, pos, tab) || v.width == 0, "caret {pos} hidden in {v:?} of {text:?}");
                }
            }
        }
    }
}
