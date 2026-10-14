//! Scroll state of one editor view.

use myde_core::Rope;
use myde_core::text::{last_line, pos_at_col, visual_col};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ViewState {
    pub top: usize,
    /// First visible visual column.
    pub left: usize,
    pub height: usize,
    pub width: usize,
    /// Scroll to the primary caret on next render.
    pub follow: bool,
}

impl Default for ViewState {
    fn default() -> Self {
        Self { top: 0, left: 0, height: 20, width: 80, follow: true }
    }
}

const H_MARGIN: usize = 4;

impl ViewState {
    pub fn ensure_visible(&mut self, rope: &Rope, pos: usize, tab: usize) {
        let pos = pos.min(rope.len_chars());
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
        let max = last_line(rope) as isize;
        self.top = (self.top as isize + delta).clamp(0, max) as usize;
        self.follow = false;
    }

    pub fn pos_at(&self, rope: &Rope, x: usize, y: usize, tab: usize) -> usize {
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
