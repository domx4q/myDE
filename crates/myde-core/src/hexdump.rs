//! The text of the read-only hex view: bytes laid out like `hexdump -C -v`, and the way from a
//! byte offset or a searched byte sequence to places in that text.
//!
//! Every char of the dump is ASCII and every line but the last two has [`LINE`] chars, so a byte
//! offset maps to its place by arithmetic: no per-key work over the dump.

use std::fmt::Write;

/// Chars of a full line without its break: offset, 16 bytes in two groups of 8, ASCII column.
pub const LINE: usize = 78;

/// Bytes per line.
const PER_LINE: usize = 16;

const DIGITS: &[u8; 16] = b"0123456789abcdef";

/// `hexdump -C -v`: every line (repeated ones are not folded into `*`), then a line with the
/// total length. No break after that last line.
pub fn dump(bytes: &[u8]) -> String {
    let mut out = String::with_capacity((bytes.len() / PER_LINE + 1) * (LINE + 1) + 8);
    for (n, chunk) in bytes.chunks(PER_LINE).enumerate() {
        push_offset(&mut out, n * PER_LINE);
        out.push(' ');
        for i in 0..PER_LINE {
            if i % 8 == 0 {
                out.push(' ');
            }
            match chunk.get(i) {
                Some(&b) => {
                    out.push(DIGITS[usize::from(b >> 4)] as char);
                    out.push(DIGITS[usize::from(b & 15)] as char);
                    out.push(' ');
                }
                None => out.push_str("   "),
            }
        }
        out.push_str(" |");
        out.extend(chunk.iter().map(|&b| if (0x20..0x7f).contains(&b) { b as char } else { '.' }));
        out.push_str("|\n");
    }
    push_offset(&mut out, bytes.len());
    out
}

/// At least 8 hex digits, like hexdump.
fn push_offset(out: &mut String, n: usize) {
    let _ = write!(out, "{n:08x}");
}

/// Char position of the first hex digit of byte `offset` in [`dump`]'s text.
pub fn pos_of_byte(offset: usize) -> usize {
    let k = offset % PER_LINE;
    (offset / PER_LINE).saturating_mul(LINE + 1).saturating_add(10 + 3 * k + usize::from(k >= 8))
}

/// A search text that means bytes: at least two hex pairs separated by blanks (`ff d9`, also
/// `ff  d9` copied across the gap). Anything else is searched as text.
pub fn parse_bytes(query: &str) -> Option<Vec<u8>> {
    let pairs: Vec<&str> = query.split_ascii_whitespace().collect();
    if pairs.len() < 2 || pairs.iter().any(|p| p.len() != 2) {
        return None;
    }
    pairs.iter().map(|p| u8::from_str_radix(p, 16).ok()).collect()
}

/// Places of `needle` in `bytes` (not overlapping, at most `max`), as char ranges of the dump from
/// the first digit of the first byte to the last digit of the last: across the gap between the
/// groups and across line ends.
pub fn find(bytes: &[u8], needle: &[u8], max: usize) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let Some(&first) = needle.first() else { return out };
    let mut at = 0;
    while out.len() < max {
        let Some(i) = bytes.get(at..).and_then(|rest| rest.iter().position(|&b| b == first)) else { break };
        let start = at + i;
        let Some(rest) = bytes.get(start..) else { break };
        if rest.len() < needle.len() {
            break;
        }
        if rest.starts_with(needle) {
            out.push((pos_of_byte(start), pos_of_byte(start + needle.len() - 1) + 2));
            at = start + needle.len();
        } else {
            at = start + 1;
        }
    }
    out
}

/// A raw netpbm image (`P4`/`P5`/`P6`): its pixel bytes need not hold a NUL, so the editor's
/// binary test alone would show it as text. Only a whole header counts – magic, width, height (and
/// maxval 1..=65535 for P5/P6), blanks or `#` comments before each number, exactly one blank after
/// the last – followed by at least the bytes the pixels need (`len`: the file's length, `head` may
/// be cut). Text that only starts like one (`P4 2024 Projektplan`) stays text.
pub fn raw_netpbm(head: &[u8], len: u64) -> bool {
    // Comments longer than this are no image header (keeps the scan bounded).
    const HEADER_MAX: usize = 4096;
    let kind = match head {
        [b'P', k @ b'4'..=b'6', ..] => *k,
        _ => return false,
    };
    let head = &head[..head.len().min(HEADER_MAX)];
    let mut at = 2;
    let mut nums = [0u64; 3];
    for n in nums.iter_mut().take(if kind == b'4' { 2 } else { 3 }) {
        let start = at;
        loop {
            match head.get(at) {
                Some(c) if c.is_ascii_whitespace() => at += 1,
                Some(b'#') => match head[at..].iter().position(|&c| c == b'\n') {
                    Some(k) => at += k + 1,
                    None => return false,
                },
                _ => break,
            }
        }
        let digits = head[at..].iter().take_while(|c| c.is_ascii_digit()).count();
        // Ten digits fit in u64 without overflow.
        if at == start || digits == 0 || digits > 10 {
            return false;
        }
        *n = head[at..at + digits].iter().fold(0, |v, &d| v * 10 + u64::from(d - b'0'));
        at += digits;
    }
    // Exactly one blank ends the header; the pixel data follow it.
    if !head.get(at).is_some_and(|c| c.is_ascii_whitespace()) {
        return false;
    }
    let [w, h, maxval] = nums;
    if w == 0 || h == 0 || (kind != b'4' && !(1..=65535).contains(&maxval)) {
        return false;
    }
    let need = match kind {
        b'4' => w.div_ceil(8).checked_mul(h),
        _ => {
            let per = if maxval < 256 { 1 } else { 2 } * if kind == b'6' { 3 } else { 1 };
            w.checked_mul(h).and_then(|p| p.checked_mul(per))
        }
    };
    need.is_some_and(|n| len.saturating_sub(at as u64 + 1) >= n)
}

