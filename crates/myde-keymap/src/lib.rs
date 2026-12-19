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
/// Largest keymap.xml read (the built-in ones are below 100 KB).
const MAX_KEYMAP: u64 = 4 << 20;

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
    /// Actions the user's keymap lists without a shortcut: they get no key from myDE either
    /// (no legacy fallback, no double Shift).
    cleared: HashSet<String>,
    /// Keys set on top of the layers by `set_extra` (own actions with a key in config.toml), and
    /// the legacy fallbacks of those actions: the next `set_extra` removes both.
    extra: Vec<(String, KeyStroke)>,
    /// Actions that exist only through `extra` (no layer names them).
    extra_ids: HashSet<String>,
}

/// Terminals without the kitty keyboard protocol cannot send these: Ctrl+Shift+letter arrives as
/// Ctrl+letter, and Enter, Backspace and Esc lose Ctrl and Shift (Tab loses Ctrl).
pub fn legacy_unreachable(ks: KeyStroke) -> bool {
    let (ctrl, shift) = (ks.mods.contains(Mods::CTRL), ks.mods.contains(Mods::SHIFT));
    match ks.key {
        Key::Char(_) | Key::Space => ctrl && shift,
        Key::Enter | Key::Backspace | Key::Escape => ctrl || shift,
        Key::Tab => ctrl,
        _ => false,
    }
}

/// End of the message for a user keymap that works except for what the message names.
pub const PARTIAL: &str = " – die übrigen Tasten gelten";

/// What myDE cannot take over from the user's keymap.
fn skipped(user: &str) -> Option<String> {
    let layer = parse_layer(user).ok()?;
    if let Some((id, key)) = layer.unknown.first() {
        let more = match layer.unknown.len() {
            1 => String::new(),
            n => format!(" und {} weitere", n - 1),
        };
        return Some(format!("unbekannte Taste „{key}“ ({id}){more}"));
    }
    // JetBrains' own Linux variants differ from "Default for XWin" in a few keys only.
    let parent = layer.parent.filter(|p| p != "$default" && !p.starts_with("Default for "))?;
    Some(format!("parent „{parent}“ gibt es in myDE nicht, es gilt $default"))
}

impl Keymap {
    /// For terminals without the kitty keyboard protocol (Spec 7.11): every action `used` accepts
    /// whose shortcuts all need keys such a terminal cannot send gets Alt+Shift with the letter of
    /// its Ctrl+Shift shortcut (never O: Esc O starts a terminal sequence), and each of `extra`
    /// its key, unless an action `used` accepts has that key already. The new key becomes the
    /// action's first shortcut (menus show it) and its first action. A fallback for an action that
    /// exists only through `set_extra` goes with its key there. Returns what was added; calling it
    /// again adds only what is missing.
    pub fn add_legacy_fallbacks(
        &mut self,
        used: &dyn Fn(&str) -> bool,
        extra: &[(&str, KeyStroke)],
    ) -> Vec<(String, KeyStroke)> {
        let mut wanted: Vec<(String, KeyStroke)> = Vec::new();
        for id in self.order.iter().filter(|id| used(id)) {
            let sc = &self.shortcuts[id];
            if sc.is_empty() || !sc.iter().all(|(a, _)| legacy_unreachable(*a)) {
                continue;
            }
            let alt_shift = Mods::ALT.with(Mods::SHIFT);
            if let Some(k) = sc.iter().find_map(|(a, b)| match a.key {
                Key::Char(c)
                    if b.is_none() && a.mods == Mods::CTRL.with(Mods::SHIFT) && c.is_ascii_lowercase() && c != 'o' =>
                {
                    Some(KeyStroke::new(alt_shift, a.key))
                }
                _ => None,
            }) {
                wanted.push((id.clone(), k));
            }
        }
        wanted.extend(extra.iter().filter(|(id, _)| !self.cleared_by_user(id)).map(|(id, k)| (id.to_string(), *k)));
        let mut added = Vec::new();
        for (id, k) in wanted {
            let taken = self.index.get(&(k, None)).is_some_and(|v| v.iter().any(|&i| used(&self.order[i])))
                || self.prefixes.contains(&k);
            if taken {
                continue;
            }
            let i = match self.order.iter().position(|o| *o == id) {
                Some(i) => i,
                None => {
                    self.order.push(id.clone());
                    self.order.len() - 1
                }
            };
            self.shortcuts.entry(id.clone()).or_default().insert(0, (k, None));
            self.index.entry((k, None)).or_default().insert(0, i);
            if self.extra_ids.contains(&id) {
                self.extra.push((id.clone(), k));
            }
            added.push((id, k));
        }
        added
    }

