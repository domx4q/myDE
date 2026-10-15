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
    side_app_with(name, files, "")
}

fn side_app_with(name: &str, files: &[&str], config: &str) -> (PathBuf, App) {
    let d = tmp(name);
    fs::create_dir_all(d.join("config/notes/sub")).unwrap();
    fs::create_dir_all(d.join("notes")).unwrap();
    fs::write(d.join("config/config.toml"), format!("[lsp]\ncommand = []\n{config}")).unwrap();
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

// ---- mouse and resizing (Task 5) ----

use ratatui::crossterm::event::{MouseButton, MouseEvent, MouseEventKind};

fn mouse(a: &mut App, kind: MouseEventKind, x: u16, y: u16) {
    a.handle_event(Event::Mouse(MouseEvent { kind, column: x, row: y, modifiers: M::NONE }));
    a.after_event();
}

fn click(a: &mut App, x: u16, y: u16) {
    mouse(a, MouseEventKind::Down(MouseButton::Left), x, y);
    mouse(a, MouseEventKind::Up(MouseButton::Left), x, y);
}

#[test]
fn click_in_side_panel_focuses_it() {
    let (_, mut a) = side_app("clickside", &["main.c"]);
    a.open_note("a.md");
    key(&mut a, KeyCode::Esc, M::NONE);
    screen(&mut a, 120, 20);
    assert!(!a.side_focused());
    click(&mut a, 75, 3);
    assert!(a.side_focused());
    assert_eq!(active_name(&a), "a.md");
}

#[test]
fn click_in_code_focuses_code() {
    let (_, mut a) = side_app("clickcode", &["main.c"]);
    a.open_note("a.md");
    screen(&mut a, 120, 20);
    let code = a.pane_bodies().0;
    click(&mut a, code.x + 10, code.y);
    assert_eq!(active_name(&a), "main.c");
    let dv = &a.docs[a.active];
    assert!(dv.doc.sels().primary().head > 0, "the click placed the caret");
    // From the tree, too.
    alt(&mut a, '1');
    screen(&mut a, 120, 20);
    let code = a.pane_bodies().0;
    click(&mut a, code.x + 3, code.y);
    assert!(!a.tree_focused());
}

#[test]
fn tab_click_in_side_bar() {
    let (_, mut a) = side_app("tabclick", &["main.c"]);
    a.open_note("a.md");
    a.open_note("b.md");
    key(&mut a, KeyCode::Esc, M::NONE);
    let lines = screen(&mut a, 120, 20);
    let x =
        lines[0].chars().collect::<Vec<_>>().windows(11).position(|w| w.iter().collect::<String>() == "Notiz: a.md");
    let x = x.expect("tab shown") as u16;
    click(&mut a, x + 1, 0);
    assert_eq!(active_name(&a), "a.md");
    assert!(a.side_focused());
}

#[test]
fn drag_border_resizes_with_limits() {
    let (_, mut a) = side_app("drag", &["main.c"]);
    a.open_note("a.md");
    screen(&mut a, 120, 20);
    let border = a.pane_bodies().1.x - 1;
    assert_eq!(border, 66);
    mouse(&mut a, MouseEventKind::Down(MouseButton::Left), border, 5);
    mouse(&mut a, MouseEventKind::Drag(MouseButton::Left), 56, 5);
    screen(&mut a, 120, 20);
    assert_eq!(a.pane_bodies().1.x - 1, 56, "border follows the pointer");
    mouse(&mut a, MouseEventKind::Drag(MouseButton::Left), 10, 5);
    screen(&mut a, 120, 20);
    assert_eq!(a.pane_bodies().0.width, 40, "code keeps 40 columns");
    mouse(&mut a, MouseEventKind::Drag(MouseButton::Left), 119, 5);
    screen(&mut a, 120, 20);
    assert_eq!(a.pane_bodies().1.width + 1, 30, "panel keeps 30 columns");
    mouse(&mut a, MouseEventKind::Up(MouseButton::Left), 119, 5);
    mouse(&mut a, MouseEventKind::Drag(MouseButton::Left), 60, 5);
    screen(&mut a, 120, 20);
    assert_eq!(a.pane_bodies().1.width + 1, 30, "after release dragging does not resize");
}

#[test]
fn resize_keys_change_width() {
    let (_, mut a) = side_app("resizekeys", &["main.c"]);
    a.open_note("sub/c.c");
    key(&mut a, KeyCode::F(4), M::NONE);
    screen(&mut a, 120, 20);
    assert_eq!(a.pane_bodies().1.width, 53);
    let all = M::CONTROL | M::ALT | M::SHIFT;
    key(&mut a, KeyCode::Left, all);
    screen(&mut a, 120, 20);
    assert_eq!(a.pane_bodies().1.width, 55, "← widens, also in an editable note");
    key(&mut a, KeyCode::Right, all);
    key(&mut a, KeyCode::Right, all);
    screen(&mut a, 120, 20);
    assert_eq!(a.pane_bodies().1.width, 51);
    key(&mut a, KeyCode::Esc, M::SHIFT);
    alt(&mut a, '3');
    key(&mut a, KeyCode::Esc, M::NONE);
    // Esc in an editable note does not leave it; click into the code instead.
    let code = a.pane_bodies().0;
    click(&mut a, code.x + 3, code.y);
    key(&mut a, KeyCode::Left, all);
    screen(&mut a, 120, 20);
    assert_eq!(a.pane_bodies().1.width, 51, "only while the panel has the focus");
}

#[test]
fn wheel_scrolls_the_pane_under_pointer() {
    let (d, mut a) = side_app("wheel", &["main.c"]);
    let long: String = (0..100).map(|i| format!("Zeile {i}\n\n")).collect();
    fs::write(d.join("config/notes/lang.md"), long).unwrap();
    a.open_note("lang.md");
    key(&mut a, KeyCode::Esc, M::NONE);
    screen(&mut a, 120, 20);
    let note = a.docs.iter().position(|d| d.side).unwrap();
    mouse(&mut a, MouseEventKind::ScrollDown, 80, 5);
    screen(&mut a, 120, 20);
    assert_eq!(active_name(&a), "main.c", "the wheel does not move the focus");
    assert!(a.docs[note].reading.as_ref().unwrap().top > 0, "the note scrolled");
}

// ---- final review fixes ----

#[test]
fn deleting_the_code_file_never_leaves_keys_in_a_hidden_note() {
    let (d, mut a) = side_app("delhidden", &["main.c"]);
    a.open_note("sub/c.c");
    key(&mut a, KeyCode::F(4), M::NONE);
    key(&mut a, KeyCode::Esc, M::SHIFT);
    assert!(!a.side_visible());
    alt(&mut a, '1');
    let i = a.tree.tree.index_of(std::path::Path::new("main.c")).expect("main.c in the tree");
    a.tree.selected = i;
    key(&mut a, KeyCode::Delete, M::NONE);
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(!d.join("main.c").exists());
    assert!(!a.docs[a.active].side || a.side_visible(), "the focused tab is always visible");
}

#[test]
fn narrow_terminal_shows_a_focused_bottom_window() {
    let (_, mut a) = side_app("narrowbottom", &["main.c"]);
    a.open_note("a.md");
    alt(&mut a, '6');
    let lines = screen(&mut a, 60, 20);
    assert!(lines.iter().any(|l| l.contains("Probleme")), "{lines:#?}");
}

// ---- M5f: bottom window across code and notes (Spec 7.8) ----

#[test]
fn bottom_window_spans_code_and_notes() {
    let (_, mut a) = side_app("bottomwide", &["main.c"]);
    a.open_note("a.md");
    alt(&mut a, '6');
    let lines = screen(&mut a, 120, 30);
    let bottom = a.layout_bottom();
    let (code, side) = a.pane_bodies();
    assert_eq!((bottom.x, bottom.width), (0, 120), "{lines:#?}");
    assert_eq!(bottom.y, code.bottom(), "code ends above it: {lines:#?}");
    assert_eq!(side.bottom(), code.bottom(), "the panel ends there too: {lines:#?}");
    let col = |l: &str, x: usize| l.chars().nth(x).unwrap();
    assert_eq!(col(&lines[(code.bottom() - 1) as usize], 66), '│', "{lines:#?}");
    assert_ne!(col(&lines[(bottom.y + 1) as usize], 66), '│', "no border through the bottom window: {lines:#?}");
}

#[test]
fn bottom_window_without_panel_unchanged() {
    let (_, mut a) = side_app("bottomplain", &["main.c"]);
    alt(&mut a, '1');
    alt(&mut a, '6');
    screen(&mut a, 120, 30);
    let bottom = a.layout_bottom();
    assert_eq!((bottom.x, bottom.width), (30, 90), "right of the left column");
    assert_eq!(a.layout_tree().height, 29, "the left column keeps its height");
}

#[test]
fn narrow_terminal_bottom_window_under_the_shown_area() {
    let (_, mut a) = side_app("bottomnarrow", &["main.c"]);
    a.open_note("a.md");
    alt(&mut a, '6');
    alt(&mut a, '3');
    let lines = screen(&mut a, 60, 24);
    assert!(a.side_focused());
    assert_eq!(a.layout_bottom().width, 60, "{lines:#?}");
    assert!(lines.iter().any(|l| l.contains("Probleme")), "{lines:#?}");
}

#[test]
fn alt3_and_alt2_work_from_the_terminal() {
    let (_, mut a) = side_app_with("termalt3", &["main.c"], "[terminal]\nshell = [\"/bin/sh\"]\n");
    a.open_note("a.md");
    key(&mut a, KeyCode::F(12), M::ALT);
    assert!(a.term.focused);
    alt(&mut a, '3');
    assert!(a.side_focused() && !a.term.focused, "Alt+3 is myDE's, not the shell's");
    key(&mut a, KeyCode::F(12), M::ALT);
    assert!(a.term.focused);
    alt(&mut a, '2');
    assert!(a.notes_focused() && !a.term.focused);
}

#[test]
fn narrow_terminal_keeps_the_note_when_a_tool_window_takes_the_focus() {
    let (_, mut a) = side_app("narrowtool", &["main.c"]);
    a.open_note("a.md");
    assert!(a.side_focused());
    alt(&mut a, '6');
    let lines = screen(&mut a, 60, 24);
    let (code, side) = a.pane_bodies();
    assert_eq!((code.width, side.width), (0, 60), "the note stays above the bottom window: {lines:#?}");
}

#[test]
fn find_bar_keeps_the_bottom_window_height() {
    let (_, mut a) = side_app("findslot", &["main.c"]);
    a.open_note("a.md");
    alt(&mut a, '6');
    alt(&mut a, '3');
    screen(&mut a, 120, 29);
    let before = a.layout_bottom();
    key(&mut a, KeyCode::Char('f'), M::CONTROL);
    let lines = screen(&mut a, 120, 29);
    assert_eq!(a.layout_bottom(), before, "a program in it would get a resize: {lines:#?}");
}

#[test]
fn alt3_and_alt2_work_while_a_program_runs() {
    if std::process::Command::new("gcc").arg("--version").output().is_err() {
        return;
    }
    let (d, _) = side_app_with("runalt3", &[], "[build]\ncflags = [\"-Wall\"]\n");
    fs::write(d.join("compile_flags.txt"), "-Wall\n").unwrap();
    fs::write(d.join("main.c"), "#include <stdio.h>\nint main(void) { int x; return scanf(\"%d\", &x); }\n").unwrap();
    let mut a = App::new(Options {
        files: vec![d.join("main.c")],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    a.open_note("a.md");
    assert!(a.focus_code());
    key(&mut a, KeyCode::F(10), M::SHIFT);
    let end = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while a.run.phase != myde::run::Phase::Running {
        assert!(
            std::time::Instant::now() < end,
            "program did not start: {} {:?} {:?}",
            a.run.console.text(),
            a.status(),
            a.run.phase
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
        a.tick(std::time::Instant::now());
        a.after_event();
    }
    assert!(a.run.focused);
    alt(&mut a, '3');
    assert!(a.side_focused() && !a.run.focused, "Alt+3 is myDE's, not the program's");
    alt(&mut a, '4');
    assert!(a.run.focused, "Alt+4 back to the Run window");
    alt(&mut a, '2');
    assert!(a.notes_focused() && !a.run.focused);
    assert_eq!(a.run.phase, myde::run::Phase::Running, "the program got no input");
}

#[test]
fn narrow_panel_alone_has_no_border_to_drag() {
    let (_, mut a) = side_app("narrowdrag", &["main.c"]);
    a.open_note("a.md");
    alt(&mut a, '1');
    alt(&mut a, '3');
    let lines = screen(&mut a, 80, 20);
    let side = a.pane_bodies().1;
    assert_eq!(a.pane_bodies().0.width, 0, "panel alone: {lines:#?}");
    mouse(&mut a, MouseEventKind::Down(MouseButton::Left), side.x - 1, 5);
    mouse(&mut a, MouseEventKind::Drag(MouseButton::Left), 5, 5);
    mouse(&mut a, MouseEventKind::Up(MouseButton::Left), 5, 5);
    assert_eq!(a.side.width, None, "the tree's last column is no border");
    assert!(a.tree_focused(), "the click went to the tree");
}

#[test]
fn border_does_not_drag_under_a_popup() {
    let (_, mut a) = side_app("dragmodal", &["main.c"]);
    a.open_note("a.md");
    screen(&mut a, 120, 20);
    let border = a.pane_bodies().1.x - 1;
    key(&mut a, KeyCode::Char('N'), M::CONTROL | M::SHIFT);
    assert!(matches!(a.overlay, myde::overlay::Overlay::Goto(_)), "popup open");
    mouse(&mut a, MouseEventKind::Down(MouseButton::Left), border, 5);
    mouse(&mut a, MouseEventKind::Drag(MouseButton::Left), 56, 5);
    mouse(&mut a, MouseEventKind::Up(MouseButton::Left), 56, 5);
    assert_eq!(a.side.width, None);
}

#[test]
fn releasing_over_the_console_ends_a_selection_drag() {
    let (_, mut a) = side_app("dragconsole", &["main.c"]);
    alt(&mut a, '4');
    assert!(a.focus_code());
    screen(&mut a, 120, 30);
    let code = a.pane_bodies().0;
    let console = a.layout_bottom();
    assert!(console.height > 0);
    mouse(&mut a, MouseEventKind::Down(MouseButton::Left), code.x + 6, code.y);
    mouse(&mut a, MouseEventKind::Up(MouseButton::Left), 10, console.y + 2);
    let before = a.docs[a.active].doc.sels().primary();
    mouse(&mut a, MouseEventKind::Drag(MouseButton::Left), code.x + 2, code.y);
    assert_eq!(a.docs[a.active].doc.sels().primary(), before, "no drag after the button was released");
}

#[test]
fn very_wide_terminal_splits_without_overflow() {
    let (_, mut a) = side_app("wide", &["main.c"]);
    a.open_note("a.md");
    screen(&mut a, 2000, 10);
    let (code, side) = a.pane_bodies();
    assert_eq!(side.width + 1, 900, "45 % of 2000 columns");
    assert_eq!(code.width, 1100);
}

#[test]
fn wheel_over_the_panel_tab_bar_leaves_the_code_alone() {
    let (d, mut a) = side_app("wheeltabs", &["main.c"]);
    fs::write(d.join("long.c"), "int x;\n".repeat(100)).unwrap();
    a.open(&d.join("long.c"));
    a.open_note("a.md");
    assert!(a.focus_code());
    screen(&mut a, 120, 20);
    let (code, side) = a.pane_bodies();
    mouse(&mut a, MouseEventKind::ScrollDown, side.x + 3, side.y - 1);
    assert_eq!(a.docs[a.active].view.top, 0, "the code under no pointer stays");
    mouse(&mut a, MouseEventKind::ScrollDown, code.x + 3, code.y - 1);
    assert_eq!(a.docs[a.active].view.top, 3, "over the code's own tab bar it scrolls");
}

#[test]
fn tiny_terminal_or_cleared_screen_drops_the_image() {
    let (d, mut a) = side_app("imgtiny", &["main.c"]);
    fs::write(d.join("config/notes/bild.png"), png(80, 40)).unwrap();
    a.graphics = true;
    a.open_note("bild.png");
    screen(&mut a, 120, 30);
    assert!(a.graphics_update().is_some());
    screen(&mut a, 8, 2);
    assert_eq!(a.image_area(), None, "nothing is drawn in a tiny terminal");
    assert!(String::from_utf8(a.graphics_update().unwrap()).unwrap().contains("a=d"));
    screen(&mut a, 120, 30);
    assert!(a.graphics_update().is_some());
    // After a drawing error the screen is cleared: the picture is placed again.
    assert!(String::from_utf8(a.screen_cleared().unwrap()).unwrap().contains("a=d"));
    assert!(a.graphics_update().is_some_and(|b| String::from_utf8_lossy(&b).contains("a=T")));
}

#[test]
fn hidden_bottom_window_gives_up_the_focus() {
    let (_, mut a) = side_app_with("lowterm", &["main.c"], "[terminal]\nshell = [\"/bin/sh\"]\n");
    key(&mut a, KeyCode::F(12), M::ALT);
    assert!(a.term.focused);
    screen(&mut a, 120, 9);
    assert!(!a.term.focused, "too low for the terminal: keys must not go to a hidden shell");
    key(&mut a, KeyCode::Char('x'), M::NONE);
    assert!(text(&a, a.active).starts_with('x'), "typed into the editor");
    alt(&mut a, '6');
    screen(&mut a, 120, 9);
    assert!(!a.problems.as_ref().is_some_and(|p| p.focused), "Problems hidden: not focused either");
}

#[test]
fn shift_insert_pastes_into_a_running_program() {
    if std::process::Command::new("gcc").arg("--version").output().is_err() {
        return;
    }
    let (d, _) = side_app_with("runpaste", &[], "[build]\ncflags = [\"-Wall\"]\n");
    fs::write(d.join("compile_flags.txt"), "-Wall\n").unwrap();
    let src = "#include <stdio.h>\nint main(void) { int x; if (scanf(\"%d\", &x) == 1) printf(\"doppelt %d\\n\", 2 * x); return 0; }\n";
    fs::write(d.join("main.c"), src).unwrap();
    let mut a = App::new(Options {
        files: vec![d.join("main.c")],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    a.clipboard.set("21\n".into(), false);
    key(&mut a, KeyCode::F(10), M::SHIFT);
    let wait = |a: &mut App, what: &str, f: &dyn Fn(&mut App) -> bool| {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while !f(a) {
            assert!(std::time::Instant::now() < end, "{what}: {}", a.run.console.text());
            std::thread::sleep(std::time::Duration::from_millis(10));
            a.tick(std::time::Instant::now());
            a.after_event();
        }
    };
    wait(&mut a, "start", &|a| a.run.phase == myde::run::Phase::Running);
    key(&mut a, KeyCode::Insert, M::SHIFT);
    wait(&mut a, "pasted input", &|a| a.run.console.text().contains("doppelt 42"));
}

#[test]
fn goto_from_a_focused_tool_window_focuses_the_editor() {
    let (_, mut a) = side_app("gotofocus", &["main.c", "other.c"]);
    alt(&mut a, '6');
    assert!(a.problems.as_ref().is_some_and(|p| p.focused));
    key(&mut a, KeyCode::Char('N'), M::CONTROL | M::SHIFT);
    for c in "other".chars() {
        key(&mut a, KeyCode::Char(c), M::NONE);
    }
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(active_name(&a), "other.c");
    assert!(!a.problems.as_ref().is_some_and(|p| p.focused), "the opened file gets the keys");
    key(&mut a, KeyCode::Char('x'), M::NONE);
    assert!(text(&a, a.active).starts_with('x'));
}

#[test]
fn click_on_the_gutter_returns_the_focus_to_the_editor() {
    let (_, mut a) = side_app("gutterclick", &["main.c"]);
    alt(&mut a, '1');
    assert!(a.tree_focused());
    screen(&mut a, 120, 20);
    let code = a.pane_bodies().0;
    click(&mut a, code.x, code.y);
    assert!(!a.tree_focused(), "a click on the line numbers");
}

#[test]
fn low_terminal_keeps_a_build_error_visible() {
    if std::process::Command::new("gcc").arg("--version").output().is_err() {
        return;
    }
    let (d, _) = side_app_with("lowbuild", &[], "[build]\ncflags = [\"-Wall\"]\n");
    fs::write(d.join("compile_flags.txt"), "-Wall\n").unwrap();
    fs::write(d.join("main.c"), "int main(void) { return x; }\n").unwrap();
    let mut a = App::new(Options {
        files: vec![d.join("main.c")],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    key(&mut a, KeyCode::F(10), M::SHIFT);
    let end = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while a.run.phase != myde::run::Phase::Idle || !a.status().is_some_and(|s| s.contains("Bauen")) {
        assert!(std::time::Instant::now() < end, "{:?}", a.status());
        std::thread::sleep(std::time::Duration::from_millis(10));
        a.tick(std::time::Instant::now());
        a.after_event();
    }
    screen(&mut a, 120, 9);
    assert!(a.status().is_some_and(|s| s.contains("Bauen")), "the build error stays: {:?}", a.status());
    assert!(!a.run.focused);
}
