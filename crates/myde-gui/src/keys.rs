//! winit keyboard and mouse input as the crossterm events the app understands (Spec 11.3).

use ratatui::crossterm::event::{
    KeyCode, KeyEvent, KeyEventKind, KeyEventState, KeyModifiers, ModifierKeyCode, MouseButton as CtButton, MouseEvent,
    MouseEventKind,
};
use winit::event::{ElementState, MouseButton};
use winit::keyboard::{Key, KeyLocation, ModifiersState, NamedKey};

pub fn modifiers(m: ModifiersState) -> KeyModifiers {
    let mut k = KeyModifiers::NONE;
    if m.shift_key() {
        k |= KeyModifiers::SHIFT;
    }
    if m.control_key() {
        k |= KeyModifiers::CONTROL;
    }
    if m.alt_key() {
        k |= KeyModifiers::ALT;
    }
    if m.super_key() {
        k |= KeyModifiers::SUPER;
    }
    k
}

fn event(code: KeyCode, modifiers: KeyModifiers, kind: KeyEventKind) -> KeyEvent {
    KeyEvent { code, modifiers, kind, state: KeyEventState::NONE }
}

/// One key press or release; `text` is what the key typed (for AltGr characters). Lone modifier
/// keys report press and release (Double-Shift), other keys presses only.
pub fn key_event(
    key: &Key,
    location: KeyLocation,
    state: ElementState,
    mods: ModifiersState,
    text: Option<&str>,
) -> Option<KeyEvent> {
    let kind = if state == ElementState::Pressed { KeyEventKind::Press } else { KeyEventKind::Release };
    let right = location == KeyLocation::Right;
    let m = modifiers(mods);
    let modifier = |l, r| Some(event(KeyCode::Modifier(if right { r } else { l }), m, kind));
    if let Key::Named(n) = key {
        match n {
            NamedKey::Shift => return modifier(ModifierKeyCode::LeftShift, ModifierKeyCode::RightShift),
            NamedKey::Control => return modifier(ModifierKeyCode::LeftControl, ModifierKeyCode::RightControl),
            NamedKey::Alt => return modifier(ModifierKeyCode::LeftAlt, ModifierKeyCode::RightAlt),
            NamedKey::Super => return modifier(ModifierKeyCode::LeftSuper, ModifierKeyCode::RightSuper),
            _ => {}
        }
    }
    if state != ElementState::Pressed {
        return None;
    }
    let code = match key {
        Key::Character(s) => {
            let c = s.chars().next()?;
            // AltGr (reported as Alt or Ctrl+Alt) types characters like @ { \ on many layouts.
            let altgr = mods.alt_key() && !c.is_alphanumeric() && text.is_some_and(|t| t.starts_with(c));
            let m = if altgr { m - KeyModifiers::ALT - KeyModifiers::CONTROL } else { m };
            return Some(event(KeyCode::Char(c), m, kind));
        }
        Key::Named(n) => match n {
            NamedKey::Enter => KeyCode::Enter,
            NamedKey::Tab if mods.shift_key() => KeyCode::BackTab,
            NamedKey::Tab => KeyCode::Tab,
            NamedKey::Space => KeyCode::Char(' '),
            NamedKey::Backspace => KeyCode::Backspace,
            NamedKey::Escape => KeyCode::Esc,
            NamedKey::Delete => KeyCode::Delete,
            NamedKey::Insert => KeyCode::Insert,
            NamedKey::Home => KeyCode::Home,
            NamedKey::End => KeyCode::End,
            NamedKey::PageUp => KeyCode::PageUp,
            NamedKey::PageDown => KeyCode::PageDown,
            NamedKey::ArrowUp => KeyCode::Up,
            NamedKey::ArrowDown => KeyCode::Down,
            NamedKey::ArrowLeft => KeyCode::Left,
            NamedKey::ArrowRight => KeyCode::Right,
            NamedKey::ContextMenu => KeyCode::Menu,
            other => KeyCode::F(function_number(other)?),
        },
        _ => return None,
    };
    Some(event(code, m, kind))
}

fn function_number(k: &NamedKey) -> Option<u8> {
    const KEYS: [NamedKey; 24] = [
        NamedKey::F1,
        NamedKey::F2,
        NamedKey::F3,
        NamedKey::F4,
        NamedKey::F5,
        NamedKey::F6,
        NamedKey::F7,
        NamedKey::F8,
        NamedKey::F9,
        NamedKey::F10,
        NamedKey::F11,
        NamedKey::F12,
        NamedKey::F13,
        NamedKey::F14,
        NamedKey::F15,
        NamedKey::F16,
        NamedKey::F17,
        NamedKey::F18,
        NamedKey::F19,
        NamedKey::F20,
        NamedKey::F21,
        NamedKey::F22,
        NamedKey::F23,
        NamedKey::F24,
    ];
    KEYS.iter().position(|f| f == k).map(|i| i as u8 + 1)
}

/// A mouse button at cell (`col`, `row`).
pub fn mouse_button(
    button: MouseButton,
    state: ElementState,
    col: u16,
    row: u16,
    mods: ModifiersState,
) -> Option<MouseEvent> {
    let b = match button {
        MouseButton::Left => CtButton::Left,
        MouseButton::Right => CtButton::Right,
        MouseButton::Middle => CtButton::Middle,
        _ => return None,
    };
    let kind = if state == ElementState::Pressed { MouseEventKind::Down(b) } else { MouseEventKind::Up(b) };
    Some(MouseEvent { kind, column: col, row, modifiers: modifiers(mods) })
}

