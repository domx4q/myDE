//! Keystrokes in Java `KeyStroke.getKeyStroke` notation as used by JetBrains keymaps.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default, PartialOrd, Ord)]
pub struct Mods(pub u8);

impl Mods {
    pub const NONE: Mods = Mods(0);
    pub const CTRL: Mods = Mods(1);
    pub const SHIFT: Mods = Mods(2);
    pub const ALT: Mods = Mods(4);
    pub const META: Mods = Mods(8);

    pub fn with(self, o: Mods) -> Mods {
        Mods(self.0 | o.0)
    }
    pub fn without(self, o: Mods) -> Mods {
        Mods(self.0 & !o.0)
    }
    pub fn contains(self, o: Mods) -> bool {
        self.0 & o.0 == o.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    Char(char),
    F(u8),
    Enter,
    Tab,
    Backspace,
    Delete,
    Insert,
    Home,
    End,
    PageUp,
    PageDown,
    Up,
    Down,
    Left,
    Right,
    Escape,
    Space,
    Menu,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct KeyStroke {
    pub mods: Mods,
    pub key: Key,
}

fn parse_key(tok: &str) -> Option<Key> {
    let up = tok.to_ascii_uppercase();
    Some(match up.as_str() {
        "ENTER" => Key::Enter,
        "TAB" => Key::Tab,
        "BACK_SPACE" => Key::Backspace,
        "DELETE" => Key::Delete,
        "INSERT" => Key::Insert,
        "HOME" => Key::Home,
        "END" => Key::End,
        "PAGE_UP" => Key::PageUp,
        "PAGE_DOWN" => Key::PageDown,
        "UP" | "KP_UP" => Key::Up,
        "DOWN" | "KP_DOWN" => Key::Down,
        "LEFT" | "KP_LEFT" => Key::Left,
        "RIGHT" | "KP_RIGHT" => Key::Right,
        "ESCAPE" => Key::Escape,
        "SPACE" => Key::Space,
        "CONTEXT_MENU" => Key::Menu,
        "SLASH" | "DIVIDE" => Key::Char('/'),
        "BACK_SLASH" => Key::Char('\\'),
        "MULTIPLY" | "ASTERISK" => Key::Char('*'),
        "ADD" | "PLUS" => Key::Char('+'),
        "SUBTRACT" | "MINUS" => Key::Char('-'),
        "EQUALS" => Key::Char('='),
        "PERIOD" | "DECIMAL" => Key::Char('.'),
        "COMMA" => Key::Char(','),
        "SEMICOLON" => Key::Char(';'),
        "QUOTE" => Key::Char('\''),
        "BACK_QUOTE" | "DEAD_GRAVE" => Key::Char('`'),
        "OPEN_BRACKET" => Key::Char('['),
        "CLOSE_BRACKET" => Key::Char(']'),
        "NUMBER_SIGN" => Key::Char('#'),
        "LESS" => Key::Char('<'),
        "GREATER" => Key::Char('>'),
        // Keys of German, French and other layouts.
        "CIRCUMFLEX" | "DEAD_CIRCUMFLEX" => Key::Char('^'),
        "DEAD_ACUTE" => Key::Char('´'),
        "DEAD_TILDE" => Key::Char('~'),
        "AMPERSAND" => Key::Char('&'),
        "AT" => Key::Char('@'),
        "COLON" => Key::Char(':'),
        "DOLLAR" => Key::Char('$'),
        "EXCLAMATION_MARK" => Key::Char('!'),
        "LEFT_PARENTHESIS" => Key::Char('('),
        "RIGHT_PARENTHESIS" => Key::Char(')'),
        "QUOTEDBL" => Key::Char('"'),
        "UNDERSCORE" => Key::Char('_'),
        "BRACELEFT" => Key::Char('{'),
        "BRACERIGHT" => Key::Char('}'),
        "EURO_SIGN" => Key::Char('€'),
        s if s.len() == 1 && s.chars().all(|c| c.is_ascii_alphanumeric()) => {
            Key::Char(s.chars().next()?.to_ascii_lowercase())
        }
        s if s.len() == 7 && s.starts_with("NUMPAD") => Key::Char(s.chars().last()?),
        s if s.starts_with('F') && s.len() > 1 => Key::F(s[1..].parse().ok()?),
        _ => return None,
    })
}

impl KeyStroke {
    pub fn new(mods: Mods, key: Key) -> Self {
        Self { mods, key }
    }

    pub fn parse_java(s: &str) -> Option<KeyStroke> {
        let mut mods = Mods::NONE;
        let mut key = None;
        for tok in s.split_whitespace() {
            match tok.to_ascii_lowercase().as_str() {
                "shift" => mods = mods.with(Mods::SHIFT),
                "control" | "ctrl" => mods = mods.with(Mods::CTRL),
                "alt" => mods = mods.with(Mods::ALT),
                "meta" => mods = mods.with(Mods::META),
                "pressed" | "released" | "typed" => {}
                _ => {
                    if key.is_some() {
                        return None;
                    }
                    key = Some(parse_key(tok)?);
                }
            }
        }
        Some(KeyStroke { mods, key: key? })
    }

    pub fn label(&self) -> String {
        let mut s = String::new();
        for (m, name) in [(Mods::CTRL, "Ctrl+"), (Mods::ALT, "Alt+"), (Mods::SHIFT, "Shift+"), (Mods::META, "Meta+")] {
            if self.mods.contains(m) {
                s.push_str(name);
            }
        }
        let key = match self.key {
            Key::Char(c) => c.to_uppercase().to_string(),
            Key::F(n) => format!("F{n}"),
            Key::Enter => "Enter".into(),
            Key::Tab => "Tab".into(),
            Key::Backspace => "Backspace".into(),
            Key::Delete => "Delete".into(),
            Key::Insert => "Insert".into(),
            Key::Home => "Home".into(),
            Key::End => "End".into(),
            Key::PageUp => "PgUp".into(),
            Key::PageDown => "PgDn".into(),
            Key::Up => "Up".into(),
            Key::Down => "Down".into(),
            Key::Left => "Left".into(),
            Key::Right => "Right".into(),
            Key::Escape => "Esc".into(),
            Key::Space => "Space".into(),
            Key::Menu => "Menu".into(),
        };
        s + &key
    }
}
