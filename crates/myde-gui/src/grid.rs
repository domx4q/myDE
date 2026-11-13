//! A ratatui backend that keeps the screen as a grid of cells for the window to paint.

use ratatui::backend::{Backend, ClearType, WindowSize};
use ratatui::buffer::{Cell, CellWidth};
use ratatui::layout::{Position, Size};
use std::convert::Infallible;

pub struct GridBackend {
    pub cols: u16,
    pub rows: u16,
    pub cells: Vec<Cell>,
    pub cursor: Position,
    pub cursor_shown: bool,
    /// Something changed since the last paint.
    pub dirty: bool,
}

impl GridBackend {
    pub fn new(cols: u16, rows: u16) -> Self {
        let mut g = GridBackend {
            cols: 0,
            rows: 0,
            cells: Vec::new(),
            cursor: Position::default(),
            cursor_shown: false,
            dirty: true,
        };
        g.resize(cols, rows);
        g
    }

    /// New size in cells (at least 1×1); the content is cleared.
    pub fn resize(&mut self, cols: u16, rows: u16) {
        self.cols = cols.max(1);
        self.rows = rows.max(1);
        self.cells = vec![Cell::default(); usize::from(self.cols) * usize::from(self.rows)];
        self.dirty = true;
    }

    pub fn cell(&self, x: u16, y: u16) -> Option<&Cell> {
        (x < self.cols && y < self.rows).then(|| &self.cells[usize::from(y) * usize::from(self.cols) + usize::from(x)])
    }

    fn clear_cells(&mut self, from: usize, to: usize) {
        let to = to.min(self.cells.len());
        for c in &mut self.cells[from.min(to)..to] {
            *c = Cell::default();
        }
        self.dirty = true;
    }
}

/// New grid size for `t`. The next draw paints every cell: ratatui redraws in full only when it
/// sees a new size, and a size changed and changed back before that draw would leave the grid empty.
pub fn resize_term(t: &mut ratatui::Terminal<GridBackend>, cols: u16, rows: u16) {
    let g = t.backend_mut();
    if (g.cols, g.rows) != (cols, rows) {
        g.resize(cols, rows);
        let _ = t.clear();
    }
}

impl Backend for GridBackend {
    type Error = Infallible;

