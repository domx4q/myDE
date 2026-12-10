//! Keys for programs on a pseudo terminal, encoded like xterm.

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

/// Bytes a terminal sends for `k`; `app_cursor`: the program switched the cursor keys to
/// `ESC O A`. Unknown keys give nothing.
pub fn encode(k: &KeyEvent, app_cursor: bool) -> Vec<u8> {
    let m = k.modifiers;
    let (shift, alt, ctrl) =
        (m.contains(KeyModifiers::SHIFT), m.contains(KeyModifiers::ALT), m.contains(KeyModifiers::CONTROL));
    let param = 1 + u8::from(shift) + 2 * u8::from(alt) + 4 * u8::from(ctrl);
    let cursor = |end: char| -> Vec<u8> {
        if param > 1 {
            format!("\x1b[1;{param}{end}")
        } else if app_cursor {
            format!("\x1bO{end}")
        } else {
            format!("\x1b[{end}")
        }
        .into_bytes()
    };
    let tilde =
        |n: u8| -> Vec<u8> { if param > 1 { format!("\x1b[{n};{param}~") } else { format!("\x1b[{n}~") }.into_bytes() };
    let mut out = match k.code {
        // AltGr arrives as Ctrl+Alt: the symbol is text.
        KeyCode::Char(c) if ctrl && alt && !c.is_ascii_alphanumeric() => return c.to_string().into_bytes(),
        KeyCode::Char(c) if ctrl => match ctrl_byte(c) {
            Some(b) => vec![b],
            None => return Vec::new(),
        },
        KeyCode::Char(c) => c.to_string().into_bytes(),
        KeyCode::Enter => vec![b'\r'],
        KeyCode::Tab => vec![b'\t'],
        KeyCode::Backspace => vec![0x7f],
        KeyCode::Esc => vec![0x1b],
        KeyCode::BackTab => return b"\x1b[Z".to_vec(),
        KeyCode::Up => return cursor('A'),
        KeyCode::Down => return cursor('B'),
        KeyCode::Right => return cursor('C'),
        KeyCode::Left => return cursor('D'),
        KeyCode::Home => return cursor('H'),
        KeyCode::End => return cursor('F'),
        KeyCode::Insert => return tilde(2),
        KeyCode::Delete => return tilde(3),
        KeyCode::PageUp => return tilde(5),
        KeyCode::PageDown => return tilde(6),
        KeyCode::F(n @ 1..=4) => {
            let end = ['P', 'Q', 'R', 'S'][usize::from(n - 1)];
            return if param > 1 { format!("\x1b[1;{param}{end}") } else { format!("\x1bO{end}") }.into_bytes();
        }
        KeyCode::F(n @ 5..=12) => return tilde([15, 17, 18, 19, 20, 21, 23, 24][usize::from(n - 5)]),
        _ => return Vec::new(),
    };
    if alt {
        out.insert(0, 0x1b);
    }
    out
}

fn ctrl_byte(c: char) -> Option<u8> {
    match c.to_ascii_lowercase() {
        c @ 'a'..='z' => Some(c as u8 - b'a' + 1),
        '@' | ' ' | '2' => Some(0),
        '[' | '3' => Some(0x1b),
        '\\' | '4' => Some(0x1c),
        ']' | '5' => Some(0x1d),
        '^' | '6' => Some(0x1e),
        '_' | '-' | '/' | '7' => Some(0x1f),
        '?' | '8' => Some(0x7f),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::crossterm::event::{KeyCode as C, KeyEvent, KeyModifiers as M};

    fn e(code: C, m: M) -> Vec<u8> {
        encode(&KeyEvent::new(code, m), false)
    }

    #[test]
    fn text_control_and_alt() {
        assert_eq!(e(C::Char('ä'), M::NONE), "ä".as_bytes());
        assert_eq!(e(C::Char('A'), M::SHIFT), b"A");
        assert_eq!(e(C::Char('c'), M::CONTROL), [3]);
        assert_eq!(e(C::Char('D'), M::CONTROL | M::SHIFT), [4]);
        assert_eq!(e(C::Char('['), M::CONTROL), [0x1b]);
        assert_eq!(e(C::Char('/'), M::CONTROL), [0x1f], "undo in readline and nano");
        assert_eq!(e(C::Char('b'), M::ALT), b"\x1bb");
        assert_eq!(e(C::Char('@'), M::CONTROL | M::ALT), b"@", "AltGr");
        assert_eq!(e(C::Enter, M::NONE), b"\r");
        assert_eq!(e(C::Backspace, M::NONE), [0x7f]);
        assert_eq!(e(C::Backspace, M::ALT), [0x1b, 0x7f]);
        assert_eq!(e(C::Esc, M::NONE), [0x1b]);
        assert_eq!(e(C::BackTab, M::SHIFT), b"\x1b[Z");
    }

    #[test]
    fn cursor_and_function_keys() {
        assert_eq!(e(C::Up, M::NONE), b"\x1b[A");
        assert_eq!(encode(&KeyEvent::new(C::Up, M::NONE), true), b"\x1bOA");
        assert_eq!(e(C::Right, M::CONTROL), b"\x1b[1;5C");
        assert_eq!(e(C::Home, M::NONE), b"\x1b[H");
        assert_eq!(e(C::Delete, M::NONE), b"\x1b[3~");
        assert_eq!(e(C::PageDown, M::SHIFT), b"\x1b[6;2~");
        assert_eq!(e(C::F(1), M::NONE), b"\x1bOP");
        assert_eq!(e(C::F(5), M::NONE), b"\x1b[15~");
        assert_eq!(e(C::F(12), M::NONE), b"\x1b[24~");
        assert!(e(C::F(13), M::NONE).is_empty());
    }

    #[test]
    fn every_key_encodes_without_panic() {
        let mods: Vec<M> = (0..64u8).map(M::from_bits_truncate).collect();
        let mut codes: Vec<C> = vec![
            C::Enter,
            C::Tab,
            C::BackTab,
            C::Backspace,
            C::Esc,
            C::Up,
            C::Down,
            C::Left,
            C::Right,
            C::Home,
            C::End,
            C::Insert,
            C::Delete,
            C::PageUp,
            C::PageDown,
            C::Null,
            C::CapsLock,
            C::Menu,
            C::KeypadBegin,
        ];
        codes.extend((0..=255u8).map(C::F));
        codes.extend((0..0x3000u32).chain([0xD7FF, 0xE000, 0xFFFF, 0x10FFFF]).filter_map(char::from_u32).map(C::Char));
        for code in codes {
            for &m in &mods {
                for app in [false, true] {
                    let k = KeyEvent::new(code, m);
                    let _ = (crate::input::candidates(&k), crate::input::typed_char(&k), crate::input::field_key(&k));
                    let out = encode(&k, app);
                    if let C::Char(c) = code {
                        if m.is_empty() {
                            assert_eq!(out, c.to_string().into_bytes());
                        }
                    }
                }
            }
        }
    }
}
