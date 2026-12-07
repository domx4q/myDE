//! Pixel helpers for window-like decorations (Spec 11.3a): soft shadows, rounded frames, rounded
//! selection fills. All writes are clipped to the buffer and to the areas of shapes drawn later.

use crate::paint::mix;

/// A pixel rectangle `x0..x1` × `y0..y1`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PxRect {
    pub x0: isize,
    pub y0: isize,
    pub x1: isize,
    pub y1: isize,
}

impl PxRect {
    pub fn contains(&self, x: isize, y: isize) -> bool {
        x >= self.x0 && x < self.x1 && y >= self.y0 && y < self.y1
    }

    pub fn inset(&self, dx: isize, dy: isize) -> PxRect {
        PxRect { x0: self.x0 + dx, y0: self.y0 + dy, x1: self.x1 - dx, y1: self.y1 - dy }
    }

    fn empty(&self) -> bool {
        self.x1 <= self.x0 || self.y1 <= self.y0
    }

    /// How far the center of pixel (`x`, `y`) lies inside the rectangle with corners of `radius`
    /// (negative: outside).
    pub fn depth(&self, radius: f32, x: isize, y: isize) -> f32 {
        let (hw, hh) = ((self.x1 - self.x0) as f32 / 2.0, (self.y1 - self.y0) as f32 / 2.0);
        let r = radius.min(hw).min(hh).max(0.0);
        let (cx, cy) = (self.x0 as f32 + hw, self.y0 as f32 + hh);
        let (qx, qy) = ((x as f32 + 0.5 - cx).abs() - (hw - r), (y as f32 + 0.5 - cy).abs() - (hh - r));
        let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
        -(outside + qx.max(qy).min(0.0) - r)
    }
}

/// The pixel buffer, with areas that must stay untouched (shapes drawn on top later).
pub struct Canvas<'a> {
    pub buf: &'a mut [u32],
    pub w: usize,
    pub h: usize,
    pub clip: Vec<PxRect>,
}

