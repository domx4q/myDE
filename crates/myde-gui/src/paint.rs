//! Paints the cell grid into a pixel buffer (0RGB per pixel) with a monospace font.

use crate::grid::GridBackend;
use fontdue::{Font, FontSettings, Metrics};
use ratatui::style::{Color, Modifier};
use std::collections::HashMap;
use std::path::PathBuf;

/// Colors for `Color::Reset` (the Darcula editor colors).
pub const DEFAULT_FG: u32 = 0x00A9_B7C6;
pub const DEFAULT_BG: u32 = 0x002B_2B2B;

/// Monospace fonts tried when neither `MYDE_GUI_FONT` nor fontconfig names one.
const KNOWN_FONTS: &[&str] = &[
    "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
    "/usr/share/fonts/TTF/DejaVuSansMono.ttf",
    "/usr/share/fonts/dejavu/DejaVuSansMono.ttf",
    "/usr/share/fonts/truetype/noto/NotoSansMono-Regular.ttf",
    "/usr/share/fonts/noto/NotoSansMono-Regular.ttf",
    "/usr/share/fonts/truetype/liberation/LiberationMono-Regular.ttf",
    "/usr/share/fonts/liberation/LiberationMono-Regular.ttf",
];

/// The font file to use: `MYDE_GUI_FONT`, else `fc-match monospace`, else a known path.
pub fn find_font() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("MYDE_GUI_FONT").map(PathBuf::from).filter(|p| p.is_file()) {
        return Some(p);
    }
    let matched = std::process::Command::new("fc-match")
        .args(["-f", "%{file}", "monospace:style=Regular"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| PathBuf::from(String::from_utf8_lossy(&o.stdout).trim().to_string()))
        .filter(|p| p.is_file() && p.extension().is_some_and(|e| e == "ttf" || e == "otf"));
    matched.or_else(|| KNOWN_FONTS.iter().map(PathBuf::from).find(|p| p.is_file()))
}

pub struct Painter {
    font: Font,
    px: f32,
    pub cell_w: usize,
    pub cell_h: usize,
    ascent: usize,
    glyphs: HashMap<char, (Metrics, Vec<u8>)>,
}

impl Painter {
    pub fn new(font: &[u8], px: f32) -> Result<Painter, String> {
        let font = Font::from_bytes(font, FontSettings { scale: px, ..FontSettings::default() })
            .map_err(|e| format!("Schrift unlesbar: {e}"))?;
        let line = font.horizontal_line_metrics(px).ok_or("Schrift ohne waagerechte Maße")?;
        let cell_w = font.metrics('M', px).advance_width.ceil().max(1.0) as usize;
        let cell_h = line.new_line_size.ceil().max(1.0) as usize;
        Ok(Painter { font, px, cell_w, cell_h, ascent: line.ascent.ceil() as usize, glyphs: HashMap::new() })
    }

    /// Grid size in cells for a window of `w`×`h` pixels.
    pub fn grid_size(&self, w: u32, h: u32) -> (u16, u16) {
        let cols = (w as usize / self.cell_w).clamp(1, usize::from(u16::MAX));
        let rows = (h as usize / self.cell_h).clamp(1, usize::from(u16::MAX));
        (cols as u16, rows as u16)
    }

    fn glyph(&mut self, c: char) -> &(Metrics, Vec<u8>) {
        let (font, px) = (&self.font, self.px);
        self.glyphs.entry(c).or_insert_with(|| font.rasterize(c, px))
    }

    /// Paints the whole grid into `buf` (`w`×`h` pixels, row by row).
    pub fn paint(&mut self, grid: &GridBackend, buf: &mut [u32], w: usize, h: usize) {
        let fill = |buf: &mut [u32], x0: usize, y0: usize, cw: usize, ch: usize, color: u32| {
            for y in y0..(y0 + ch).min(h) {
                let row = y * w;
                for x in x0..(x0 + cw).min(w) {
                    buf[row + x] = color;
                }
            }
        };
        fill(buf, 0, 0, w, h, DEFAULT_BG);
        for gy in 0..grid.rows {
            for gx in 0..grid.cols {
                let Some(cell) = grid.cell(gx, gy) else { continue };
                let (x0, y0) = (usize::from(gx) * self.cell_w, usize::from(gy) * self.cell_h);
                if x0 >= w || y0 >= h {
                    continue;
                }
                let mut fg = rgb(cell.fg, DEFAULT_FG);
                let mut bg = rgb(cell.bg, DEFAULT_BG);
                if cell.modifier.contains(Modifier::REVERSED) {
                    std::mem::swap(&mut fg, &mut bg);
                }
                if cell.modifier.contains(Modifier::DIM) {
                    fg = mix(bg, fg, 150);
                }
                fill(buf, x0, y0, self.cell_w, self.cell_h, bg);
                let Some(c) = cell.symbol().chars().next().filter(|c| !c.is_whitespace()) else { continue };
                let bold = cell.modifier.contains(Modifier::BOLD);
                let ascent = self.ascent;
                let (m, bitmap) = self.glyph(c).clone();
                let top = (y0 + ascent) as isize - (m.height as isize + m.ymin as isize);
                for pass in 0..if bold { 2 } else { 1 } {
                    let left = x0 as isize + m.xmin as isize + pass;
                    for gy2 in 0..m.height {
                        let y = top + gy2 as isize;
                        if y < 0 || y as usize >= h {
                            continue;
                        }
                        for gx2 in 0..m.width {
                            let x = left + gx2 as isize;
                            if x < 0 || x as usize >= w {
                                continue;
                            }
                            let a = bitmap[gy2 * m.width + gx2];
                            if a > 0 {
                                let i = y as usize * w + x as usize;
                                buf[i] = mix(buf[i], fg, a);
                            }
                        }
                    }
                }
                if cell.modifier.contains(Modifier::UNDERLINED) {
                    let under = rgb(cell.underline_color, fg);
                    fill(buf, x0, y0 + self.cell_h.saturating_sub(2), self.cell_w, 1, under);
                }
            }
        }
        if grid.cursor_shown && grid.cursor.x < grid.cols && grid.cursor.y < grid.rows {
            let (x0, y0) = (usize::from(grid.cursor.x) * self.cell_w, usize::from(grid.cursor.y) * self.cell_h);
            fill(buf, x0, y0, 2, self.cell_h, DEFAULT_FG);
        }
    }
}

