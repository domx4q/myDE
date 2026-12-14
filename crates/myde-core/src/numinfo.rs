//! Number inspector (Ctrl+Q on a literal, action „Wert untersuchen“): what an integer, character,
//! float, IPv4 address, hex string or marked text means in bits and bytes. Pure: text in, lines
//! out; every input is bounded (window around the caret, capped selection), nothing panics.

use ropey::Rope;

/// What the popup shows: its title and the table.
#[derive(Clone, Debug, PartialEq)]
pub struct Info {
    pub title: String,
    pub lines: Vec<String>,
    /// Only the bytes of a marked text: no number, char, address, hex string or list in it.
    pub dump: bool,
}

/// Chars looked at on each side of the caret: a longer literal is not inspected (its cut part
/// would give a wrong value).
const WINDOW: usize = 128;
/// Bytes of a hex string or marked text shown at most.
pub const MAX_BYTES: usize = 4096;
/// Chars of a selection read at most (hex with `\x` separators needs four per byte).
const MAX_SELECTION: usize = 4 * MAX_BYTES + 64;
/// Values of a marked list read at most.
const MAX_VALUES: usize = 512;
const WIDTHS: [u32; 4] = [8, 16, 32, 64];

/// The value at `head` (`from == to`) or in the marked text `from..to` of `rope`.
pub fn inspect(rope: &Rope, from: usize, to: usize) -> Option<Info> {
    let len = rope.len_chars();
    let (from, to) = (from.min(len), to.min(len));
    if from < to {
        let end = to.min(from + MAX_SELECTION);
        let mut info = selection(&rope.slice(from..end).to_string())?;
        if end < to {
            info.lines.push(format!("(Markierung gekürzt auf die ersten {MAX_SELECTION} Zeichen)"));
        }
        return Some(info);
    }
    // A literal (also one ending at the caret) first, else a control char (drawn as `⎋`, `⍰`) at
    // the caret, else one right before it.
    let control_at = |p: usize| (p < len).then(|| rope.char(p)).filter(|c| crate::text::control_picture(*c).is_some());
    let control_here = || control_at(from).or_else(|| from.checked_sub(1).and_then(control_at)).map(control);
    let line = rope.char_to_line(from);
    let start = rope.line_to_char(line);
    let full = rope.line(line).len_chars();
    let lo = from.saturating_sub(WINDOW).max(start);
    let hi = (from + WINDOW).min(start + full);
    let mut chars: Vec<char> = rope.slice(lo..hi).chars().collect();
    let col = from - lo;
    // The line break is no part of a literal.
    let cut_right = match chars.iter().skip(col).position(|c| matches!(c, '\n' | '\r')) {
        Some(p) => {
            chars.truncate(col + p);
            false
        }
        None => hi < start + full,
    };
    literal_at(&chars, col, lo > start, cut_right).or_else(control_here)
}

/// Names of the C0 controls (0–31) and DEL: abbreviation and German meaning.
const CONTROL_NAMES: [(&str, &str); 33] = [
    ("NUL", "Nullzeichen"),
    ("SOH", "Kopfanfang"),
    ("STX", "Textanfang"),
    ("ETX", "Textende"),
    ("EOT", "Übertragungsende"),
    ("ENQ", "Anfrage"),
    ("ACK", "Bestätigung"),
    ("BEL", "Klingel"),
    ("BS", "Rückschritt"),
    ("HT", "Tabulator"),
    ("LF", "Zeilenvorschub"),
    ("VT", "vertikaler Tabulator"),
    ("FF", "Seitenvorschub"),
    ("CR", "Wagenrücklauf"),
    ("SO", "Umschalten aus"),
    ("SI", "Umschalten ein"),
    ("DLE", "Datenverbindungs-Umschaltung"),
    ("DC1", "Gerätesteuerung 1, XON"),
    ("DC2", "Gerätesteuerung 2"),
    ("DC3", "Gerätesteuerung 3, XOFF"),
    ("DC4", "Gerätesteuerung 4"),
    ("NAK", "negative Bestätigung"),
    ("SYN", "Synchronisation"),
    ("ETB", "Blockende"),
    ("CAN", "Abbruch"),
    ("EM", "Medienende"),
    ("SUB", "Ersatz"),
    ("ESC", "Escape"),
    ("FS", "Dateitrenner"),
    ("GS", "Gruppentrenner"),
    ("RS", "Satztrenner"),
    ("US", "Einheitentrenner"),
    ("DEL", "Löschen"),
];

/// Ctrl+Q on a control char in the text (`text::control_picture`): its name, code and how to
/// write it in C.
fn control(c: char) -> Info {
    let v = u32::from(c);
    let shown = crate::text::control_picture(c).unwrap_or(c);
    let named = match v {
        0..=31 => Some(CONTROL_NAMES[v as usize]),
        127 => Some(CONTROL_NAMES[32]),
        _ => None,
    };
    let Some((abbr, name)) = named else {
        let mut b = [0u8; 4];
        let utf8: Vec<String> = c.encode_utf8(&mut b).bytes().map(|x| format!("{x:02X}")).collect();
        let lines = vec![
            format!("Steuerzeichen (C1), dezimal {v}, in der Datei UTF-8 {}", utf8.join(" ")),
            format!("Im Editor als {shown} gezeigt; meist ein falsch dekodiertes Zeichen (Latin-1/Windows-1252)"),
        ];
        return Info { title: format!("U+{v:04X} C1-Steuerzeichen"), lines, dump: false };
    };
    let escape = match c {
        '\u{7}' => "'\\a', ".to_string(),
        '\u{8}' => "'\\b', ".to_string(),
        '\u{b}' => "'\\v', ".to_string(),
        '\u{c}' => "'\\f', ".to_string(),
        '\r' => "'\\r', ".to_string(),
        '\u{1b}' => "'\\e' (gcc), ".to_string(),
        _ => String::new(),
    };
    // `cat -v` and the terminal write them as `^[`; the key is Ctrl+ the same char.
    let caret = if v == 127 { '?' } else { char::from_u32(v + 64).unwrap_or('?') };
    let mut lines = vec![
        format!("Steuerzeichen, dezimal {v}, hex 0x{v:02X}, oktal {v:03o}"),
        format!("in C: {escape}'\\x{v:02x}' oder '\\{v:03o}'"),
        format!("cat -v zeigt ^{caret}; im Editor als {shown} gezeigt, in der Datei steht das eine Byte 0x{v:02X}"),
    ];
    if c == '\u{1b}' {
        lines.push("Beginnt ANSI-Escape-Sequenzen: \\e[H\\e[J Bildschirm löschen, \\e[31m rot, \\e[0m normal".into());
    }
    Info { title: format!("U+{v:04X} {abbr} ({name})"), lines, dump: false }
}

