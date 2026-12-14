//! Paints the cell grid into a pixel buffer (0RGB per pixel) with a monospace font.

use crate::deco::{Canvas, PxRect};
use crate::grid::GridBackend;
use crate::lines;
use fontdue::{Font, FontSettings, Metrics};
use myde_tui::shapes::Shape;
use ratatui::buffer::Cell;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier};
use std::collections::HashMap;
use std::path::PathBuf;
use unicode_width::UnicodeWidthChar;

/// Colors for `Color::Reset` (the Darcula editor colors) until [`Painter::set_theme`] names others.
pub const DEFAULT_FG: u32 = 0x00A9_B7C6;
pub const DEFAULT_BG: u32 = 0x002B_2B2B;

/// Monospace fonts tried when fontconfig names none.
const KNOWN_FONTS: &[&str] = &[
    "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
    "/usr/share/fonts/TTF/DejaVuSansMono.ttf",
    "/usr/share/fonts/dejavu/DejaVuSansMono.ttf",
    "/usr/share/fonts/truetype/noto/NotoSansMono-Regular.ttf",
    "/usr/share/fonts/noto/NotoSansMono-Regular.ttf",
    "/usr/share/fonts/truetype/liberation/LiberationMono-Regular.ttf",
    "/usr/share/fonts/liberation/LiberationMono-Regular.ttf",
];

