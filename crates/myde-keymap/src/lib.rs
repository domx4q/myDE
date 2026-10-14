//! JetBrains keymap support: parse layered keymap XML and look up shortcuts.

mod keystroke;
mod xml;

pub use keystroke::{Key, KeyStroke, Mods};
pub use xml::{Layer, parse_layer};

use std::collections::{HashMap, HashSet};

pub type Shortcut = (KeyStroke, Option<KeyStroke>);

const DEFAULT: &str =
    include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/reference/jetbrains-keymaps/$default.xml"));
const XWIN: &str =
    include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/reference/jetbrains-keymaps/Default for XWin.xml"));
const MYDE: &str = include_str!("../keymaps/myde.xml");

#[derive(Debug, PartialEq, Eq)]
pub enum Lookup {
    Actions(Vec<String>),
    Prefix,
    None,
}

#[derive(Debug, Default)]
pub struct Keymap {
    order: Vec<String>,
    shortcuts: HashMap<String, Vec<Shortcut>>,
    index: HashMap<Shortcut, Vec<usize>>,
    prefixes: HashSet<KeyStroke>,
}

impl Keymap {
    pub fn from_layers(layers: &[&str]) -> Result<Self, String> {
        let mut km = Keymap::default();
        for src in layers {
            for (id, sc) in parse_layer(src)?.actions {
                if !km.shortcuts.contains_key(&id) {
                    km.order.push(id.clone());
                }
                km.shortcuts.insert(id, sc);
            }
        }
        for (i, id) in km.order.iter().enumerate() {
            for sc in &km.shortcuts[id] {
                let v = km.index.entry(*sc).or_default();
                if !v.contains(&i) {
                    v.push(i);
                }
                if sc.1.is_some() {
                    km.prefixes.insert(sc.0);
                }
            }
        }
        Ok(km)
    }

    pub fn builtin() -> Self {
        Self::from_layers(&[DEFAULT, MYDE]).expect("built-in keymap is valid")
    }

    /// Built-in layers plus the user's JetBrains keymap. On error: built-in keymap and message.
    pub fn load(user_xml: Option<&str>) -> (Self, Option<String>) {
        let Some(user) = user_xml else { return (Self::builtin(), None) };
        let layer = match parse_layer(user) {
            Ok(l) => l,
            Err(e) => return (Self::builtin(), Some(format!("keymap.xml: {e}"))),
        };
        let mut layers = vec![DEFAULT];
        if layer.parent.as_deref() == Some("Default for XWin") {
            layers.push(XWIN);
        }
        layers.push(MYDE);
        layers.push(user);
        match Self::from_layers(&layers) {
            Ok(km) => (km, None),
            Err(e) => (Self::builtin(), Some(format!("keymap.xml: {e}"))),
        }
    }

    pub fn lookup(&self, pending: Option<KeyStroke>, ks: KeyStroke) -> Lookup {
        let key = match pending {
            Some(p) => (p, Some(ks)),
            None => (ks, None),
        };
        if let Some(v) = self.index.get(&key) {
            return Lookup::Actions(v.iter().map(|&i| self.order[i].clone()).collect());
        }
        if pending.is_none() && self.prefixes.contains(&ks) {
            return Lookup::Prefix;
        }
        Lookup::None
    }

    pub fn shortcuts(&self, id: &str) -> &[Shortcut] {
        self.shortcuts.get(id).map_or(&[], Vec::as_slice)
    }

    pub fn action_ids(&self) -> &[String] {
        &self.order
    }

