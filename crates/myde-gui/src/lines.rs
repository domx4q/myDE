//! Box-drawing (U+2500–U+257F) and block characters (U+2580–U+259F) drawn as geometry, so lines join
//! without gaps across cells instead of showing the font's glyphs (Spec 11.3a).

/// Arms of U+2500–U+257F, four digits each (up, right, down, left): 0 none, 1 light, 2 heavy,
/// 3 double, 4 rounded; all zero for the diagonals, which the font draws. Dashed lines count as solid.
const ARMS: &str = concat!(
    "0101020210102020010102021010202001010202101020200110021001200220",
    "0011001200210022110012002100220010011002200120021110121021101120",
    "2120221012202220101110122011102120212012102220220111011202110212",
    "0121012202210222110111021201120221012102220122021111111212111212",
    "2111112121212112221111221221221212222122222122220101020210102020",
    "0303303003100130033000130031003313003100330010033001300313103130",
    "3330101330313033031301310333130331013303131331313333044000444004",
    "4400000000000000000110000100001000022000020000200201102001022010",
);

/// Coverage mask (`cw`×`ch`, row by row, 0–255) for `c`; `None` for characters the font draws.
pub fn mask(c: char, cw: usize, ch: usize) -> Option<Vec<u8>> {
    let cp = u32::from(c);
    let mut m = Mask { w: cw as isize, h: ch as isize, px: vec![0; cw * ch] };
    match cp {
        0x2500..=0x257F => {
            let i = (cp - 0x2500) as usize * 4;
            let a: Vec<u8> = ARMS.as_bytes()[i..i + 4].iter().map(|b| b - b'0').collect();
            let arms = [a[0], a[1], a[2], a[3]];
            match arms {
                [0, 0, 0, 0] => return None,
                _ if arms.contains(&4) => m.arc(arms),
                _ => m.lines(arms),
            }
        }
        0x2580..=0x259F => m.block(cp),
        _ => return None,
    }
    Some(m.px)
}

const UP: usize = 0;
const RIGHT: usize = 1;
const DOWN: usize = 2;
const LEFT: usize = 3;

struct Mask {
    w: isize,
    h: isize,
    px: Vec<u8>,
}

impl Mask {
    /// Fills `x0..x1` × `y0..y1` (clipped) with at least coverage `a`.
    fn fill(&mut self, x0: isize, y0: isize, x1: isize, y1: isize, a: u8) {
        for y in y0.max(0)..y1.min(self.h) {
            for x in x0.max(0)..x1.min(self.w) {
                let p = &mut self.px[(y * self.w + x) as usize];
                *p = (*p).max(a);
            }
        }
    }

    /// Width of a light line.
    fn light(&self) -> isize {
        ((self.w.min(self.h) + 5) / 12).max(1)
    }

