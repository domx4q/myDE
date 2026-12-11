//! QA round 7 (mutation testing): behaviour the earlier tests left open.

use myde_keymap::{KeyStroke, Keymap, Lookup};

fn ks(s: &str) -> KeyStroke {
    KeyStroke::parse_java(s).unwrap()
}

fn acts(km: &Keymap, s: &str) -> Vec<String> {
    match km.lookup(None, ks(s)) {
        Lookup::Actions(v) => v,
        _ => Vec::new(),
    }
}

fn scratch(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("myde-qa7-keymap-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A missing keymap.xml is no error; one that cannot be read is reported, never skipped silently.
#[test]
fn load_file_tells_missing_from_unreadable() {
    let d = scratch("load");
    let (km, err) = Keymap::load_file(&d.join("keymap.xml"));
    assert_eq!(err, None, "no file: the built-in keymap without a message");
    assert!(acts(&km, "control D").contains(&"EditorDuplicate".into()));

    // A folder in its place cannot be read.
    std::fs::create_dir(d.join("dir.xml")).unwrap();
    let (km, err) = Keymap::load_file(&d.join("dir.xml"));
    assert!(err.as_deref().is_some_and(|e| e.starts_with("keymap.xml: ")), "{err:?}");
    assert!(acts(&km, "control D").contains(&"EditorDuplicate".into()), "built-in keys stay");

    std::fs::write(d.join("latin1.xml"), b"<keymap name=\"\xe4\"></keymap>").unwrap();
    assert!(Keymap::load_file(&d.join("latin1.xml")).1.is_some(), "not UTF-8: reported");

    let user = r#"<keymap name="u" parent="$default"><action id="Own.Q"><keyboard-shortcut first-keystroke="alt F11"/></action></keymap>"#;
    std::fs::write(d.join("keymap.xml"), user).unwrap();
    let (km, err) = Keymap::load_file(&d.join("keymap.xml"));
    assert_eq!(err, None);
    assert_eq!(acts(&km, "alt F11"), ["Own.Q"], "the file's keys are taken over");
    let _ = std::fs::remove_dir_all(&d);
}

/// Every action of every layer is listed once, in the order the layers name them first.
#[test]
fn action_ids_list_each_action_once() {
    let user = r#"<keymap name="u"><action id="GotoFile"><keyboard-shortcut first-keystroke="alt F11"/></action><action id="Own.Z"/></keymap>"#;
    let (km, _) = Keymap::load(Some(user));
    let ids = km.action_ids();
    assert!(ids.iter().any(|i| i == "GotoFile") && ids.iter().any(|i| i == "EditorDuplicate"));
    assert_eq!(ids.last().map(String::as_str), Some("Own.Z"), "new actions of the user come last");
    assert_eq!(ids.iter().filter(|i| *i == "GotoFile").count(), 1, "overridden, not repeated");
    let builtin = Keymap::builtin();
    assert_eq!(ids.len(), builtin.action_ids().len() + 1);
}

/// An action with a key the terminal can send gets no Alt+Shift fallback, even when its other
/// key is Ctrl+Shift+letter.
#[test]
fn reachable_actions_get_no_fallback_even_beside_a_ctrl_shift_key() {
    let user = r#"<keymap name="u"><action id="Own.Both"><keyboard-shortcut first-keystroke="control shift K"/><keyboard-shortcut first-keystroke="alt F11"/></action><action id="Own.Only"><keyboard-shortcut first-keystroke="control shift Y"/></action></keymap>"#;
    let (mut km, err) = Keymap::load(Some(user));
    assert_eq!(err, None);
    // Only the own actions: a built-in one with Ctrl+Shift+K would take Alt+Shift+K first.
    let added = km.add_legacy_fallbacks(&|id| id.starts_with("Own."), &[]);
    assert!(!added.iter().any(|(a, _)| a == "Own.Both"), "{added:?}");
    assert!(added.iter().any(|(a, k)| a == "Own.Only" && *k == ks("alt shift Y")), "{added:?}");
}

/// A fallback for an action no layer names: it is appended and its key finds it.
#[test]
fn legacy_fallback_for_an_unknown_action_is_found_by_its_key() {
    let mut km = Keymap::builtin();
    let before = km.action_ids().len();
    let added = km.add_legacy_fallbacks(&|id| id == "Own.New", &[("Own.New", ks("alt shift F11"))]);
    assert_eq!(added, [("Own.New".to_string(), ks("alt shift F11"))]);
    assert_eq!(km.action_ids().len(), before + 1);
    assert_eq!(km.lookup(None, ks("alt shift F11")), Lookup::Actions(vec!["Own.New".into()]));
    assert_eq!(km.label("Own.New").as_deref(), Some("Alt+Shift+F11"));
}

/// Modifier sets: adding one twice keeps it, removing takes only that one.
#[test]
fn modifier_sets() {
    use myde_keymap::Mods;
    let cs = Mods::CTRL.with(Mods::SHIFT);
    assert_eq!(cs.with(Mods::CTRL), cs, "Ctrl twice is Ctrl");
    assert_eq!(cs.without(Mods::SHIFT), Mods::CTRL);
    assert_eq!(cs.without(Mods::ALT), cs, "removing what is not there changes nothing");
    assert_eq!(Mods::CTRL.without(Mods::CTRL), Mods::NONE);
    assert!(cs.contains(Mods::CTRL) && cs.contains(cs) && !cs.contains(Mods::ALT));
    assert_eq!(ks("control control A"), ks("control A"));
}

/// Every Java key name the keymaps use maps to its key.
#[test]
fn java_key_names() {
    use myde_keymap::{Key, Mods};
    let key = |s: &str| KeyStroke::parse_java(s).map(|k| k.key);
    for (name, want) in [
        ("ENTER", Key::Enter),
        ("TAB", Key::Tab),
        ("BACK_SPACE", Key::Backspace),
        ("DELETE", Key::Delete),
        ("INSERT", Key::Insert),
        ("HOME", Key::Home),
        ("END", Key::End),
        ("PAGE_UP", Key::PageUp),
        ("PAGE_DOWN", Key::PageDown),
        ("UP", Key::Up),
        ("KP_UP", Key::Up),
        ("DOWN", Key::Down),
        ("KP_DOWN", Key::Down),
        ("LEFT", Key::Left),
        ("KP_LEFT", Key::Left),
        ("RIGHT", Key::Right),
        ("KP_RIGHT", Key::Right),
        ("ESCAPE", Key::Escape),
        ("SPACE", Key::Space),
        ("CONTEXT_MENU", Key::Menu),
        ("SLASH", Key::Char('/')),
        ("DIVIDE", Key::Char('/')),
        ("BACK_SLASH", Key::Char('\\')),
        ("MULTIPLY", Key::Char('*')),
        ("ADD", Key::Char('+')),
        ("PLUS", Key::Char('+')),
        ("SUBTRACT", Key::Char('-')),
        ("MINUS", Key::Char('-')),
        ("EQUALS", Key::Char('=')),
        ("PERIOD", Key::Char('.')),
        ("DECIMAL", Key::Char('.')),
        ("COMMA", Key::Char(',')),
        ("SEMICOLON", Key::Char(';')),
        ("QUOTE", Key::Char('\'')),
        ("BACK_QUOTE", Key::Char('`')),
        ("OPEN_BRACKET", Key::Char('[')),
        ("CLOSE_BRACKET", Key::Char(']')),
        ("NUMBER_SIGN", Key::Char('#')),
        ("LESS", Key::Char('<')),
        ("GREATER", Key::Char('>')),
        ("NUMPAD5", Key::Char('5')),
        ("numpad0", Key::Char('0')),
        ("F1", Key::F(1)),
        ("F12", Key::F(12)),
        ("f", Key::Char('f')),
        ("7", Key::Char('7')),
    ] {
        assert_eq!(key(name), Some(want), "{name}");
    }
    assert_eq!(key("NUMPAD55"), None);
    assert_eq!(key("Fx"), None);
    assert_eq!(key("F256"), None, "beyond u8");
    assert_eq!(key("KANJI"), None);
    // Modifier words and the event words Java allows.
    assert_eq!(ks("meta A").mods, Mods::META);
    assert_eq!(ks("shift pressed A"), ks("shift A"));
    assert_eq!(ks("released F5"), ks("F5"));
    assert_eq!(ks("typed a"), ks("A"));
    assert_eq!(ks("ctrl alt A").mods, Mods::CTRL.with(Mods::ALT));
    assert_eq!(KeyStroke::parse_java("A B"), None, "two keys");
    assert_eq!(KeyStroke::parse_java("shift"), None, "no key");
}

/// Runs `f` on its own thread; a parser that loops forever fails the test instead of hanging it.
fn within_2s<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(f());
    });
    rx.recv_timeout(std::time::Duration::from_secs(2)).expect("parser hung or panicked")
}

/// Short comments, empty tags and tag names with umlauts are read past, never looped on.
#[test]
fn odd_tags_and_short_comments_are_skipped() {
    for src in [
        r#"<keymap name="n"><!--x--><action id="A"/></keymap>"#,
        r#"<keymap name="n"><!----><action id="A"/></keymap>"#,
        r#"<keymap name="n"><><action id="A"/></keymap>"#,
        r#"<keymap name="n"><ä><action id="A"/></keymap>"#,
        r#"<keymap name="n"><!-- <action id="Kommentar"/> --><action id="A"/></keymap>"#,
    ] {
        let layer = within_2s(move || myde_keymap::parse_layer(src)).unwrap_or_else(|e| panic!("{src}: {e}"));
        let ids: Vec<&str> = layer.actions.iter().map(|a| a.0.as_str()).collect();
        assert_eq!(ids, ["A"], "{src}");
    }
}
