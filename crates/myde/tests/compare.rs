//! Compare (Spec 14.4): two files, with the clipboard; the diff view without Git.

use myde::app::{App, Options};
use myde::overlay::Overlay;
use myde_core::diff::Tag;
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers as M};
use std::fs;
use std::path::PathBuf;

fn app(name: &str) -> (PathBuf, App) {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-cmp-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(d.join("config")).unwrap();
    fs::write(d.join("config/config.toml"), "[lsp]\ncommand = []\n").unwrap();
    fs::write(d.join("a.c"), "eins\nzwei\ndrei\nvier\n").unwrap();
    fs::write(d.join("b.c"), "eins\nZWEI\ndrei\nvier\nfünf\n").unwrap();
    let a = App::new(Options {
        files: vec![d.join("a.c")],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    (d, a)
}

fn key(a: &mut App, code: KeyCode, mods: M) {
    a.handle_event(Event::Key(KeyEvent::new(code, mods)));
    a.after_event();
}

fn typ(a: &mut App, s: &str) {
    for c in s.chars() {
        key(a, KeyCode::Char(c), M::NONE);
    }
}

/// (title, diff as `±text`).
fn shown(a: &App) -> (String, Vec<String>) {
    let Overlay::Diff(d) = &a.overlay else { panic!("no diff") };
    let lines = d
        .diff
        .iter()
        .map(|l| {
            format!(
                "{}{}",
                match l.tag {
                    Tag::Equal => ' ',
                    Tag::Delete => '-',
                    Tag::Insert => '+',
                },
                l.text
            )
        })
        .collect();
    (d.title.clone(), lines)
}

#[test]
fn compare_with_the_clipboard() {
    let (_d, mut a) = app("clip");
    a.clipboard.set("eins\nzwo\n".into(), false);
    // Whole file without a selection.
    assert!(myde::actions::dispatch(&mut a, "CompareClipboardWithSelection"));
    let (title, lines) = shown(&a);
    assert!(title.contains("Zwischenablage"), "{title}");
    assert_eq!(lines, [" eins", "-zwo", "+zwei", "+drei", "+vier"]);
    key(&mut a, KeyCode::Esc, M::NONE);
    // With a selection: only it.
    key(&mut a, KeyCode::Down, M::SHIFT);
    key(&mut a, KeyCode::Down, M::SHIFT);
    assert!(myde::actions::dispatch(&mut a, "CompareClipboardWithSelection"));
    assert_eq!(shown(&a).1, [" eins", "-zwo", "+zwei"]);
}

#[test]
fn compare_the_tab_with_a_chosen_file_and_jump_to_the_change() {
    let (d, mut a) = app("files");
    // Unsaved text counts.
    key(&mut a, KeyCode::End, M::CONTROL);
    typ(&mut a, "x");
    assert!(myde::actions::dispatch(&mut a, "CompareTwoFiles"));
    assert!(matches!(a.overlay, Overlay::Goto(_)), "file chooser");
    typ(&mut a, "b.c");
    key(&mut a, KeyCode::Enter, M::NONE);
    let (title, lines) = shown(&a);
    assert!(title.contains("a.c") && title.contains("b.c"), "{title}");
    assert_eq!(lines, [" eins", "-zwei", "+ZWEI", " drei", " vier", "-x", "+fünf"]);
    // Enter opens the right file at the first change shown.
    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 20)).unwrap();
    term.draw(|f| a.render(f)).unwrap();
    key(&mut a, KeyCode::Enter, M::NONE);
    let dv = &a.docs[a.active];
    assert_eq!(dv.doc.path, d.join("b.c"));
    assert_eq!(dv.doc.rope().char_to_line(dv.doc.sels().primary().head), 1);
}

#[test]
fn ctrl_d_in_the_project_tree_compares_the_selected_file() {
    let (d, mut a) = app("tree");
    key(&mut a, KeyCode::Char('1'), M::ALT);
    assert!(a.tree_focused());
    let i = a.tree.tree.rows.iter().position(|r| r.rel.ends_with("b.c")).unwrap();
    a.tree.selected = i;
    key(&mut a, KeyCode::Char('d'), M::CONTROL);
    assert!(matches!(a.overlay, Overlay::Goto(_)), "file chooser");
    typ(&mut a, "a.c");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(shown(&a).1[1], "-ZWEI");
    assert_eq!(fs::read_to_string(d.join("b.c")).unwrap(), "eins\nZWEI\ndrei\nvier\nfünf\n", "nothing duplicated");
}