/// The system's font file: `fc-match monospace`, else a known path.
pub fn find_font() -> Option<PathBuf> {
    let matched = std::process::Command::new("fc-match")
        .args(["-f", "%{file}", "monospace:style=Regular"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| PathBuf::from(String::from_utf8_lossy(&o.stdout).trim().to_string()))
        .filter(|p| p.is_file() && p.extension().is_some_and(|e| e == "ttf" || e == "otf"));
    matched.or_else(|| KNOWN_FONTS.iter().map(PathBuf::from).find(|p| p.is_file()))
}

/// The first font of `chosen` (where it was named, its file) that loads, else the system's; a
/// chosen font that does not load is skipped with a message (third value). `Err` without any font.
pub fn load_font(chosen: &[(&str, Option<PathBuf>)], px: f32) -> Result<(Vec<u8>, Painter, Vec<String>), String> {
    let mut notes = Vec::new();
    for (from, path) in chosen {
        let Some(path) = path else { continue };
        match std::fs::read(path).map_err(|e| e.to_string()).and_then(|f| Painter::new(&f, px).map(|p| (f, p))) {
            Ok((font, painter)) => return Ok((font, painter, notes)),
            // The outcome first: a narrow status bar cuts the end.
            Err(e) => notes.push(format!("{from} unbrauchbar, nehme die Standardschrift – {}: {e}", path.display())),
        }
    }
    let path =
        find_font().ok_or("keine Schrift gefunden (MYDE_GUI_FONT=/pfad/zu/schrift.ttf; apt: fonts-dejavu-core)")?;
    let font = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let painter = Painter::new(&font, px).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok((font, painter, notes))
}

pub struct Painter {
    font: Font,
    px: f32,
    pub cell_w: usize,
    pub cell_h: usize,
    ascent: usize,
    /// What `Color::Reset` means: the theme's text and background.
    fg: u32,
    bg: u32,
    glyphs: HashMap<char, (Metrics, Vec<u8>)>,
    /// Line and block characters drawn as geometry (`None`: the font draws it).
    lines: HashMap<char, Option<Vec<u8>>>,
}

impl Painter {
    pub fn new(font: &[u8], px: f32) -> Result<Painter, String> {
        // Font size times a display scale the X server may report as anything: no cells of
        // gigabytes, none of a fraction of a pixel.
        if !(4.0..=1024.0).contains(&px) {
            return Err(format!("Schriftgröße {px} px unbrauchbar"));
        }
        let font = Font::from_bytes(font, FontSettings { scale: px, ..FontSettings::default() })
            .map_err(|e| format!("Schrift unlesbar: {e}"))?;
        let line = font.horizontal_line_metrics(px).ok_or("Schrift ohne waagerechte Maße")?;
        let cell_w = font.metrics('M', px).advance_width.ceil().max(1.0) as usize;
        let cell_h = line.new_line_size.ceil().max(1.0) as usize;
        Ok(Painter {
            font,
            px,
            cell_w,
            cell_h,
            ascent: line.ascent.ceil() as usize,
            fg: DEFAULT_FG,
            bg: DEFAULT_BG,
            glyphs: HashMap::new(),
            lines: HashMap::new(),
        })
    }

    /// `Color::Reset` (and the window outside the grid) takes the theme's `fg`/`bg` (`[theme]`).
    pub fn set_theme(&mut self, theme: &myde_tui::theme::Theme) {
        (self.fg, self.bg) = (rgb(theme.fg, DEFAULT_FG), rgb(theme.bg, DEFAULT_BG));
    }

    /// Grid size in cells for a window of `w`×`h` pixels.
    pub fn grid_size(&self, w: u32, h: u32) -> (u16, u16) {
        let cols = (w as usize / self.cell_w).clamp(1, usize::from(u16::MAX));
        let rows = (h as usize / self.cell_h).clamp(1, usize::from(u16::MAX));
        (cols as u16, rows as u16)
    }

    fn glyph(&mut self, c: char) -> &(Metrics, Vec<u8>) {
        let (font, px) = (&self.font, self.px);
        self.glyphs.entry(c).or_insert_with(|| font.rasterize(drawn(c, |c| font.lookup_glyph_index(c) != 0), px))
    }

    /// The pixel rectangle of a cell area.
    fn px(&self, r: Rect) -> PxRect {
        let (cw, ch) = (self.cell_w as isize, self.cell_h as isize);
        PxRect {
            x0: r.x as isize * cw,
            y0: r.y as isize * ch,
            x1: r.right() as isize * cw,
            y1: r.bottom() as isize * ch,
        }
    }

    /// Paints the grid into `buf` (`w`×`h` pixels, row by row): cell backgrounds, then the window-like
    /// decorations of `shapes` (Spec 11.3a), then glyphs and lines, then the cursor.
    pub fn paint(&mut self, grid: &GridBackend, shapes: &[Shape], buf: &mut [u32], w: usize, h: usize) {
        let n = (w * h).min(buf.len());
        buf[..n].fill(self.bg);
        for gy in 0..grid.rows {
            for gx in 0..grid.cols {
                let Some(cell) = grid.cell(gx, gy) else { continue };
                let at = (usize::from(gx) * self.cell_w, usize::from(gy) * self.cell_h);
                fill(buf, w, h, at, (self.cell_w, self.cell_h), colors(cell, self.fg, self.bg).1);
            }
        }
        let hidden = self.hidden_glyphs(grid, shapes);
        let mut cv = Canvas { buf, w, h, clip: Vec::new() };
        // Shapes drawn later (dialogs, popups) cover the decorations of earlier ones.
        let covers: Vec<Option<PxRect>> = shapes
            .iter()
            .map(|s| match s {
                Shape::Dialog { area, .. } | Shape::Popup { area, .. } => Some(self.px(*area)),
                _ => None,
            })
            .collect();
        for stroke in [false, true] {
            for (i, s) in shapes.iter().enumerate() {
                cv.clip = covers[i + 1..].iter().flatten().copied().collect();
                self.decorate(&mut cv, grid, s, stroke);
            }
        }
        let buf = cv.buf;
        for gy in 0..grid.rows {
            for gx in 0..grid.cols {
                let Some(cell) = grid.cell(gx, gy) else { continue };
                let (x0, y0) = (usize::from(gx) * self.cell_w, usize::from(gy) * self.cell_h);
                if x0 >= w || y0 >= h || hidden[usize::from(gy) * usize::from(grid.cols) + usize::from(gx)] {
                    continue;
                }
                let (fg, _) = colors(cell, self.fg, self.bg);
                let bold = cell.modifier.contains(Modifier::BOLD);
                let mut chars = cell.symbol().chars();
                let base = chars.next();
                if let Some(c) = base.filter(|c| !c.is_whitespace()) {
                    self.glyph_at(c, bold, (x0, y0), None, fg, buf, w, h);
                }
                // Accents joined to the char (`a` + U+0308, e.g. a file in NFD): centered over its
                // cells like a terminal draws them; the font's own mark placement needs text shaping.
                let cells = base.and_then(UnicodeWidthChar::width).unwrap_or(1).max(1);
                for m in chars.filter(|&m| m.width() == Some(0)) {
                    self.glyph_at(m, bold, (x0, y0), Some(cells * self.cell_w), fg, buf, w, h);
                }
                if cell.modifier.contains(Modifier::UNDERLINED) {
                    let under = rgb(cell.underline_color, fg);
                    fill(buf, w, h, (x0, y0 + self.cell_h.saturating_sub(2)), (self.cell_w, 1), under);
                }
            }
        }
        if grid.cursor_shown && grid.cursor.x < grid.cols && grid.cursor.y < grid.rows {
            let (x0, y0) = (usize::from(grid.cursor.x) * self.cell_w, usize::from(grid.cursor.y) * self.cell_h);
            fill(buf, w, h, (x0, y0), (2, self.cell_h), self.fg);
        }
    }

    /// Cells whose line characters the decorations replace: dialog borders and tab separators.
    fn hidden_glyphs(&self, grid: &GridBackend, shapes: &[Shape]) -> Vec<bool> {
        let cols = usize::from(grid.cols);
        let mut hidden = vec![false; cols * usize::from(grid.rows)];
        let line = |x: u16, y: u16| {
            grid.cell(x, y)
                .and_then(|c| c.symbol().chars().next())
                .is_some_and(|c| ('\u{2500}'..='\u{257F}').contains(&c))
        };
        for s in shapes {
            match s {
                Shape::Dialog { area, .. } | Shape::Popup { area, .. } => {
                    let dialog = matches!(s, Shape::Dialog { .. });
                    for y in area.y..area.bottom().min(grid.rows) {
                        for x in area.x..area.right().min(grid.cols) {
                            let ring = x == area.x || y == area.y || x + 1 == area.right() || y + 1 == area.bottom();
                            hidden[usize::from(y) * cols + usize::from(x)] = dialog && ring && line(x, y);
                        }
                    }
                }
                Shape::Tab { area, sep: true, .. } if area.right() < grid.cols && line(area.right(), area.y) => {
                    hidden[usize::from(area.y) * cols + usize::from(area.right())] = true;
                }
                _ => {}
            }
        }
        hidden
    }

    /// One shape: first the fills (`stroke` false: shadows, header, rounded selection), then the lines.
    fn decorate(&self, cv: &mut Canvas, grid: &GridBackend, s: &Shape, stroke: bool) {
        let (cw, ch) = (self.cell_w as isize, self.cell_h as isize);
        let radius = (ch as f32 / 3.5).round();
        match *s {
            Shape::Dialog { area, bg, border } | Shape::Popup { area, bg, border } => {
                let dialog = matches!(s, Shape::Dialog { .. });
                let r = self.px(area);
                let (bg, border) = (rgb(bg, self.bg), rgb(border, self.fg));
                if !stroke {
                    let (size, drop, strength) =
                        if dialog { (ch * 2 / 3, ch / 5, 0.45) } else { (ch / 3, ch / 10, 0.35) };
                    cv.shadow(r, size, drop, strength);
                    if dialog && area.height > 2 {
                        let head = PxRect { y1: r.y0 + ch, ..r };
                        cv.recolor(head, bg, mix(bg, 0x00FF_FFFF, 14));
                        cv.fill(PxRect { y0: head.y1 - 1, ..head.inset(1, 0) }, mix(bg, border, 140));
                    }
                } else {
                    // Outside the rounded corners: what lies beside the box on the same pixel row.
                    let rr = if dialog { radius * 1.5 } else { radius };
                    cv.frame(r, rr, Some(border), Some(self.bg));
                }
            }
            Shape::Pick { area, base, fill } if !stroke => {
                let row = self.px(area);
                let inset = (cw / 3).min((row.x1 - row.x0) / 2).max(0);
                cv.pill(row, row.inset(inset, 1), radius, rgb(fill, self.bg), rgb(base, self.bg));
            }
            Shape::Field { area, color } if stroke => {
                let r = self.px(area);
                let f = PxRect { x0: r.x0 - cw / 2, x1: r.x1 + 2, ..r.inset(0, 1) };
                cv.frame(f, radius, Some(rgb(color, self.fg)), None);
            }
            Shape::Tab { area, active, accent, sep } if stroke => {
                let r = self.px(area);
                if active {
                    cv.fill(PxRect { y0: r.y1 - 2, ..r }, rgb(accent, self.fg));
                }
                // A short separator instead of the full-height line character.
                if sep {
                    if let Some(cell) = grid.cell(area.right(), area.y) {
                        if cell.symbol().chars().next().is_some_and(|c| ('\u{2500}'..='\u{257F}').contains(&c)) {
                            let x = r.x1 + cw / 2;
                            cv.fill(
                                PxRect { x0: x, y0: r.y0 + ch / 4, x1: x + 1, y1: r.y1 - ch / 4 },
                                colors(cell, self.fg, self.bg).0,
                            );
                        }
                    }
                }
            }
            _ => {}
        }
    }

    /// Draws `c` (font glyph or line geometry) into the cell at pixel `(x0, y0)`; with `center`,
    /// a mark centered over that many pixels from `x0`.
    #[allow(clippy::too_many_arguments)]
    fn glyph_at(
        &mut self,
        c: char,
        bold: bool,
        (x0, y0): (usize, usize),
        center: Option<usize>,
        fg: u32,
        buf: &mut [u32],
        w: usize,
        h: usize,
    ) {
        let (cw, ch) = (self.cell_w, self.cell_h);
        if let Some(m) =
            self.lines.entry(c).or_insert_with(|| lines::mask(c, cw, ch)).as_ref().filter(|_| center.is_none())
        {
            for y in 0..ch.min(h.saturating_sub(y0)) {
                for x in 0..cw.min(w.saturating_sub(x0)) {
                    let a = m[y * cw + x];
                    if a > 0 {
                        let i = (y0 + y) * w + x0 + x;
                        buf[i] = mix(buf[i], fg, a);
                    }
                }
            }
            return;
        }
        let ascent = self.ascent;
        let (m, bitmap) = self.glyph(c);
        let top = (y0 + ascent) as isize - (m.height as isize + m.ymin as isize);
        for pass in 0..if bold { 2 } else { 1 } {
            let left = match center {
                Some(span) => x0 as isize + (span as isize - m.width as isize) / 2 + pass,
                None => x0 as isize + m.xmin as isize + pass,
            };
            for gy in 0..m.height {
                let y = top + gy as isize;
                if y < 0 || y as usize >= h {
                    continue;
                }
                for gx in 0..m.width {
                    let x = left + gx as isize;
                    if x < 0 || x as usize >= w {
                        continue;
                    }
                    let a = bitmap[gy * m.width + gx];
                    if a > 0 {
                        let i = y as usize * w + x as usize;
                        buf[i] = mix(buf[i], fg, a);
                    }
                }
            }
        }
    }
}

/// Foreground and background of a cell (reverse and dim applied); `Reset` is `default_fg`/`_bg`.
fn colors(cell: &Cell, default_fg: u32, default_bg: u32) -> (u32, u32) {
    // Bold black is drawn bright, as most terminals do: pure black on the dark background is
    // unreadable (UBSan prints its "note:" that way).
    let black = matches!(cell.fg, Color::Black | Color::Indexed(0));
    let fg_color = if black && cell.modifier.contains(Modifier::BOLD) { Color::DarkGray } else { cell.fg };
    let mut fg = rgb(fg_color, default_fg);
    let mut bg = rgb(cell.bg, default_bg);
    if cell.modifier.contains(Modifier::REVERSED) {
        std::mem::swap(&mut fg, &mut bg);
    }
    if cell.modifier.contains(Modifier::DIM) {
        fg = mix(bg, fg, 150);
    }
    (fg, bg)
}

/// Fills `size` pixels at `at`, clipped to the `w`×`h` buffer.
fn fill(buf: &mut [u32], w: usize, h: usize, (x0, y0): (usize, usize), (cw, ch): (usize, usize), color: u32) {
    let x1 = (x0 + cw).min(w);
    if x0 >= x1 {
        return;
    }
    for y in y0..(y0 + ch).min(h) {
        if let Some(row) = buf.get_mut(y * w + x0..y * w + x1) {
            row.fill(color);
        }
    }
}

/// `over` on `under` with coverage `a` (0–255).
#[inline]
pub fn mix(under: u32, over: u32, a: u8) -> u32 {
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

/// The char painted for `c`: the editor's control-char pictures (`⎋`, `⍰`,
/// `myde_core::text::control_picture`) as `?` like before when the font (`has`) lacks them – the
/// GUI has one font and no fallback; every other char as it is.
fn drawn(c: char, has: impl Fn(char) -> bool) -> char {
    if matches!(c, '\u{238b}' | '\u{2370}') && !has(c) { '?' } else { c }
}

#[cfg(test)]
mod tests {
    use super::*;
    use myde_tui::shapes::Shape;
    use myde_tui::theme::Theme;
    use ratatui::Terminal;
    use ratatui::style::Style;
    use ratatui::widgets::{Block, Paragraph};

    #[test]
    fn control_pictures_the_font_lacks_are_drawn_as_question_marks() {
        let none = |_: char| false;
        let all = |_: char| true;
        assert_eq!(drawn('⎋', none), '?');
        assert_eq!(drawn('⍰', none), '?');
        assert_eq!(drawn('⎋', all), '⎋');
        assert_eq!(drawn('⍰', all), '⍰');
        // Other chars stay, whatever the font has (the font's own missing-glyph box).
        assert_eq!(drawn('ä', none), 'ä');
        assert_eq!(drawn('?', none), '?');
    }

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
        p.paint(t.backend(), &[], &mut buf, w, h);
        let first_cell: Vec<u32> = (0..p.cell_h).flat_map(|y| buf[y * w..y * w + p.cell_w].to_vec()).collect();
        assert!(first_cell.contains(&0x0000FF), "background");
        assert!(first_cell.iter().any(|&c| c & 0xFF0000 > 0x800000), "glyph pixels");
        assert!(buf[w * h - 1] == 0x0000FF, "the paragraph fills the area with its background");
    }

    /// Draws `f` on a `cols`×`rows` grid with hints on; returns the pixels, their width and the hints.
    fn picture(
        p: &mut Painter,
        cols: u16,
        rows: u16,
        f: impl FnOnce(&mut ratatui::buffer::Buffer, ratatui::layout::Rect),
    ) -> (Vec<u32>, usize, Vec<Shape>) {
        myde_tui::shapes::enable();
        myde_tui::shapes::take();
        let mut t = Terminal::new(GridBackend::new(cols, rows)).unwrap();
        t.draw(|fr| {
            let area = fr.area();
            f(fr.buffer_mut(), area)
        })
        .unwrap();
        let shapes = myde_tui::shapes::take();
        let (w, h) = (p.cell_w * usize::from(cols), p.cell_h * usize::from(rows));
        let mut buf = vec![0u32; w * h];
        p.paint(t.backend(), &shapes, &mut buf, w, h);
        (buf, w, shapes)
    }

    fn cell_px(p: &Painter, x: u16, y: u16) -> (usize, usize) {
        (usize::from(x) * p.cell_w, usize::from(y) * p.cell_h)
    }

    #[test]
    fn dialogs_get_a_shadow_round_corners_a_header_and_no_line_glyphs() {
        let Some(mut p) = painter() else { return };
        let theme = Theme::darcula();
        let (buf, w, shapes) =
            picture(&mut p, 40, 14, |b, a| myde_tui::overlays::render_message(b, a, "Titel", "Hallo", &theme));
        let Shape::Dialog { area, bg, .. } = shapes[0] else { panic!("{shapes:?}") };
        let bg = rgb(bg, 0);
        let (x0, y0) = cell_px(&p, area.x, area.y);
        let (x1, y1) = cell_px(&p, area.right(), area.bottom());
        assert!(buf[(y1 + 2) * w + (x0 + x1) / 2] < DEFAULT_BG, "shadow below");
        assert_ne!(buf[y0 * w + x0], bg, "the corner is rounded off");
        // Bottom border row: no glyph of `─`, only the dialog color above the frame line.
        let (bx, by) = cell_px(&p, area.x + 3, area.bottom() - 1);
        for y in by..by + p.cell_h - 2 {
            for x in bx..bx + p.cell_w {
                assert_eq!(buf[y * w + x], bg, "({x},{y})");
            }
        }
        // Title row: lighter than the body, next to the right border.
        let (hx, hy) = cell_px(&p, area.right() - 2, area.y);
        assert!(buf[(hy + p.cell_h / 2) * w + hx] > bg, "header strip");
    }

    #[test]
    fn selected_rows_become_rounded() {
        let Some(mut p) = painter() else { return };
        let theme = Theme::darcula();
        let rows = [
            myde_tui::popups::LookupRow { kind: 'f', label: "printf", detail: "int" },
            myde_tui::popups::LookupRow { kind: 'v', label: "x", detail: "int" },
        ];
        let (buf, w, shapes) = picture(&mut p, 40, 10, |b, a| {
            myde_tui::popups::render_lookup(b, a, (5, 2), &rows, 1, &theme);
        });
        let Some(Shape::Pick { area, base, fill }) = shapes.iter().find(|s| matches!(s, Shape::Pick { .. })).cloned()
        else {
            panic!("{shapes:?}")
        };
        let (x, y) = cell_px(&p, area.x, area.y);
        let mid = y + p.cell_h / 2;
        assert_eq!(buf[mid * w + x + 1], rgb(base, 0), "left of the rounded fill");
        assert_eq!(buf[mid * w + x + 5], rgb(fill, 0), "inside the rounded fill");
    }

    #[test]
    fn the_active_tab_gets_an_accent_line() {
        let Some(mut p) = painter() else { return };
        let theme = Theme::darcula();
        let tabs = [
            myde_tui::chrome::TabInfo { title: "a.c".into(), dirty: false, color: None },
            myde_tui::chrome::TabInfo { title: "b.c".into(), dirty: false, color: None },
        ];
        let (buf, w, _) = picture(&mut p, 30, 2, |b, _| {
            let area = ratatui::layout::Rect::new(0, 0, 30, 1);
            myde_tui::chrome::render_tabs(b, area, &tabs, 1, &theme);
        });
        let bottom = p.cell_h - 1;
        let (ax, _) = cell_px(&p, 7, 0);
        let (ix, _) = cell_px(&p, 1, 0);
        assert_eq!(buf[bottom * w + ax], rgb(theme.accent, 0), "active tab");
        assert_eq!(buf[bottom * w + ix], rgb(theme.tab_bg, 0), "other tab");
        // The separator between the tabs is shorter than the row.
        let (sx, _) = cell_px(&p, 5, 0);
        let sep: Vec<bool> =
            (0..p.cell_h).map(|y| (sx..sx + p.cell_w).any(|x| buf[y * w + x] != rgb(theme.tab_bg, 0))).collect();
        assert!(sep.iter().any(|&s| s), "a separator is drawn");
        assert!(!sep[0] && !sep[p.cell_h - 1], "but not over the full height");
    }

    #[test]
    fn a_dialog_on_top_hides_what_lies_below() {
        let Some(mut p) = painter() else { return };
        let theme = Theme::darcula();
        let mut tree_pick = None;
        let (buf, w, shapes) = picture(&mut p, 40, 14, |buf, area| {
            buf.set_style(area, ratatui::style::Style::default().bg(theme.selection));
            tree_pick = Some(Shape::Pick {
                area: ratatui::layout::Rect::new(0, 6, 40, 1),
                base: theme.gutter_bg,
                fill: theme.selection,
            });
            myde_tui::shapes::record(tree_pick.clone().unwrap());
            myde_tui::overlays::render_message(buf, area, "Titel", "Hallo", &theme);
        });
        let Shape::Dialog { area, .. } = shapes[1] else { panic!("{shapes:?}") };
        assert!(area.y <= 6 && area.bottom() > 6);
        let (x, y) = cell_px(&p, area.x + 1, 6);
        assert_ne!(buf[(y + p.cell_h / 2) * w + x], rgb(theme.gutter_bg, 0), "the row below does not show through");
    }

    #[test]
    fn input_fields_get_a_frame_in_their_color() {
        let Some(mut p) = painter() else { return };
        let theme = Theme::darcula();
        let field = myde_tui::field::TextField::default();
        let (buf, w, shapes) = picture(&mut p, 60, 10, |b, a| {
            myde_tui::overlays::render_prompt(b, a, "Neu", "Name: ", &field, &theme);
        });
        let Some(Shape::Field { area, color }) = shapes.iter().find(|s| matches!(s, Shape::Field { .. })).cloned()
        else {
            panic!("{shapes:?}")
        };
        let (x, y) = cell_px(&p, area.x + 4, area.y);
        let column: Vec<u32> = (y..y + p.cell_h).map(|y| buf[y * w + x]).collect();
        assert!(column.contains(&rgb(color, 0)), "{column:x?}");
    }

    #[test]
    fn shapes_beyond_the_window_are_clipped() {
        let Some(mut p) = painter() else { return };
        let t = Terminal::new(GridBackend::new(10, 3)).unwrap();
        let big = ratatui::layout::Rect::new(5, 1, 200, 200);
        let c = Color::Rgb(1, 2, 3);
        let shapes = [
            Shape::Dialog { area: big, bg: c, border: c },
            Shape::Popup { area: big, bg: c, border: c },
            Shape::Tab { area: big, active: true, accent: c, sep: true },
            Shape::Field { area: big, color: c },
            Shape::Pick { area: big, base: c, fill: c },
            Shape::Pick { area: ratatui::layout::Rect::new(1, 1, 0, 1), base: c, fill: c },
            Shape::Dialog { area: ratatui::layout::Rect::new(0, 0, 1, 1), bg: c, border: c },
        ];
        let (w, h) = (p.cell_w * 4, p.cell_h * 2);
        let mut buf = vec![0u32; w * h];
        p.paint(t.backend(), &shapes, &mut buf, w, h);
    }

    #[test]
    fn rounded_corners_take_the_color_beside_them_on_each_row() {
        let Some(mut p) = painter() else { return };
        let theme = Theme::darcula();
        let (buf, w, shapes) = picture(&mut p, 40, 14, |b, a| {
            for y in a.y..a.bottom() {
                let bg = ratatui::style::Color::Rgb(10 * y as u8, 40, 40);
                b.set_style(ratatui::layout::Rect::new(a.x, y, a.width, 1), ratatui::style::Style::default().bg(bg));
            }
            myde_tui::overlays::render_message(b, a, "Titel", "Hallo", &theme)
        });
        let Shape::Dialog { area, .. } = shapes[0] else { panic!("{shapes:?}") };
        let (x0, y0) = cell_px(&p, area.x, area.y);
        let (x1, y1) = cell_px(&p, area.right(), area.bottom());
        assert_eq!(buf[y0 * w + x0], buf[y0 * w + x0 - 1], "top left");
        assert_eq!(buf[y0 * w + x1 - 1], buf[y0 * w + x1], "top right");
        assert_eq!(buf[(y1 - 1) * w + x0], buf[(y1 - 1) * w + x0 - 1], "bottom left");
    }

    #[test]
    fn the_split_divider_next_to_clipped_tabs_stays_whole() {
        let Some(mut p) = painter() else { return };
        let theme = Theme::darcula();
        let tabs = [
            myde_tui::chrome::TabInfo { title: "eins.c".into(), dirty: false, color: None },
            myde_tui::chrome::TabInfo { title: "zwei.c".into(), dirty: false, color: None },
        ];
        // Tabs fill columns 0..12, the divider of a split view sits in column 12.
        let (buf, _, _) = picture(&mut p, 20, 2, |b, _| {
            myde_tui::chrome::render_tabs(b, ratatui::layout::Rect::new(0, 0, 12, 1), &tabs, 0, &theme);
            b.set_string(12, 0, "│", ratatui::style::Style::default().fg(theme.dialog_border));
        });
        let x = 12 * p.cell_w + p.cell_w / 2;
        assert_eq!(buf[x], rgb(theme.dialog_border, 0), "the divider reaches the top of the row");
    }

    /// Release build: `cargo test --release -p myde-gui paint_is_fast -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn paint_is_fast_on_a_large_window() {
        let Some(mut p) = painter() else { return };
        let (cols, rows) = (256u16, 65u16);
        let mut t = Terminal::new(GridBackend::new(cols, rows)).unwrap();
        t.draw(|f| {
            for y in 0..rows {
                f.buffer_mut().set_string(
                    0,
                    y,
                    "int main(void) { return printf(\"%d\", 42); } // ".repeat(6),
                    Style::default(),
                );
            }
        })
        .unwrap();
        let (w, h) = (2560usize, 1440usize);
        let mut buf = vec![0u32; w * h];
        p.paint(t.backend(), &[], &mut buf, w, h);
        let start = std::time::Instant::now();
        for _ in 0..10 {
            p.paint(t.backend(), &[], &mut buf, w, h);
        }
        let per = start.elapsed() / 10;
        println!("paint 2560x1440: {per:?}");
        assert!(per < std::time::Duration::from_millis(15), "{per:?}");
    }

    #[test]
    fn grid_size_follows_the_window() {
        let Some(p) = painter() else { return };
        assert_eq!(p.grid_size(0, 0), (1, 1));
        let (c, r) = p.grid_size((p.cell_w * 80) as u32, (p.cell_h * 24 + 3) as u32);
        assert_eq!((c, r), (80, 24));
    }

    /// A chosen font that does not load (missing, no font) is skipped with a message; the
    /// system's font still starts the window.
    #[test]
    fn a_broken_chosen_font_falls_back_to_the_system_font() {
        let Some(system) = find_font() else { return eprintln!("keine Schrift – übersprungen") };
        let dir = std::env::temp_dir().join(format!("myde-gui-font-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let junk = dir.join("kaputt.ttf");
        std::fs::write(&junk, b"no font at all").unwrap();
        let chosen =
            [("MYDE_GUI_FONT", Some(dir.join("gibtsnicht.ttf"))), ("config.toml [gui] font", Some(junk)), ("x", None)];
        let (font, _, notes) = load_font(&chosen, 16.0).unwrap();
        assert_eq!(font, std::fs::read(&system).unwrap());
        assert_eq!(notes.len(), 2, "{notes:?}");
        assert!(notes[0].contains("MYDE_GUI_FONT") && notes[1].contains("kaputt.ttf"), "{notes:?}");
        let (font, _, notes) = load_font(&[("config.toml [gui] font", Some(system.clone()))], 16.0).unwrap();
        assert!(notes.is_empty() && font == std::fs::read(&system).unwrap());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// `[theme] bg`/`fg` are what `Color::Reset` and the window outside the grid show.
    #[test]
    fn the_theme_background_fills_reset_cells_and_the_border() {
        let Some(mut p) = painter() else { return eprintln!("keine Schrift – übersprungen") };
        let t = Terminal::new(GridBackend::new(2, 1)).unwrap();
        let (w, h) = (p.cell_w * 2 + 5, p.cell_h + 5);
        let mut buf = vec![0; w * h];
        p.paint(t.backend(), &[], &mut buf, w, h);
        assert!(buf.iter().all(|&px| px == DEFAULT_BG), "built in without [theme]");
        let theme = Theme { bg: Color::Rgb(0x10, 0x20, 0x30), ..Theme::darcula() };
        p.set_theme(&theme);
        p.paint(t.backend(), &[], &mut buf, w, h);
        assert!(buf.iter().all(|&px| px == 0x0010_2030), "cells and the border take bg");
        p.set_theme(&Theme { bg: Color::Reset, ..Theme::darcula() });
        p.paint(t.backend(), &[], &mut buf, w, h);
        assert_eq!(buf[0], DEFAULT_BG, "bg = \"default\" is the built-in one");
    }
}

#[cfg(test)]
mod qa_tests {
    use super::*;
    use ratatui::Terminal;

    /// Pixels of a 3×1 grid whose first cell shows `symbol`.
    fn cell_pixels(p: &mut Painter, symbol: &str) -> (Vec<u32>, usize) {
        let mut t = Terminal::new(GridBackend::new(3, 1)).unwrap();
        t.draw(|f| {
            f.buffer_mut()[(0, 0)].set_symbol(symbol);
        })
        .unwrap();
        let (w, h) = (p.cell_w * 3, p.cell_h);
        let mut buf = vec![0u32; w * h];
        p.paint(t.backend(), &[], &mut buf, w, h);
        (buf, w)
    }

    /// An accent joined to its char (`a` + U+0308, text in NFD) is painted over that cell, not
    /// dropped and not beside it.
    #[test]
    fn combining_accents_are_painted_over_their_char() {
        let Some(path) = find_font() else { return };
        let Some(mut p) = std::fs::read(path).ok().and_then(|f| Painter::new(&f, 16.0).ok()) else { return };
        let (plain, w) = cell_pixels(&mut p, "a");
        let (marked, _) = cell_pixels(&mut p, "a\u{308}");
        let differs =
            |x0: usize, x1: usize| (0..p.cell_h).any(|y| (x0..x1).any(|x| plain[y * w + x] != marked[y * w + x]));
        assert!(differs(0, p.cell_w), "the dots are painted in the cell");
        assert!(!differs(p.cell_w, w), "nothing beside the cell");
    }

    #[test]
    fn bold_black_is_drawn_bright() {
        let mut cell = Cell::default();
        cell.set_fg(Color::Black);
        assert_eq!(colors(&cell, DEFAULT_FG, DEFAULT_BG).0, rgb(Color::Black, DEFAULT_FG), "plain black stays black");
        cell.modifier = Modifier::BOLD;
        assert_eq!(colors(&cell, DEFAULT_FG, DEFAULT_BG).0, rgb(Color::DarkGray, DEFAULT_FG));
        cell.set_fg(Color::Indexed(0));
        assert_eq!(colors(&cell, DEFAULT_FG, DEFAULT_BG).0, rgb(Color::DarkGray, DEFAULT_FG));
        cell.set_fg(Color::Red);
        assert_eq!(colors(&cell, DEFAULT_FG, DEFAULT_BG).0, rgb(Color::Red, DEFAULT_FG), "other colours keep theirs");
    }
}

#[cfg(test)]
mod qa7_tests {
    use super::*;

    /// The display scale comes from the X server (`Xft.dpi / 96`) unchecked, and `rescale` asks for
    /// font size × scale. A size that is no number, zero, negative or huge must be refused (the
    /// painter in use stays): infinite cells overflow `x * cell_w`, huge ones allocate a glyph
    /// mask of gigabytes for every character, and an allocation failure aborts myDE.
    #[test]
    fn odd_font_sizes_are_refused() {
        let Some(font) = find_font().and_then(|p| std::fs::read(p).ok()) else {
            return eprintln!("keine Schrift – übersprungen");
        };
        for px in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.0, -16.0, 1.0, 1e9, f32::MAX] {
            assert!(Painter::new(&font, px).is_err(), "font size {px}");
        }
        for px in [6.0, 16.0, 18.0 * 2.5, 96.0 * 4.0] {
            let p = Painter::new(&font, px).unwrap_or_else(|e| panic!("font size {px}: {e}"));
            assert!(p.cell_w * p.cell_h < 4 * 1024 * 1024, "font size {px}: {}x{} cells", p.cell_w, p.cell_h);
        }
    }
}
