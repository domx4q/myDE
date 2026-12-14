//! Pictures as block graphics: `▀` with the upper pixel as text color and the lower one as
//! background, so one cell shows two pixels (myde_core::image).

use crate::overlays::{cells, dialog, draw_box};
use crate::theme::Theme;
use myde_core::image::Cells;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Color;

fn rgb([r, g, b]: [u8; 3]) -> Color {
    Color::Rgb(r, g, b)
}

/// Draws `pic` from the top left of `area`, cut at its edges; `bg` below an odd last row.
pub fn render_cells(buf: &mut Buffer, area: Rect, pic: &Cells, bg: Color) {
    let area = area.intersection(buf.area);
    for (row, y) in (area.y..area.bottom()).enumerate().take(pic.rows) {
        for (col, x) in (area.x..area.right()).enumerate().take(pic.cols) {
            let Some(&(up, low)) = pic.cells.get(row * pic.cols + col) else { return };
            let cell = &mut buf[(x, y)];
            cell.reset();
            cell.set_symbol("▀").set_fg(rgb(up)).set_bg(low.map_or(bg, rgb));
        }
    }
}

/// The picture window at `r`: `title` in the frame, `info` lines on top, the picture below them.
pub fn render_picture(buf: &mut Buffer, r: Rect, title: &str, info: &[String], pic: Option<&Cells>, theme: &Theme) {
    let inner = draw_box(buf, r.intersection(buf.area), title, theme);
    for (i, l) in info.iter().enumerate().take(inner.height as usize) {
        buf.set_stringn(inner.x + 1, inner.y + i as u16, l, inner.width.saturating_sub(1) as usize, dialog(theme));
    }
    if let Some(p) = pic {
        let top = inner.y.saturating_add(cells(info.len())).min(inner.bottom());
        render_cells(buf, Rect::new(inner.x, top, inner.width, inner.bottom() - top), p, theme.dialog_bg);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use myde_core::image::{cells as fit, decode};

    #[test]
    fn two_pixels_per_cell_black_on_white() {
        let t = Theme::darcula();
        let p = decode(b"P1 2 3 1 0 0 1 1 1", 1000).unwrap();
        let c = fit(&p, 2, 2).unwrap();
        let mut buf = Buffer::empty(Rect::new(0, 0, 8, 6));
        render_picture(&mut buf, Rect::new(0, 0, 8, 6), "Bild", &["info".into()], Some(&c), &t);
        // Frame row, info row, then the picture from the inner left edge.
        let (a, b) = (&buf[(1, 2)], &buf[(2, 2)]);
        assert_eq!((a.symbol(), a.fg, a.bg), ("▀", Color::Rgb(0, 0, 0), Color::Rgb(255, 255, 255)));
        assert_eq!((b.fg, b.bg), (Color::Rgb(255, 255, 255), Color::Rgb(0, 0, 0)));
        // The odd last row: its lower half is the window's background.
        assert_eq!((buf[(1, 3)].fg, buf[(1, 3)].bg), (Color::Rgb(0, 0, 0), t.dialog_bg));
        assert_eq!(buf[(3, 2)].symbol(), " ", "the picture is two cells wide");
    }

    #[test]
    fn cut_at_the_edges_of_any_area() {
        let t = Theme::darcula();
        let p = decode(b"P1 40 40", 10_000).unwrap();
        let c = fit(&p, 40, 20).unwrap();
        for r in [Rect::new(0, 0, 0, 0), Rect::new(5, 5, 1, 1), Rect::new(3, 2, 9000, 9000), Rect::new(9, 4, 3, 3)] {
            let mut buf = Buffer::empty(Rect::new(0, 0, 10, 5));
            render_picture(&mut buf, r, "Bild", &["a".into(), "b".into()], Some(&c), &t);
            render_cells(&mut buf, r, &c, t.bg);
        }
    }
}