/// The literal around char `col` of `chars`; `cut_*`: the line goes on beyond that side.
fn literal_at(chars: &[char], col: usize, cut_left: bool, cut_right: bool) -> Option<Info> {
    if chars.is_empty() {
        return None;
    }
    let (s, e) = char_literal_at(chars, col).or_else(|| token_at(chars, col))?;
    if (s == 0 && cut_left) || (e == chars.len() && cut_right) {
        return None;
    }
    literal(&chars[s..e].iter().collect::<String>())
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn is_subscript(c: char) -> bool {
    ('₀'..='₉').contains(&c)
}

/// `'A'`, `'\n'`, `'\x41'` around `col`: its range.
fn char_literal_at(chars: &[char], col: usize) -> Option<(usize, usize)> {
    let lo = col.saturating_sub(12);
    for s in (lo..=col.min(chars.len().saturating_sub(1))).rev() {
        if chars[s] != '\'' || (s > 0 && is_word(chars[s - 1])) {
            continue;
        }
        // The closing quote: after an escape, the first one after the backslash's char.
        let first = if chars.get(s + 1) == Some(&'\\') { s + 3 } else { s + 2 };
        let Some(e) = (first..chars.len().min(s + 14)).find(|&i| chars[i] == '\'') else { continue };
        if col <= e + 1 && parse_char(&chars[s + 1..e].iter().collect::<String>()).is_some() {
            return Some((s, e + 1));
        }
    }
    None
}

/// The number-like token around `col` (or ending at it): digits, letters, `.`, digit separators,
/// an exponent's sign, `/n` after an IPv4 address, subscript digits (base), a unary minus.
fn token_at(chars: &[char], col: usize) -> Option<(usize, usize)> {
    let n = chars.len();
    let mut i = 0;
    let mut hit = None;
    while i < n {
        let c = chars[i];
        let prev_word = i > 0 && is_word(chars[i - 1]);
        let starts =
            c.is_ascii_digit() || (c == '.' && !prev_word && chars.get(i + 1).is_some_and(char::is_ascii_digit));
        if starts && !prev_word {
            let s = i;
            i = scan_number(chars, i);
            let mut e = i;
            // "Die Zahl ist 42." – a sentence's full stop is no decimal point.
            if e - s > 1 && chars[e - 1] == '.' && chars.get(e).is_none_or(|c| c.is_whitespace()) {
                e -= 1;
            }
            let unary = s > 0 && chars[s - 1] == '-' && minus_is_unary(&chars[..s - 1]);
            let s = if unary { s - 1 } else { s };
            if s <= col && col <= e {
                hit = Some((s, e));
                if col < e {
                    break;
                }
            }
        } else if is_word(c) {
            let s = i;
            while i < n && is_word(chars[i]) {
                i += 1;
            }
            // `cafe1234` (xxd -p, a key): a hex string starting with a letter, if it is long and
            // has a digit (`deadbeef` stays a word).
            let w = &chars[s..i];
            let hex = w.len() >= 8 && w.iter().all(char::is_ascii_hexdigit) && w.iter().any(char::is_ascii_digit);
            if hex && s <= col && col <= i {
                hit = Some((s, i));
                if col < i {
                    break;
                }
            }
        } else {
            i += 1;
        }
    }
    hit
}

/// Whether a `-` after `before` is a sign: at the line's start, after `(`, `,`, `=`, `[`, `{`, an
/// operator, `return` or `case`; after a name, `)` or `]` it subtracts (`a -1`).
fn minus_is_unary(before: &[char]) -> bool {
    let Some(p) = before.iter().rposition(|c| !c.is_whitespace()) else { return true };
    if is_word(before[p]) {
        let start = before[..p].iter().rposition(|c| !is_word(*c)).map_or(0, |i| i + 1);
        let word: String = before[start..=p].iter().collect();
        return word == "return" || word == "case";
    }
    "(,=[{+-*/%&|^!~<>?:;".contains(before[p])
}

fn scan_number(chars: &[char], start: usize) -> usize {
    let hex = chars[start] == '0' && matches!(chars.get(start + 1), Some('x' | 'X'));
    let mut j = start;
    let mut dots = 0;
    while let Some(&c) = chars.get(j) {
        let prev = chars[j.saturating_sub(1)];
        let next = chars.get(j + 1).copied();
        let ok = c.is_ascii_alphanumeric()
            || c == '_'
            || c == '.'
            || is_subscript(c)
            || (c == '\''
                && j > start
                && prev.is_ascii_alphanumeric()
                && next.is_some_and(|n| n.is_ascii_alphanumeric()))
            || (matches!(c, '+' | '-')
                && j > start
                && (if hex { matches!(prev, 'p' | 'P') } else { matches!(prev, 'e' | 'E') })
                && next.is_some_and(|n| n.is_ascii_digit()))
            || (c == '/' && dots == 3 && next.is_some_and(|n| n.is_ascii_digit()));
        if !ok {
            break;
        }
        dots += usize::from(c == '.');
        j += 1;
    }
    j
}

/// One literal as written: `1819042120`, `-1`, `0x1p3`, `'\n'`, `42₁₆`, `192.168.0.1/24`, a
/// hex string; None if it is none of these.
pub fn literal(tok: &str) -> Option<Info> {
    let tok = tok.trim();
    if tok.is_empty() || tok.chars().count() > 2 * WINDOW + 1 {
        return None;
    }
    let lines = literal_lines(tok)?;
    Some(Info { title: tok.to_string(), lines, dump: false })
}

fn literal_lines(tok: &str) -> Option<Vec<String>> {
    if let Some(inner) = tok.strip_prefix('\'').and_then(|t| t.strip_suffix('\'')) {
        let (v, what) = parse_char(inner)?;
        let mut lines = vec![format!("Zeichen   '{inner}'  {what}")];
        let byte = inner.starts_with('\\') && !inner[1..].starts_with(['u', 'U']);
        if v > 0x7f && byte {
            // `'\xff'`, `'\377'`: char is signed with gcc on x86, so the constant is negative.
            let c = v as i32 - 256;
            lines.push(format!("in C      char ist bei gcc (x86) signed: '{inner}' = {c} (als unsigned char {v})"));
        } else if v > 0x7f {
            // Not ASCII (also `'\u00e4'`): in C its UTF-8 bytes make a multi-char constant (gcc:
            // big-endian).
            let c = gcc_multichar(&char::from_u32(v)?.to_string());
            // An `int`: four bytes from 0x80 on are negative.
            let n = c as i32;
            lines.push(format!("in C      Mehrzeichen-Konstante: gcc rechnet 0x{c:X} = {n} (Warnung -Wmultichar)"));
        }
        lines.extend(int_lines(false, u128::from(v)));
        return Some(lines);
    }
    let body = tok.trim_end_matches(is_subscript);
    let base = (body.len() < tok.len()).then(|| subscript_value(&tok[body.len()..]));
    // A base written below that is none (`5₁`, `5₉₉`): no number.
    let base = match base {
        Some(None) => return None,
        b => b.flatten(),
    };
    if body.matches('.').count() == 3 && base.is_none_or(|b| b == 256) {
        return ipv4_lines(body);
    }
    let (neg, rest) = match body.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, body),
    };
    if let Some(b) = base {
        let digits: String = rest.chars().filter(|c| !matches!(c, ' ' | '\'' | '_')).collect();
        return match digits_value(&digits, b)? {
            Ok(v) => Some(int_lines(neg, v)),
            Err(()) => Some(too_big(tok)),
        };
    }
    match parse_int(rest) {
        Some(Ok(v)) => return Some(int_lines(neg, v)),
        Some(Err(())) => return Some(too_big(tok)),
        None => {}
    }
    if let Some((d, f, single)) = parse_float(rest) {
        let (d, f) = if neg { (-d, -f) } else { (d, f) };
        return Some(float_lines(d, f, single));
    }
    // A hex string at the caret (hexdump of a binary, `xxd -p`): its bytes.
    let hexish = !neg && rest.len() >= 4 && rest.len() % 2 == 0 && rest.chars().all(|c| c.is_ascii_hexdigit());
    if hexish && rest.chars().any(|c| c.is_ascii_alphabetic()) {
        let (bytes, cut) = hex_bytes(rest)?;
        return Some(bytes_lines(&bytes, cut));
    }
    None
}

fn subscript_value(s: &str) -> Option<u32> {
    let digits: String = s.chars().map(|c| char::from(b'0' + (c as u32 - '₀' as u32) as u8)).collect();
    digits.parse().ok().filter(|b| (2..=36).contains(b) || *b == 256)
}

fn too_big(tok: &str) -> Vec<String> {
    vec![format!("{tok}: zu groß – passt in keine Breite bis 64 Bit (auch nicht in 128 Bit)")]
}

/// `v` written in `radix` (no prefix, no separators); `Err` beyond 128 bit.
fn digits_value(digits: &str, radix: u32) -> Option<Result<u128, ()>> {
    // `to_digit` panics beyond 36 (`42₂₅₆` is no IPv4 address).
    if digits.is_empty() || !(2..=36).contains(&radix) {
        return None;
    }
    let mut v: u128 = 0;
    for c in digits.chars() {
        let d = c.to_digit(radix)?;
        match v.checked_mul(u128::from(radix)).and_then(|x| x.checked_add(u128::from(d))) {
            Some(x) => v = x,
            // Still check the remaining digits: `99x` is no number at all.
            None => return digits.chars().all(|c| c.is_digit(radix)).then_some(Err(())),
        }
    }
    Some(Ok(v))
}

