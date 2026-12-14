//! Pictures of the HP course: netpbm (PBM, PGM, PPM; plain `P1`–`P3` and raw `P4`–`P6`) and XBM
//! (C source, also inside a larger .c file), decoded without a crate, and their reduction to
//! terminal cells of two pixels each (upper and lower half block).
//!
//! Any input is safe: a header is checked against `max_pixels` before anything is allocated,
//! missing data leaves the rest white and says so, nothing is quadratic in the input.

use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Pbm,
    Pgm,
    Ppm,
    Xbm,
}

impl Format {
    pub fn label(self) -> &'static str {
        match self {
            Format::Pbm => "PBM",
            Format::Pgm => "PGM",
            Format::Ppm => "PPM",
            Format::Xbm => "XBM",
        }
    }

    /// Black and white only: a reduced picture keeps every black pixel (thin lines stay).
    fn mono(self) -> bool {
        matches!(self, Format::Pbm | Format::Xbm)
    }
}

/// File names this module reads (the extension decides, the content picks the decoder).
pub fn is_picture(name: &str) -> bool {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    matches!(ext.as_str(), "pbm" | "pgm" | "ppm" | "pnm" | "xbm")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    pub format: Format,
    /// netpbm `P1`–`P3`: the numbers are text.
    pub plain: bool,
    pub width: usize,
    pub height: usize,
    /// Row by row: one byte per pixel (0 = black … 255 = white), three (RGB) for PPM.
    pub px: Vec<u8>,
    /// Pixels the file has data for; the others are white.
    pub given: usize,
    /// What is worth knowing about the file (German): an odd value, bytes left over.
    pub notes: Vec<String>,
}

impl Picture {
    /// The file had data for every pixel.
    pub fn complete(&self) -> bool {
        self.given >= self.width * self.height
    }

    fn rgb(&self, x: usize, y: usize) -> [u8; 3] {
        let i = y * self.width + x;
        if self.format == Format::Ppm {
            let p = |k: usize| self.px.get(3 * i + k).copied().unwrap_or(255);
            [p(0), p(1), p(2)]
        } else {
            [self.px.get(i).copied().unwrap_or(255); 3]
        }
    }

    /// `PBM 14×14 Pixel` and, if so, that data is missing.
    pub fn summary(&self) -> String {
        let mut s = format!("{} {}×{} Pixel", self.format.label(), self.width, self.height);
        if !self.complete() {
            s.push_str(&format!(" – Datei unvollständig ({} von {} Pixeln)", self.given, self.width * self.height));
        }
        s
    }
}

/// A netpbm or XBM picture from the bytes of a file (or the text of an editor tab).
pub fn decode(data: &[u8], max_pixels: usize) -> Result<Picture, String> {
    match data {
        [b'P', d @ b'1'..=b'6', ..] => netpbm(data, *d - b'0', max_pixels),
        _ => xbm(data, max_pixels),
    }
}

/// White pixels for a `w`×`h` picture: refused before allocating if it is too big.
fn canvas(w: u64, h: u64, channels: usize, max_pixels: usize) -> Result<Vec<u8>, String> {
    if w == 0 || h == 0 {
        return Err(format!("Bildgröße {w}×{h}: Breite und Höhe müssen über 0 liegen"));
    }
    match w.checked_mul(h).filter(|&n| n <= max_pixels as u64) {
        Some(n) => Ok(vec![255; n as usize * channels]),
        None => Err(format!("Bild zu groß: {w}×{h} Pixel (höchstens {max_pixels})")),
    }
}

/// Reader of netpbm header fields and plain samples.
struct Scan<'a> {
    d: &'a [u8],
    i: usize,
}

impl Scan<'_> {
    /// Over whitespace and `#` comments (to the end of their line).
    fn skip(&mut self) {
        while let Some(&c) = self.d.get(self.i) {
            if c.is_ascii_whitespace() {
                self.i += 1;
            } else if c == b'#' {
                while self.d.get(self.i).is_some_and(|&c| c != b'\n' && c != b'\r') {
                    self.i += 1;
                }
            } else {
                break;
            }
        }
    }

    /// The next decimal number (saturating); None at the end or before anything else.
    fn number(&mut self) -> Option<u64> {
        self.skip();
        let start = self.i;
        let mut n: u64 = 0;
        while let Some(&c) = self.d.get(self.i).filter(|c| c.is_ascii_digit()) {
            n = n.saturating_mul(10).saturating_add(u64::from(c - b'0'));
            self.i += 1;
        }
        (self.i > start).then_some(n)
    }
}

/// `v` of `0..=maxval` as `0..=255`.
fn level(v: u64, maxval: u64) -> u8 {
    ((v.min(maxval) * 255 + maxval / 2) / maxval) as u8
}

