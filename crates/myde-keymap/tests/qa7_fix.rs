//! QA round 7, corrections after the cross-check (myde-keymap).

use myde_keymap::Keymap;

/// keymap.xml is read whole into memory: a huge one (here 5 MB of blanks, otherwise a valid
/// keymap) is refused with a message instead of being read without bound.
#[test]
fn a_huge_keymap_file_is_refused() {
    let d = std::env::temp_dir().join(format!("myde-qa7-fix-keymap-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let f = d.join("keymap.xml");
    let body = " ".repeat(5 << 20);
    std::fs::write(&f, format!("<keymap version=\"1\" name=\"x\" parent=\"$default\">{body}</keymap>\n")).unwrap();
    let (_, err) = Keymap::load_file(&f);
    assert!(err.as_deref().is_some_and(|e| e.contains("zu groß")), "{err:?}");
    let _ = std::fs::remove_dir_all(&d);
}