/// A C integer literal without sign: decimal, `0x`, `0b`, `0o`, C octal `0755`, separators `'`
/// and `_`, suffixes `u`, `l`, `ll` and their mixes.
fn parse_int(s: &str) -> Option<Result<u128, ()>> {
    let lower = s.to_ascii_lowercase();
    let suffix = ["ull", "llu", "ul", "lu", "ll", "u", "l"].iter().find(|x| lower.ends_with(*x)).map_or(0, |x| x.len());
    let s = &s[..s.len() - suffix];
    let (digits, radix) = if let Some(r) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        (r, 16)
    } else if let Some(r) = s.strip_prefix("0b").or_else(|| s.strip_prefix("0B")) {
        (r, 2)
    } else if let Some(r) = s.strip_prefix("0o").or_else(|| s.strip_prefix("0O")) {
        (r, 8)
    } else if s.len() > 1 && s.starts_with('0') {
        (&s[1..], 8)
    } else {
        (s, 10)
    };
    if digits.starts_with(['\'', '_']) || digits.ends_with(['\'', '_']) {
        return None;
    }
    digits_value(&digits.replace(['\'', '_'], ""), radix)
}

/// A C float literal without sign: `1.5`, `.5`, `1e-3`, `1.5f`, `0x1p3`; the double, the float
/// (each rounded from the text) and whether it is a float (`f` suffix).
fn parse_float(s: &str) -> Option<(f64, f32, bool)> {
    let s = s.replace(['\'', '_'], "");
    let hex = s.starts_with("0x") || s.starts_with("0X");
    let single = s.ends_with(['f', 'F']) && (!hex || s.contains(['p', 'P']));
    let body = if single || (s.ends_with(['l', 'L'])) { &s[..s.len() - 1] } else { &s[..] };
    if hex {
        // Each type rounded from the exact value: via double, `0x1.0000010000000001p0f` would
        // round twice and miss gcc's 0x3F800001.
        let (m, e, sticky) = hex_float_parts(&body[2..])?;
        let d = f64::from_bits(round_binary(m, e, sticky, 52, 11));
        let f = f32::from_bits(round_binary(m, e, sticky, 23, 8) as u32);
        return Some((d, f, single));
    }
    let plain = body.chars().all(|c| c.is_ascii_digit() || matches!(c, '.' | 'e' | 'E' | '+' | '-'));
    if !plain || !body.contains(['.', 'e', 'E']) || !body.starts_with(|c: char| c.is_ascii_digit() || c == '.') {
        return None;
    }
    Some((body.parse().ok()?, body.parse().ok()?, single))
}

/// `1.8p1` (after `0x`; mantissa in hex, binary exponent in decimal): the first 61 to 64 bits of
/// the mantissa `m`, the exponent `e` of its last bit, and whether a digit beyond them is not 0
/// (the sticky bit for rounding): the value is `(m + sticky·ε) · 2^e`.
fn hex_float_parts(s: &str) -> Option<(u64, i64, bool)> {
    let (mant, exp) = s.split_once(['p', 'P'])?;
    let exp: i64 = exp.parse().ok()?;
    let (int, frac) = mant.split_once('.').unwrap_or((mant, ""));
    if int.is_empty() && frac.is_empty() {
        return None;
    }
    let (mut m, mut e, mut sticky) = (0u64, exp.clamp(-20_000, 20_000), false);
    for (i, c) in int.chars().chain(frac.chars()).enumerate() {
        let d = u64::from(c.to_digit(16)?);
        let in_frac = i >= int.len();
        if m >> 60 == 0 {
            m = m * 16 + d;
            e -= if in_frac { 4 } else { 0 };
        } else {
            sticky |= d != 0;
            if !in_frac {
                e += 4; // digits beyond 64 bit only scale
            }
        }
    }
    Some((m, e, sticky))
}

/// The IEEE-754 bits nearest to `(m + sticky·ε) · 2^e` (ties to even) for a type with `man_bits`
/// mantissa and `exp_bits` exponent bits: subnormals and overflow to infinity included.
fn round_binary(m: u64, e: i64, sticky: bool, man_bits: u32, exp_bits: u32) -> u64 {
    if m == 0 {
        return 0;
    }
    let bias = (1i64 << (exp_bits - 1)) - 1;
    let max_exp = (1u64 << exp_bits) - 1;
    // The value lies in [2^exp, 2^(exp+1)).
    let exp = i64::from(63 - m.leading_zeros()) + e;
    if exp > bias {
        return max_exp << man_bits;
    }
    // Bits of `m` below the last bit the type keeps (normal or subnormal); with `sticky` set, `m`
    // has 61+ bits, so this is always > 0 then.
    let shift = exp.max(1 - bias) - i64::from(man_bits) - e;
    let kept = if shift <= 0 {
        m << -shift
    } else if shift > 64 {
        0 // below half the smallest step
    } else {
        let (mm, s) = (u128::from(m), shift as u32);
        let (kept, rest, half) = (mm >> s, mm & ((1u128 << s) - 1), 1u128 << (s - 1));
        let up = rest > half || (rest == half && (sticky || kept & 1 == 1));
        (kept + u128::from(up)) as u64
    };
    // A subnormal is its mantissa; a carry out of it gives the smallest normal number, and one out
    // of a normal mantissa the next exponent.
    let bits = if exp < 1 - bias { kept } else { (((exp + bias) as u64) << man_bits) + kept - (1u64 << man_bits) };
    if bits >> man_bits >= max_exp { max_exp << man_bits } else { bits }
}

/// gcc's `int` value of a char constant of several bytes: each byte shifted in from the right.
fn gcc_multichar(s: &str) -> u32 {
    s.bytes().fold(0u32, |v, b| (v << 8) | u32::from(b))
}

/// Inside `'…'`: the value and how to read it.
fn parse_char(inner: &str) -> Option<(u32, String)> {
    let mut it = inner.chars();
    let first = it.next()?;
    if first != '\\' {
        if it.next().is_some() || first == '\'' {
            return None;
        }
        return Some((u32::from(first), code_point(first)));
    }
    let rest: String = it.collect();
    let simple = match rest.as_str() {
        "n" => Some(10),
        "t" => Some(9),
        "r" => Some(13),
        "a" => Some(7),
        "b" => Some(8),
        "f" => Some(12),
        "v" => Some(11),
        "e" => Some(27),
        "\\" => Some(92),
        "'" => Some(39),
        "\"" => Some(34),
        "?" => Some(63),
        _ => None,
    };
    let v = match simple {
        Some(v) => v,
        None => match rest.chars().next()? {
            'x' if rest.len() >= 2 && rest.len() <= 3 => u32::from_str_radix(&rest[1..], 16).ok()?,
            // A universal character name is that char (a surrogate is none).
            'u' | 'U' if rest.len() == if rest.starts_with('u') { 5 } else { 9 } => {
                let c = char::from_u32(u32::from_str_radix(&rest[1..], 16).ok()?)?;
                return Some((u32::from(c), code_point(c)));
            }
            '0'..='7' if rest.len() <= 3 => u32::from_str_radix(&rest, 8).ok().filter(|v| *v <= 0o377)?,
            _ => return None,
        },
    };
    let what = if v > 0x7f {
        format!("Escape-Sequenz, Byte 0x{v:02X} (kein ASCII)")
    } else {
        format!("Escape-Sequenz, ASCII {v}")
    };
    Some((v, what))
}

/// `ASCII 65`, or the code point and UTF-8 bytes of a char beyond ASCII.
fn code_point(c: char) -> String {
    let v = u32::from(c);
    if c.is_ascii() {
        return format!("ASCII {v}");
    }
    let mut b = [0u8; 4];
    let utf8: Vec<String> = c.encode_utf8(&mut b).bytes().map(|x| format!("{x:02X}")).collect();
    format!("U+{v:04X}, UTF-8 {}", utf8.join(" "))
}

/// Printable ASCII as is, everything else `.` (like hexdump -C).
fn ascii(bytes: &[u8]) -> String {
    bytes.iter().map(|&b| if (0x20..0x7f).contains(&b) { char::from(b) } else { '.' }).collect()
}

fn hex_list(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(" ")
}

/// Bits in groups of four, the leftmost group shorter.
fn grouped(bits: &str) -> String {
    let n = bits.len();
    let mut out = String::with_capacity(n + n / 4);
    for (i, c) in bits.chars().enumerate() {
        if i > 0 && (n - i) % 4 == 0 {
            out.push(' ');
        }
        out.push(c);
    }
    out
}

fn fits(x: i128, w: u32) -> bool {
    if x >= 0 { x < 1i128 << w } else { x >= -(1i128 << (w - 1)) }
}