    /// Replaces the keys of the last call with `wanted` (action, key). An action a layer names
    /// (the user's keymap.xml, even without a shortcut) keeps its keys from there and gets none.
    /// Otherwise the key becomes the action's first shortcut and the key's first action: it wins
    /// over every other action bound to it, like the newest assignment in JetBrains. Returns
    /// what was bound.
    pub fn set_extra(&mut self, wanted: &[(String, KeyStroke)]) -> Vec<(String, KeyStroke)> {
        for (id, k) in std::mem::take(&mut self.extra) {
            let sc = (k, None);
            if let Some(v) = self.shortcuts.get_mut(&id) {
                if let Some(p) = v.iter().position(|s| *s == sc) {
                    v.remove(p);
                }
            }
            let i = self.order.iter().position(|o| *o == id);
            if let (Some(i), Some(v)) = (i, self.index.get_mut(&sc)) {
                v.retain(|&j| j != i);
                if v.is_empty() {
                    self.index.remove(&sc);
                }
            }
        }
        for (id, k) in wanted {
            if self.shortcuts.contains_key(id) && !self.extra_ids.contains(id) {
                continue;
            }
            let i = match self.order.iter().position(|o| o == id) {
                Some(i) => i,
                None => {
                    self.order.push(id.clone());
                    self.extra_ids.insert(id.clone());
                    self.order.len() - 1
                }
            };
            self.shortcuts.entry(id.clone()).or_default().insert(0, (*k, None));
            let v = self.index.entry((*k, None)).or_default();
            v.retain(|&j| j != i);
            v.insert(0, i);
            self.extra.push((id.clone(), *k));
        }
        self.extra.clone()
    }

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

    /// JetBrains' Linux keymap: "Default for XWin" moves the Ctrl+Alt+F-keys, which switch the
    /// virtual console, to Ctrl+Alt+digits.
    pub fn builtin() -> Self {
        Self::from_layers(&[DEFAULT, XWIN, MYDE]).expect("built-in keymap is valid")
    }

    /// Built-in layers plus the user's JetBrains keymap. On error: built-in keymap and message; a
    /// message ending in `PARTIAL` only names what was left out.
    pub fn load(user_xml: Option<&str>) -> (Self, Option<String>) {
        let Some(user) = user_xml else { return (Self::builtin(), None) };
        match Self::from_layers(&[DEFAULT, XWIN, MYDE, user]) {
            Ok(mut km) => {
                let layer = parse_layer(user).unwrap_or_default();
                km.cleared = layer.actions.into_iter().filter(|(_, sc)| sc.is_empty()).map(|(id, _)| id).collect();
                (km, skipped(user).map(|e| format!("keymap.xml: {e}{PARTIAL}")))
            }
            Err(e) => (Self::builtin(), Some(format!("keymap.xml: {e}"))),
        }
    }