fn netpbm(d: &[u8], kind: u8, max_pixels: usize) -> Result<Picture, String> {
    let format = match kind {
        1 | 4 => Format::Pbm,
        2 | 5 => Format::Pgm,
        _ => Format::Ppm,
    };
    let what = format.label();
    let mut s = Scan { d, i: 2 };
    let w = s.number().ok_or_else(|| format!("{what}: Breite fehlt im Kopf"))?;
    let h = s.number().ok_or_else(|| format!("{what}: Höhe fehlt im Kopf"))?;
    let maxval = match format {
        Format::Pbm => 1,
        _ => s.number().ok_or_else(|| format!("{what}: Maximalwert fehlt im Kopf"))?,
    };
    if !(1..=65535).contains(&maxval) {
        return Err(format!("{what}: Maximalwert {maxval} geht nicht (1 bis 65535)"));
    }
    let channels = if format == Format::Ppm { 3 } else { 1 };
    let mut px = canvas(w, h, channels, max_pixels)?;
    let (w, h) = (w as usize, h as usize);
    let samples = px.len();
    let (mut got, mut over) = (0, false);
    match kind {
        1 => {
            // Digits need no space between them in P1.
            while got < samples {
                s.skip();
                px[got] = match d.get(s.i) {
                    Some(b'0') => 255,
                    Some(b'1') => 0,
                    _ => break,
                };
                s.i += 1;
                got += 1;
            }
        }
        2 | 3 => {
            while got < samples {
                let Some(v) = s.number() else { break };
                over |= v > maxval;
                px[got] = level(v, maxval);
                got += 1;
            }
        }
        _ => {
            // Exactly one whitespace byte ends the header (a comment may come before it); the next
            // may already be a pixel.
            if d.get(s.i) == Some(&b'#') {
                while d.get(s.i).is_some_and(|&c| c != b'\n' && c != b'\r') {
                    s.i += 1;
                }
            }
            if d.get(s.i).is_some_and(u8::is_ascii_whitespace) {
                s.i += 1;
            }
            let raw = d.get(s.i..).unwrap_or_default();
            if kind == 4 {
                // Rows padded to whole bytes, the leftmost pixel in the highest bit, 1 = black.
                let row = w.div_ceil(8);
                'rows: for y in 0..h {
                    for x in 0..w {
                        let Some(b) = raw.get(y * row + x / 8) else { break 'rows };
                        px[y * w + x] = if (b >> (7 - x % 8)) & 1 == 1 { 0 } else { 255 };
                        got += 1;
                    }
                }
            } else {
                let size = if maxval < 256 { 1 } else { 2 };
                for (k, c) in raw.chunks_exact(size).take(samples).enumerate() {
                    let v = if size == 1 { u64::from(c[0]) } else { u64::from(u16::from_be_bytes([c[0], c[1]])) };
                    over |= v > maxval;
                    px[k] = level(v, maxval);
                    got = k + 1;
                }
            }
        }
    }
    let mut notes = Vec::new();
    if over {
        notes.push(format!("Werte über dem Maximalwert {maxval} (als {maxval} gezeigt)"));
    }
    Ok(Picture { format, plain: kind <= 3, width: w, height: h, px, given: got / channels, notes })
}

fn is_ident(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

fn trim(b: &[u8]) -> &[u8] {
    let start = b.iter().position(|c| !c.is_ascii_whitespace()).unwrap_or(b.len());
    let end = b.iter().rposition(|c| !c.is_ascii_whitespace()).map_or(start, |i| i + 1);
    &b[start..end.max(start)]
}

/// A C integer literal (`0x3c`, `074`, `60`, suffixes `u`/`l`), saturating.
fn c_int(t: &[u8]) -> Option<u64> {
    let end = t.iter().rposition(|c| !b"uUlL".contains(c)).map_or(0, |i| i + 1);
    let t = &t[..end];
    let (digits, radix) = match t {
        [b'0', b'x' | b'X', rest @ ..] => (rest, 16),
        [b'0', rest @ ..] if !rest.is_empty() => (rest, 8),
        _ => (t, 10),
    };
    if digits.is_empty() {
        return None;
    }
    let mut n: u64 = 0;
    for &c in digits {
        let v = char::from(c).to_digit(radix)?;
        n = n.saturating_mul(u64::from(radix)).saturating_add(u64::from(v));
    }
    Some(n)
}

/// The value of `#define x_width …`: a number, or the last part of a comma expression in
/// parentheses (`(printf ("…"), 12)` – the exploit exercise); None for anything else.
fn define_value(v: &[u8]) -> Option<u64> {
    let v = trim(v);
    if let Some(n) = c_int(v) {
        return Some(n);
    }
    let inner = v.strip_prefix(b"(")?.strip_suffix(b")")?;
    let last = inner.iter().rposition(|&c| c == b',').map_or(0, |i| i + 1);
    c_int(trim(&inner[last..]))
}

/// Whether the declaration `d[from..to]` (before an array name) has the word `short`; comments
/// don't count (`/* short version */ static char x_bits[]` stays bytes).
fn names_short(d: &[u8], from: usize, to: usize) -> bool {
    let find = |s: &[u8], pat: &[u8]| s.windows(2).position(|w| w == pat);
    let mut s = &d[from..to];
    // A block comment that began before the window ends in it: only what follows counts.
    if let Some(e) = find(s, b"*/").filter(|&e| find(s, b"/*").is_none_or(|o| o > e)) {
        s = &s[e + 2..];
    } else if from > 0 && d[from - 1] != b'\n' {
        // The window starts inside a line: a `//` earlier in that line comments out its rest.
        let line = d[from.saturating_sub(256)..from].iter().rposition(|&c| c == b'\n').map_or(0, |i| i + 1);
        if find(&d[from.saturating_sub(256)..from][line..], b"//").is_some() {
            s = s.iter().position(|&c| c == b'\n').map_or(&[], |i| &s[i + 1..]);
        }
    }
    let mut words = Vec::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        if s[i..].starts_with(b"/*") {
            i = find(&s[i + 2..], b"*/").map_or(s.len(), |k| i + 2 + k + 2);
            words.push(b' ');
        } else if s[i..].starts_with(b"//") {
            i = s[i..].iter().position(|&c| c == b'\n').map_or(s.len(), |k| i + k);
        } else {
            words.push(s[i]);
            i += 1;
        }
    }
    words.split(|&c| !is_ident(c)).any(|w| w == b"short")
}