/// Table of an integer (`neg`: written with a minus).
fn int_lines(neg: bool, v: u128) -> Vec<String> {
    let x = match (neg, i128::try_from(v)) {
        (false, Ok(x)) => x,
        (true, Ok(x)) => -x,
        _ => return too_big(&format!("{}{v}", if neg { "-" } else { "" })),
    };
    let Some(w) = WIDTHS.into_iter().find(|&w| fits(x, w)) else {
        let mut l = vec![format!("dezimal   {x}")];
        if !neg {
            l.push(format!("hex       0x{v:X}"));
        }
        l.push("passt in keine Breite bis 64 Bit (größer als uint64_t / kleiner als int64_t)".into());
        return l;
    };
    let pattern = |w: u32| x.rem_euclid(1i128 << w) as u64;
    let p = pattern(w);
    let note = if neg { format!(" ({w} Bit, Zweierkomplement)") } else { String::new() };
    let mut l = vec![
        format!("dezimal   {x}"),
        format!("hex       0x{p:X}{note}"),
        format!("oktal     0{p:o}{note}"),
        format!("binär     {}", grouped(&format!("{p:0width$b}", width = w as usize))),
        String::new(),
        format!("{:<5} {:<20} {:<21} {}", "Bit", "hex", "unsigned", "signed (Zweierkompl.)"),
    ];
    for w in WIDTHS.into_iter().filter(|&w| fits(x, w)) {
        let p = pattern(w);
        let signed = if (p >> (w - 1)) & 1 == 1 { i128::from(p) - (1i128 << w) } else { i128::from(p) };
        let hex = format!("0x{p:0digits$X}", digits = (w / 4) as usize);
        l.push(format!("{w:<5} {hex:<20} {p:<21} {signed}"));
    }
    let n = (w / 8) as usize;
    let be: Vec<u8> = p.to_be_bytes()[8 - n..].to_vec();
    let le: Vec<u8> = be.iter().rev().copied().collect();
    l.push(String::new());
    l.push(format!("Bytes ({w} Bit, kleinste passende Breite)"));
    l.push(format!("  little-endian (x86)  {:<23}  „{}“", hex_list(&le), ascii(&le)));
    l.push(format!("  big-endian           {:<23}  „{}“", hex_list(&be), ascii(&be)));
    l
}

/// Sign | exponent | mantissa of a float with `exp_bits` exponent bits and `man_bits` mantissa bits.
fn float_part(name: &str, bits: u64, exp_bits: u32, man_bits: u32, stored: f64) -> Vec<String> {
    let bias = (1i64 << (exp_bits - 1)) - 1;
    let sign = bits >> (exp_bits + man_bits);
    let exp = ((bits >> man_bits) & ((1 << exp_bits) - 1)) as i64;
    let man = bits & ((1 << man_bits) - 1);
    let total = (1 + exp_bits + man_bits) as usize;
    let hex_digits = total / 4;
    let exp_text = grouped(&format!("{exp:0w$b}", w = exp_bits as usize));
    let man_text = grouped(&format!("{man:0w$b}", w = man_bits as usize));
    let max = (1i64 << exp_bits) - 1;
    let sig = if sign == 1 { "-" } else { "+" };
    let (meaning, value) = if exp == 0 && man == 0 {
        ("Null".to_string(), format!("{sig}0"))
    } else if exp == 0 {
        let fraction = man as f64 / (1u64 << man_bits) as f64;
        (format!("subnormal (2^{})", 1 - bias), format!("{sig}{fraction} · 2^{}", 1 - bias))
    } else if exp == max {
        ("alle Einsen".to_string(), if man == 0 { format!("{sig}unendlich") } else { "NaN".to_string() })
    } else {
        let significand = 1.0 + man as f64 / (1u64 << man_bits) as f64;
        (format!("{exp} − {bias} = {}", exp - bias), format!("{sig}{significand} · 2^{}", exp - bias))
    };
    let mut le = bits.to_le_bytes().to_vec();
    le.truncate(total / 8);
    vec![
        format!("{name} ({total} Bit)  0x{bits:0hex_digits$X}"),
        format!("  Vorzeichen  {sign}"),
        format!("  Exponent    {exp_text} = {meaning}"),
        format!("  Mantisse    {man_text}"),
        format!("  Wert        {value}"),
        format!("  gespeichert {}", exact(stored)),
        format!("  Bytes LE    {}", hex_list(&le)),
    ]
}

/// The decimal value a double holds, digit for digit (0.1f is 0.100000001490116119384765625).
fn exact(x: f64) -> String {
    if x.is_nan() {
        return "NaN".into();
    }
    if x.is_infinite() {
        return if x > 0.0 { "+unendlich".into() } else { "−unendlich".into() };
    }
    if x == 0.0 {
        return if x.is_sign_negative() { "-0".into() } else { "0".into() };
    }
    let bits = x.to_bits();
    let raw_exp = ((bits >> 52) & 0x7ff) as i32;
    let man = bits & ((1 << 52) - 1);
    let (m, e) = if raw_exp == 0 { (man, -1074) } else { (man | (1 << 52), raw_exp - 1075) };
    let e = e + m.trailing_zeros() as i32;
    if e >= 0 && x.abs() < 1e40 {
        format!("{x:.0}")
    } else if e < 0 && -e <= 100 {
        format!("{x:.prec$}", prec = (-e) as usize)
    } else {
        format!("≈ {x:.30e} (gekürzt)")
    }
}

fn float_lines(d: f64, f: f32, single: bool) -> Vec<String> {
    let kind = if single { "float (Suffix f)" } else { "double (ohne Suffix f)" };
    let mut l = vec![format!("Typ       {kind}"), String::new()];
    let float = float_part("float ", u64::from(f.to_bits()), 8, 23, f64::from(f));
    let double = float_part("double", d.to_bits(), 11, 52, d);
    let (first, second) = if single { (float, double) } else { (double, float) };
    l.extend(first);
    l.push(String::new());
    l.extend(second);
    l
}

fn ipv4(s: &str) -> Option<u32> {
    let mut v = 0u32;
    let mut parts = 0;
    for p in s.split('.') {
        if p.is_empty() || p.len() > 3 || !p.chars().all(|c| c.is_ascii_digit()) {
            return None;
        }
        v = (v << 8) | p.parse::<u8>().ok().map(u32::from)?;
        parts += 1;
    }
    (parts == 4).then_some(v)
}

fn dotted(v: u32) -> String {
    let b = v.to_be_bytes();
    format!("{}.{}.{}.{}", b[0], b[1], b[2], b[3])
}

fn ipv4_lines(s: &str) -> Option<Vec<String>> {
    let (addr, prefix) = match s.split_once('/') {
        Some((a, p)) => (a, Some(p.parse::<u32>().ok().filter(|p| *p <= 32)?)),
        None => (s, None),
    };
    let v = ipv4(addr)?;
    let b = v.to_be_bytes();
    let mut l = vec![
        format!("IPv4      {}", dotted(v)),
        format!("hex       {:02X}.{:02X}.{:02X}.{:02X}  (0x{v:08X})", b[0], b[1], b[2], b[3]),
        format!("dezimal   {v}  (32 Bit)"),
        format!("binär     {:08b}.{:08b}.{:08b}.{:08b}", b[0], b[1], b[2], b[3]),
    ];
    // `010.1.1.1`: inet_aton (ping, getaddrinfo) reads a leading 0 as octal.
    let octal: Vec<String> = addr
        .split('.')
        .filter(|p| p.len() > 1 && p.starts_with('0'))
        .map(|p| u32::from_str_radix(&p[1..], 8).map_or_else(|_| format!("{p} ungültig"), |o| format!("{p} = {o}")))
        .collect();
    if !octal.is_empty() {
        l.push(format!("Achtung   führende 0: inet_aton (z. B. ping) liest oktal: {}", octal.join(", ")));
    }
    let ones = v.leading_ones();
    // 0.0.0.0 as a mask is /0.
    if prefix.is_none() && v.checked_shl(ones).unwrap_or(0) == 0 {
        l.push(format!("Netzmaske = /{ones}  ({} Adressen im Netz)", 1u64 << (32 - ones)));
    } else if prefix.is_none() && b[0] == 255 {
        l.push("keine gültige Netzmaske (die Einsen stehen nicht zusammenhängend vorn)".into());
    }
    if let Some(n) = prefix {
        let mask = if n == 0 { 0 } else { u32::MAX << (32 - n) };
        let (net, bcast) = (v & mask, v | !mask);
        let size = 1u64 << (32 - n);
        l.push(String::new());
        l.push(format!("Präfix    /{n} → Netzmaske {}  (0x{mask:08X})", dotted(mask)));
        l.push(format!("Netz      {}/{n}", dotted(net)));
        l.push(format!("Broadcast {}", dotted(bcast)));
        let hosts = match n {
            32 => format!("{} (1 Adresse)", dotted(v)),
            31 => format!("{} – {} (2 Adressen, Punkt-zu-Punkt)", dotted(net), dotted(bcast)),
            _ => format!("{} – {} ({} Hosts von {size} Adressen)", dotted(net + 1), dotted(bcast - 1), size - 2),
        };
        l.push(format!("Hosts     {hosts}"));
    }
    Some(l)
}