/// `over` on `under` with coverage `a` (0–255).
fn mix(under: u32, over: u32, a: u8) -> u32 {
    let a = u32::from(a);
    let ch = |s: u32| {
        let (u, o) = ((under >> s) & 0xFF, (over >> s) & 0xFF);
        ((o * a + u * (255 - a)) / 255) << s
    };
    ch(16) | ch(8) | ch(0)
}

/// 0RGB of a ratatui color; `Reset` is `default`.
pub fn rgb(c: Color, default: u32) -> u32 {
    let n = |r: u32, g: u32, b: u32| (r << 16) | (g << 8) | b;
    match c {
        Color::Reset => default,
        Color::Rgb(r, g, b) => n(r.into(), g.into(), b.into()),
        Color::Black => n(0, 0, 0),
        Color::Red => n(205, 49, 49),
        Color::Green => n(13, 188, 121),
        Color::Yellow => n(229, 229, 16),
        Color::Blue => n(36, 114, 200),
        Color::Magenta => n(188, 63, 188),
        Color::Cyan => n(17, 168, 205),
        Color::Gray => n(204, 204, 204),
        Color::DarkGray => n(118, 118, 118),
        Color::LightRed => n(241, 76, 76),
        Color::LightGreen => n(35, 209, 139),
        Color::LightYellow => n(245, 245, 67),
        Color::LightBlue => n(59, 142, 234),
        Color::LightMagenta => n(214, 112, 214),
        Color::LightCyan => n(41, 184, 219),
        Color::White => n(229, 229, 229),
        Color::Indexed(i) => indexed(i),
    }
}

/// xterm's 256-color palette.
fn indexed(i: u8) -> u32 {
    const BASE: [u32; 16] = [
        0x000000, 0xCD3131, 0x0DBC79, 0xE5E510, 0x2472C8, 0xBC3FBC, 0x11A8CD, 0xE5E5E5, 0x767676, 0xF14C4C, 0x23D18B,
        0xF5F543, 0x3B8EEA, 0xD670D6, 0x29B8DB, 0xFFFFFF,
    ];
    match i {
        0..16 => BASE[usize::from(i)],
        16..232 => {
            let v = u32::from(i - 16);
            let level = |x: u32| if x == 0 { 0 } else { 55 + x * 40 };
            (level(v / 36) << 16) | (level(v / 6 % 6) << 8) | level(v % 6)
        }
        _ => {
            let g = 8 + 10 * u32::from(i - 232);
            (g << 16) | (g << 8) | g
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::Terminal;
    use ratatui::style::Style;
    use ratatui::widgets::{Block, Paragraph};

    fn painter() -> Option<Painter> {
        let path = find_font()?;
        Painter::new(&std::fs::read(path).ok()?, 16.0).ok()
    }

    #[test]
    fn colors() {
        assert_eq!(rgb(Color::Rgb(1, 2, 3), 0), 0x010203);
        assert_eq!(rgb(Color::Reset, DEFAULT_BG), DEFAULT_BG);
        assert_eq!(rgb(Color::Indexed(196), 0), 0xFF0000);
        assert_eq!(rgb(Color::Indexed(232), 0), 0x080808);
        assert_eq!(mix(0x000000, 0xFFFFFF, 255), 0xFFFFFF);
        assert_eq!(mix(0x000000, 0xFFFFFF, 0), 0x000000);
    }

    #[test]
    fn cells_get_their_background_and_glyphs_their_color() {
        let Some(mut p) = painter() else { return eprintln!("keine Schrift – übersprungen") };
        let mut t = Terminal::new(GridBackend::new(4, 2)).unwrap();
        t.draw(|f| {
            let style = Style::default().fg(Color::Rgb(255, 255, 255)).bg(Color::Rgb(0, 0, 255));
            f.render_widget(Paragraph::new("M").style(style).block(Block::default()), f.area());
        })
        .unwrap();
        let (w, h) = (p.cell_w * 4, p.cell_h * 2);
        let mut buf = vec![0u32; w * h];
        p.paint(t.backend(), &mut buf, w, h);
        let first_cell: Vec<u32> = (0..p.cell_h).flat_map(|y| buf[y * w..y * w + p.cell_w].to_vec()).collect();
        assert!(first_cell.contains(&0x0000FF), "background");
        assert!(first_cell.iter().any(|&c| c & 0xFF0000 > 0x800000), "glyph pixels");
        assert!(buf[w * h - 1] == 0x0000FF, "the paragraph fills the area with its background");
    }

    #[test]
    fn grid_size_follows_the_window() {
        let Some(p) = painter() else { return };
        assert_eq!(p.grid_size(0, 0), (1, 1));
        let (c, r) = p.grid_size((p.cell_w * 80) as u32, (p.cell_h * 24 + 3) as u32);
        assert_eq!((c, r), (80, 24));
    }
}