impl Canvas<'_> {
    fn bounds(&self, r: PxRect) -> PxRect {
        PxRect { x0: r.x0.max(0), y0: r.y0.max(0), x1: r.x1.min(self.w as isize), y1: r.y1.min(self.h as isize) }
    }

    fn index(&self, x: isize, y: isize) -> Option<usize> {
        let inside = x >= 0 && y >= 0 && (x as usize) < self.w && (y as usize) < self.h;
        (inside && !self.clip.iter().any(|c| c.contains(x, y))).then(|| y as usize * self.w + x as usize)
    }

    pub fn get(&self, x: isize, y: isize) -> Option<u32> {
        let inside = x >= 0 && y >= 0 && (x as usize) < self.w && (y as usize) < self.h;
        inside.then(|| self.buf[y as usize * self.w + x as usize])
    }

    /// Blends `color` with coverage `a` (0–1) onto pixel (`x`, `y`).
    #[inline]
    pub fn blend(&mut self, x: isize, y: isize, color: u32, a: f32) {
        if a <= 0.0 {
            return;
        }
        if let Some(i) = self.index(x, y) {
            self.buf[i] = mix(self.buf[i], color, (a.min(1.0) * 255.0).round() as u8);
        }
    }

    pub fn fill(&mut self, r: PxRect, color: u32) {
        let b = self.bounds(r);
        if b.empty() {
            return;
        }
        for y in b.y0..b.y1 {
            if self.clip.iter().all(|c| y < c.y0 || y >= c.y1 || b.x1 <= c.x0 || b.x0 >= c.x1) {
                let row = y as usize * self.w;
                self.buf[row + b.x0 as usize..row + b.x1 as usize].fill(color);
                continue;
            }
            for x in b.x0..b.x1 {
                self.blend(x, y, color, 1.0);
            }
        }
    }

    /// Replaces `from` by `to` inside `r` (keeps text and highlights in other colors).
    pub fn recolor(&mut self, r: PxRect, from: u32, to: u32) {
        let b = self.bounds(r);
        for y in b.y0..b.y1 {
            for x in b.x0..b.x1 {
                if let Some(i) = self.index(x, y) {
                    if self.buf[i] == from {
                        self.buf[i] = to;
                    }
                }
            }
        }
    }

    /// A soft shadow around `r`, moved down by `drop`, fading out over `size` pixels; `r` itself stays.
    pub fn shadow(&mut self, r: PxRect, size: isize, drop: isize, strength: f32) {
        if r.empty() || size <= 0 {
            return;
        }
        let cast = PxRect { y0: r.y0 + drop, y1: r.y1 + drop, ..r };
        let b = self.bounds(PxRect { x0: cast.x0 - size, y0: cast.y0 - size, x1: cast.x1 + size, y1: cast.y1 + size });
        for y in b.y0..b.y1 {
            for x in b.x0..b.x1 {
                if r.contains(x, y) {
                    continue;
                }
                let dx = (cast.x0 - x).max(x - (cast.x1 - 1)).max(0);
                let dy = (cast.y0 - y).max(y - (cast.y1 - 1)).max(0);
                let dist = ((dx * dx + dy * dy) as f32).sqrt() / size as f32;
                if dist < 1.0 {
                    self.blend(x, y, 0, strength * (1.0 - dist).powi(2));
                }
            }
        }
    }

    /// Rounds the corners of `r` and strokes a 1-pixel `border` along its inner edge. With `outside`,
    /// pixels outside the rounding take the color beside `r` on their row (`outside` past the buffer).
    pub fn frame(&mut self, r: PxRect, radius: f32, border: Option<u32>, outside: Option<u32>) {
        let b = self.bounds(r);
        for y in b.y0..b.y1 {
            for x in b.x0..b.x1 {
                // Only the edge band and the corners are affected.
                let near = x - r.x0 < radius as isize + 2
                    || r.x1 - x <= radius as isize + 2
                    || y - r.y0 < radius as isize + 2
                    || r.y1 - y <= radius as isize + 2;
                if !near {
                    continue;
                }
                let s = r.depth(radius, x, y);
                if let Some(fallback) = outside {
                    if s < 0.5 {
                        let beside = if x - r.x0 < r.x1 - x { self.get(r.x0 - 1, y) } else { self.get(r.x1, y) };
                        self.blend(x, y, beside.unwrap_or(fallback), 0.5 - s);
                    }
                }
                if let Some(c) = border {
                    self.blend(x, y, c, (s + 0.5).min(1.5 - s));
                }
            }
        }
    }

    /// The selected row as a rounded area: pixels of `fill` outside the rounded rectangle `pill` (inside
    /// `row`) become `base`.
    pub fn pill(&mut self, row: PxRect, pill: PxRect, radius: f32, fill: u32, base: u32) {
        let b = self.bounds(row);
        for y in b.y0..b.y1 {
            for x in b.x0..b.x1 {
                let Some(i) = self.index(x, y) else { continue };
                if self.buf[i] != fill {
                    continue;
                }
                let out = (0.5 - pill.depth(radius, x, y)).clamp(0.0, 1.0);
                if out > 0.0 {
                    self.buf[i] = mix(fill, base, (out * 255.0).round() as u8);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn canvas(buf: &mut [u32], w: usize, h: usize) -> Canvas<'_> {
        Canvas { buf, w, h, clip: Vec::new() }
    }

    const R: PxRect = PxRect { x0: 10, y0: 10, x1: 30, y1: 20 };

    #[test]
    fn depth_is_positive_inside_and_negative_outside() {
        assert!(R.depth(0.0, 15, 15) > 4.0);
        assert!((R.depth(0.0, 10, 15) - 0.5).abs() < 1e-4, "outermost pixel");
        assert!(R.depth(0.0, 9, 15) < 0.0);
        assert!(R.depth(4.0, 10, 10) < 0.0, "the corner pixel lies outside the rounding");
        assert!(R.depth(4.0, 12, 12) > 0.0);
    }

    #[test]
    fn shadow_darkens_around_but_not_inside() {
        let mut buf = vec![0x00FF_FFFF; 40 * 40];
        let mut c = canvas(&mut buf, 40, 40);
        c.shadow(R, 6, 2, 0.5);
        assert_eq!(c.get(20, 15), Some(0x00FF_FFFF), "inside");
        assert!(c.get(20, 21).unwrap() < 0x00FF_FFFF, "just below");
        assert_eq!(c.get(20, 35), Some(0x00FF_FFFF), "far away");
        assert!(c.get(20, 21) < c.get(20, 8), "stronger below than above");
    }

    #[test]
    fn frame_rounds_corners_and_strokes_the_edge() {
        let mut buf = vec![0x0000_00FF; 40 * 40];
        buf[10 * 40 + 9] = 0x0000_FF00; // beside the top left corner
        let mut c = canvas(&mut buf, 40, 40);
        c.frame(R, 4.0, Some(0x00FF_0000), Some(0x0012_3456));
        assert_eq!(c.get(10, 10), Some(0x0000_FF00), "corner takes the color beside it");
        assert_eq!(c.get(20, 10), Some(0x00FF_0000), "top edge stroked");
        assert_eq!(c.get(20, 15), Some(0x0000_00FF), "inside untouched");
        assert_eq!(c.get(5, 5), Some(0x0000_00FF), "outside the rectangle untouched");
        c.frame(PxRect { x0: 0, y0: 0, x1: 20, y1: 10 }, 4.0, None, Some(0x0012_3456));
        assert_eq!(c.get(0, 0), Some(0x0012_3456), "past the buffer: the fallback");
    }

    #[test]
    fn pill_turns_only_fill_pixels_outside_into_base() {
        let mut buf = vec![0x0000_00AA; 40 * 40];
        buf[15 * 40 + 11] = 0x0012_3456; // a highlight in the row
        let mut c = canvas(&mut buf, 40, 40);
        c.pill(R, R.inset(3, 1), 4.0, 0x0000_00AA, 0x0000_0011);
        assert_eq!(c.get(10, 15), Some(0x0000_0011), "left of the pill");
        assert_eq!(c.get(11, 15), Some(0x0012_3456), "other colors stay");
        assert_eq!(c.get(20, 15), Some(0x0000_00AA), "inside the pill");
    }

    #[test]
    fn clipped_areas_and_the_outside_stay_untouched() {
        let mut buf = vec![0x0000_00FF; 20 * 20];
        let mut c = canvas(&mut buf, 20, 20);
        c.clip.push(PxRect { x0: 0, y0: 0, x1: 20, y1: 10 });
        c.fill(PxRect { x0: -5, y0: -5, x1: 50, y1: 50 }, 0);
        assert_eq!(c.get(3, 3), Some(0x0000_00FF));
        assert_eq!(c.get(3, 15), Some(0));
        c.shadow(PxRect { x0: -100, y0: -100, x1: 100, y1: 100 }, 8, 3, 1.0);
        c.frame(PxRect { x0: 15, y0: 15, x1: 60, y1: 60 }, 6.0, Some(1), Some(2));
    }
}