/// Pointer movement: a drag while a button is held, else a move.
pub fn mouse_move(held: Option<MouseButton>, col: u16, row: u16, mods: ModifiersState) -> MouseEvent {
    let kind = match held {
        Some(MouseButton::Right) => MouseEventKind::Drag(CtButton::Right),
        Some(MouseButton::Middle) => MouseEventKind::Drag(CtButton::Middle),
        Some(_) => MouseEventKind::Drag(CtButton::Left),
        None => MouseEventKind::Moved,
    };
    MouseEvent { kind, column: col, row, modifiers: modifiers(mods) }
}

/// The wheel: `lines` up (positive) or down.
pub fn wheel(lines: i32, col: u16, row: u16, mods: ModifiersState) -> Vec<MouseEvent> {
    let kind = if lines > 0 { MouseEventKind::ScrollUp } else { MouseEventKind::ScrollDown };
    (0..lines.unsigned_abs().min(10))
        .map(|_| MouseEvent { kind, column: col, row, modifiers: modifiers(mods) })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use winit::keyboard::SmolStr;

    fn press(key: Key, mods: ModifiersState, text: Option<&str>) -> Option<KeyEvent> {
        key_event(&key, KeyLocation::Standard, ElementState::Pressed, mods, text)
    }

    fn ch(s: &str) -> Key {
        Key::Character(SmolStr::new(s))
    }

    #[test]
    fn letters_and_shortcuts() {
        let e = press(ch("a"), ModifiersState::empty(), Some("a")).unwrap();
        assert_eq!((e.code, e.modifiers), (KeyCode::Char('a'), KeyModifiers::NONE));
        let e = press(ch("N"), ModifiersState::CONTROL | ModifiersState::SHIFT, None).unwrap();
        assert_eq!((e.code, e.modifiers), (KeyCode::Char('N'), KeyModifiers::CONTROL | KeyModifiers::SHIFT));
        let e = press(Key::Named(NamedKey::Space), ModifiersState::CONTROL, None).unwrap();
        assert_eq!(e.code, KeyCode::Char(' '));
    }

    #[test]
    fn altgr_characters_type() {
        // German layout: AltGr+Q is @; winit may report Alt (or Ctrl+Alt) with the typed text.
        for mods in [ModifiersState::ALT, ModifiersState::CONTROL | ModifiersState::ALT] {
            let e = press(ch("@"), mods, Some("@")).unwrap();
            assert_eq!((e.code, e.modifiers), (KeyCode::Char('@'), KeyModifiers::NONE), "{mods:?}");
        }
        // A real Alt+letter shortcut stays one.
        let e = press(ch("z"), ModifiersState::ALT, Some("z")).unwrap();
        assert_eq!(e.modifiers, KeyModifiers::ALT);
    }

    #[test]
    fn named_keys() {
        let e = press(Key::Named(NamedKey::Tab), ModifiersState::SHIFT, None).unwrap();
        assert_eq!((e.code, e.modifiers), (KeyCode::BackTab, KeyModifiers::SHIFT));
        let e = press(Key::Named(NamedKey::F12), ModifiersState::ALT, None).unwrap();
        assert_eq!((e.code, e.modifiers), (KeyCode::F(12), KeyModifiers::ALT));
        assert_eq!(press(Key::Named(NamedKey::Enter), ModifiersState::SHIFT, None).unwrap().code, KeyCode::Enter);
        assert_eq!(press(Key::Named(NamedKey::Escape), ModifiersState::empty(), None).unwrap().code, KeyCode::Esc);
        assert_eq!(press(Key::Named(NamedKey::ArrowLeft), ModifiersState::empty(), None).unwrap().code, KeyCode::Left);
    }

    #[test]
    fn lone_shift_is_reported_for_double_shift() {
        let e = press(Key::Named(NamedKey::Shift), ModifiersState::SHIFT, None).unwrap();
        assert_eq!((e.code, e.kind), (KeyCode::Modifier(ModifierKeyCode::LeftShift), KeyEventKind::Press));
        let r = key_event(
            &Key::Named(NamedKey::Shift),
            KeyLocation::Right,
            ElementState::Released,
            ModifiersState::empty(),
            None,
        )
        .unwrap();
        assert_eq!((r.code, r.kind), (KeyCode::Modifier(ModifierKeyCode::RightShift), KeyEventKind::Release));
        // Other keys report presses only.
        assert!(
            key_event(&ch("a"), KeyLocation::Standard, ElementState::Released, ModifiersState::empty(), None).is_none()
        );
    }

    #[test]
    fn mouse_buttons_at_cells() {
        let m = mouse_button(MouseButton::Left, ElementState::Pressed, 3, 4, ModifiersState::CONTROL).unwrap();
        assert_eq!(
            (m.kind, m.column, m.row, m.modifiers),
            (MouseEventKind::Down(CtButton::Left), 3, 4, KeyModifiers::CONTROL)
        );
        let m = mouse_button(MouseButton::Right, ElementState::Released, 0, 0, ModifiersState::empty()).unwrap();
        assert_eq!(m.kind, MouseEventKind::Up(CtButton::Right));
        assert!(mouse_button(MouseButton::Back, ElementState::Pressed, 0, 0, ModifiersState::empty()).is_none());
    }
}