    /// Straight arms. Along one axis at a time: `along` runs from the center to the edge, `across` is
    /// the line's position; the arms on the other axis decide where a line starts at the joint.
    fn lines(&mut self, arms: [u8; 4]) {
        let t1 = self.light();
        let thick = |w: u8| if w == 2 { 2 * t1 + 1 } else { t1 };
        let d = t1;
        let h = t1 / 2;
        for horizontal in [true, false] {
            let (len, center, cross) =
                if horizontal { (self.w, self.w / 2, self.h / 2) } else { (self.h, self.h / 2, self.w / 2) };
            // Arms on this axis (towards 0, towards `len`) and on the other axis (smaller side, larger side).
            let (neg, pos, perp_neg, perp_pos) = if horizontal {
                (arms[LEFT], arms[RIGHT], arms[UP], arms[DOWN])
            } else {
                (arms[UP], arms[DOWN], arms[LEFT], arms[RIGHT])
            };
            let perp_double = perp_neg == 3 || perp_pos == 3;
            // How far a single or heavy line reaches past the center to cover the other axis' lines.
            let (lo, hi) = [perp_neg, perp_pos]
                .iter()
                .map(|&w| match w {
                    0 => (0, 0),
                    3 => (d + h, d + t1 - h),
                    w => (thick(w) / 2, thick(w) - thick(w) / 2),
                })
                .fold((0, 0), |a, b| (a.0.max(b.0), a.1.max(b.1)));
            for (w, positive, opposite) in [(neg, false, pos), (pos, true, neg)] {
                if w == 0 {
                    continue;
                }
                let put = |m: &mut Mask, from: isize, to: isize, c0: isize, c1: isize| {
                    let (a0, a1) = if positive { (from, len) } else { (0, to) };
                    if horizontal { m.fill(a0, c0, a1, c1, 255) } else { m.fill(c0, a0, c1, a1, 255) }
                };
                if w == 3 {
                    for o in [-d, d] {
                        let (same, other) = if o < 0 { (perp_neg, perp_pos) } else { (perp_pos, perp_neg) };
                        // Start of the line seen from the positive side; the negative side mirrors it.
                        let (from, to) = match (same, other) {
                            (3, _) => (center + d - h, center - d - h + t1),
                            (0, 3) | (0, 0) => (center - d - h, center + d - h + t1),
                            (0, w) | (w, _) => (center - thick(w) / 2, center - thick(w) / 2 + thick(w)),
                        };
                        let c0 = cross + o - h;
                        put(self, from, to, c0, c0 + t1);
                    }
                } else {
                    let t = thick(w);
                    let c0 = cross - t / 2;
                    // A lone arm meeting a double line stops at the near one; a crossing line passes through.
                    let (from, to) = if perp_double && opposite == 0 {
                        (center + d - h, center - d - h + t1)
                    } else {
                        (center - lo, center + hi)
                    };
                    put(self, from, to, c0, c0 + t);
                }
            }
        }
    }

    /// A rounded corner: a quarter circle between the two arms, straight on to the edges.
    fn arc(&mut self, arms: [u8; 4]) {
        let t = self.light();
        let sx: f32 = if arms[RIGHT] > 0 { 1.0 } else { -1.0 };
        let sy: f32 = if arms[DOWN] > 0 { 1.0 } else { -1.0 };
        // The center of a line of width `t` drawn from `w/2 - t/2`.
        let half = (t % 2) as f32 * 0.5;
        let (lx, ly) = ((self.w / 2) as f32 + half, (self.h / 2) as f32 + half);
        let r = (self.w.min(self.h) / 2) as f32;
        let (ax, ay) = (lx + sx * r, ly + sy * r);
        for y in 0..self.h {
            for x in 0..self.w {
                let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                if (px - ax) * sx > 0.0 || (py - ay) * sy > 0.0 {
                    continue;
                }
                let dist = ((px - ax).powi(2) + (py - ay).powi(2)).sqrt();
                let cover = (t as f32 / 2.0 + 0.5 - (dist - r).abs()).clamp(0.0, 1.0);
                let a = (cover * 255.0) as u8;
                self.fill(x, y, x + 1, y + 1, a);
            }
        }
        let (cx, cy) = (self.w / 2, self.h / 2);
        let (ex, ey) = (ax as isize, ay as isize);
        if sx > 0.0 {
            self.fill(ex, cy - t / 2, self.w, cy - t / 2 + t, 255)
        } else {
            self.fill(0, cy - t / 2, ex, cy - t / 2 + t, 255)
        }
        if sy > 0.0 {
            self.fill(cx - t / 2, ey, cx - t / 2 + t, self.h, 255)
        } else {
            self.fill(cx - t / 2, 0, cx - t / 2 + t, ey, 255)
        }
        // Where the arc leaves the cell it must match the straight line next door exactly.
        let edge_x = if sx > 0.0 { self.w - 1 } else { 0 };
        let edge_y = if sy > 0.0 { self.h - 1 } else { 0 };
        for y in 0..self.h {
            let on = y >= cy - t / 2 && y < cy - t / 2 + t;
            self.set(edge_x, y, if on { 255 } else { 0 });
        }
        for x in 0..self.w {
            let on = x >= cx - t / 2 && x < cx - t / 2 + t;
            self.set(x, edge_y, if on { 255 } else { 0 });
        }
    }

