//! M5e: notes panel on the right (Alt+3), own tabs, focus between code and notes (Spec 7.7).

use myde::app::{App, Options};
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers as M};
use std::fs;
use std::path::PathBuf;

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-side-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(&d).unwrap();
    d
}

fn key(a: &mut App, code: KeyCode, mods: M) {
    a.handle_event(Event::Key(KeyEvent::new(code, mods)));
    a.after_event();
}

fn alt(a: &mut App, c: char) {
    key(a, KeyCode::Char(c), M::ALT);
}

fn text(a: &App, i: usize) -> String {
    a.docs[i].doc.rope().to_string()
}

fn active_name(a: &App) -> String {
    a.docs[a.active].doc.path.file_name().unwrap().to_string_lossy().into_owned()
}

/// Project with the given code files; notes in config/notes (a.md, b.md, sub/c.c) and notes/p.md in the project.
fn side_app(name: &str, files: &[&str]) -> (PathBuf, App) {
    let d = tmp(name);
    fs::create_dir_all(d.join("config/notes/sub")).unwrap();
    fs::create_dir_all(d.join("notes")).unwrap();
    fs::write(d.join("config/config.toml"), "[lsp]\ncommand = []\n").unwrap();
    fs::write(d.join("config/notes/a.md"), "# A\n\nText\n").unwrap();
    fs::write(d.join("config/notes/b.md"), "# B\n").unwrap();
    fs::write(d.join("config/notes/sub/c.c"), "int c;\n").unwrap();
    fs::write(d.join("notes/p.md"), "# P\n").unwrap();
    // Marks the project root for tests without code files.
    fs::create_dir_all(d.join(".git")).unwrap();
    for f in files {
        fs::write(d.join(f), format!("// {f}\n")).unwrap();
    }
    let a = App::new(Options {
        files: files.iter().map(|f| d.join(f)).collect(),
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    (d, a)
}

#[test]
fn notes_open_in_the_side_panel() {
    let (_, mut a) = side_app("open", &["main.c"]);
    assert!(a.open_note("a.md"));
    assert!(a.docs[a.active].side);
    assert!(a.side_focused() && a.side_visible());
    assert!(!a.docs[0].side, "code stays in the code area");
    assert_eq!(a.shown_in(false), Some(0));
    assert_eq!(a.shown_in(true), Some(a.active));
}

#[test]
fn alt3_toggles_like_tool_windows() {
    let (_, mut a) = side_app("alt3", &["main.c"]);
    a.open_note("a.md");
    alt(&mut a, '3');
    assert!(!a.side_visible(), "focused → hidden");
    assert_eq!(active_name(&a), "main.c");
    alt(&mut a, '3');
    assert!(a.side_visible() && a.side_focused(), "hidden → shown and focused");
    assert_eq!(active_name(&a), "a.md");
    key(&mut a, KeyCode::Esc, M::NONE);
    assert!(a.side_visible() && !a.side_focused());
    alt(&mut a, '3');
    assert!(a.side_focused(), "shown without focus → focused");
    alt(&mut a, '1');
    assert!(a.tree_focused());
    alt(&mut a, '3');
    assert!(a.side_focused() && !a.tree_focused(), "from the tree: focus, not hide");
    assert!(a.side_visible());
}

#[test]
fn alt3_without_notes_says_so() {
    let (_, mut a) = side_app("alt3none", &["main.c"]);
    alt(&mut a, '3');
    assert_eq!(a.status(), Some("Keine Notiz offen – Alt+2 öffnet den Notizbaum"));
    assert_eq!(active_name(&a), "main.c");
}

#[test]
fn esc_in_reading_view_goes_to_code() {
    let (_, mut a) = side_app("esc", &["main.c"]);
    a.open_note("a.md");
    key(&mut a, KeyCode::Esc, M::NONE);
    assert_eq!(active_name(&a), "main.c");
    assert!(a.side_visible(), "the panel stays");
    // A read-only C note (editor, not reading view) too.
    a.open_note("sub/c.c");
    key(&mut a, KeyCode::Esc, M::NONE);
    assert_eq!(active_name(&a), "main.c");
}

#[test]
fn shift_esc_hides_panel_keeps_tabs() {
    let (_, mut a) = side_app("shiftesc", &["main.c"]);
    a.open_note("a.md");
    a.open_note("b.md");
    key(&mut a, KeyCode::Esc, M::SHIFT);
    assert!(!a.side_visible());
    assert_eq!(active_name(&a), "main.c");
    assert_eq!(a.docs.iter().filter(|d| d.side).count(), 2);
    alt(&mut a, '3');
    assert_eq!(active_name(&a), "b.md", "the last note comes back");
}

#[test]
fn closing_last_note_tab_focuses_code() {
    let (_, mut a) = side_app("closelast", &["main.c"]);
    a.open_note("a.md");
    key(&mut a, KeyCode::F(4), M::CONTROL);
    assert_eq!(a.docs.len(), 1);
    assert_eq!(active_name(&a), "main.c");
    assert!(!a.side_visible());
}

#[test]
fn closing_code_tab_keeps_focus_in_code() {
    let (_, mut a) = side_app("closecode", &["main.c", "x.c"]);
    a.open_note("a.md");
    key(&mut a, KeyCode::Esc, M::NONE);
    let code = active_name(&a);
    key(&mut a, KeyCode::F(4), M::CONTROL);
    assert!(!a.docs[a.active].side, "next code tab, not the note");
    assert_ne!(active_name(&a), code);
    key(&mut a, KeyCode::F(4), M::CONTROL);
    assert!(a.docs[a.active].side, "no code left: the note");
    assert!(a.side_visible(), "never focus a hidden pane");
}

#[test]
fn tab_cycling_stays_in_its_area() {
    let (_, mut a) = side_app("cycle", &["main.c", "x.c"]);
    a.open_note("a.md");
    a.open_note("b.md");
    for _ in 0..4 {
        assert!(myde::actions::dispatch(&mut a, "NextTab"));
        assert!(a.docs[a.active].side, "{}", active_name(&a));
    }
    assert!(myde::actions::dispatch(&mut a, "Switcher"));
    assert!(a.docs[a.active].side);
    key(&mut a, KeyCode::Esc, M::NONE);
    for _ in 0..3 {
        assert!(myde::actions::dispatch(&mut a, "PreviousTab"));
        assert!(!a.docs[a.active].side);
    }
    assert!(myde::actions::dispatch(&mut a, "Switcher"));
    assert!(!a.docs[a.active].side);
}

#[test]
fn f4_edits_in_the_side_panel() {
    let (_, mut a) = side_app("f4", &["main.c"]);
    a.open_note("a.md");
    key(&mut a, KeyCode::F(4), M::NONE);
    let dv = &a.docs[a.active];
    assert!(dv.side && dv.reading.is_none() && dv.doc.read_only.is_none());
    key(&mut a, KeyCode::F(4), M::NONE);
    let dv = &a.docs[a.active];
    assert!(dv.side && dv.reading.is_some());
}

#[test]
fn note_open_in_code_is_activated_not_duplicated() {
    let (d, mut a) = side_app("dupcode", &["main.c"]);
    a.open(&d.join("notes/p.md"));
    let i = a.active;
    assert!(!a.docs[i].side, "from the project tree: an ordinary file in the code area");
    assert!(a.docs[i].doc.read_only.is_none());
    let n = a.docs.len();
    assert!(a.open_note("p.md"));
    assert_eq!((a.active, a.docs.len()), (i, n));
}

#[test]
fn project_tree_open_activates_side_note() {
    let (d, mut a) = side_app("dupside", &["main.c"]);
    a.open_note("p.md");
    let i = a.active;
    assert!(a.docs[i].side);
    key(&mut a, KeyCode::Esc, M::NONE);
    let n = a.docs.len();
    a.open(&d.join("notes/p.md"));
    assert_eq!((a.active, a.docs.len()), (i, n));
}

#[test]
fn hidden_panel_never_receives_keys() {
    let (_, mut a) = side_app("hiddenkeys", &["main.c"]);
    a.open_note("sub/c.c");
    key(&mut a, KeyCode::F(4), M::NONE);
    let note = a.active;
    key(&mut a, KeyCode::Esc, M::SHIFT);
    key(&mut a, KeyCode::Char('x'), M::NONE);
    assert_eq!(text(&a, note), "int c;\n");
    assert!(text(&a, 0).contains('x'));
}

#[test]
fn panel_cannot_hide_without_code_tab() {
    let (_, mut a) = side_app("nocode", &[]);
    a.open_note("a.md");
    key(&mut a, KeyCode::Esc, M::SHIFT);
    assert!(a.side_visible() && a.side_focused());
    assert_eq!(a.status(), Some("Keine Datei im Code offen"));
    alt(&mut a, '3');
    assert!(a.side_visible() && a.side_focused());
    key(&mut a, KeyCode::Esc, M::NONE);
    assert!(a.side_focused(), "Esc has nowhere to go");
}

// ---- drawing (Task 4) ----

fn screen(a: &mut App, w: u16, h: u16) -> Vec<String> {
    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(w, h)).unwrap();
    term.draw(|f| a.render(f)).unwrap();
    myde_tui::buffer_lines(term.backend().buffer())
}

fn png(w: u32, h: u32) -> Vec<u8> {
    let mut v = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
    v.extend_from_slice(&w.to_be_bytes());
    v.extend_from_slice(&h.to_be_bytes());
    v.extend_from_slice(&[8, 6, 0, 0, 0]);
    v.extend(std::iter::repeat_n(0u8, 300));
    v
}

#[test]
fn side_panel_beside_code() {
    let (_, mut a) = side_app("draw", &["main.c"]);
    a.open_note("a.md");
    let lines = screen(&mut a, 120, 20);
    let (code, side) = a.pane_bodies();
    // 45 % of 120 = 54 columns for the panel, its first column is the border.
    assert_eq!((code.x, code.width), (0, 66), "{lines:#?}");
    assert_eq!((side.x, side.width), (67, 53), "{lines:#?}");
    let col = |l: &str, x: usize| l.chars().nth(x).unwrap();
    assert_eq!(col(&lines[3], 66), '│', "{lines:#?}");
    assert!(lines[0].contains("main.c") && lines[0].contains("Notiz: a.md"), "{lines:#?}");
    let tab_side: String = lines[0].chars().skip(67).collect();
    assert!(tab_side.contains("Notiz: a.md") && !tab_side.contains("main.c"), "{lines:#?}");
    assert!(lines[1].contains("// main.c"), "{lines:#?}");
    let body_side: String = lines.iter().map(|l| l.chars().skip(67).collect::<String>()).collect::<Vec<_>>().join("\n");
    assert!(body_side.contains("Text"), "{lines:#?}");
    assert_eq!(a.layout_editor(), side, "the focused pane");
}

#[test]
fn hidden_side_panel_gives_code_full_width() {
    let (_, mut a) = side_app("drawhidden", &["main.c"]);
    a.open_note("a.md");
    key(&mut a, KeyCode::Esc, M::SHIFT);
    let lines = screen(&mut a, 120, 20);
    let (code, side) = a.pane_bodies();
    assert_eq!((code.width, side.width), (120, 0), "{lines:#?}");
    assert!(!lines[0].contains("Notiz"), "{lines:#?}");
}

#[test]
fn narrow_terminal_shows_focused_area_only() {
    let (_, mut a) = side_app("drawnarrow", &["main.c"]);
    a.open_note("a.md");
    let lines = screen(&mut a, 60, 16);
    let (code, side) = a.pane_bodies();
    assert_eq!(code.width, 0, "{lines:#?}");
    assert!(side.width >= 58, "{lines:#?}");
    key(&mut a, KeyCode::Esc, M::NONE);
    let lines = screen(&mut a, 60, 16);
    let (code, side) = a.pane_bodies();
    assert_eq!((code.width, side.width), (60, 0), "{lines:#?}");
}

#[test]
fn find_bar_over_the_focused_area() {
    let (_, mut a) = side_app("drawfind", &["main.c"]);
    a.open_note("sub/c.c");
    key(&mut a, KeyCode::Char('f'), M::CONTROL);
    let lines = screen(&mut a, 120, 20);
    let (_, side) = a.pane_bodies();
    assert!(lines[1].contains("// main.c"), "code keeps its first line: {lines:#?}");
    assert_eq!(side.y, 2, "panel body below the find bar: {lines:#?}");
}

#[test]
fn stored_width_is_clamped_after_resize() {
    let (_, mut a) = side_app("drawclamp", &["main.c"]);
    a.open_note("a.md");
    a.side.width = Some(100);
    screen(&mut a, 120, 20);
    let (code, side) = a.pane_bodies();
    assert_eq!((code.width, side.width + 1), (40, 80), "code keeps 40 columns");
    a.side.width = Some(5);
    screen(&mut a, 120, 20);
    assert_eq!(a.pane_bodies().1.width + 1, 30, "panel keeps 30 columns");
    a.side.width = Some(100);
    screen(&mut a, 80, 20);
    assert_eq!(a.pane_bodies().0.width, 40);
}

#[test]
fn image_is_placed_in_the_side_panel() {
    let (d, mut a) = side_app("drawimg", &["main.c"]);
    fs::write(d.join("config/notes/bild.png"), png(80, 40)).unwrap();
    a.graphics = true;
    a.open_note("bild.png");
    screen(&mut a, 120, 30);
    let (_, side) = a.pane_bodies();
    let img = a.image_area().expect("image wanted");
    assert!(img.x >= side.x && img.right() <= side.right(), "{img:?} in {side:?}");
    key(&mut a, KeyCode::Esc, M::NONE);
    screen(&mut a, 120, 30);
    assert!(a.image_area().is_some(), "code focused: the panel still shows the image");
}

#[test]
fn overlay_or_hide_removes_side_image() {
    let (d, mut a) = side_app("drawimggone", &["main.c"]);
    fs::write(d.join("config/notes/bild.png"), png(80, 40)).unwrap();
    a.graphics = true;
    a.open_note("bild.png");
    screen(&mut a, 120, 30);
    assert!(a.graphics_update().is_some());
    key(&mut a, KeyCode::Char('n'), M::CONTROL | M::SHIFT);
    screen(&mut a, 120, 30);
    assert_eq!(a.image_area(), None);
    assert!(String::from_utf8(a.graphics_update().unwrap()).unwrap().contains("a=d"));
    key(&mut a, KeyCode::Esc, M::NONE);
    screen(&mut a, 120, 30);
    assert!(a.graphics_update().is_some(), "back");
    alt(&mut a, '3');
    screen(&mut a, 120, 30);
    assert!(!a.side_visible());
    assert_eq!(a.image_area(), None);
    assert!(String::from_utf8(a.graphics_update().unwrap()).unwrap().contains("a=d"));
}