/// `#define <prefix>_width|_height <value>` lines: the first of each name counts.
fn defines(d: &[u8]) -> HashMap<(&[u8], bool), &[u8]> {
    let mut defs = HashMap::new();
    for line in d.split(|&c| c == b'\n') {
        let Some(rest) = trim(line).strip_prefix(b"#") else { continue };
        let Some(rest) = trim(rest).strip_prefix(b"define") else { continue };
        if !rest.first().is_some_and(u8::is_ascii_whitespace) {
            continue;
        }
        let rest = trim(rest);
        let end = rest.iter().position(|&c| !is_ident(c)).unwrap_or(rest.len());
        let (name, mut value) = rest.split_at(end);
        if let Some(k) = value.windows(2).position(|w| w == b"/*" || w == b"//") {
            value = &value[..k];
        }
        for (suffix, height) in [(&b"_width"[..], false), (&b"_height"[..], true)] {
            if let Some(prefix) = name.strip_suffix(suffix) {
                defs.entry((prefix, height)).or_insert(value);
            }
        }
    }
    defs
}

/// Bytes of an array initializer from just after its `{` to `}` (or the end of the data).
struct Array {
    bytes: Vec<u8>,
    /// Values beyond what the picture needs.
    extra: usize,
    /// The first value that is no number (taken as 0) and how many there are.
    bad: Option<(String, usize)>,
    /// The first value too big for one unit.
    wide: Option<String>,
}

fn array(body: &[u8], short: bool, want: Option<usize>) -> Array {
    let unit_max: u64 = if short { 0xffff } else { 0xff };
    let mut a = Array { bytes: Vec::new(), extra: 0, bad: None, wide: None };
    let mut i = 0;
    while i < body.len() {
        let c = body[i];
        if c.is_ascii_whitespace() || c == b',' {
            i += 1;
        } else if body[i..].starts_with(b"/*") {
            i = body[i + 2..].windows(2).position(|w| w == b"*/").map_or(body.len(), |k| i + 2 + k + 2);
        } else if body[i..].starts_with(b"//") {
            i = body[i..].iter().position(|&c| c == b'\n').map_or(body.len(), |k| i + k);
        } else if c == b'}' || c == b';' {
            break;
        } else {
            let end = body[i..]
                .iter()
                .position(|&c| c.is_ascii_whitespace() || b",}/;".contains(&c))
                .map_or(body.len(), |k| i + k);
            let tok = &body[i..end.max(i + 1)];
            i = end.max(i + 1);
            let unit_bytes = if short { 2 } else { 1 };
            if want.is_some_and(|n| a.bytes.len() >= n) {
                a.extra += unit_bytes;
                continue;
            }
            let v = c_int(tok).unwrap_or_else(|| {
                let b = a.bad.get_or_insert_with(|| (String::from_utf8_lossy(tok).into_owned(), 0));
                b.1 += 1;
                0
            });
            if v > unit_max && a.wide.is_none() {
                a.wide = Some(String::from_utf8_lossy(tok).into_owned());
            }
            // LSB first in both: the low byte of a short holds its first eight pixels.
            a.bytes.push(v as u8);
            if short {
                a.bytes.push((v >> 8) as u8);
            }
        }
    }
    a
}