/// Hex digits with optional spaces, `0x` or `\x` before each byte; None if anything else is in
/// it or a group between separators has an odd count (`72 101 108` are values, not a hexdump).
/// At most `MAX_BYTES` bytes (`true`: there were more); the rest is checked all the same.
fn hex_bytes(s: &str) -> Option<(Vec<u8>, bool)> {
    let mut digits = Vec::new();
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    let mut cut = false;
    let mut group = 0;
    while i < chars.len() {
        let c = chars[i];
        let at_group = i == 0 || chars[i - 1].is_whitespace() || chars[i - 1] == ',';
        let prefix = (c == '\\' || (c == '0' && at_group)) && matches!(chars.get(i + 1), Some('x' | 'X'));
        if c.is_whitespace() || c == ',' || prefix {
            if group % 2 != 0 {
                return None;
            }
            group = 0;
            i += if prefix { 2 } else { 1 };
        } else {
            let d = u8::try_from(c.to_digit(16)?).ok()?;
            if digits.len() < 2 * MAX_BYTES {
                digits.push(d);
            } else {
                cut = true;
            }
            group += 1;
            i += 1;
        }
    }
    if digits.is_empty() || group % 2 != 0 {
        return None;
    }
    Some((digits.chunks(2).map(|p| (p[0] << 4) | p[1]).collect(), cut))
}

/// Text of bytes: UTF-8 where valid, `\n`, `\t`, `\r`, `\0` written out, other control bytes and
/// every byte of invalid UTF-8 `.` (one each, like hexdump -C).
fn readable(bytes: &[u8]) -> String {
    let mut out = String::new();
    for chunk in bytes.utf8_chunks() {
        for c in chunk.valid().chars() {
            match c {
                '\n' => out.push_str("\\n"),
                '\t' => out.push_str("\\t"),
                '\r' => out.push_str("\\r"),
                '\0' => out.push_str("\\0"),
                c if c.is_control() => out.push('.'),
                c => out.push(c),
            }
        }
        out.extend(chunk.invalid().iter().map(|_| '.'));
    }
    out
}

/// Long text in pieces of `n` chars (popup lines do not wrap).
fn pieces(s: &str, n: usize) -> Vec<String> {
    let chars: Vec<char> = s.chars().collect();
    chars.chunks(n).map(|c| c.iter().collect()).collect()
}

fn bytes_lines(bytes: &[u8], truncated: bool) -> Vec<String> {
    let shown = &bytes[..bytes.len().min(MAX_BYTES)];
    let mut l = vec![format!("Bytes     {} (hex gelesen)", bytes.len())];
    for (i, p) in pieces(&readable(shown), 64).into_iter().enumerate() {
        l.push(format!("{}„{p}“", if i == 0 { "Text      " } else { "          " }));
    }
    let first = &shown[..shown.len().min(8)];
    let mut be = [0u8; 8];
    be[8 - first.len()..].copy_from_slice(first);
    let be = u64::from_be_bytes(be);
    let mut le = [0u8; 8];
    le[..first.len()].copy_from_slice(first);
    let le = u64::from_le_bytes(le);
    let n = first.len();
    l.push(String::new());
    l.push(format!("als Zahl ({}{n} Bytes)", if bytes.len() > 8 { "erste " } else { "" }));
    l.push(format!("  little-endian  0x{le:0w$X} = {le}", w = 2 * n));
    l.push(format!("  big-endian     0x{be:0w$X} = {be}", w = 2 * n));
    if truncated || bytes.len() > MAX_BYTES {
        l.push(format!("(gekürzt auf {MAX_BYTES} Bytes)"));
    }
    l
}

/// `xxd`-like rows of the text's UTF-8 bytes.
fn text_lines(text: &str) -> Vec<String> {
    let bytes = text.as_bytes();
    let shown = &bytes[..bytes.len().min(MAX_BYTES)];
    let mut l = vec![format!("Text      {} Zeichen, {} Bytes (UTF-8)", text.chars().count(), bytes.len())];
    for (i, row) in shown.chunks(16).enumerate() {
        let (a, b) = row.split_at(row.len().min(8));
        let hex = format!("{} {}", hex_list(a), hex_list(b)).to_lowercase();
        l.push(format!("{:08x}: {hex:<48}  {}", i * 16, ascii(row)));
    }
    if bytes.len() > MAX_BYTES {
        l.push(format!("(gekürzt auf {MAX_BYTES} Bytes)"));
    }
    l
}

/// `25928, 27756, 33` (a C array's values): their bytes at the smallest width that fits all.
fn list_lines(values: &[i128]) -> Option<Vec<String>> {
    let w = WIDTHS.into_iter().find(|&w| values.iter().all(|&x| fits(x, w)))?;
    let n = (w / 8) as usize;
    let mut le = Vec::new();
    let mut be = Vec::new();
    for &x in values {
        let p = x.rem_euclid(1i128 << w) as u64;
        be.extend_from_slice(&p.to_be_bytes()[8 - n..]);
        le.extend(p.to_be_bytes()[8 - n..].iter().rev());
        if le.len() >= MAX_BYTES {
            break;
        }
    }
    let mut l = vec![format!("Feld      {} Werte, je {w} Bit (kleinste passende Breite)", values.len())];
    for (name, bytes) in [("little-endian (x86)", &le), ("big-endian", &be)] {
        l.push(String::new());
        l.push(format!("{name}:"));
        for row in bytes.chunks(16).take(16) {
            l.push(format!("  {}", hex_list(row)));
        }
        for p in pieces(&readable(bytes), 64) {
            l.push(format!("  „{p}“"));
        }
    }
    Some(l)
}

/// Integers of a marked list (`{ 1, 2, -3 }`, `0x41 0x42`): None unless at least two, all integers.
fn int_list(t: &str, seps: &[char]) -> Option<Vec<i128>> {
    let parts: Vec<&str> =
        t.split(|c: char| c.is_whitespace() || seps.contains(&c)).filter(|p| !p.is_empty()).collect();
    if parts.len() < 2 || parts.len() > MAX_VALUES {
        return None;
    }
    parts.iter().map(|p| int_value(p)).collect()
}

/// One C integer of a list, with its sign.
fn int_value(p: &str) -> Option<i128> {
    let (neg, r) = p.strip_prefix('-').map_or((false, p), |r| (true, r));
    let v = i128::try_from(parse_int(r)?.ok()?).ok()?;
    Some(if neg { -v } else { v })
}

/// More integers than a list reads (`MAX_VALUES`): the text dump says why it is one.
fn too_many_values(t: &str) -> bool {
    let mut parts = t.split(|c: char| c.is_whitespace() || ",;{}[]".contains(c)).filter(|p| !p.is_empty());
    parts.by_ref().take(MAX_VALUES + 1).filter(|p| int_value(p).is_some()).count() > MAX_VALUES
}

/// `72 65 76 76` reads as hex bytes, but may as well be decimal codes from an ASCII table: that
/// reading too, labelled (nothing if a group is not all digits).
fn decimal_reading(t: &str) -> Vec<String> {
    let parts: Vec<&str> = t.split_whitespace().collect();
    if parts.len() < 2 || parts.len() > MAX_VALUES || !parts.iter().all(|p| p.bytes().all(|b| b.is_ascii_digit())) {
        return Vec::new();
    }
    // Decimal, also with a leading 0 (a table, not C).
    let values: Option<Vec<i128>> = parts.iter().map(|p| p.parse().ok()).collect();
    match values.as_deref().and_then(list_lines) {
        Some(l) => [String::new(), "── dezimal gelesen ──".into()].into_iter().chain(l).collect(),
        None => Vec::new(),
    }
}