    fn set(&mut self, x: isize, y: isize, a: u8) {
        if x >= 0 && y >= 0 && x < self.w && y < self.h {
            self.px[(y * self.w + x) as usize] = a;
        }
    }

    /// U+2580–U+259F: halves, eighths, shades and quadrants.
    fn block(&mut self, cp: u32) {
        let (w, h) = (self.w, self.h);
        let eighth = |n: isize, of: isize| (of * n / 8).max(1);
        let (hw, hh) = (w / 2, h / 2);
        match cp {
            0x2580 => self.fill(0, 0, w, hh, 255),
            0x2581..=0x2587 => self.fill(0, h - eighth(cp as isize - 0x2580, h), w, h, 255),
            0x2588 => self.fill(0, 0, w, h, 255),
            0x2589..=0x258F => self.fill(0, 0, eighth(0x2590 - cp as isize, w), h, 255),
            0x2590 => self.fill(w - hw, 0, w, h, 255),
            0x2591..=0x2593 => self.fill(0, 0, w, h, (cp - 0x2590) as u8 * 64),
            0x2594 => self.fill(0, 0, w, eighth(1, h), 255),
            0x2595 => self.fill(w - eighth(1, w), 0, w, h, 255),
            _ => {
                // Quadrants: upper left, upper right, lower left, lower right.
                let q: [bool; 4] = match cp {
                    0x2596 => [false, false, true, false],
                    0x2597 => [false, false, false, true],
                    0x2598 => [true, false, false, false],
                    0x2599 => [true, false, true, true],
                    0x259A => [true, false, false, true],
                    0x259B => [true, true, true, false],
                    0x259C => [true, true, false, true],
                    0x259D => [false, true, false, false],
                    0x259E => [false, true, true, false],
                    _ => [false, true, true, true],
                };
                let parts = [(0, 0, hw, hh), (hw, 0, w, hh), (0, hh, hw, h), (hw, hh, w, h)];
                for (on, (x0, y0, x1, y1)) in q.into_iter().zip(parts) {
                    if on {
                        self.fill(x0, y0, x1, y1, 255);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CW: usize = 10;
    const CH: usize = 22;

    fn at(m: &[u8], x: usize, y: usize) -> u8 {
        m[y * CW + x]
    }

    /// Columns with any coverage in row `y`.
    fn cols(m: &[u8], y: usize) -> Vec<usize> {
        (0..CW).filter(|&x| at(m, x, y) > 0).collect()
    }

    /// Rows with any coverage in column `x`.
    fn rows(m: &[u8], x: usize) -> Vec<usize> {
        (0..CH).filter(|&y| at(m, x, y) > 0).collect()
    }

    #[test]
    fn vertical_line_covers_every_row_at_the_center() {
        let m = mask('│', CW, CH).unwrap();
        for y in 0..CH {
            assert_eq!(cols(&m, y), vec![CW / 2], "row {y}");
            assert_eq!(at(&m, CW / 2, y), 255);
        }
    }

    #[test]
    fn horizontal_line_covers_every_column_at_the_middle() {
        let m = mask('─', CW, CH).unwrap();
        for x in 0..CW {
            assert_eq!(rows(&m, x), vec![CH / 2], "column {x}");
        }
    }

    #[test]
    fn corner_reaches_only_its_two_edges() {
        let m = mask('┌', CW, CH).unwrap();
        assert!(at(&m, CW - 1, CH / 2) > 0, "right edge");
        assert!(at(&m, CW / 2, CH - 1) > 0, "bottom edge");
        assert_eq!(at(&m, 0, CH / 2), 0, "nothing on the left");
        assert_eq!(at(&m, CW / 2, 0), 0, "nothing at the top");
        assert!(at(&m, CW / 2, CH / 2) > 0, "the joint is filled");
    }

    #[test]
    fn heavy_lines_are_wider_and_dashes_solid() {
        let heavy = mask('┃', CW, CH).unwrap();
        assert!(cols(&heavy, 3).len() > 1);
        let dashed = mask('┆', CW, CH).unwrap();
        assert_eq!(dashed, mask('│', CW, CH).unwrap());
    }

    #[test]
    fn double_corner_has_two_lines_and_a_closed_outer_edge() {
        let m = mask('╔', CW, CH).unwrap();
        assert_eq!(cols(&m, CH - 1).len(), 2, "two lines leave at the bottom");
        assert_eq!(rows(&m, CW - 1).len(), 2, "two lines leave at the right");
        let outer_x = cols(&m, CH - 1)[0];
        let outer_y = rows(&m, CW - 1)[0];
        assert!(at(&m, outer_x, outer_y) > 0, "outer lines meet");
        assert_eq!(at(&m, 0, CH / 2), 0);
    }

    #[test]
    fn rounded_corner_bends_without_a_square_joint() {
        let m = mask('╭', CW, CH).unwrap();
        assert!(at(&m, CW / 2, CH - 1) > 0, "leaves at the bottom");
        assert!(at(&m, CW - 1, CH / 2) > 0, "leaves at the right");
        assert_eq!(at(&m, CW / 2, CH / 2), 0, "no square corner at the center");
    }

    #[test]
    fn blocks_fill_their_part() {
        assert!(mask('█', CW, CH).unwrap().iter().all(|&a| a == 255));
        let upper = mask('▀', CW, CH).unwrap();
        assert_eq!(at(&upper, 3, 0), 255);
        assert_eq!(at(&upper, 3, CH - 1), 0);
        let right = mask('▐', CW, CH).unwrap();
        assert_eq!((at(&right, 0, 5), at(&right, CW - 1, 5)), (0, 255));
        let quad = mask('▚', CW, CH).unwrap();
        assert_eq!((at(&quad, 0, 0), at(&quad, CW - 1, 0), at(&quad, CW - 1, CH - 1)), (255, 0, 255));
        let shade = mask('▒', CW, CH).unwrap();
        assert!(shade.iter().all(|&a| a > 0 && a < 255));
        assert!(mask('a', CW, CH).is_none());
        assert!(mask('╱', CW, CH).is_none(), "diagonals stay with the font");
    }

    #[test]
    fn rounded_corners_meet_straight_lines_at_large_sizes() {
        let (cw, ch) = (20, 30);
        let line = mask('─', cw, ch).unwrap();
        let rows_at = |m: &[u8], x: usize| (0..ch).filter(|&y| m[y * cw + x] > 0).collect::<Vec<_>>();
        let corner = mask('╭', cw, ch).unwrap();
        assert_eq!(rows_at(&corner, cw - 1), rows_at(&line, 0), "joins ─ on the right");
        assert!(rows_at(&corner, cw - 1).iter().all(|&y| corner[y * cw + cw - 1] == 255), "no seam");
        let vertical = mask('│', cw, ch).unwrap();
        let cols_at = |m: &[u8], y: usize| (0..cw).filter(|&x| m[y * cw + x] > 0).collect::<Vec<_>>();
        assert_eq!(cols_at(&corner, ch - 1), cols_at(&vertical, 0), "joins │ below");
    }

    #[test]
    fn tiny_cells_do_not_panic() {
        for c in ['│', '╔', '╭', '▚', '┼'] {
            assert_eq!(mask(c, 1, 1).map(|m| m.len()), Some(1));
            assert_eq!(mask(c, 0, 5).map(|m| m.len()), Some(0));
        }
    }
}