#[test]
fn binary_files_are_not_compared() {
    let (d, mut a) = app("binary");
    fs::write(d.join("bild.bin"), b"\x00\x01\x02").unwrap();
    assert!(myde::actions::dispatch(&mut a, "CompareTwoFiles"));
    typ(&mut a, "bild.bin");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(!matches!(a.overlay, Overlay::Diff(_)));
    assert!(a.status().unwrap().contains("Binärdatei"), "{:?}", a.status());
}

#[test]
fn tab_keys_keep_the_file_chooser_comparing() {
    let (_d, mut a) = app("tabkeys");
    assert!(myde::actions::dispatch(&mut a, "CompareTwoFiles"));
    key(&mut a, KeyCode::Tab, M::NONE);
    key(&mut a, KeyCode::BackTab, M::SHIFT);
    typ(&mut a, "b.c");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(shown(&a).0.contains("b.c"));
}

#[test]
fn closed_latin1_and_crlf_files_compare_like_the_editor_reads_them() {
    let (d, mut a) = app("latin1");
    // b.c on disk: ISO-8859-1 and CRLF, otherwise like the tab's a.c plus one line.
    fs::write(d.join("b.c"), b"eins\r\nzwei\r\ndrei\r\nvier\r\nf\xfcnf\r\n").unwrap();
    assert!(myde::actions::dispatch(&mut a, "CompareTwoFiles"));
    typ(&mut a, "b.c");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(shown(&a).1, [" eins", " zwei", " drei", " vier", "+fünf"]);
}

#[test]
fn enter_opens_the_change_only_when_it_is_on_screen() {
    let (d, mut a) = app("visible");
    let text: String = (0..60).map(|i| format!("zeile {i}\n")).collect();
    fs::write(d.join("a.c"), &text).unwrap();
    fs::write(d.join("b.c"), text.replace("zeile 50\n", "ZEILE 50\n")).unwrap();
    a.reload(a.active);
    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 20)).unwrap();
    assert!(myde::actions::dispatch(&mut a, "CompareTwoFiles"));
    typ(&mut a, "b.c");
    key(&mut a, KeyCode::Enter, M::NONE);
    term.draw(|f| a.render(f)).unwrap();
    // From the top the change (line 51) is far below the 17 rows shown: Enter opens the top line.
    key(&mut a, KeyCode::Home, M::NONE);
    key(&mut a, KeyCode::Enter, M::NONE);
    let dv = &a.docs[a.active];
    assert_eq!(dv.doc.path, d.join("b.c"));
    assert_eq!(dv.doc.rope().char_to_line(dv.doc.sels().primary().head), 0);
    // Side by side the same; as opened (three lines above the change) Enter takes the change.
    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(130, 20)).unwrap();
    for (home, line) in [(true, 0), (false, 50)] {
        a.open(&d.join("a.c"));
        assert!(myde::actions::dispatch(&mut a, "CompareTwoFiles"));
        typ(&mut a, "b.c");
        key(&mut a, KeyCode::Enter, M::NONE);
        term.draw(|f| a.render(f)).unwrap();
        if home {
            key(&mut a, KeyCode::Home, M::NONE);
        }
        key(&mut a, KeyCode::Enter, M::NONE);
        let dv = &a.docs[a.active];
        assert_eq!(dv.doc.rope().char_to_line(dv.doc.sels().primary().head), line, "home: {home}");
    }
}

#[test]
fn a_file_in_the_hex_view_is_compared_by_its_text() {
    // The hex view's tab holds a dump; the file's text is on disk (saved on the way in).
    let (d, mut a) = app("hex");
    a.open(&d.join("b.c"));
    a.toggle_hex();
    assert!(a.docs[a.active].hex.is_some());
    a.activate(0);
    assert!(myde::actions::dispatch(&mut a, "CompareTwoFiles"));
    typ(&mut a, "b.c");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(shown(&a).1, [" eins", "-zwei", "+ZWEI", " drei", " vier", "+fünf"]);
}
