//! kitty graphics protocol: show a PNG in a screen area, delete it again (Spec 7.6).

/// Assumed pixel size of a cell; only the ratio matters for the shape.
const CELL: (u32, u32) = (8, 16);
const CHUNK: usize = 4096;

fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n =
            (u32::from(c[0]) << 16) | (u32::from(*c.get(1).unwrap_or(&0)) << 8) | u32::from(*c.get(2).unwrap_or(&0));
        for k in 0..4 {
            if k <= c.len() {
                out.push(T[((n >> (18 - 6 * k)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// Cells for an image of `px` pixels inside `max` cells: shape kept, never larger than its pixels.
pub fn fit_cells(px: (u32, u32), max: (u16, u16)) -> (u16, u16) {
    // u64: the sizes come from a file header and may be anything.
    let (w, h) = (u64::from(px.0.max(1)), u64::from(px.1.max(1)));
    let cell = (u64::from(CELL.0), u64::from(CELL.1));
    let native = (w.div_ceil(cell.0), h.div_ceil(cell.1));
    let (mw, mh) = (u64::from(max.0.max(1)), u64::from(max.1.max(1)));
    // Scale = min(1, mw/native.w, mh/native.h), in pixels of a cell grid.
    let (cols, rows) = if native.0 <= mw && native.1 <= mh {
        native
    } else if native.0 * mh >= native.1 * mw {
        (mw, (h * mw * cell.0).div_ceil(w * cell.1).max(1))
    } else {
        ((w * mh * cell.1).div_ceil(h * cell.0).max(1), mh)
    };
    (cols.min(mw) as u16, rows.min(mh) as u16)
}

/// Transmits and shows `png` with its top left cell at (`x`, `y`) over `cols`×`rows` cells.
/// The cursor is saved and restored; kitty does not move it (`C=1`).
pub fn kitty_place(id: u32, png: &[u8], x: u16, y: u16, cols: u16, rows: u16) -> Vec<u8> {
    let data = base64(png);
    let mut out = format!("\x1b7\x1b[{};{}H", y + 1, x + 1);
    let chunks: Vec<&str> = data.as_bytes().chunks(CHUNK).map(|c| std::str::from_utf8(c).expect("ascii")).collect();
    for (k, c) in chunks.iter().enumerate() {
        let more = u8::from(k + 1 < chunks.len());
        if k == 0 {
            out += &format!("\x1b_Ga=T,f=100,i={id},c={cols},r={rows},C=1,q=2,m={more};{c}\x1b\\");
        } else {
            out += &format!("\x1b_Gm={more};{c}\x1b\\");
        }
    }
    out += "\x1b8";
    out.into_bytes()
}

/// Deletes every image myDE placed.
pub fn kitty_delete() -> Vec<u8> {
    b"\x1b_Ga=d,d=A,q=2\x1b\\".to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_the_standard() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn fit_cells_keeps_aspect() {
        assert_eq!(fit_cells((80, 40), (100, 30)), (10, 3), "small: native size");
        assert_eq!(fit_cells((1600, 800), (100, 30)), (100, 25), "wide: full width");
        assert_eq!(fit_cells((800, 1600), (100, 30)), (30, 30), "tall: full height");
        assert_eq!(fit_cells((0, 0), (0, 0)), (1, 1));
        let huge = fit_cells((u32::MAX, u32::MAX - 1), (100, 30));
        assert!(huge.0 <= 100 && huge.1 <= 30, "a broken PNG header never overflows: {huge:?}");
    }

    #[test]
    fn place_sequence_in_chunks() {
        let s = String::from_utf8(kitty_place(7, &vec![1u8; 5000], 4, 2, 10, 5)).unwrap();
        assert!(s.starts_with("\x1b7\x1b[3;5H\x1b_Ga=T,f=100,i=7,c=10,r=5,C=1,q=2,m=1;"), "{:?}", &s[..60]);
        assert_eq!(s.matches("\x1b_G").count(), 2, "6668 base64 chars: two chunks");
        assert!(s.contains("\x1b_Gm=0;"), "last chunk ends the transfer");
        assert!(s.ends_with("\x1b\\\x1b8"));
        assert_eq!(kitty_delete(), b"\x1b_Ga=d,d=A,q=2\x1b\\");
    }
}