    /// `load` with the user's keymap file at `path`; a missing file means none. A file that
    /// cannot be read (rights, not UTF-8) is reported like a broken one, not silently skipped.
    pub fn load_file(path: &std::path::Path) -> (Self, Option<String>) {
        // A FIFO in its place would block reading forever, a device would never end.
        if std::fs::metadata(path).is_ok_and(|m| !m.is_file()) {
            return (Self::builtin(), Some("keymap.xml: keine normale Datei".to_string()));
        }
        // Bounded: a huge file is no keymap and must not fill the memory.
        let read = std::fs::File::open(path).and_then(|f| {
            let mut s = String::new();
            std::io::Read::read_to_string(&mut std::io::Read::take(f, MAX_KEYMAP + 1), &mut s)?;
            if s.len() as u64 > MAX_KEYMAP {
                return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "Datei zu groß"));
            }
            Ok(s)
        });
        match read {
            Ok(s) => Self::load(Some(&s)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (Self::builtin(), None),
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

    /// The user's keymap lists `id` without any shortcut (JetBrains: the action's keys removed).
    pub fn cleared_by_user(&self, id: &str) -> bool {
        self.cleared.contains(id)
    }

    pub fn action_ids(&self) -> &[String] {
        &self.order
    }

    pub fn label(&self, id: &str) -> Option<String> {
        self.labels(id).into_iter().next()
    }

    /// Every shortcut of the action as text, without repeats (`Ctrl+/` and numpad `Ctrl+/`).
    pub fn labels(&self, id: &str) -> Vec<String> {
        let mut v: Vec<String> = Vec::new();
        for (a, b) in self.shortcuts(id) {
            let l = match b {
                Some(b) => format!("{}, {}", a.label(), b.label()),
                None => a.label(),
            };
            if !v.contains(&l) {
                v.push(l);
            }
        }
        v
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
        assert_eq!(km.labels("$Copy"), ["Ctrl+C", "Ctrl+Insert"]);
        assert_eq!(km.labels("CommentByLineComment"), ["Ctrl+/", "Ctrl+#"], "DIVIDE is SLASH: once");
    }

    #[test]
    fn linux_layer_keeps_ctrl_alt_function_keys_free() {
        // Ctrl+Alt+F1..F12 switch the virtual console on Linux and never reach the editor.
        for km in [
            Keymap::builtin(),
            Keymap::load(Some(include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../docs/reference/jetbrains-keymaps/user-windows-copy.xml"
            ))))
            .0,
        ] {
            for n in 1..=12 {
                assert_eq!(acts(&km, &format!("control alt F{n}")), Vec::<String>::new(), "Ctrl+Alt+F{n}");
            }
            assert!(acts(&km, "control alt 7").contains(&"ShowUsages".into()));
        }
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

    #[test]
    fn goto_class_moves_to_ctrl_t() {
        let km = Keymap::builtin();
        assert_eq!(km.label("GotoClass").as_deref(), Some("Ctrl+T"));
        match km.lookup(None, ks("control T")) {
            Lookup::Actions(v) => assert!(v.contains(&"GotoClass".to_string())),
            _ => panic!("Ctrl+T unbound"),
        }
    }

    #[test]
    fn legacy_terminals_lose_shift_with_ctrl_letters() {
        assert!(legacy_unreachable(ks("control shift N")));
        assert!(legacy_unreachable(ks("control alt shift N")));
        assert!(legacy_unreachable(ks("shift ENTER")));
        assert!(legacy_unreachable(ks("shift ESCAPE")));
        assert!(legacy_unreachable(ks("control TAB")));
        assert!(!legacy_unreachable(ks("control N")));
        assert!(!legacy_unreachable(ks("shift TAB")));
        assert!(!legacy_unreachable(ks("control shift UP")));
        assert!(!legacy_unreachable(ks("shift F10")));
    }

    #[test]
    fn legacy_fallbacks_use_alt_shift_where_free() {
        let mut km = Keymap::builtin();
        // myDE has no Save As (Ctrl+Shift+S), so Alt+Shift+S stays free for Search Everywhere.
        let used = |id: &str| !matches!(id, "UnselectPreviousOccurrence" | "VcsHistory.ShowAllAffected" | "SaveAs");
        let added = km.add_legacy_fallbacks(&used, &[("SearchEverywhere", ks("alt shift S"))]);
        let has = |id: &str, k: &str| added.iter().any(|(a, b)| a == id && *b == ks(k));
        assert!(has("GotoFile", "alt shift N"), "{added:?}");
        assert!(has("FindInPath", "alt shift F"));
        assert!(has("Exit", "alt shift Q"));
        assert!(has("EditorJoinLines", "alt shift J"), "an unused action's key is taken over");
        assert!(has("GotoAction", "alt shift A"));
        assert!(has("SearchEverywhere", "alt shift S"));
        assert!(!added.iter().any(|(a, _)| a == "GotoSymbol"), "Alt+Shift+N belongs to GotoFile already");
        assert!(!added.iter().any(|(a, _)| a == "SaveAll"), "reachable actions get nothing");
        assert!(!added.iter().any(|(_, k)| *k == ks("alt shift O")), "Esc O starts a terminal sequence");
        assert_eq!(acts(&km, "alt shift N")[0], "GotoFile");
        assert_eq!(acts(&km, "alt shift J")[0], "EditorJoinLines", "first in line for the key");
        assert_eq!(km.label("GotoFile").as_deref(), Some("Alt+Shift+N"), "menus show the key that works");
        assert!(acts(&km, "control shift N").contains(&"GotoFile".into()), "the original stays");
    }

    #[test]
    fn an_action_without_shortcut_in_the_user_keymap_loses_every_key() {
        // JetBrains semantics: <action id="X"/> removes X's keys, also myDE's own and fallbacks.
        let user = r#"<keymap name="u" parent="$default"><action id="SearchEverywhere"/><action id="myDE.Glossary"/><action id="GotoFile"/><action id="Exit"><keyboard-shortcut first-keystroke="control alt Q"/></action></keymap>"#;
        let (mut km, err) = Keymap::load(Some(user));
        assert!(err.is_none(), "{err:?}");
        assert!(km.cleared_by_user("SearchEverywhere") && km.cleared_by_user("GotoFile"));
        assert!(!km.cleared_by_user("Exit") && !Keymap::builtin().cleared_by_user("SearchEverywhere"));
        assert!(km.shortcuts("myDE.Glossary").is_empty());
        assert!(!acts(&km, "shift F1").contains(&"myDE.Glossary".into()));
        assert!(!acts(&km, "control shift N").contains(&"GotoFile".into()));
        let added = km.add_legacy_fallbacks(&|_| true, &[("SearchEverywhere", ks("alt shift S"))]);
        assert!(!added.iter().any(|(a, _)| a == "SearchEverywhere" || a == "GotoFile" || a == "Exit"), "{added:?}");
        assert_eq!(km.labels("Exit"), ["Ctrl+Alt+Q"], "rebound to a reachable key: no fallback");
        assert!(!acts(&km, "alt shift S").contains(&"SearchEverywhere".into()));
    }

    #[test]
    fn legacy_fallbacks_never_take_a_used_key() {
        let mut km = Keymap::builtin();
        let added = km.add_legacy_fallbacks(&|_| true, &[("SearchEverywhere", ks("alt shift F10"))]);
        assert!(!added.iter().any(|(a, _)| a == "SearchEverywhere"), "Alt+Shift+F10 keeps running");
        for (id, k) in &added {
            assert_eq!(km.lookup(None, *k), Lookup::Actions(vec![id.clone()]), "{id}: key was free");
        }
        assert!(!added.iter().any(|(a, _)| a == "EditorJoinLines"), "Alt+Shift+J is used when every action counts");
    }

    #[test]
    fn extra_keys_win_replace_and_yield_to_the_user_keymap() {
        let user = r#"<keymap name="u"><action id="Own.B"><keyboard-shortcut first-keystroke="alt F11"/></action><action id="Own.C"/></keymap>"#;
        let (mut km, err) = Keymap::load(Some(user));
        assert!(err.is_none());
        let want = |v: &[(&str, &str)]| v.iter().map(|(a, k)| (a.to_string(), ks(k))).collect::<Vec<_>>();
        let set = km.set_extra(&want(&[("Own.A", "control D"), ("Own.B", "alt F12"), ("Own.C", "alt F10")]));
        assert_eq!(set, want(&[("Own.A", "control D")]), "keymap.xml names B and C: they keep its keys");
        assert_eq!(acts(&km, "control D")[0], "Own.A", "the own key comes first");
        assert!(acts(&km, "control D").contains(&"EditorDuplicate".into()));
        assert!(acts(&km, "alt F11").contains(&"Own.B".into()));
        assert!(!acts(&km, "alt F12").contains(&"Own.B".into()));
        assert_eq!(km.label("Own.A").as_deref(), Some("Ctrl+D"));
        // Again with other keys: the old one is gone, nothing is doubled.
        km.set_extra(&want(&[("Own.A", "control alt W")]));
        assert!(!acts(&km, "control D").contains(&"Own.A".into()));
        assert_eq!(acts(&km, "control D")[0], "EditorDuplicate");
        assert_eq!(acts(&km, "control alt W"), ["Own.A"]);
        km.set_extra(&want(&[("Own.A", "control alt W")]));
        assert_eq!(km.labels("Own.A"), ["Ctrl+Alt+W"]);
        km.set_extra(&[]);
        assert_eq!(km.lookup(None, ks("control alt W")), Lookup::None);
        assert!(km.shortcuts("Own.A").is_empty());
        // A chord prefix as the key: the own action wins, the chord's first key is taken.
        km.set_extra(&want(&[("Own.A", "alt shift 6")]));
        assert_eq!(km.lookup(None, ks("alt shift 6")), Lookup::Actions(vec!["Own.A".into()]));
    }

    #[test]
    fn legacy_fallbacks_of_extra_keys_follow_set_extra() {
        let mut km = Keymap::builtin();
        let want = |v: &[(&str, &str)]| v.iter().map(|(a, k)| (a.to_string(), ks(k))).collect::<Vec<_>>();
        let used = |id: &str| id.starts_with("Own.");
        km.set_extra(&want(&[("Own.A", "control shift Y")]));
        let added = km.add_legacy_fallbacks(&used, &[]);
        assert_eq!(added, want(&[("Own.A", "alt shift Y")]));
        assert!(km.add_legacy_fallbacks(&used, &[]).is_empty(), "nothing twice");
        // Another key: the old fallback goes with the old key, the new one comes on the next call.
        km.set_extra(&want(&[("Own.A", "control shift U")]));
        assert_eq!(km.lookup(None, ks("alt shift Y")), Lookup::None);
        assert_eq!(km.add_legacy_fallbacks(&used, &[]), want(&[("Own.A", "alt shift U")]));
        assert_eq!(km.labels("Own.A"), ["Alt+Shift+U", "Ctrl+Shift+U"]);
        // The action gone: no key of it is left.
        km.set_extra(&[]);
        assert_eq!(km.lookup(None, ks("alt shift U")), Lookup::None);
        assert!(km.shortcuts("Own.A").is_empty());
    }

    #[test]
    fn broken_user_keymaps_never_panic() {
        let base = format!(
            "{MYDE}<keymap name=\"u\"><action id=\"A\"><keyboard-shortcut first-keystroke=\"ctrl ä\" second-keystroke=\"F99999\"/></action></keymap>"
        );
        let chars: Vec<char> = base.chars().collect();
        let pieces = [
            "<",
            ">",
            "/",
            "\"",
            "'",
            "=",
            "<!--",
            "-->",
            "&amp;",
            "ä",
            "日",
            " ",
            "\n",
            "<action",
            "</action>",
            "<?",
            "F",
            "F0",
        ];
        let mut seed: u64 = 0x9e37_79b9_7f4a_7c15;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for n in 0..3000 {
            let mut c = chars.clone();
            for _ in 0..1 + next() % 8 {
                let at = next() as usize % (c.len() + 1);
                match next() % 3 {
                    0 if at < c.len() => {
                        c.remove(at);
                    }
                    1 => c.splice(at..at, pieces[next() as usize % pieces.len()].chars()).for_each(drop),
                    _ => c.truncate(at),
                }
            }
            let src: String = c.into_iter().collect();
            let _ = parse_layer(&src);
            if n % 20 == 0 {
                let _ = Keymap::load(Some(&src));
            }
        }
        for s in ["", "<", ">", "<!--", "<a", "<keymap name=", "<keymap name='x", "<keymap a=\"1\" b>"] {
            let _ = parse_layer(s);
        }
        for s in ["", "F", "Fä", "shift", "ctrl F256", "NUMPADä", "ä", "日本", "pressed released"] {
            let _ = KeyStroke::parse_java(s);
        }
    }
}
