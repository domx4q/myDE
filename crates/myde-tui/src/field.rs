//! Single-line text input for dialogs.

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TextField {
    pub text: String,
    /// Cursor as char index.
    pub cursor: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldKey {
    Left,
    Right,
    Home,
    End,
    Backspace,
    Delete,
    WordBackspace,
    Char(char),
}

impl TextField {
    pub fn new(text: &str) -> Self {
        Self { text: text.into(), cursor: text.chars().count() }
    }

    fn byte(&self, ci: usize) -> usize {
        self.text.char_indices().nth(ci).map_or(self.text.len(), |(b, _)| b)
    }

    /// Applies a key; returns true when the text changed.
    pub fn apply(&mut self, k: FieldKey) -> bool {
        let n = self.text.chars().count();
        match k {
            FieldKey::Left => self.cursor = self.cursor.saturating_sub(1),
            FieldKey::Right => self.cursor = (self.cursor + 1).min(n),
            FieldKey::Home => self.cursor = 0,
            FieldKey::End => self.cursor = n,
            FieldKey::Backspace => {
                if self.cursor == 0 {
                    return false;
                }
                let b = self.byte(self.cursor - 1);
                self.text.remove(b);
                self.cursor -= 1;
                return true;
            }
            FieldKey::Delete => {
                if self.cursor >= n {
                    return false;
                }
                let b = self.byte(self.cursor);
                self.text.remove(b);
                return true;
            }
            FieldKey::WordBackspace => {
                let chars: Vec<char> = self.text.chars().collect();
                let mut p = self.cursor;
                while p > 0 && chars[p - 1] == ' ' {
                    p -= 1;
                }
                while p > 0 && chars[p - 1] != ' ' {
                    p -= 1;
                }
                if p == self.cursor {
                    return false;
                }
                let (a, b) = (self.byte(p), self.byte(self.cursor));
                self.text.replace_range(a..b, "");
                self.cursor = p;
                return true;
            }
            FieldKey::Char(c) => {
                let b = self.byte(self.cursor);
                self.text.insert(b, c);
                self.cursor += 1;
                return true;
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editing() {
        let mut f = TextField::new("äb");
        assert!(f.apply(FieldKey::Char('c')));
        assert_eq!((f.text.as_str(), f.cursor), ("äbc", 3));
        f.apply(FieldKey::Home);
        assert!(!f.apply(FieldKey::Backspace));
        assert!(f.apply(FieldKey::Delete));
        assert_eq!(f.text, "bc");
        f.apply(FieldKey::End);
        f.apply(FieldKey::Char(' '));
        f.apply(FieldKey::Char('x'));
        assert!(f.apply(FieldKey::WordBackspace));
        assert_eq!(f.text, "bc ");
    }
}
