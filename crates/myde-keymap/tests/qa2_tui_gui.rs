//! QA round 2: keymaps exported from a JetBrains IDE with other layouts and parents.

use myde_keymap::{Key, KeyStroke, Keymap, Lookup, Mods};

fn xml(parent: &str, key: &str) -> String {
    format!(
        "<keymap version=\"1\" name=\"Meine\" parent=\"{parent}\"><action id=\"GotoLine\">\
         <keyboard-shortcut first-keystroke=\"{key}\" /></action><action id=\"GotoFile\">\
         <keyboard-shortcut first-keystroke=\"alt F2\" /></action></keymap>"
    )
}

/// Java's names of the symbol keys on German, French and other layouts were skipped silently, and
/// with them the action lost every key.
#[test]
fn symbol_keys_of_other_layouts() {
    for (name, c) in [
        ("CIRCUMFLEX", '^'),
        ("DEAD_CIRCUMFLEX", '^'),
        ("DEAD_ACUTE", '´'),
        ("DEAD_GRAVE", '`'),
        ("DEAD_TILDE", '~'),
        ("ASTERISK", '*'),
        ("AMPERSAND", '&'),
        ("AT", '@'),
        ("COLON", ':'),
        ("DOLLAR", '$'),
        ("EXCLAMATION_MARK", '!'),
        ("LEFT_PARENTHESIS", '('),
        ("RIGHT_PARENTHESIS", ')'),
        ("QUOTEDBL", '"'),
        ("UNDERSCORE", '_'),
        ("BRACELEFT", '{'),
        ("BRACERIGHT", '}'),
        ("EURO_SIGN", '€'),
    ] {
        let (km, err) = Keymap::load(Some(&xml("$default", &format!("control {name}"))));
        assert_eq!(err, None, "{name}");
        let Lookup::Actions(ids) = km.lookup(None, KeyStroke::new(Mods::CTRL, Key::Char(c))) else {
            panic!("{name} is not bound");
        };
        assert!(ids.iter().any(|i| i == "GotoLine"), "{name}: {ids:?}");
    }
}

/// A key myDE does not know, or a parent it does not have (Eclipse, Emacs), is named; the rest works.
#[test]
fn what_is_not_taken_over_is_said() {
    let alt_f2 = KeyStroke::new(Mods::ALT, Key::F(2));
    for (parent, key, words) in
        [("$default", "control KANJI", ["control KANJI", "GotoLine"]), ("Eclipse", "control L", ["Eclipse", "parent"])]
    {
        let (km, err) = Keymap::load(Some(&xml(parent, key)));
        let err = err.unwrap_or_default();
        assert!(err.starts_with("keymap.xml: ") && words.iter().all(|w| err.contains(w)), "{err:?}");
        let Lookup::Actions(ids) = km.lookup(None, alt_f2) else { panic!("the other keys work") };
        assert!(ids.iter().any(|i| i == "GotoFile"), "{ids:?}");
    }
    for parent in ["$default", "Default for XWin", "Default for GNOME", "Default for KDE"] {
        assert_eq!(Keymap::load(Some(&xml(parent, "control L"))).1, None, "{parent}");
    }
}

/// `>` is allowed inside an attribute value.
#[test]
fn a_greater_sign_in_an_attribute() {
    let src = xml("$default", "control L").replace("Meine", "Linux -> Mac");
    assert_eq!(Keymap::load(Some(&src)).1, None);
}