    pub fn label(&self, id: &str) -> Option<String> {
        let (a, b) = self.shortcuts(id).first()?;
        Some(match b {
            Some(b) => format!("{}, {}", a.label(), b.label()),
            None => a.label(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ks(s: &str) -> KeyStroke {
        KeyStroke::parse_java(s).unwrap()
    }

    fn acts(km: &Keymap, s: &str) -> Vec<String> {
        match km.lookup(None, ks(s)) {
            Lookup::Actions(v) => v,
            _ => Vec::new(),
        }
    }

    #[test]
    fn parse_java_variants() {
        let cs = Mods::CTRL.with(Mods::SHIFT);
        assert_eq!(ks("control shift SPACE"), KeyStroke::new(cs, Key::Space));
        assert_eq!(ks("shift ctrl b"), KeyStroke::new(cs, Key::Char('b')));
        assert_eq!(ks("alt page_up"), KeyStroke::new(Mods::ALT, Key::PageUp));
        assert_eq!(ks("ctrl number_sign"), KeyStroke::new(Mods::CTRL, Key::Char('#')));
        assert_eq!(ks("control DIVIDE"), ks("control SLASH"));
        assert_eq!(ks("Alt Shift O"), KeyStroke::new(Mods::ALT.with(Mods::SHIFT), Key::Char('o')));
        assert_eq!(ks("F12"), KeyStroke::new(Mods::NONE, Key::F(12)));
        assert!(KeyStroke::parse_java("control button1").is_none());
        assert_eq!(ks("control shift N").label(), "Ctrl+Shift+N");
        assert_eq!(ks("control alt shift J").label(), "Ctrl+Alt+Shift+J");
        assert_eq!(ks("control SLASH").label(), "Ctrl+/");
    }

    #[test]
    fn parse_layer_basics() {
        let l = parse_layer(
            r#"<?xml version="1.0"?><!-- c --><keymap name="n" parent="$default"><action id="A"><keyboard-shortcut first-keystroke="ctrl A" second-keystroke="B"/><mouse-shortcut keystroke="ctrl button1"/></action><action id="R"/></keymap>"#,
        )
        .unwrap();
        assert_eq!(l.parent.as_deref(), Some("$default"));
        assert_eq!(l.actions.len(), 2);
        assert_eq!(l.actions[0].1, vec![(ks("ctrl A"), Some(ks("B")))]);
        assert!(l.actions[1].1.is_empty());
        assert!(parse_layer("<keymap><action id=\"X\">").is_err());
        assert!(parse_layer("no xml").is_err());
    }

    #[test]
    fn default_bindings() {
        let km = Keymap::builtin();
        assert!(acts(&km, "control SPACE").contains(&"CodeCompletion".into()));
        assert!(acts(&km, "control shift N").contains(&"GotoFile".into()));
        assert!(acts(&km, "control D").contains(&"EditorDuplicate".into()));
        assert!(acts(&km, "TAB").contains(&"EditorChooseLookupItemReplace".into()));
        assert!(acts(&km, "TAB").contains(&"EditorTab".into()));
        assert!(acts(&km, "control L").contains(&"FindNext".into()));
        assert!(acts(&km, "control shift Q").contains(&"Exit".into()));
        assert!(acts(&km, "control NUMBER_SIGN").contains(&"CommentByLineComment".into()));
        assert_eq!(km.label("SaveAll").as_deref(), Some("Ctrl+S"));
    }

    #[test]
    fn chords() {
        let km = Keymap::builtin();
        assert_eq!(km.lookup(None, ks("alt shift 6")), Lookup::Prefix);
        assert_eq!(km.lookup(Some(ks("alt shift 6")), ks("F")), Lookup::Actions(vec!["EditorFocusGutter".into()]));
        assert_eq!(km.lookup(None, ks("alt F24")), Lookup::None);
    }

    #[test]
    fn user_layer_overrides() {
        let user = include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../docs/reference/jetbrains-keymaps/user-windows-copy.xml"
        ));
        let (km, err) = Keymap::load(Some(user));
        assert!(err.is_none());
        assert!(acts(&km, "control NUMBER_SIGN").contains(&"CommentByLineComment".into()));
        assert!(!acts(&km, "alt RIGHT").contains(&"NextTab".into()));
        assert!(acts(&km, "alt PAGE_UP").contains(&"EditorCloneCaretAbove".into()));
    }

    #[test]
    fn xwin_parent_and_invalid_user_keymap() {
        let xwin = r#"<keymap version="1" name="XWin copy" parent="Default for XWin"><action id="GotoTypeDeclaration"><keyboard-shortcut first-keystroke="shift ctrl b" /></action></keymap>"#;
        let (km, err) = Keymap::load(Some(xwin));
        assert!(err.is_none());
        assert!(acts(&km, "control shift B").contains(&"GotoTypeDeclaration".into()));
        let (km, err) = Keymap::load(Some("<keymap><action id=\"X\">"));
        assert!(err.is_some());
        assert!(acts(&km, "control D").contains(&"EditorDuplicate".into()));
    }
}