fn xbm(d: &[u8], max_pixels: usize) -> Result<Picture, String> {
    const NONE: &str = "keine PBM/PGM/PPM- oder XBM-Grafik (XBM: #define name_width, name_height, name_bits[] = { … })";
    let defs = defines(d);
    let mut from = 0;
    // Where the last search for `{`/`;` ended: names before it share that answer (linear scan).
    let mut end: Option<usize> = None;
    while let Some(k) = d[from..].windows(5).position(|w| w == b"_bits") {
        let at = from + k;
        from = at + 5;
        // The name before `_bits`; identifiers longer than this are no XBM (keeps the scan linear).
        let floor = at.saturating_sub(256);
        let start = d[floor..at].iter().rposition(|&c| !is_ident(c)).map_or(floor, |i| floor + i + 1);
        let prefix = &d[start..at];
        if d[from..].iter().find(|c| !c.is_ascii_whitespace()) != Some(&b'[') {
            continue;
        }
        let Some(wv) = defs.get(&(prefix, false)) else { continue };
        // `= {` before the declaration ends: `extern char x_bits[];` has no data.
        let stop = match end.filter(|&e| e >= from) {
            Some(e) => e,
            None => {
                let Some(k) = d[from..].iter().position(|&c| c == b'{' || c == b';') else { break };
                from + k
            }
        };
        end = Some(stop);
        if d[stop] != b'{' {
            continue;
        }
        let open = stop - from;
        let name = String::from_utf8_lossy(prefix);
        let w = define_value(wv)
            .ok_or_else(|| format!("{name}_width ist keine Zahl: {}", String::from_utf8_lossy(trim(wv))))?;
        // The declaration before the name, also over line breaks: `short` as a word makes it X10.
        let floor = start.saturating_sub(64);
        let decl = d[floor..start].iter().rposition(|&c| b";{}#".contains(&c)).map_or(floor, |i| floor + i + 1);
        let short = names_short(d, decl, start);
        let unit = if short { 16 } else { 8 };
        let row = (w.min(max_pixels as u64) as usize).div_ceil(unit) * (unit / 8);
        let mut notes = Vec::new();
        let hv = defs.get(&(prefix, true));
        let h = hv.and_then(|v| define_value(v));
        let want = h.map(|h| row.saturating_mul(h.min(max_pixels as u64) as usize));
        let a = array(&d[from + open + 1..], short, want);
        let h = match (h, hv) {
            (Some(h), _) => h,
            (None, v) => {
                let n = a.bytes.len().checked_div(row).unwrap_or(0);
                notes.push(match v {
                    Some(v) => format!(
                        "{name}_height ist keine Zahl ({}): {n} Zeilen aus der Länge des Arrays",
                        String::from_utf8_lossy(trim(v))
                    ),
                    None => format!("{name}_height fehlt: {n} Zeilen aus der Länge des Arrays"),
                });
                n as u64
            }
        };
        let mut px = canvas(w, h, 1, max_pixels)?;
        let (w, h) = (w as usize, h as usize);
        let mut given = 0;
        'rows: for y in 0..h {
            for x in 0..w {
                let Some(b) = a.bytes.get(y * row + x / 8) else { break 'rows };
                px[y * w + x] = if (b >> (x % 8)) & 1 == 1 { 0 } else { 255 };
                given += 1;
            }
        }
        if a.extra > 0 {
            notes.push(format!("{} Byte mehr im Array als nötig", a.extra));
        }
        if let Some((tok, n)) = a.bad {
            notes.push(format!(
                "„{tok}“ ist keine Zahl (als 0 gezeigt){}",
                if n > 1 { format!(", {n} solche Werte") } else { String::new() }
            ));
        }
        if let Some(tok) = a.wide {
            let unit = if short { "short" } else { "Byte" };
            notes.push(format!("„{tok}“ passt nicht in ein {unit} (nur die unteren Bits zählen)"));
        }
        return Ok(Picture { format: Format::Xbm, plain: true, width: w, height: h, px, given, notes });
    }
    Err(NONE.into())
}

/// How a picture was fitted into the room: `Up(2)` = each pixel 2×2 screen pixels, `Down(3)` =
/// 3×3 pixels in one screen pixel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Zoom {
    Up(usize),
    Down(usize),
}

impl Zoom {
    /// `vergrößert 2:1`, `verkleinert 1:3`; empty at 1:1.
    pub fn label(self) -> String {
        match self {
            Zoom::Up(1) | Zoom::Down(1) => String::new(),
            Zoom::Up(n) => format!("vergrößert {n}:1"),
            Zoom::Down(n) => format!("verkleinert 1:{n}"),
        }
    }
}

