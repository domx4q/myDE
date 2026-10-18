//! Converts crossterm key events into keymap keystrokes and typed text.

use crate::field::FieldKey;
use myde_keymap::{Key, KeyStroke, Mods};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

fn mods_of(m: KeyModifiers) -> Mods {
    let mut r = Mods::NONE;
    if m.contains(KeyModifiers::CONTROL) {
        r = r.with(Mods::CTRL);
    }
    if m.contains(KeyModifiers::SHIFT) {
        r = r.with(Mods::SHIFT);
    }
    if m.contains(KeyModifiers::ALT) {
        r = r.with(Mods::ALT);
    }
    if m.intersects(KeyModifiers::SUPER | KeyModifiers::META) {
        r = r.with(Mods::META);
    }
    r
}

/// Keymap candidates for one key event, most specific first.
pub fn candidates(ev: &KeyEvent) -> Vec<KeyStroke> {
    let mods = mods_of(ev.modifiers);
    let key = match ev.code {
        KeyCode::Char(' ') => Key::Space,
        KeyCode::Char(c) if c.is_alphabetic() => {
            let m = if c.is_uppercase() { mods.with(Mods::SHIFT) } else { mods };
            return vec![KeyStroke::new(m, Key::Char(c.to_lowercase().next().unwrap_or(c)))];
        }
        KeyCode::Char(c) => {
            let ks = KeyStroke::new(mods, Key::Char(c));
            // Shifted symbols (e.g. Ctrl+Shift+7 = Ctrl+/ on German layouts) also try without Shift.
            return if mods.contains(Mods::SHIFT) {
                vec![ks, KeyStroke::new(mods.without(Mods::SHIFT), Key::Char(c))]
            } else {
                vec![ks]
            };
        }
        KeyCode::BackTab => return vec![KeyStroke::new(mods.with(Mods::SHIFT), Key::Tab)],
        KeyCode::F(n) => Key::F(n),
        KeyCode::Enter => Key::Enter,
        KeyCode::Tab => Key::Tab,
        KeyCode::Backspace => Key::Backspace,
        KeyCode::Delete => Key::Delete,
        KeyCode::Insert => Key::Insert,
        KeyCode::Home => Key::Home,
        KeyCode::End => Key::End,
        KeyCode::PageUp => Key::PageUp,
        KeyCode::PageDown => Key::PageDown,
        KeyCode::Up => Key::Up,
        KeyCode::Down => Key::Down,
        KeyCode::Left => Key::Left,
        KeyCode::Right => Key::Right,
        KeyCode::Esc => Key::Escape,
        KeyCode::Menu => Key::Menu,
        _ => return Vec::new(),
    };
    vec![KeyStroke::new(mods, key)]
}

/// Text produced by a key press; AltGr (reported as Ctrl+Alt) symbols count as text. Control
/// chars never do (a malformed key sequence like `ESC [ 0 u` must not put a NUL into the text).
pub fn typed_char(ev: &KeyEvent) -> Option<char> {
    let KeyCode::Char(c) = ev.code else { return None };
    if c.is_control() {
        return None;
    }
    let ctrl = ev.modifiers.contains(KeyModifiers::CONTROL);
    let alt = ev.modifiers.contains(KeyModifiers::ALT);
    if (!ctrl && !alt) || (ctrl && alt && !c.is_ascii_alphanumeric()) { Some(c) } else { None }
}

pub fn field_key(ev: &KeyEvent) -> Option<FieldKey> {
    let ctrl = ev.modifiers.contains(KeyModifiers::CONTROL);
    Some(match ev.code {
        KeyCode::Left => FieldKey::Left,
        KeyCode::Right => FieldKey::Right,
        KeyCode::Home => FieldKey::Home,
        KeyCode::End => FieldKey::End,
        KeyCode::Backspace if ctrl => FieldKey::WordBackspace,
        KeyCode::Backspace => FieldKey::Backspace,
        KeyCode::Delete => FieldKey::Delete,
        _ => FieldKey::Char(typed_char(ev)?),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers as M};

    fn ev(code: KeyCode, m: M) -> KeyEvent {
        KeyEvent::new(code, m)
    }

    #[test]
    fn candidates_normalize() {
        let cs = Mods::CTRL.with(Mods::SHIFT);
        assert_eq!(
            candidates(&ev(KeyCode::Char('N'), M::CONTROL | M::SHIFT)),
            vec![KeyStroke::new(cs, Key::Char('n'))]
        );
        assert_eq!(candidates(&ev(KeyCode::Char('N'), M::CONTROL)), vec![KeyStroke::new(cs, Key::Char('n'))]);
        assert_eq!(candidates(&ev(KeyCode::Char('d'), M::CONTROL)), vec![KeyStroke::new(Mods::CTRL, Key::Char('d'))]);
        assert_eq!(
            candidates(&ev(KeyCode::Char('/'), M::CONTROL | M::SHIFT)),
            vec![KeyStroke::new(cs, Key::Char('/')), KeyStroke::new(Mods::CTRL, Key::Char('/'))]
        );
        assert_eq!(candidates(&ev(KeyCode::Char(' '), M::CONTROL)), vec![KeyStroke::new(Mods::CTRL, Key::Space)]);
        assert_eq!(candidates(&ev(KeyCode::BackTab, M::SHIFT)), vec![KeyStroke::new(Mods::SHIFT, Key::Tab)]);
        assert_eq!(
            candidates(&ev(KeyCode::Up, M::ALT | M::SHIFT)),
            vec![KeyStroke::new(Mods::ALT.with(Mods::SHIFT), Key::Up)]
        );
    }

    #[test]
    fn typed_chars() {
        assert_eq!(typed_char(&ev(KeyCode::Char('a'), M::NONE)), Some('a'));
        assert_eq!(typed_char(&ev(KeyCode::Char('A'), M::SHIFT)), Some('A'));
        assert_eq!(typed_char(&ev(KeyCode::Char('a'), M::CONTROL)), None);
        assert_eq!(typed_char(&ev(KeyCode::Char('@'), M::CONTROL | M::ALT)), Some('@'));
        assert_eq!(typed_char(&ev(KeyCode::Enter, M::NONE)), None);
        for c in ['\0', '\u{1b}', '\u{7f}', '\u{9b}', '\t'] {
            assert_eq!(typed_char(&ev(KeyCode::Char(c), M::NONE)), None, "{c:?}");
            assert_eq!(field_key(&ev(KeyCode::Char(c), M::NONE)), None);
        }
    }
}