    fn draw<'a, I>(&mut self, content: I) -> Result<(), Infallible>
    where
        I: Iterator<Item = (u16, u16, &'a Cell)>,
    {
        for (x, y, c) in content {
            if x < self.cols && y < self.rows {
                let i = usize::from(y) * usize::from(self.cols) + usize::from(x);
                // A wide char covers the next columns: a terminal blanks them, and ratatui never
                // sends them again, so they would keep what was there before.
                let end = (i + usize::from(c.cell_width().max(1))).min(i - usize::from(x) + usize::from(self.cols));
                for (k, cell) in self.cells[i..end].iter_mut().enumerate() {
                    let want = if k == 0 {
                        c.clone()
                    } else {
                        let mut blank = Cell::default();
                        blank.set_style(c.style());
                        blank
                    };
                    if *cell != want {
                        *cell = want;
                        self.dirty = true;
                    }
                }
            }
        }
        Ok(())
    }

    fn hide_cursor(&mut self) -> Result<(), Infallible> {
        self.dirty |= self.cursor_shown;
        self.cursor_shown = false;
        Ok(())
    }

    fn show_cursor(&mut self) -> Result<(), Infallible> {
        self.dirty |= !self.cursor_shown;
        self.cursor_shown = true;
        Ok(())
    }

    fn get_cursor_position(&mut self) -> Result<Position, Infallible> {
        Ok(self.cursor)
    }

    fn set_cursor_position<P: Into<Position>>(&mut self, position: P) -> Result<(), Infallible> {
        let p = position.into();
        self.dirty |= p != self.cursor;
        self.cursor = p;
        Ok(())
    }

    fn clear(&mut self) -> Result<(), Infallible> {
        self.clear_cells(0, self.cells.len());
        Ok(())
    }

    fn clear_region(&mut self, clear_type: ClearType) -> Result<(), Infallible> {
        let cols = usize::from(self.cols);
        let at = usize::from(self.cursor.y) * cols + usize::from(self.cursor.x);
        let line = usize::from(self.cursor.y) * cols;
        match clear_type {
            ClearType::All => self.clear_cells(0, self.cells.len()),
            ClearType::AfterCursor => self.clear_cells(at, self.cells.len()),
            ClearType::BeforeCursor => self.clear_cells(0, at),
            ClearType::CurrentLine => self.clear_cells(line, line + cols),
            ClearType::UntilNewLine => self.clear_cells(at, line + cols),
        }
        Ok(())
    }

    fn size(&self) -> Result<Size, Infallible> {
        Ok(Size::new(self.cols, self.rows))
    }

    fn window_size(&mut self) -> Result<WindowSize, Infallible> {
        Ok(WindowSize { columns_rows: Size::new(self.cols, self.rows), pixels: Size::new(0, 0) })
    }

    fn flush(&mut self) -> Result<(), Infallible> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::Terminal;
    use ratatui::widgets::Paragraph;

    #[test]
    fn ratatui_draws_into_the_grid() {
        let mut t = Terminal::new(GridBackend::new(10, 3)).unwrap();
        t.draw(|f| {
            f.render_widget(Paragraph::new("hallo"), f.area());
            f.set_cursor_position((2, 1));
        })
        .unwrap();
        let g = t.backend();
        assert_eq!(g.cell(0, 0).unwrap().symbol(), "h");
        assert_eq!(g.cell(4, 0).unwrap().symbol(), "o");
        assert_eq!((g.cursor, g.cursor_shown), (Position::new(2, 1), true));
        assert!(g.cell(10, 0).is_none());
    }

    #[test]
    fn drawing_the_same_screen_again_changes_nothing() {
        let mut t = Terminal::new(GridBackend::new(6, 2)).unwrap();
        t.draw(|f| f.render_widget(Paragraph::new("ab"), f.area())).unwrap();
        t.backend_mut().dirty = false;
        let cell = t.backend().cell(0, 0).unwrap().clone();
        t.backend_mut().draw([(0u16, 0u16, &cell)].into_iter()).unwrap();
        assert!(!t.backend().dirty, "an unchanged cell needs no repaint");
        let mut other = cell.clone();
        other.set_symbol("x");
        t.backend_mut().draw([(0u16, 0u16, &other)].into_iter()).unwrap();
        assert!(t.backend().dirty);
    }

    #[test]
    fn a_wide_char_covers_the_old_cell_after_it() {
        let mut t = Terminal::new(GridBackend::new(4, 1)).unwrap();
        t.draw(|f| f.render_widget(Paragraph::new("ab"), f.area())).unwrap();
        t.draw(|f| f.render_widget(Paragraph::new("日"), f.area())).unwrap();
        let g = t.backend();
        assert_eq!(g.cell(0, 0).unwrap().symbol(), "日");
        assert_eq!(g.cell(1, 0).unwrap().symbol(), " ", "a terminal blanks the second column");
    }

    #[test]
    fn a_size_changed_and_back_before_a_draw_still_shows_the_screen() {
        let mut t = Terminal::new(GridBackend::new(4, 1)).unwrap();
        t.draw(|f| f.render_widget(Paragraph::new("ab"), f.area())).unwrap();
        resize_term(&mut t, 3, 1);
        resize_term(&mut t, 4, 1);
        t.draw(|f| f.render_widget(Paragraph::new("ab"), f.area())).unwrap();
        assert_eq!(t.backend().cell(0, 0).unwrap().symbol(), "a");
    }

    #[test]
    fn resize_never_goes_below_one_cell() {
        let mut g = GridBackend::new(0, 0);
        assert_eq!(g.size().unwrap(), Size::new(1, 1));
        g.resize(5, 2);
        assert_eq!(g.cells.len(), 10);
    }

    #[test]
    fn clearing_a_line_keeps_the_others() {
        let mut t = Terminal::new(GridBackend::new(4, 2)).unwrap();
        t.draw(|f| f.render_widget(Paragraph::new("ab\ncd"), f.area())).unwrap();
        let g = t.backend_mut();
        g.set_cursor_position((0, 0)).unwrap();
        g.clear_region(ClearType::CurrentLine).unwrap();
        assert_eq!(g.cell(0, 0).unwrap().symbol(), " ");
        assert_eq!(g.cell(0, 1).unwrap().symbol(), "c");
    }
}
