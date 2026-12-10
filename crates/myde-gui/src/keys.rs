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

/// The events of one key: what it typed when no shortcut modifier is held (dead keys and compose
/// give `^`, `^x`, `é` as text), else the key itself (`key_event`).
pub fn key_events(
    key: &Key,
    location: KeyLocation,
    state: ElementState,
    mods: ModifiersState,
    text: Option<&str>,
) -> Vec<KeyEvent> {
    let lone_modifier =
        matches!(key, Key::Named(NamedKey::Shift | NamedKey::Control | NamedKey::Alt | NamedKey::Super));
    if state == ElementState::Pressed && !lone_modifier && !mods.control_key() && !mods.alt_key() {
        if let Some(t) = text.filter(|t| !t.is_empty() && !t.chars().any(char::is_control)) {
            let m = modifiers(mods) & KeyModifiers::SHIFT;
            return t.chars().map(|c| event(KeyCode::Char(c), m, KeyEventKind::Press)).collect();
        }
    }
    key_event(key, location, state, mods, text).into_iter().collect()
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
            let mut c = s.chars().next()?;
            // Caps Lock changes the reported letter; for shortcuts only Shift decides its case.
            if (mods.control_key() || mods.alt_key()) && c.is_alphabetic() {
                let cased: Vec<char> =
                    if mods.shift_key() { c.to_uppercase().collect() } else { c.to_lowercase().collect() };
                if let [one] = cased[..] {
                    c = one;
                }
            }
            // AltGr sent as Ctrl+Alt types characters like @ { \ on many layouts. Alt alone is a
            // shortcut (Alt+/), although winit reports a text for it too.
            let altgr =
                mods.control_key() && mods.alt_key() && !c.is_alphanumeric() && text.is_some_and(|t| t.starts_with(c));
            let m = if altgr { m - KeyModifiers::ALT - KeyModifiers::CONTROL } else { m };
            return Some(event(KeyCode::Char(c), m, kind));
        }
        // With Alt or Ctrl a dead key (` ´ ^ on a German layout) is a shortcut, else it waits for a letter.
        Key::Dead(Some(c)) if mods.control_key() || mods.alt_key() => KeyCode::Char(*c),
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