/// `0x1f0` (also `0X1F0`): a byte offset for "Gehe zu".
pub fn parse_offset(text: &str) -> Option<usize> {
    let t = text.trim();
    let hex = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X"))?;
    usize::from_str_radix(hex, 16).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_file_is_only_the_length() {
        assert_eq!(dump(b""), "00000000");
    }

    #[test]
    fn one_byte() {
        assert_eq!(dump(b"A"), format!("00000000  41{}|A|\n00000001", " ".repeat(48)));
    }

    #[test]
    fn layout_matches_hexdump_c() {
        // `printf 'P4\n14 14\n\0\0?\xf0@\x08\x80abcdefghijklmnopq' | hexdump -C`
        let mut b = b"P4\n14 14\n\0\0?\xf0@\x08\x80".to_vec();
        b.extend_from_slice(b"abcdefghijklmnopq");
        let want = "00000000  50 34 0a 31 34 20 31 34  0a 00 00 3f f0 40 08 80  |P4.14 14...?.@..|\n\
                    00000010  61 62 63 64 65 66 67 68  69 6a 6b 6c 6d 6e 6f 70  |abcdefghijklmnop|\n\
                    00000020  71                                                |q|\n\
                    00000021";
        assert_eq!(dump(&b), want);
        assert!(dump(&b).lines().take(2).all(|l| l.len() == LINE));
    }

    #[test]
    fn fifteen_sixteen_seventeen_bytes() {
        let d15 = dump(&[0x41; 15]);
        assert_eq!(d15.lines().count(), 2);
        assert!(d15.lines().next().unwrap().ends_with(&format!("|{}|", "A".repeat(15))));
        assert!(d15.ends_with("\n0000000f"));
        let d16 = dump(&[0x41; 16]);
        assert_eq!(d16.lines().count(), 2);
        assert_eq!(d16.lines().next().unwrap().len(), LINE);
        assert!(d16.ends_with("\n00000010"));
        let d17 = dump(&[0x41; 17]);
        assert_eq!(d17.lines().count(), 3);
        assert_eq!(d17.lines().nth(1).unwrap(), format!("00000010  41{}|A|", " ".repeat(48)));
        assert!(d17.ends_with("\n00000011"));
    }

    #[test]
    fn every_byte_value_once() {
        let all: Vec<u8> = (0..=255).collect();
        let d = dump(&all);
        let lines: Vec<&str> = d.lines().collect();
        assert_eq!(lines.len(), 17);
        assert!(lines[..16].iter().all(|l| l.len() == LINE && l.is_ascii()));
        assert_eq!(lines[2], "00000020  20 21 22 23 24 25 26 27  28 29 2a 2b 2c 2d 2e 2f  | !\"#$%&'()*+,-./|");
        assert_eq!(lines[7], "00000070  70 71 72 73 74 75 76 77  78 79 7a 7b 7c 7d 7e 7f  |pqrstuvwxyz{|}~.|");
        assert_eq!(lines[15], "000000f0  f0 f1 f2 f3 f4 f5 f6 f7  f8 f9 fa fb fc fd fe ff  |................|");
        assert_eq!(lines[16], "00000100");
        // Each byte's place holds its two digits.
        for b in 0..=255usize {
            let p = pos_of_byte(b);
            assert_eq!(&d[p..p + 2], format!("{b:02x}"), "byte {b}");
        }
    }

    #[test]
    fn bytes_are_found_across_the_gap_and_the_line_end() {
        let mut b = vec![0u8; 40];
        b[7] = 0xff;
        b[8] = 0xd9;
        b[15] = 0xff;
        b[16] = 0xd9;
        let d = dump(&b);
        let hits = find(&b, &[0xff, 0xd9], 100);
        assert_eq!(hits.len(), 2);
        assert_eq!(&d[hits[0].0..hits[0].1], "ff  d9");
        let across = &d[hits[1].0..hits[1].1];
        assert!(across.starts_with("ff  |") && across.ends_with("00000010  d9"), "{across:?}");
        assert!(find(&b, &[0xd9, 0xff], 100).is_empty());
        assert_eq!(find(&b, &[0, 0], 3).len(), 3, "capped");
        assert_eq!(find(&[0, 0, 0], &[0, 0], 9).len(), 1, "not overlapping");
        assert!(find(&b, &[], 9).is_empty());
        assert!(find(&[0xff], &[0xff, 0xd9], 9).is_empty());
    }

    #[test]
    fn byte_queries_need_two_pairs() {
        assert_eq!(parse_bytes("ff d9"), Some(vec![0xff, 0xd9]));
        assert_eq!(parse_bytes(" FF  d9 0a "), Some(vec![0xff, 0xd9, 0x0a]));
        assert_eq!(parse_bytes("ff"), None, "one pair stays a text search");
        assert_eq!(parse_bytes("ffd9"), None);
        assert_eq!(parse_bytes("00000010"), None, "an offset is text");
        assert_eq!(parse_bytes("fg d9"), None);
        assert_eq!(parse_bytes("ü d9"), None);
        assert_eq!(parse_bytes(""), None);
    }

    #[test]
    fn raw_netpbm_images_are_known_by_their_header() {
        let raw = |d: &[u8]| raw_netpbm(d, d.len() as u64);
        // Header, one blank, then at least the pixel bytes the header asks for.
        assert!(raw(b"P4\n14 2\n\xff\x80\x0d\x0a"));
        assert!(raw(b"P4\n16 2\n\x0d\x0a\x81\x84"));
        assert!(raw(b"P4\n# c\n8 1\n\x0a"));
        assert!(raw(b"P6 2 1 255 abcdef"));
        assert!(raw(b"P6 1 1 255\n\x0d\x0a\x41"));
        assert!(raw(b"P5\n# GIMP\n3 1\n# max\n255\n\x00\x01\x02"));
        assert!(raw(b"P5 1 1 65535\n\x01\x02"), "two bytes per sample above 255");
        assert!(raw(b"P4 8 1 \xff\xff"), "more bytes than needed (another image after it)");
        // A file cut when loading: the file's length counts, not what was read.
        assert!(raw_netpbm(b"P4\n800 600\n\x00", 11 + 100 * 600));
        assert!(!raw_netpbm(b"P4\n800 600\n\x00", 11 + 100 * 600 - 1));
        assert!(!raw(b"P1\n2 2\n0 1\n1 0\n"), "plain (text) PBM");
        // Text that only starts like a header.
        for t in [
            &b"P4 2024 Projektplan\n- Aufgabe 1\n"[..],
            b"P5 3 Punkte fuer Aufgabe 2\nP6 4 Punkte\n",
            b"P6\n# Ueberschrift\nText\n",
            b"P4 12 13 14\nP5 1 2 3\n",
            b"P4\t17\tMueller\n",
            b"P4 Projektplan\n",
            b"P5 2 \xc4pfel\n",
            b"P4\n#include <stdio.h>\nint main(void) { return 0; }\n",
            b"P4 8 1\n",
            b"P4 8 1",
            b"P4 0 1\n\xff",
            b"P5 1 1 0\n\x00",
            b"P5 1 1 65536\n\x00\x00",
            b"P6 99999999999999999999 1 255\n",
            b"P4",
            b"P42 1",
            b"",
        ] {
            assert!(!raw(t), "{:?}", String::from_utf8_lossy(t));
        }
        // Huge sizes never overflow; a long comment is no header.
        assert!(!raw_netpbm(b"P6 4294967295 4294967295 65535\n", u64::MAX));
        let mut long = b"P4\n#".to_vec();
        long.extend(std::iter::repeat_n(b'x', 100_000));
        long.extend_from_slice(b"\n8 1\n\xff");
        assert!(!raw(&long));
    }

    #[test]
    fn offsets_for_goto() {
        assert_eq!(parse_offset("0x1f0"), Some(0x1f0));
        assert_eq!(parse_offset(" 0X1F "), Some(0x1f));
        assert_eq!(parse_offset("1f0"), None);
        assert_eq!(parse_offset("0x"), None);
        assert_eq!(parse_offset("0xffffffffffffffffffff"), None);
        assert_eq!(pos_of_byte(0x1f0), 0x1f * (LINE + 1) + 10);
        assert!(pos_of_byte(usize::MAX) > 0, "no overflow");
    }
}