/// Bytes read elsewhere (the hex view's mark): their text and value.
pub fn bytes(b: &[u8]) -> Info {
    Info { title: format!("{} Bytes", b.len()), lines: bytes_lines(b, false), dump: false }
}

/// A marked text: one literal, a list of integers, a hex string, or else its bytes.
pub fn selection(text: &str) -> Option<Info> {
    let t = text.trim();
    if t.is_empty() {
        return None;
    }
    let title: String = {
        let first: String = t.chars().take(24).collect();
        let first = first.lines().next().unwrap_or_default().to_string();
        if first.chars().count() < t.chars().count() { format!("{first}…") } else { first }
    };
    let short = t.chars().count() <= 2 * WINDOW && !t.contains('\n');
    // `0010 0000₂`: a base written below joins the groups.
    let joined = (short && t.ends_with(is_subscript)).then(|| t.replace(' ', ""));
    // Commas or braces make a C array's values; space-separated pairs are rather a hexdump.
    let list = |seps: &[char]| int_list(t, seps).and_then(|v| list_lines(&v));
    let mut dump = false;
    let lines = if let Some(l) = short.then(|| literal_lines(joined.as_deref().unwrap_or(t))).flatten() {
        l
    } else if let Some(l) = t.contains([',', '{']).then(|| list(&[',', ';', '{', '}', '[', ']'])).flatten() {
        l
    } else if let Some((b, cut)) = hex_bytes(t) {
        let mut l = bytes_lines(&b, cut);
        l.extend(decimal_reading(t));
        l
    } else if let Some(l) = list(&[]) {
        l
    } else if too_many_values(t) {
        dump = true;
        let mut l =
            vec![format!("Feld      mehr als {MAX_VALUES} Werte: zu viele für die Feld-Ansicht – hier die Bytes")];
        l.extend(text_lines(text));
        l
    } else {
        dump = true;
        text_lines(text)
    };
    Some(Info { title, lines, dump })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(line: &str, col: usize) -> Option<Info> {
        let r = Rope::from_str(line);
        inspect(&r, col, col)
    }

    fn text(i: &Info) -> String {
        i.lines.join("\n")
    }

    fn lit(s: &str) -> String {
        text(&literal(s).unwrap_or_else(|| panic!("{s} is a literal")))
    }

    #[test]
    fn hall_in_little_endian() {
        let t = lit("1819042120");
        assert!(t.contains("hex       0x6C6C6148"), "{t}");
        assert!(t.contains("48 61 6C 6C") && t.contains("„Hall“"), "{t}");
        assert!(t.contains("6C 6C 61 48") && t.contains("„llaH“"), "{t}");
        assert!(t.contains("Bytes (32 Bit"), "{t}");
        assert!(t.contains("binär     0110 1100 0110 1100 0110 0001 0100 1000"), "{t}");
    }

    #[test]
    fn widths_and_twos_complement() {
        let t = lit("255");
        assert!(t.lines().any(|l| l.starts_with("8 ") && l.contains("0xFF") && l.ends_with(" -1")), "{t}");
        assert!(t.lines().any(|l| l.starts_with("16 ") && l.contains("0x00FF") && l.ends_with(" 255")), "{t}");
        let t = lit("-1");
        assert!(t.contains("hex       0xFF (8 Bit, Zweierkomplement)"), "{t}");
        assert!(
            t.lines().any(|l| l.starts_with("64 ")
                && l.contains("0xFFFFFFFFFFFFFFFF")
                && l.contains("18446744073709551615")),
            "{t}"
        );
        let t = lit("-128");
        assert!(t.contains("0x80 (8 Bit"), "{t}");
        let t = lit("-129");
        assert!(t.contains("0xFF7F (16 Bit"), "{t}");
        let t = lit("0");
        assert!(t.contains("binär     0000 0000"), "{t}");
        let t = lit("0x8000000000000000");
        assert!(t.lines().any(|l| l.starts_with("64 ") && l.ends_with("-9223372036854775808")), "{t}");
    }

    #[test]
    fn number_systems_and_suffixes() {
        for (s, v) in [
            ("0x2A", "42"),
            ("0X2a", "42"),
            ("0b101010", "42"),
            ("052", "42"),
            ("0o52", "42"),
            ("42u", "42"),
            ("42UL", "42"),
            ("42ull", "42"),
            ("42LL", "42"),
            ("1'000'000", "1000000"),
            ("1_000_000", "1000000"),
            ("0755", "493"),
            ("17₈", "15"),
            ("42₁₆", "66"),
            ("750₈", "488"),
            ("00100000₂", "32"),
        ] {
            assert!(lit(s).starts_with(&format!("dezimal   {v}\n")), "{s}: {}", lit(s));
        }
        assert!(lit("0755").contains("oktal     0755"));
        for bad in ["42₂₅₆", "1₁", "5₉₉", "09", "0x", "0b2", "1'", "'1", "12abc", "0x1g", "4_", "1.2.3", "08.5.", "_1"]
        {
            assert!(literal(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn values_beyond_64_bit_are_named_not_wrapped() {
        let t = lit("18446744073709551616");
        assert!(t.contains("passt in keine Breite bis 64 Bit"), "{t}");
        assert!(t.contains("0x10000000000000000"), "{t}");
        let t = lit("-9223372036854775809");
        assert!(t.contains("passt in keine Breite"), "{t}");
        let huge = "9".repeat(60);
        assert!(lit(&huge).contains("zu groß"));
        assert!(lit(&format!("0x{}", "f".repeat(40))).contains("zu groß"));
        assert!(lit(&format!("-{huge}")).contains("zu groß"));
    }

    #[test]
    fn control_chars_at_the_caret_are_named() {
        let at = |t: &str, p: usize| inspect(&Rope::from_str(t), p, p).map(|i| (i.title, i.lines.join("\n")));
        let (t, l) = at("x\u{1b}[H", 1).unwrap();
        assert_eq!(t, "U+001B ESC (Escape)");
        assert!(l.contains("dezimal 27, hex 0x1B, oktal 033"), "{l}");
        assert!(l.contains("'\\e' (gcc), '\\x1b' oder '\\033'"), "{l}");
        assert!(l.contains("cat -v zeigt ^[") && l.contains("als ⎋ gezeigt"), "{l}");
        assert_eq!(at("\u{0}", 0).unwrap().0, "U+0000 NUL (Nullzeichen)");
        assert!(at("\u{0}", 0).unwrap().1.contains("cat -v zeigt ^@"));
        assert_eq!(at("a\u{7f}", 2).unwrap().0, "U+007F DEL (Löschen)", "right after it");
        assert!(at("\u{7f}", 0).unwrap().1.contains("^?"));
        assert_eq!(at("\u{1f}", 0).unwrap().0, "U+001F US (Einheitentrenner)");
        assert_eq!(at("\r", 0).unwrap().0, "U+000D CR (Wagenrücklauf)");
        assert!(at("\u{85}", 0).unwrap().1.contains("UTF-8 C2 85"));
        // Tab and line break are no such chars; a literal right after one is the literal's.
        assert!(at("\tx", 0).is_none() && at("\n", 0).is_none());
        assert!(at("\u{1b}27", 1).unwrap().0.contains("27"));
        assert!(!at("\u{1b}27", 1).unwrap().0.contains("ESC"));
        // A number ending at the caret wins over the control char at the caret.
        assert_eq!(at("x = 27\u{1}", 6).unwrap().0, "27");
        assert_eq!(at("x = \u{1}", 4).unwrap().0, "U+0001 SOH (Kopfanfang)");
    }

    #[test]
    fn char_literals() {
        let t = lit("'A'");
        assert!(t.starts_with("Zeichen   'A'  ASCII 65\ndezimal   65"), "{t}");
        for (s, v) in [("'\\n'", 10), ("'\\0'", 0), ("'\\x41'", 65), ("'\\101'", 65), ("'\\''", 39), ("'\\\\'", 92)] {
            assert!(lit(s).contains(&format!("dezimal   {v}\n")), "{s}");
        }
        assert!(lit("'ä'").contains("U+00E4, UTF-8 C3 A4"));
        assert!(lit("'ä'").contains("0xC3A4 = 50084"), "gcc's value of the multi-char constant: {}", lit("'ä'"));
        for bad in ["'ab'", "''", "'\\q'", "'\\x'", "'\\777'", "'''"] {
            assert!(literal(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn floats_show_both_layouts_and_the_stored_value() {
        let t = lit("0.1f");
        assert!(t.starts_with("Typ       float (Suffix f)"), "{t}");
        assert!(t.contains("float  (32 Bit)  0x3DCCCCCD"), "{t}");
        assert!(t.contains("Exponent    0111 1011 = 123 − 127 = -4"), "{t}");
        assert!(t.contains("Mantisse    100 1100 1100 1100 1100 1101"), "{t}");
        assert!(t.contains("Wert        +1.600000023841858 · 2^-4"), "{t}");
        assert!(t.contains("gespeichert 0.100000001490116119384765625"), "{t}");
        assert!(t.contains("Bytes LE    CD CC CC 3D"), "{t}");
        assert!(t.contains("double (64 Bit)  0x3FB999999999999A"), "{t}");
        assert!(t.contains("gespeichert 0.1000000000000000055511151231257827021181583404541015625"), "{t}");
        let t = lit("1.5");
        assert!(t.starts_with("Typ       double"), "{t}");
        assert!(t.contains("0x3FF8000000000000") && t.contains("0x3FC00000"), "{t}");
        assert!(lit("1e-3").contains("0x3F50624DD2F1A9FC"));
        assert!(lit(".5").contains("0x3FE0000000000000"));
        assert!(lit("0x1p3").contains("0x4020000000000000"));
        assert!(lit("0x1.8p1f").contains("float  (32 Bit)  0x40400000"));
        assert!(lit("-2.0").contains("Vorzeichen  1"));
        assert!(lit("1e400").contains("unendlich"));
        assert!(lit("1e-310").contains("subnormal"));
        assert!(lit("4.9e-324").contains("≈"), "{}", lit("4.9e-324"));
        assert!(lit("1e300").contains("double (64 Bit)"));
        for bad in ["1e", "e5", "1.2.3f", "0x1.8", "1ef"] {
            assert!(literal(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn ipv4_and_subnets() {
        let t = lit("192.168.20.254");
        assert!(t.contains("hex       C0.A8.14.FE  (0xC0A814FE)"), "{t}");
        assert!(t.contains("dezimal   3232240894"), "{t}");
        assert!(t.contains("binär     11000000.10101000.00010100.11111110"), "{t}");
        assert!(lit("192.168.20.254₂₅₆").contains("C0.A8.14.FE"));
        let t = lit("192.168.192.0/25");
        assert!(t.contains("Netzmaske 255.255.255.128"), "{t}");
        assert!(t.contains("Broadcast 192.168.192.127"), "{t}");
        assert!(t.contains("192.168.192.1 – 192.168.192.126 (126 Hosts von 128 Adressen)"), "{t}");
        assert!(lit("255.255.240.0").contains("Netzmaske = /20"));
        assert!(lit("255.0.255.0").contains("keine gültige Netzmaske"));
        assert!(lit("10.0.0.1/32").contains("1 Adresse"));
        assert!(lit("10.0.0.0/31").contains("2 Adressen"));
        assert!(lit("10.1.2.3/0").contains("Broadcast 255.255.255.255"));
        for bad in ["256.1.1.1", "1.2.3.4/33", "1..2.3", "1.2.3.4/", "1.2.3.4.5"] {
            assert!(literal(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn caret_finds_the_literal_around_it() {
        let line = "uint32_t a = 1819042120; x = -1; y = a-1; f(0x1p-3, 1e-3f);";
        let title = |col: usize| at(line, col).map(|i| i.title);
        let p = |s: &str| line.find(s).unwrap();
        assert_eq!(title(p("1819")), Some("1819042120".into()));
        assert_eq!(title(p("1819") + 10), Some("1819042120".into()), "caret right after it");
        assert_eq!(title(p("-1;")), Some("-1".into()));
        assert_eq!(title(p("-1;") + 1), Some("-1".into()));
        assert_eq!(title(p("a-1") + 2), Some("1".into()), "binary minus stays out");
        assert_eq!(title(p("0x1p")), Some("0x1p-3".into()));
        assert_eq!(title(p("1e-3f") + 3), Some("1e-3f".into()));
        assert_eq!(title(p("uint32")), None);
        assert_eq!(title(p("uint32") + 5), None, "digits in a name are no number");
        assert_eq!(title(p(" a =") + 1), None);
    }

    #[test]
    fn caret_on_chars_ips_and_prose() {
        let title = |line: &str, needle: &str, off: usize| at(line, line.find(needle).unwrap() + off).map(|i| i.title);
        assert_eq!(title("c = '\\n';", "'", 2), Some("'\\n'".into()));
        assert_eq!(title("c = 'A';", "'", 0), Some("'A'".into()));
        assert_eq!(title("x = 1'000;", "1'", 3), Some("1'000".into()));
        assert_eq!(title("Netz 192.168.192.0/25.", "192", 4), Some("192.168.192.0/25".into()));
        assert_eq!(title("Die Antwort ist 42.", "42", 1), Some("42".into()));
        assert_eq!(title("Maske 255.255.240.0 ist /20", "255", 0), Some("255.255.240.0".into()));
        assert_eq!(title("17₈ = 15", "17", 0), Some("17₈".into()));
        assert_eq!(title("xxd: 44696573206973742065696e", "4469", 2), Some("44696573206973742065696e".into()));
        assert!(text(&at("xxd: 44696573206973742065696e", 8).unwrap()).contains("„Dies ist ein“"));
        assert_eq!(title("gcc -m32 x.c", "32", 0), None);
        assert_eq!(title("echo 09:30", "09", 0), None);
    }

    #[test]
    fn long_lines_cut_the_window_safely() {
        let long = format!("{} 42 {}", "x".repeat(100_000), "y".repeat(100_000));
        let at42 = 100_001;
        assert_eq!(at(&long, at42).map(|i| i.title), Some("42".into()));
        // A literal longer than the window would be cut: no wrong value, nothing.
        let digits = "1".repeat(1000);
        assert_eq!(at(&digits, 500), None);
        let multi = "a = 1;\nb = 0x10;\n";
        assert_eq!(at(multi, multi.find("0x10").unwrap()).map(|i| i.title), Some("0x10".into()));
        assert_eq!(at(multi, multi.len()), None);
        assert_eq!(at("", 0), None);
        assert_eq!(at("42", 99).map(|i| i.title), Some("42".into()), "past the end: clamped");
    }

    #[test]
    fn selections() {
        let sel = |s: &str| text(&selection(s).unwrap());
        let t = sel("44696573206973742065696e20546573742e0a");
        assert!(t.contains("Bytes     19") && t.contains("„Dies ist ein Test.\\n“"), "{t}");
        assert!(t.contains("big-endian     0x4469657320697374"), "{t}");
        assert!(sel("44 69 65 73").contains("„Dies“"));
        assert!(sel("\\x48\\x61\\x6c\\x6c").contains("„Hall“"));
        assert!(sel("0x48 0x61").contains("„Ha“"));
        // Groups of odd length are values, not a hexdump: no nibbles across a gap.
        assert!(sel("72 101 108 108 111").contains("„Hello“"), "{}", sel("72 101 108 108 111"));
        assert!(sel("0x1 0x2").contains("01 02"), "{}", sel("0x1 0x2"));
        let t = sel("25928, 27756, 11375, 30496, 29295, 25708, 33");
        assert!(t.contains("je 16 Bit") && t.contains("„Hello, world!\\0“"), "{t}");
        assert!(sel("{ 72, 105 }").contains("„Hi“"));
        assert!(sel("0010 0000₂").starts_with("dezimal   32"));
        assert!(sel(" 1819042120 ").contains("„Hall“"));
        let t = sel("Hello, world!\n");
        assert!(t.contains("14 Zeichen, 14 Bytes"), "{t}");
        assert!(t.contains("00000000: 48 65 6c 6c 6f 2c 20 77 6f 72 6c 64 21 0a"), "{t}");
        assert!(sel("äb").contains("2 Zeichen, 3 Bytes"));
        assert!(selection("   ").is_none());
        let big = "ab".repeat(10_000);
        assert!(sel(&big).contains("gekürzt"));
        let r = Rope::from_str(&"x".repeat(50_000));
        let i = inspect(&r, 0, 50_000).unwrap();
        assert!(text(&i).contains("gekürzt"));
        assert!(i.title.ends_with('…'));
    }

    /// Deterministic random strings from literal-ish characters: no input panics.
    #[test]
    fn random_input_never_panics() {
        let alphabet: Vec<char> = "0123456789abcdefxXpPeE.'_-+/uUlLfF₀₁₂₃₄₅₆₈\\ ,{};\n\tä€".chars().collect();
        let mut seed: u64 = 0x2545_F491_4F6C_DD1D;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for _ in 0..20_000 {
            let len = (next() % 40) as usize;
            let s: String = (0..len).map(|_| alphabet[(next() % alphabet.len() as u64) as usize]).collect();
            let _ = literal(&s);
            let _ = selection(&s);
            let r = Rope::from_str(&s);
            let n = r.len_chars();
            let col = if n == 0 { 0 } else { (next() as usize) % (n + 1) };
            let _ = inspect(&r, col, col);
            let _ = inspect(&r, 0, n);
        }
    }

    /// Review doc B1: gcc rounds a hex float to float from its exact value (sticky bits beyond
    /// 64 bits included), not via double. Expected bits printed by gcc 16 on x86_64.
    #[test]
    fn hex_floats_round_like_gcc() {
        for (s, bits) in [
            ("0x1.0000010000000001p0f", "0x3F800001"),
            ("0x1.000001p0f", "0x3F800000"),
            ("0x1.000003p0f", "0x3F800002"),
            ("0x1p-149f", "0x00000001"),
            ("0x1p-150f", "0x00000000"),
            ("0x1.000001p-150f", "0x00000001"),
            ("0x1.fffffep127f", "0x7F7FFFFF"),
            ("0x1.ffffffp127f", "0x7F800000"),
            ("0x123456789abcdef01p0f", "0x5F91A2B4"),
        ] {
            let t = lit(s);
            assert!(t.contains(&format!("float  (32 Bit)  {bits}")), "{s}: {t}");
        }
        for (s, bits) in [
            ("0x1.fffffffffffff8p0", "0x4000000000000000"),
            ("0x1.00000000000008000000000000001p0", "0x3FF0000000000001"),
            ("0x1p-1075", "0x0000000000000000"),
            ("0x1.0000000000001p-1075", "0x0000000000000001"),
            ("0x0.000000000000000000001p0", "0x3AB0000000000000"),
        ] {
            let t = lit(s);
            assert!(t.contains(&format!("double (64 Bit)  {bits}")), "{s}: {t}");
        }
    }

    /// Review doc B2: `'\xff'` is no ASCII; in C on gcc/x86 (char signed) it is -1.
    #[test]
    fn char_escapes_above_127_show_the_c_value() {
        let in_c = |t: &str| t.lines().find(|l| l.starts_with("in C")).unwrap_or_default().to_string();
        for s in ["'\\xff'", "'\\377'"] {
            let t = lit(s);
            assert!(!t.contains("ASCII 255") && t.contains("kein ASCII"), "{t}");
            assert!(in_c(&t).contains("= -1"), "{t}");
        }
        assert!(in_c(&lit("'\\x80'")).contains("= -128"));
        // `'ä'` is `'ä'`: the code point and gcc's multi-char value.
        let t = lit("'\\u00e4'");
        assert!(t.contains("U+00E4, UTF-8 C3 A4") && in_c(&t).contains("= 50084"), "{t}");
        assert!(lit("'\\U0001F600'").contains("U+1F600"));
        assert!(literal("'\\ud800'").is_none(), "a surrogate is no char");
        // ASCII escapes stay as they were.
        assert!(lit("'\\n'").contains("ASCII 10") && in_c(&lit("'\\n'")).is_empty());
    }

    /// Review doc K1: a minus after a name, `)` or `]` is a subtraction.
    #[test]
    fn a_minus_after_a_name_is_a_subtraction() {
        let title = |line: &str, needle: &str, off: usize| at(line, line.find(needle).unwrap() + off).map(|i| i.title);
        assert_eq!(title("y = a -1;", "1", 0), Some("1".into()));
        assert_eq!(title("y = f(x) -1;", "1", 0), Some("1".into()));
        for line in [
            "x = -1;",
            "f(-1)",
            "f(a, -1)",
            "a[-1]",
            "{-1}",
            "return -1;",
            "-1",
            "  -1",
            "x += -1",
            "case -1:",
            "x ? -1 : 2",
            "n - -1",
        ] {
            assert_eq!(title(line, "-1", 1), Some("-1".into()), "{line}");
        }
    }

    /// Review doc K2: `72 65 76 76` may be ASCII codes from a table: both readings, labelled.
    #[test]
    fn decimal_groups_are_read_both_ways() {
        let t = text(&selection("72 65 76 76").unwrap());
        assert!(t.contains("hex gelesen") && t.contains("„revv“"), "{t}");
        assert!(t.contains("dezimal gelesen") && t.contains("„HALL“"), "{t}");
        assert!(!text(&selection("4a 41").unwrap()).contains("dezimal gelesen"));
    }

    /// Review doc K3: every invalid UTF-8 byte is one `.`, none merged.
    #[test]
    fn invalid_utf8_bytes_are_one_dot_each() {
        let t = text(&selection("e2 82 41").unwrap());
        assert!(t.contains("„..A“"), "{t}");
        let t = text(&selection("41 c3 a4 ff 42").unwrap());
        assert!(t.contains("„Aä.B“"), "{t}");
    }

    /// Review doc K4: a hex string starting with a letter, at least 8 digits, one of them a digit.
    #[test]
    fn a_hex_string_that_starts_with_a_letter() {
        let line = "key cafe1234 x";
        let i = at(line, 6).expect("cafe1234");
        assert_eq!(i.title, "cafe1234");
        assert!(text(&i).contains("big-endian     0xCAFE1234"), "{}", text(&i));
        assert_eq!(at("deadbeef", 2), None, "no digit: a word");
        assert_eq!(at("x abc123 y", 4), None, "too short");
        assert_eq!(at("x cafe12345 y", 4), None, "odd count: no bytes");
    }

    /// Review doc K5: the digits beyond the shown 4096 bytes are checked too; a list too long to
    /// read says so.
    #[test]
    fn a_long_hex_string_is_checked_to_the_end_and_a_long_list_says_why() {
        let bad = format!("{}zz", "ab".repeat(5000));
        let t = text(&selection(&bad).unwrap());
        assert!(t.starts_with("Text "), "{}", t.chars().take(80).collect::<String>());
        assert!(text(&selection(&"ab".repeat(5000)).unwrap()).contains("hex gelesen"));
        let many = (0..600).map(|i| (i % 100).to_string()).collect::<Vec<_>>().join(", ");
        let t = text(&selection(&many).unwrap());
        assert!(t.contains("mehr als 512 Werte"), "{}", t.chars().take(200).collect::<String>());
    }

    /// Review doc K6: `010.1.1.1` is 8.1.1.1 for inet_aton; `0.0.0.0` as a mask is /0.
    #[test]
    fn ipv4_with_a_leading_zero_and_the_zero_mask() {
        let t = lit("010.1.1.1");
        assert!(t.contains("oktal") && t.contains("010 = 8"), "{t}");
        assert!(lit("08.1.1.1").contains("08 ungültig"));
        assert!(!lit("10.1.1.1").contains("oktal"));
        assert!(lit("0.0.0.0").contains("Netzmaske = /0"), "{}", lit("0.0.0.0"));
    }

    #[test]
    fn four_byte_chars_show_gccs_signed_int() {
        // Review round 2: UTF-8 F0 9F 98 80 shifted into an int is negative with gcc.
        let in_c = |t: &str| t.lines().find(|l| l.starts_with("in C")).unwrap_or_default().to_string();
        for s in ["'😀'", "'\\U0001F600'"] {
            let t = lit(s);
            assert!(in_c(&t).contains("0xF09F9880 = -257976192"), "{t}");
        }
        assert!(in_c(&lit("'ä'")).contains("0xC3A4 = 50084"));
    }
}