/// The button a drag reports after `button` went `state`: only the left, right and middle button
/// drag, and releasing one button does not end the drag of another.
pub fn held_after(held: Option<MouseButton>, button: MouseButton, state: ElementState) -> Option<MouseButton> {
    match state {
        ElementState::Pressed if matches!(button, MouseButton::Left | MouseButton::Right | MouseButton::Middle) => {
            Some(button)
        }
        ElementState::Released if held == Some(button) => None,
        _ => held,
    }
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

/// Whole lines out of a fractional wheel delta; the remainder stays in `acc` for the next event
/// (touchpads and smooth wheels send many deltas below one line).
pub fn wheel_lines(acc: &mut f64, delta: f64) -> i32 {
    // A broken delta (NaN, infinite) would poison the remainder and stop the wheel for good.
    if !delta.is_finite() {
        return 0;
    }
    *acc += delta;
    // The tolerance keeps 10 × 0.3 from summing to 2.999…
    let whole = (*acc + acc.signum() * 1e-9).trunc();
    *acc -= whole;
    whole as i32
}

#[cfg(test)]
mod tests {
    use super::*;
    use winit::keyboard::SmolStr;

    #[test]
    fn only_drag_buttons_are_held() {
        let (p, r) = (ElementState::Pressed, ElementState::Released);
        assert_eq!(held_after(None, MouseButton::Back, p), None, "the side button does not drag");
        assert_eq!(held_after(None, MouseButton::Left, p), Some(MouseButton::Left));
        assert_eq!(held_after(Some(MouseButton::Left), MouseButton::Right, r), Some(MouseButton::Left));
        assert_eq!(held_after(Some(MouseButton::Left), MouseButton::Left, r), None);
    }

    #[test]
    fn small_wheel_deltas_add_up() {
        let mut acc = 0.0;
        let up: i32 = (0..10).map(|_| wheel_lines(&mut acc, 0.3)).sum();
        assert_eq!(up, 3);
        let down: i32 = (0..4).map(|_| wheel_lines(&mut acc, -0.3)).sum();
        assert_eq!(down, -1);
    }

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
        // German layout: AltGr+Q is @. AltGr itself is no Alt for winit; a remote desktop may send Ctrl+Alt.
        for mods in [ModifiersState::empty(), ModifiersState::CONTROL | ModifiersState::ALT] {
            let e = press(ch("@"), mods, Some("@")).unwrap();
            assert_eq!((e.code, e.modifiers), (KeyCode::Char('@'), KeyModifiers::NONE), "{mods:?}");
        }
        // A real Alt+letter shortcut stays one.
        let e = press(ch("z"), ModifiersState::ALT, Some("z")).unwrap();
        assert_eq!(e.modifiers, KeyModifiers::ALT);
    }

    fn all(key: Key, mods: ModifiersState, text: Option<&str>) -> Vec<(KeyCode, KeyModifiers)> {
        key_events(&key, KeyLocation::Standard, ElementState::Pressed, mods, text)
            .into_iter()
            .map(|e| (e.code, e.modifiers))
            .collect()
    }

    #[test]
    fn dead_keys_type_their_text() {
        // German layout: ^ then Space types ^; ^ then x types ^x; ` is Shift+´ then Space.
        assert_eq!(
            all(Key::Named(NamedKey::Space), ModifiersState::empty(), Some("^")),
            [(KeyCode::Char('^'), KeyModifiers::NONE)]
        );
        assert_eq!(
            all(ch("x"), ModifiersState::empty(), Some("^x")),
            [(KeyCode::Char('^'), KeyModifiers::NONE), (KeyCode::Char('x'), KeyModifiers::NONE)]
        );
        assert_eq!(
            all(Key::Named(NamedKey::Space), ModifiersState::SHIFT, Some("`")),
            [(KeyCode::Char('`'), KeyModifiers::SHIFT)]
        );
        // Control characters as text (Enter, Tab) stay named keys.
        assert_eq!(
            all(Key::Named(NamedKey::Enter), ModifiersState::empty(), Some("\r")),
            [(KeyCode::Enter, KeyModifiers::NONE)]
        );
    }

    #[test]
    fn caps_lock_does_not_turn_shortcuts_into_shift_shortcuts() {
        // Caps Lock on: winit reports Z for Ctrl+Z.
        let e = press(ch("Z"), ModifiersState::CONTROL, None).unwrap();
        assert_eq!((e.code, e.modifiers), (KeyCode::Char('z'), KeyModifiers::CONTROL));
        let e = press(ch("z"), ModifiersState::CONTROL | ModifiersState::SHIFT, None).unwrap();
        assert_eq!(e.code, KeyCode::Char('Z'), "Shift still counts");
        // Typing keeps the Caps Lock case.
        assert_eq!(press(ch("A"), ModifiersState::empty(), Some("A")).unwrap().code, KeyCode::Char('A'));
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

#[cfg(test)]
mod qa_tests {
    use super::*;

    /// A NaN or infinite delta (a confused driver) is dropped; the wheel keeps working.
    #[test]
    fn broken_wheel_deltas_do_not_stop_the_wheel() {
        let mut acc = 0.0;
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert_eq!(wheel_lines(&mut acc, bad), 0);
        }
        assert_eq!(wheel_lines(&mut acc, 1.0), 1);
        assert_eq!(wheel_lines(&mut acc, 1e12), i32::MAX, "a huge delta saturates");
        assert_eq!(wheel(i32::MAX, 0, 0, ModifiersState::empty()).len(), 10, "at most 10 lines per event");
    }
}

#[cfg(test)]
mod qa2_tests {
    use super::*;

    fn press(key: Key, mods: ModifiersState, text: Option<&str>) -> Vec<(KeyCode, KeyModifiers)> {
        key_events(&key, KeyLocation::Standard, ElementState::Pressed, mods, text)
            .into_iter()
            .map(|e| (e.code, e.modifiers))
            .collect()
    }

    /// Alt+/ (complete word) typed a slash: winit reports the text of the key also with Alt.
    #[test]
    fn alt_with_a_symbol_is_a_shortcut() {
        let alt = ModifiersState::ALT;
        let slash = Key::Character("/".into());
        assert_eq!(press(slash.clone(), alt, Some("/")), [(KeyCode::Char('/'), KeyModifiers::ALT)]);
        // German layout: / is Shift+7.
        let shift = alt | ModifiersState::SHIFT;
        assert_eq!(press(slash, shift, Some("/")), [(KeyCode::Char('/'), KeyModifiers::ALT | KeyModifiers::SHIFT)]);
    }

    /// Alt+` (Git menu) did nothing where ` is a dead key (German layout).
    #[test]
    fn a_dead_key_with_alt_or_ctrl_is_a_shortcut() {
        let dead = Key::Dead(Some('`'));
        assert_eq!(press(dead.clone(), ModifiersState::ALT, None), [(KeyCode::Char('`'), KeyModifiers::ALT)]);
        assert_eq!(press(dead.clone(), ModifiersState::CONTROL, None), [(KeyCode::Char('`'), KeyModifiers::CONTROL)]);
        // Alone it waits for the next letter.
        assert_eq!(press(dead, ModifiersState::empty(), None), []);
    }
}