/// A picture as terminal cells: each holds an upper and a lower screen pixel (`▀`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cells {
    pub cols: usize,
    pub rows: usize,
    pub zoom: Zoom,
    /// Row by row; the lower pixel is None below the picture's last row.
    pub cells: Vec<([u8; 3], Option<[u8; 3]>)>,
}

/// Largest enlargement: a 14×14 exam picture is readable, a 1×1 one does not fill the screen.
pub const MAX_ZOOM: usize = 8;

/// `p` fitted into `cols`×`rows` cells (two screen pixels high each): enlarged by a whole factor
/// up to [`MAX_ZOOM`] when it is small, else reduced by the smallest whole factor that fits — a
/// black-and-white picture keeps a black screen pixel where any pixel of its box is black (thin
/// lines stay), gray and color ones get the mean. Each pixel is read once. None without room.
pub fn cells(p: &Picture, cols: usize, rows: usize) -> Option<Cells> {
    let (mw, mh) = (cols, rows.saturating_mul(2));
    if mw == 0 || mh == 0 || p.width == 0 || p.height == 0 {
        return None;
    }
    let zoom = if p.width <= mw && p.height <= mh {
        Zoom::Up((mw / p.width).min(mh / p.height).clamp(1, MAX_ZOOM))
    } else {
        Zoom::Down(p.width.div_ceil(mw).max(p.height.div_ceil(mh)))
    };
    let (ow, oh) = match zoom {
        Zoom::Up(f) => (p.width * f, p.height * f),
        Zoom::Down(s) => (p.width.div_ceil(s), p.height.div_ceil(s)),
    };
    let pixel = |sx: usize, sy: usize| -> [u8; 3] {
        match zoom {
            Zoom::Up(f) => p.rgb(sx / f, sy / f),
            Zoom::Down(s) => {
                let (x0, y0) = (sx * s, sy * s);
                let (x1, y1) = ((x0 + s).min(p.width), (y0 + s).min(p.height));
                if p.format.mono() {
                    let dark = (y0..y1).any(|y| (x0..x1).any(|x| p.rgb(x, y)[0] < 128));
                    return if dark { [0; 3] } else { [255; 3] };
                }
                let mut sum = [0u64; 3];
                for y in y0..y1 {
                    for x in x0..x1 {
                        for (s, v) in sum.iter_mut().zip(p.rgb(x, y)) {
                            *s += u64::from(v);
                        }
                    }
                }
                let n = ((x1 - x0) * (y1 - y0)).max(1) as u64;
                sum.map(|s| (s / n) as u8)
            }
        }
    };
    let rows = oh.div_ceil(2);
    let mut out = Vec::with_capacity(ow * rows);
    for r in 0..rows {
        for x in 0..ow {
            out.push((pixel(x, 2 * r), (2 * r + 1 < oh).then(|| pixel(x, 2 * r + 1))));
        }
    }
    Some(Cells { cols: ow, rows, zoom, cells: out })
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAX: usize = 1 << 24;

    /// The picture as rows of `#` (dark) and `.` (light).
    fn art(p: &Picture) -> Vec<String> {
        (0..p.height).map(|y| (0..p.width).map(|x| if p.rgb(x, y)[0] < 128 { '#' } else { '.' }).collect()).collect()
    }

    #[test]
    fn plain_pbm_with_comments_and_no_spaces_between_digits() {
        let p = decode(b"P1\n# kommentar\n3 2 # noch einer\n0 1 0\n101\n", MAX).unwrap();
        assert_eq!((p.format, p.plain, p.width, p.height), (Format::Pbm, true, 3, 2));
        assert_eq!(art(&p), [".#.", "#.#"]);
        assert!(p.complete() && p.notes.is_empty());
    }

    #[test]
    fn raw_pbm_rows_are_padded_to_bytes_msb_first() {
        // 14 wide: two bytes per row, the last two bits of each row are padding.
        let mut d = b"P4\n14 2\n".to_vec();
        d.extend([0b1000_0000, 0b0000_0111, 0b0101_0101, 0b0101_0100]);
        let p = decode(&d, MAX).unwrap();
        assert_eq!(art(&p), ["#............#", ".#.#.#.#.#.#.#"]);
        assert!(!p.plain);
    }

    #[test]
    fn raw_data_may_start_with_a_whitespace_byte_value() {
        // 0x0a (LF) and 0x20 are pixel data after the single separator.
        let p = decode(b"P5 2 1 255\n\n ", MAX).unwrap();
        assert_eq!(p.px, [10, 32]);
    }

    #[test]
    fn pgm_maxval_one_and_sixteen_bit_samples() {
        let p = decode(b"P2 3 1 1\n0 1 1", MAX).unwrap();
        assert_eq!(p.px, [0, 255, 255]);
        let mut d = b"P5 2 1 65535\n".to_vec();
        d.extend([0xff, 0xff, 0x80, 0x00]);
        let p = decode(&d, MAX).unwrap();
        assert_eq!(p.px, [255, 128]);
        assert_eq!(decode(b"P2 1 1 7\n9", MAX).unwrap().notes, ["Werte über dem Maximalwert 7 (als 7 gezeigt)"]);
    }

    #[test]
    fn ppm_plain_and_raw_give_rgb() {
        let a = decode(b"P3 2 1 255 255 0 0  0 0 255", MAX).unwrap();
        let b = decode(b"P6 2 1 255\n\xff\0\0\0\0\xff", MAX).unwrap();
        assert_eq!(a.px, [255, 0, 0, 0, 0, 255]);
        assert_eq!(a.px, b.px);
        assert_eq!(a.rgb(1, 0), [0, 0, 255]);
    }

    #[test]
    fn truncated_data_keeps_what_is_there() {
        let p = decode(b"P1 4 2 1 0 1", MAX).unwrap();
        assert_eq!((p.given, p.complete()), (3, false));
        assert_eq!(art(&p), ["#.#.", "...."]);
        assert_eq!(p.summary(), "PBM 4×2 Pixel – Datei unvollständig (3 von 8 Pixeln)");
        let p = decode(b"P4 9 3\n\xff\x80\xff", MAX).unwrap();
        assert_eq!(p.given, 9 + 8);
    }

    #[test]
    fn broken_headers_are_errors() {
        assert_eq!(decode(b"P4", MAX).unwrap_err(), "PBM: Breite fehlt im Kopf");
        assert_eq!(decode(b"P2 3 3", MAX).unwrap_err(), "PGM: Maximalwert fehlt im Kopf");
        assert_eq!(decode(b"P5 1 1 0\n", MAX).unwrap_err(), "PGM: Maximalwert 0 geht nicht (1 bis 65535)");
        assert_eq!(decode(b"P6 1 1 65536\n", MAX).unwrap_err(), "PPM: Maximalwert 65536 geht nicht (1 bis 65535)");
        assert!(decode(b"P1 0 5", MAX).unwrap_err().contains("über 0"));
        assert!(decode(b"hallo", MAX).unwrap_err().starts_with("keine PBM"));
        assert!(decode(b"", MAX).is_err());
    }

    #[test]
    fn huge_headers_are_refused_before_allocating() {
        assert_eq!(
            decode(b"P4 100000 100000\n", MAX).unwrap_err(),
            "Bild zu groß: 100000×100000 Pixel (höchstens 16777216)"
        );
        assert!(decode(b"P6 18446744073709551615 18446744073709551615 255\n", MAX).is_err());
        assert!(decode(b"P1 99999999999999999999999999 2", MAX).is_err());
        let x = b"#define a_width 4294967296\n#define a_height 4294967296\nchar a_bits[] = {0};";
        assert!(decode(x, MAX).unwrap_err().starts_with("Bild zu groß"));
    }

    const AUFGABE: &[u8] = b"#define bild_width 14\n#define bild_height 3\nstatic unsigned char bild_bits[] = {\n   0x01, 0x20, 0xff, 0x3f, 0x0a, 0x00 };\n";

    #[test]
    fn xbm_bits_are_lsb_first_and_rows_padded() {
        let p = decode(AUFGABE, MAX).unwrap();
        assert_eq!((p.format, p.width, p.height), (Format::Xbm, 14, 3));
        assert_eq!(art(&p), ["#............#", "##############", ".#.#.........."]);
        assert!(p.complete() && p.notes.is_empty(), "{:?}", p.notes);
    }

    #[test]
    fn xbm_inside_a_c_file_with_comments_and_other_arrays() {
        let src = b"#include <stdio.h>\n/* other_bits[] = { 0xff } */\nint other_bits[3];\n#define x_hot 1\n\
            #define pic_width 3 /* Pixel */\n#define pic_height 2\nstatic char pic_bits[] = { /* row 0 */ 0x05,\n\
            // row 1\n 02 };\nint main(void) { return 0; }\n";
        let p = decode(src, MAX).unwrap();
        assert_eq!(art(&p), ["#.#", ".#."]);
    }

    #[test]
    fn xbm_takes_the_first_complete_triple() {
        let src = b"#define b_width 1\n#define b_height 1\nchar a_bits[] = {1};\nchar b_bits[] = {1};\n";
        let p = decode(src, MAX).unwrap();
        assert_eq!(art(&p), ["#"]);
        assert!(decode(b"#define a_width 1\nextern char a_bits[];\n", MAX).is_err());
    }

    #[test]
    fn xbm_of_the_exploit_exercise() {
        // smiley_height is a comma expression with printf: its value is the last part.
        let src = b"#define s_width 2\n#define s_height (printf (\"Hello, world!\\n\"), 2)\nchar s_bits[] = {1, 2};";
        let p = decode(src, MAX).unwrap();
        assert_eq!(art(&p), ["#.", ".#"]);
        // An expression myDE cannot work out: the height from the array, the width is an error.
        let src = b"#define s_width 2\n#define s_height (2 * 1)\nchar s_bits[] = {1, 2, 3};";
        let p = decode(src, MAX).unwrap();
        assert_eq!(p.height, 3);
        assert_eq!(p.notes, ["s_height ist keine Zahl ((2 * 1)): 3 Zeilen aus der Länge des Arrays"]);
        let src = b"#define s_width (36 / 3)\n#define s_height 1\nchar s_bits[] = {1, 2};";
        assert_eq!(decode(src, MAX).unwrap_err(), "s_width ist keine Zahl: (36 / 3)");
    }

    #[test]
    fn xbm_short_long_and_odd_arrays() {
        // Too short (the exploit's 42×42 with a 12×12 array): what is there, the rest white.
        let src = b"#define s_width 16\n#define s_height 2\nchar s_bits[] = {0xff, 0xff, 0x01};";
        let p = decode(src, MAX).unwrap();
        assert_eq!((p.given, p.complete()), (16 + 8, false));
        let src = b"#define s_width 8\n#define s_height 1\nchar s_bits[] = {0x01, 0x02, 0x03};";
        assert_eq!(decode(src, MAX).unwrap().notes, ["2 Byte mehr im Array als nötig"]);
        let src = b"#define s_width 8\n#define s_height 2\nchar s_bits[] = {0x1g, 0x1ff};";
        let p = decode(src, MAX).unwrap();
        assert_eq!(
            p.notes,
            ["„0x1g“ ist keine Zahl (als 0 gezeigt)", "„0x1ff“ passt nicht in ein Byte (nur die unteren Bits zählen)"]
        );
        assert_eq!(art(&p), ["........", "########"]);
        // Being typed: no closing brace yet.
        let p = decode(b"#define s_width 8\n#define s_height 2\nchar s_bits[] = { 0x80,", MAX).unwrap();
        assert_eq!(art(&p), [".......#", "........"]);
    }

    #[test]
    fn x10_xbm_uses_shorts() {
        let src = b"#define s_width 17\n#define s_height 1\nstatic unsigned short s_bits[] = { 0x8001, 0x0001 };";
        let p = decode(src, MAX).unwrap();
        assert_eq!(art(&p), ["#..............##"]);
    }

    #[test]
    fn a_comment_may_end_the_header_before_raw_data() {
        assert_eq!(decode(b"P5 2 1 255#c\n\x00\xff", MAX).unwrap().px, [0, 255]);
        assert_eq!(decode(b"P4 8 1# kommentar\r\x80", MAX).unwrap().px, [0, 255, 255, 255, 255, 255, 255, 255]);
    }

    #[test]
    fn x10_declaration_over_two_lines_and_short_only_as_a_word() {
        let src = b"#define s_width 16\n#define s_height 1\nstatic unsigned short\ns_bits[] = { 0x0001 };";
        let p = decode(src, MAX).unwrap();
        assert!(p.complete(), "{:?}", p.summary());
        // `shorty` is no `short`: two bytes, not two shorts with two left over.
        let src = b"#define s_width 16\n#define s_height 1\nstatic unsigned char shorty, s_bits[] = { 1, 2 };";
        let p = decode(src, MAX).unwrap();
        assert!(p.complete() && p.notes.is_empty(), "{:?}", p.notes);
    }

    #[test]
    fn short_in_a_comment_keeps_bytes() {
        let long = "x".repeat(80);
        for c in [
            "/* short version */\n".to_string(),
            "// a short picture\n".to_string(),
            format!("// {long} short\n"),
            format!("/* {long} short */ "),
            "/* fix; short */\n".to_string(),
        ] {
            let src = format!("#define s_width 16\n#define s_height 1\n{c}static char s_bits[] = {{ 1, 2 }};");
            let p = decode(src.as_bytes(), MAX).unwrap();
            assert!(p.complete() && p.notes.is_empty(), "{c:?}: {:?}", p.notes);
        }
        // A comment between the words does not hide a real `short`.
        let src = b"#define s_width 16\n#define s_height 1\nstatic short /* x */ s_bits[] = { 0x0001 };";
        assert!(decode(src, MAX).unwrap().complete());
    }

    #[test]
    fn c_literals() {
        assert_eq!(c_int(b"0x3C"), Some(60));
        assert_eq!(c_int(b"074"), Some(60));
        assert_eq!(c_int(b"60u"), Some(60));
        assert_eq!(c_int(b"0"), Some(0));
        assert_eq!(c_int(b"0x"), None);
        assert_eq!(c_int(b"09"), None);
        assert_eq!(c_int(b"0xffffffffffffffffffff"), Some(u64::MAX));
    }

    #[test]
    fn same_picture_as_pbm_and_xbm() {
        // The exam's pair: aufgabe-4.pbm and aufgabe-4.xbm show the same 14×14 face.
        let xbm = b"#define a_width 14\n#define a_height 2\nstatic unsigned char a_bits[] = {0xf0, 0x03, 0x08, 0x04};";
        let mut pbm = b"P4\n14 2\n".to_vec();
        pbm.extend([0x0f, 0xc0, 0x10, 0x20]);
        assert_eq!(decode(xbm, MAX).unwrap().px, decode(&pbm, MAX).unwrap().px);
    }

    #[test]
    fn small_pictures_are_enlarged_big_ones_reduced() {
        let p = decode(b"P1 2 2 1 0 0 1", MAX).unwrap();
        let c = cells(&p, 10, 3).unwrap();
        assert_eq!((c.zoom, c.cols, c.rows), (Zoom::Up(3), 6, 3));
        assert_eq!(c.cells[0], ([0; 3], Some([0; 3])));
        assert_eq!(c.cells[3], ([255; 3], Some([255; 3])));
        // 5×5 into 2×1 cells (2×2 screen pixels): factor 3.
        let p = decode(b"P1 5 5 00000 00000 00000 00000 00001", MAX).unwrap();
        let c = cells(&p, 2, 1).unwrap();
        assert_eq!((c.zoom, c.cols, c.rows), (Zoom::Down(3), 2, 1));
        assert_eq!(c.zoom.label(), "verkleinert 1:3");
        // The single black pixel survives the reduction.
        assert_eq!(c.cells[1], ([255; 3], Some([0; 3])));
        assert!(cells(&p, 0, 5).is_none());
    }

    #[test]
    fn gray_is_averaged_and_odd_heights_leave_the_lower_half_empty() {
        let p = decode(b"P2 2 1 255 0 255", MAX).unwrap();
        let c = cells(&p, 1, 1).unwrap();
        assert_eq!(c.zoom, Zoom::Down(2));
        assert_eq!(c.cells, [([127; 3], None)]);
    }

    #[test]
    fn garbage_never_panics() {
        // Deterministic xorshift fuzz over random bytes, mutated headers and cut-off pictures.
        let mut seed: u64 = 0x9e37_79b9_7f4a_7c15;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let seeds: [&[u8]; 7] = [
            b"P1 4 4 0101 1010 0110 1001",
            b"P2 3 2 15 0 5 10 15 3 7",
            b"P3 1 2 255 1 2 3 4 5 6",
            b"P4 9 2\n\xff\x80\x7f\x00",
            b"P5 2 2 65535\n\x00\x01\x02\x03\x04\x05\x06\x07",
            b"P6 1 1 255\n\x01\x02\x03",
            AUFGABE,
        ];
        for round in 0..3000 {
            let base = seeds[round % seeds.len()];
            let mut d = base.to_vec();
            match next() % 4 {
                0 => d.truncate((next() as usize) % (d.len() + 1)),
                1 => {
                    for _ in 0..1 + next() % 4 {
                        let i = (next() as usize) % d.len();
                        d[i] = next() as u8;
                    }
                }
                2 => d = (0..next() % 64).map(|_| next() as u8).collect(),
                _ => d.extend((0..next() % 16).map(|_| b"0123456789 #\n{},xP_"[(next() % 19) as usize])),
            }
            if let Ok(p) = decode(&d, 4096) {
                assert!(p.width * p.height <= 4096);
                let _ = cells(&p, (next() % 50) as usize, (next() % 20) as usize);
            }
        }
    }

    #[test]
    fn long_hostile_input_stays_linear() {
        let t = std::time::Instant::now();
        let mut d = vec![b'a'; 1 << 20];
        d.extend(b"_bits".repeat(1 << 18));
        let _ = decode(&d, MAX);
        let _ = decode(&b"#define a_width 1\n".repeat(1 << 16), MAX);
        let _ = decode(&[b"P2 1000 1000 255 ".as_slice(), &b"9".repeat(1 << 20)].concat(), MAX);
        // Many declarations without data, then nothing that ends them: one search, not one each.
        let _ = decode(&[b"#define a_width 1\n".as_slice(), &b"a_bits[".repeat(1 << 18)].concat(), MAX);
        // Many names followed by a long run of blanks: only the blanks after each name are read.
        let _ = decode(&[b"x_bits".repeat(1 << 17), vec![b' '; 1 << 20]].concat(), MAX);
        assert!(t.elapsed() < std::time::Duration::from_secs(10), "{:?}", t.elapsed());
    }

    #[test]
    fn picture_file_names() {
        assert!(is_picture("test.pbm") && is_picture("A.XBM") && is_picture("x.pnm"));
        assert!(!is_picture("bild.png") && !is_picture("pbm"));
    }
}
