//! The user's keymap.xml is untrusted text: anything parses or fails with a message (and the
//! built-in keymap stays), never a panic; a well-formed keymap gives back what it says.

use myde_keymap::{KeyStroke, Keymap, Lookup, parse_layer};
use proptest::prelude::*;

fn cases(n: u32) -> u32 {
    std::env::var("PROPTEST_CASES").ok().and_then(|v| v.parse().ok()).unwrap_or(n)
}

const KEYS: &[&str] = &[
    "A",
    "Z",
    "F1",
    "F12",
    "F99",
    "ENTER",
    "BACK_SPACE",
    "SLASH",
    "OPEN_BRACKET",
    "SPACE",
    "KP_UP",
    "0",
    "9",
    "PERIOD",
    "CONTEXT_MENU",
    "NUMPAD5",
    "UNKNOWN",
    "ä",
    "",
];
const MODS: &[&str] = &["", "shift ", "control ", "alt ", "meta ", "ctrl shift ", "control alt shift ", "pressed "];

fn keystroke() -> impl Strategy<Value = String> {
    (prop::sample::select(MODS), prop::sample::select(KEYS)).prop_map(|(m, k)| format!("{m}{k}"))
}

/// XML-ish text: the parser's tokens in random order and nesting.
fn xmlish() -> impl Strategy<Value = String> {
    let piece = prop_oneof![
        prop::sample::select(vec![
            "<keymap version=\"1\" name=\"x\" parent=\"$default\">",
            "</keymap>",
            "<action id=\"a\">",
            "</action>",
            "<action id=\"b\"/>",
            "<action>",
            "<keyboard-shortcut first-keystroke=\"control A\"/>",
            "<keyboard-shortcut first-keystroke=\"control K\" second-keystroke=\"control C\"/>",
            "<mouse-shortcut keystroke=\"button1\"/>",
            "<!--",
            "-->",
            "<?xml version=\"1.0\"?>",
            "<",
            ">",
            "/>",
            "=",
            "\"",
            "'",
            "&amp;",
            "&lt;",
            " ",
            "\n",
            "日",
            "<keymap name='x'>",
            "<action id='c' >",
        ])
        .prop_map(str::to_string),
        keystroke().prop_map(|k| format!("<keyboard-shortcut first-keystroke=\"{k}\"/>")),
        "[a-z <>/=\"'!?-]{0,8}",
    ];
    prop::collection::vec(piece, 0..30).prop_map(|v| v.concat())
}

proptest! {
    #![proptest_config(ProptestConfig { cases: cases(512), ..ProptestConfig::default() })]

    #[test]
    fn any_text_parses_or_fails_cleanly(src in xmlish()) {
        let _ = parse_layer(&src);
        let (km, err) = Keymap::load(Some(&src));
        if err.is_some() {
            // The built-in keymap stays usable.
            prop_assert!(!km.action_ids().is_empty());
        }
        for id in km.action_ids() {
            let _ = km.labels(id);
        }
    }

    #[test]
    fn keystrokes_of_any_text(s in "[a-zA-Z_0-9 ]{0,24}") {
        if let Some(ks) = KeyStroke::parse_java(&s) {
            let _ = ks.label();
        }
    }

    /// A well-formed user keymap: every action with its parsed shortcuts, ids and escapes kept;
    /// a lookup of each shortcut finds the action.
    #[test]
    fn well_formed_keymaps_round_trip(actions in prop::collection::btree_map(
        "[a-zA-Z.$&<>\"' ]{1,12}", prop::collection::vec((keystroke(), prop::option::of(keystroke())), 0..3), 0..6)) {
        // One entry per id: a later one replaces an earlier one, as in JetBrains' files.
        let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;");
        let mut xml = String::from("<keymap version=\"1\" name=\"Mine\" parent=\"$default\">\n");
        for (id, shortcuts) in &actions {
            xml.push_str(&format!("  <action id=\"{}\">\n", esc(id)));
            for (a, b) in shortcuts {
                match b {
                    Some(b) => xml.push_str(&format!("    <keyboard-shortcut first-keystroke=\"{a}\" second-keystroke=\"{b}\" />\n")),
                    None => xml.push_str(&format!("    <keyboard-shortcut first-keystroke=\"{a}\"/>\n")),
                }
            }
            xml.push_str("  </action>\n");
        }
        xml.push_str("</keymap>\n");
        let layer = parse_layer(&xml).map_err(|e| TestCaseError::fail(format!("{e}\n{xml}")))?;
        prop_assert_eq!(layer.name, "Mine");
        prop_assert_eq!(layer.actions.len(), actions.len());
        for ((id, shortcuts), (got, parsed)) in actions.iter().zip(&layer.actions) {
            prop_assert_eq!(id, got);
            let want = shortcuts
                .iter()
                .filter(|(a, b)| KeyStroke::parse_java(a).is_some() && b.as_ref().is_none_or(|b| KeyStroke::parse_java(b).is_some()))
                .count();
            prop_assert_eq!(parsed.len(), want, "{}", xml);
        }
        let (km, err) = Keymap::load(Some(&xml));
        // A message exactly if a key was skipped, and then the rest still counts.
        prop_assert_eq!(err.is_some(), !layer.unknown.is_empty());
        prop_assert!(err.is_none_or(|e| e.ends_with(myde_keymap::PARTIAL)));
        for (id, parsed) in &layer.actions {
            for &(a, b) in parsed {
                let found = match b {
                    None => km.lookup(None, a),
                    Some(b) => {
                        // A prefix, unless the first stroke alone is bound too.
                        prop_assert_ne!(km.lookup(None, a), Lookup::None);
                        km.lookup(Some(a), b)
                    }
                };
                // Other actions may share the shortcut, this one is among them.
                prop_assert!(matches!(&found, Lookup::Actions(ids) if ids.contains(id)), "{id}: {found:?}");
            }
        }
    }
}
