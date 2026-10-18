//! M5c: notes window (Alt+2), notes opened read-only, reading view, F4, search (Spec 7.5).

use myde::app::{App, Options};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers as M};
use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-notes-{name}-{}-{nanos}", std::process::id()));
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

fn text(a: &App) -> String {
    a.docs[a.active].doc.rope().to_string()
}

fn screen(a: &mut App, w: u16, h: u16) -> Vec<String> {
    let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
    term.draw(|f| a.render(f)).unwrap();
    myde_tui::buffer_lines(term.backend().buffer())
}

const NOTE_MD: &str = "# A\n\nText\n";

/// Project with main.c; notes in config/notes (a.md, sub/b.c, bild.png) plus embedded e.md and a.md.
fn notes_app(name: &str) -> (PathBuf, App) {
    let d = tmp(name);
    fs::create_dir_all(d.join("config/notes/sub")).unwrap();
    fs::write(d.join("config/config.toml"), "[lsp]\ncommand = []\n").unwrap();
    fs::write(d.join("config/notes/a.md"), NOTE_MD).unwrap();
    fs::write(d.join("config/notes/sub/b.c"), "int b;\n").unwrap();
    fs::write(d.join("config/notes/bild.png"), [0x89, b'P', b'N', b'G', 0, 1]).unwrap();
    fs::write(d.join("main.c"), "int main(void) { return 0; }\n").unwrap();
    let mut a = App::new(Options {
        files: vec![d.join("main.c")],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    a.set_embedded_notes(vec![("e.md".into(), b"# Eingebettet\n".to_vec()), ("a.md".into(), b"# alt\n".to_vec())]);
    (d, a)
}

#[test]
fn alt2_opens_focuses_and_closes_the_notes() {
    let (_, mut a) = notes_app("alt2");
    assert!(!a.notes.open);
    alt(&mut a, '2');
    assert!(a.notes.open && a.notes.focused);
    key(&mut a, KeyCode::Esc, M::NONE);
    assert!(a.notes.open && !a.notes.focused);
    alt(&mut a, '2');
    assert!(a.notes.focused);
    alt(&mut a, '2');
    assert!(!a.notes.open);
}

#[test]
fn notes_window_lists_folder_and_embedded() {
    let (_, mut a) = notes_app("list");
    alt(&mut a, '1');
    alt(&mut a, '2');
    let lines = screen(&mut a, 100, 12);
    let names: Vec<&str> = a.notes.rows.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, ["sub", "a.md", "bild.png", "e.md (eingebettet)"]);
    assert!(lines.iter().any(|l| l.contains(" Notizen")), "{lines:#?}");
    assert!(lines.iter().any(|l| l.contains("e.md (eingebettet)")), "{lines:#?}");
    assert!(lines.iter().any(|l| l.contains(" Projekt")), "tree still open: {lines:#?}");
    let (t, n) = (a.layout_tree(), a.layout_notes());
    assert_eq!((t.x, n.x, n.y), (0, 0, t.bottom()), "notes below the tree in the left column");
}

#[test]
fn left_column_split_between_tree_and_notes() {
    let (_, mut a) = notes_app("split");
    alt(&mut a, '1');
    alt(&mut a, '2');
    let lines = screen(&mut a, 90, 13);
    let (t, n) = (a.layout_tree(), a.layout_notes());
    // 12 rows above the status bar: the tree gets the odd row.
    assert_eq!((t.x, t.y, t.width, t.height), (0, 0, 30, 6), "{lines:#?}");
    assert_eq!((n.x, n.y, n.width, n.height), (0, 6, 30, 6), "{lines:#?}");
    assert!(lines[0].starts_with(" Projekt"), "{lines:#?}");
    assert!(lines[6].starts_with(" Notizen"), "{lines:#?}");
    assert!(lines[7].contains("▸ sub"), "{lines:#?}");
    assert!(a.layout_editor().x >= 30, "editor right of the column");
}

#[test]
fn notes_alone_take_the_full_left_column() {
    let (_, mut a) = notes_app("alone");
    alt(&mut a, '2');
    let lines = screen(&mut a, 90, 13);
    let (t, n) = (a.layout_tree(), a.layout_notes());
    assert_eq!(t.width, 0);
    assert_eq!((n.x, n.y, n.width, n.height), (0, 0, 30, 12), "{lines:#?}");
    assert!(lines[0].starts_with(" Notizen"), "{lines:#?}");
    assert_eq!(a.layout_editor().x, 30);
}

#[test]
fn tree_alone_unchanged() {
    let (_, mut a) = notes_app("treealone");
    alt(&mut a, '1');
    screen(&mut a, 90, 13);
    let (t, n) = (a.layout_tree(), a.layout_notes());
    assert_eq!((t.x, t.y, t.width, t.height), (0, 0, 30, 12));
    assert_eq!(n.width, 0);
}

#[test]
fn click_in_lower_notes_tree_selects_the_row() {
    let (_, mut a) = notes_app("lowclick");
    alt(&mut a, '1');
    alt(&mut a, '2');
    screen(&mut a, 90, 13);
    let n = a.layout_notes();
    // Row 2 of the notes body: "a.md".
    a.handle_event(Event::Mouse(ratatui::crossterm::event::MouseEvent {
        kind: ratatui::crossterm::event::MouseEventKind::Down(ratatui::crossterm::event::MouseButton::Left),
        column: n.x + 4,
        row: n.y + 2,
        modifiers: M::NONE,
    }));
    a.after_event();
    assert_eq!(a.notes.selected, 1);
    assert!(a.notes_focused());
}

#[test]
fn opening_notes_locks_them() {
    let (d, mut a) = notes_app("open");
    assert!(a.open_note("sub/b.c"));
    assert_eq!(a.docs[a.active].title(), "Notiz: b.c");
    assert_eq!(a.docs[a.active].doc.path, d.join("config/notes/sub/b.c"));
    key(&mut a, KeyCode::Char('x'), M::NONE);
    assert_eq!(text(&a), "int b;\n");
    assert_eq!(a.status(), Some("Schreibgeschützt: Notiz – F4 zum Bearbeiten"));
    assert!(a.open_note("e.md"));
    assert_eq!(text(&a), "# Eingebettet\n");
    fs::write(d.join("config/notes/daten.bin"), [0u8, 159, 146, 150]).unwrap();
    assert!(!a.open_note("daten.bin"));
    assert!(a.status().unwrap().contains("keine Textdatei"), "{:?}", a.status());
    let n = a.docs.len();
    assert!(a.open_note("sub/b.c"));
    assert_eq!(a.docs.len(), n, "an open note is only activated");
}

#[test]
fn a_huge_note_is_not_read() {
    // Sparse: 12 GB on the size, nothing on the disk (like a zip bomb unpacked).
    let (d, mut a) = notes_app("huge");
    for name in ["riesig.md", "riesig.pdf"] {
        let f = fs::File::create(d.join("config/notes").join(name)).unwrap();
        f.set_len(12 << 30).unwrap();
        let n = a.docs.len();
        assert!(!a.open_note(name));
        assert_eq!(a.docs.len(), n);
        assert!(a.status().unwrap().contains("zu groß"), "{:?}", a.status());
    }
    fs::write(d.join("config/notes/gross.md"), "a".repeat(11 << 20)).unwrap();
    assert!(!a.open_note("gross.md"), "text notes like any file: at most 10 MB");
    assert!(a.status().unwrap().contains("zu groß"), "{:?}", a.status());
}

#[test]
fn notes_window_keys_open_a_note() {
    let (d, mut a) = notes_app("keys");
    alt(&mut a, '2');
    a.notes.selected = 0;
    key(&mut a, KeyCode::Right, M::NONE);
    key(&mut a, KeyCode::Down, M::NONE);
    assert_eq!(a.notes.rows[a.notes.selected].name, "b.c");
    key(&mut a, KeyCode::Char('x'), M::NONE);
    key(&mut a, KeyCode::Esc, M::NONE);
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(a.docs[a.active].doc.path, d.join("config/notes/sub/b.c"));
    assert!(!a.notes.focused, "Enter on a note moves the focus to the editor");
}

#[test]
fn reloaded_note_stays_read_only() {
    let (d, mut a) = notes_app("reload");
    assert!(a.open_note("sub/b.c"));
    fs::write(d.join("config/notes/sub/b.c"), "int neu;\n").unwrap();
    a.tick(Instant::now() + Duration::from_secs(2));
    assert_eq!(text(&a), "int neu;\n");
    assert!(a.docs[a.active].doc.read_only.is_some(), "still locked after the reload");
}

#[test]
fn empty_notes_window_explains_where_notes_go() {
    let d = tmp("empty");
    fs::create_dir_all(d.join("config")).unwrap();
    fs::write(d.join("config/config.toml"), "[lsp]\ncommand = []\n").unwrap();
    let mut a = App::new(Options {
        files: vec![],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    alt(&mut a, '2');
    let lines = screen(&mut a, 120, 10);
    assert!(lines.iter().any(|l| l.contains("Keine Notizen")), "{lines:#?}");
}

// ---- reading view (Task 4) ----

use ratatui::crossterm::event::{MouseButton, MouseEvent, MouseEventKind};

const LESEN: &str =
    "# Titel\n\nEin Absatz mit **fett**.\n\n- eins\n- zwei\n\n```c\nint x = 1;\nint y = 2;\n```\n\nEnde.\n";

fn reading_app(name: &str, md: &str) -> (PathBuf, App) {
    let (d, mut a) = notes_app(name);
    fs::write(d.join("config/notes/lesen.md"), md).unwrap();
    assert!(a.open_note("lesen.md"));
    screen(&mut a, 100, 20);
    (d, a)
}

fn cursor(a: &App) -> usize {
    a.docs[a.active].reading.as_ref().expect("reading view").cursor
}

fn mouse(a: &mut App, kind: MouseEventKind, x: u16, y: u16) {
    a.handle_event(Event::Mouse(MouseEvent { kind, column: x, row: y, modifiers: M::NONE }));
    a.after_event();
}

#[test]
fn md_note_opens_in_the_reading_view() {
    let (_, mut a) = reading_app("read-open", LESEN);
    // The notes panel: right of its border.
    let lines: Vec<String> =
        screen(&mut a, 100, 20).iter().map(|l| l.rsplit('│').next().unwrap_or("").to_string()).collect();
    assert!(a.docs[a.active].reading.is_some());
    assert!(lines.iter().any(|l| l.trim_end() == "Titel"), "{lines:#?}");
    assert!(!lines.iter().any(|l| l.contains("# Titel")), "{lines:#?}");
    assert!(lines.iter().any(|l| l.starts_with("• eins")), "{lines:#?}");
    assert!(lines.iter().any(|l| l.starts_with(" int x = 1;")), "{lines:#?}");
    assert_eq!(a.docs[a.active].title(), "Notiz: lesen.md");
}

#[test]
fn reading_keys_move_select_and_copy() {
    let (_, mut a) = reading_app("read-keys", LESEN);
    key(&mut a, KeyCode::Down, M::NONE);
    key(&mut a, KeyCode::Down, M::NONE);
    assert_eq!(cursor(&a), 2);
    key(&mut a, KeyCode::Home, M::CONTROL);
    assert_eq!(cursor(&a), 0);
    key(&mut a, KeyCode::Down, M::SHIFT);
    key(&mut a, KeyCode::Down, M::SHIFT);
    key(&mut a, KeyCode::Char('c'), M::CONTROL);
    assert_eq!(a.clipboard.get().0, "Titel\n\nEin Absatz mit fett.");
    key(&mut a, KeyCode::End, M::CONTROL);
    assert_eq!(cursor(&a), 10);
    key(&mut a, KeyCode::Char('c'), M::CONTROL);
    assert_eq!(a.clipboard.get().0, "Ende.", "no selection: the current line");
}

#[test]
fn ctrl_c_in_a_code_block_copies_the_whole_block() {
    let (_, mut a) = reading_app("read-block", LESEN);
    for _ in 0..8 {
        key(&mut a, KeyCode::Down, M::NONE);
    }
    key(&mut a, KeyCode::Char('c'), M::CONTROL);
    assert_eq!(a.clipboard.get().0, "int x = 1;\nint y = 2;");
    assert_eq!(a.status(), Some("Codeblock kopiert (2 Zeilen)"));
}

#[test]
fn reading_view_ignores_edits() {
    let (d, mut a) = reading_app("read-edit", LESEN);
    a.clipboard.set("eingefügt".into(), false);
    for (code, mods) in [
        (KeyCode::Char('x'), M::NONE),
        (KeyCode::Char('v'), M::CONTROL),
        (KeyCode::Char('z'), M::CONTROL),
        (KeyCode::Char('x'), M::CONTROL),
        (KeyCode::Enter, M::NONE),
        (KeyCode::Backspace, M::NONE),
    ] {
        key(&mut a, code, mods);
        assert!(a.status().is_some_and(|s| s.contains("F4 zum Bearbeiten")), "{code:?}: {:?}", a.status());
    }
    a.handle_event(Event::Paste("drin".into()));
    assert_eq!(text(&a), LESEN);
    assert_eq!(fs::read_to_string(d.join("config/notes/lesen.md")).unwrap(), LESEN);
}

#[test]
fn reading_view_rewraps_on_resize() {
    let long = format!("{}\n", "Wort ".repeat(60));
    let (_, mut a) = reading_app("read-wrap", &long);
    screen(&mut a, 100, 20);
    let wide = a.docs[a.active].reading.as_ref().unwrap().out.lines.len();
    screen(&mut a, 40, 20);
    let narrow = a.docs[a.active].reading.as_ref().unwrap().out.lines.len();
    assert!(narrow > wide, "{wide} → {narrow}");
}

#[test]
fn reading_mouse_click_drag_and_wheel() {
    let (_, mut a) = reading_app("read-mouse", LESEN);
    let ed = a.layout_editor();
    mouse(&mut a, MouseEventKind::Down(MouseButton::Left), ed.x + 2, ed.y + 10);
    mouse(&mut a, MouseEventKind::Up(MouseButton::Left), ed.x + 2, ed.y + 10);
    assert_eq!(cursor(&a), 10);
    assert!(a.docs[a.active].reading.as_ref().unwrap().anchor.is_none(), "a click selects nothing");
    mouse(&mut a, MouseEventKind::Down(MouseButton::Left), ed.x + 2, ed.y + 2);
    mouse(&mut a, MouseEventKind::Drag(MouseButton::Left), ed.x + 2, ed.y + 4);
    key(&mut a, KeyCode::Char('c'), M::CONTROL);
    assert_eq!(a.clipboard.get().0, "Ein Absatz mit fett.\n\n• eins".replace("• ", ""));
    let many: String = (0..40).map(|i| format!("Zeile {i}\n\n")).collect();
    let (_, mut b) = reading_app("read-wheel", &many);
    let ed = b.layout_editor();
    mouse(&mut b, MouseEventKind::ScrollDown, ed.x + 2, ed.y + 2);
    let r = b.docs[b.active].reading.as_ref().unwrap();
    assert_eq!(r.top, 3);
    assert!(r.cursor >= r.top, "the cursor stays visible");
}

// ---- find and headings in the reading view (Task 5) ----

#[test]
fn ctrl_f_in_reading_view_highlights_and_steps() {
    let (_, mut a) = reading_app("read-find", LESEN);
    key(&mut a, KeyCode::Char('f'), M::CONTROL);
    for c in "int".chars() {
        key(&mut a, KeyCode::Char(c), M::NONE);
    }
    assert_eq!(cursor(&a), 7, "typing jumps to the first hit");
    let mut term = Terminal::new(TestBackend::new(100, 20)).unwrap();
    term.draw(|f| a.render(f)).unwrap();
    let ed = a.layout_editor();
    let theme = myde_tui::theme::Theme::darcula();
    let row = ed.y + 7 - a.docs[a.active].reading.as_ref().unwrap().top as u16;
    assert_eq!(term.backend().buffer()[(ed.x + 1, row)].bg, theme.search_current);
    assert_eq!(term.backend().buffer()[(ed.x + 1, row + 1)].bg, theme.search_match);
    key(&mut a, KeyCode::F(3), M::NONE);
    assert_eq!(cursor(&a), 8);
    key(&mut a, KeyCode::F(3), M::SHIFT);
    assert_eq!(cursor(&a), 7);
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(cursor(&a), 8, "Enter in the find bar steps too");
    key(&mut a, KeyCode::Esc, M::NONE);
    key(&mut a, KeyCode::Char('x'), M::NONE);
    assert_eq!(text(&a), LESEN);
}

#[test]
fn ctrl_f12_lists_headings_and_jumps() {
    let (_, mut a) = reading_app("read-heads", "# Anfang\n\nText\n\n## Mitte\n\nText\n");
    key(&mut a, KeyCode::F(12), M::CONTROL);
    let lines = screen(&mut a, 100, 20);
    assert!(lines.iter().any(|l| l.contains("Anfang")), "{lines:#?}");
    assert!(lines.iter().any(|l| l.contains("  Mitte")), "indented by level: {lines:#?}");
    key(&mut a, KeyCode::Down, M::NONE);
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(cursor(&a), 4);
}

// ---- F4 (Task 6) ----

#[test]
fn f4_unlocks_a_folder_note_and_back() {
    let (d, mut a) = reading_app("f4-folder", LESEN);
    key(&mut a, KeyCode::F(4), M::NONE);
    let dv = &a.docs[a.active];
    assert!(dv.reading.is_none() && dv.doc.read_only.is_none(), "editable source");
    assert_eq!(dv.title(), "Notiz: lesen.md");
    key(&mut a, KeyCode::Home, M::CONTROL);
    key(&mut a, KeyCode::Char('x'), M::NONE);
    assert!(text(&a).starts_with("x# Titel"));
    key(&mut a, KeyCode::F(4), M::NONE);
    assert!(a.docs[a.active].reading.is_some(), "back to the reading view");
    assert!(a.docs[a.active].doc.read_only.is_some());
    assert!(fs::read_to_string(d.join("config/notes/lesen.md")).unwrap().starts_with("x# Titel"), "saved");
    let (_, mut b) = notes_app("f4-c");
    assert!(b.open_note("sub/b.c"));
    key(&mut b, KeyCode::F(4), M::NONE);
    assert!(b.docs[b.active].doc.read_only.is_none(), "C notes unlock too");
    key(&mut b, KeyCode::F(4), M::NONE);
    assert!(b.docs[b.active].doc.read_only.is_none(), "F4 does not lock a C note again");
}

#[test]
fn f4_copies_an_embedded_note_into_the_folder() {
    let d = tmp("f4-embedded");
    fs::create_dir_all(d.join("config")).unwrap();
    fs::write(d.join("config/config.toml"), "[lsp]\ncommand = []\n").unwrap();
    let mut a = App::new(Options {
        files: vec![],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    a.set_embedded_notes(vec![("sub/e.md".into(), b"# Eingebettet\n".to_vec())]);
    assert!(a.open_note("sub/e.md"));
    key(&mut a, KeyCode::F(4), M::NONE);
    let copy = d.join("config/notes/sub/e.md");
    assert_eq!(fs::read_to_string(&copy).unwrap(), "# Eingebettet\n");
    assert!(a.status().unwrap().contains("kopiert"), "{:?}", a.status());
    assert!(a.docs[a.active].doc.read_only.is_none());
    assert_eq!(a.docs[a.active].doc.path, copy);
}

#[test]
fn f4_never_writes_outside_the_notes_folder() {
    let (d, mut a) = notes_app("f4-escape");
    a.set_embedded_notes(vec![("../boese.md".into(), b"x".to_vec()), ("/abs.md".into(), b"x".to_vec())]);
    assert!(!a.notes.list.iter().any(|n| n.rel.contains("boese") || n.rel.contains("abs")));
    assert!(!a.open_note("../boese.md"));
    assert!(!d.join("config/boese.md").exists());
}

// ---- notes in GotoFile, Search Everywhere, Find in Path (Task 7) ----

use myde::overlay::Overlay;

fn typ(a: &mut App, s: &str) {
    for c in s.chars() {
        key(a, KeyCode::Char(c), M::NONE);
    }
}

fn wait_find(a: &mut App) {
    let t0 = Instant::now();
    loop {
        a.tick(Instant::now() + Duration::from_secs(1));
        if let Overlay::FindPath(st) = &a.overlay
            && st.done
            && st.due.is_none()
        {
            return;
        }
        assert!(t0.elapsed() < Duration::from_secs(10), "search did not finish");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn find_hits(a: &App) -> Vec<String> {
    match &a.overlay {
        Overlay::FindPath(st) => st
            .hits
            .iter()
            .map(|h| format!("{}:{}", h.path.file_name().unwrap().to_string_lossy(), h.line + 1))
            .collect(),
        _ => Vec::new(),
    }
}

#[test]
fn goto_file_finds_notes() {
    let (_, mut a) = notes_app("goto");
    key(&mut a, KeyCode::Char('n'), M::CONTROL | M::SHIFT);
    typ(&mut a, "b.c");
    let lines = screen(&mut a, 100, 20);
    assert!(lines.iter().any(|l| l.contains("Notiz: sub/b.c")), "{lines:#?}");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(a.docs[a.active].title(), "Notiz: b.c");
    assert!(a.docs[a.active].doc.read_only.is_some());
    assert!(a.docs[a.active].side, "search hits open in the notes panel");
    key(&mut a, KeyCode::Char('n'), M::CONTROL | M::SHIFT);
    typ(&mut a, "e.md");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(a.docs[a.active].title(), "Notiz: e.md", "embedded notes too");
    assert!(a.docs[a.active].reading.is_some());
}

#[test]
fn find_in_path_scope_notes() {
    let (d, mut a) = notes_app("findpath");
    alt(&mut a, '2');
    key(&mut a, KeyCode::Char('f'), M::CONTROL | M::SHIFT);
    assert!(matches!(&a.overlay, Overlay::FindPath(st) if st.notes), "from the notes window: notes");
    typ(&mut a, "Eingebettet");
    wait_find(&mut a);
    assert_eq!(find_hits(&a), ["e.md:1"]);
    let lines = screen(&mut a, 100, 24);
    assert!(lines.iter().any(|l| l.contains("Bereich: Notizen")), "{lines:#?}");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(a.docs[a.active].title(), "Notiz: e.md");
    assert!(a.docs[a.active].side, "Find in Path hits on notes open in the notes panel");
    screen(&mut a, 100, 20);
    assert_eq!(a.docs[a.active].reading.as_ref().unwrap().cursor, 0);
    a.open(&d.join("main.c"));
    key(&mut a, KeyCode::Char('f'), M::CONTROL | M::SHIFT);
    assert!(matches!(&a.overlay, Overlay::FindPath(st) if !st.notes), "from a project file: project");
    for _ in 0..20 {
        key(&mut a, KeyCode::Backspace, M::NONE);
    }
    typ(&mut a, "Eingebettet");
    wait_find(&mut a);
    assert_eq!(find_hits(&a), Vec::<String>::new(), "embedded notes are not in the project");
    key(&mut a, KeyCode::Char('n'), M::ALT);
    wait_find(&mut a);
    assert_eq!(find_hits(&a), ["e.md:1"]);
    key(&mut a, KeyCode::Esc, M::NONE);
    alt(&mut a, '2');
    key(&mut a, KeyCode::Char('f'), M::CONTROL | M::SHIFT);
    for _ in 0..20 {
        key(&mut a, KeyCode::Backspace, M::NONE);
    }
    typ(&mut a, "int b");
    wait_find(&mut a);
    assert_eq!(find_hits(&a), ["b.c:1"]);
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(a.docs[a.active].title(), "Notiz: b.c");
    let dv = &a.docs[a.active];
    assert_eq!(dv.doc.rope().slice(dv.doc.sels().primary().from()..dv.doc.sels().primary().to()).to_string(), "int b");
}

// ---- final review fixes ----

fn app_at(d: &std::path::Path) -> App {
    App::new(Options {
        files: vec![],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    })
}

#[test]
fn unsaved_note_edits_are_restored_after_a_crash() {
    let (d, mut a) = notes_app("crash");
    assert!(a.open_note("sub/b.c"));
    key(&mut a, KeyCode::F(4), M::NONE);
    key(&mut a, KeyCode::Home, M::CONTROL);
    for c in "NEU".chars() {
        key(&mut a, KeyCode::Char(c), M::NONE);
    }
    drop(a); // crash: nothing saved
    assert_eq!(fs::read_to_string(d.join("config/notes/sub/b.c")).unwrap(), "int b;\n");
    let mut b = app_at(&d);
    assert!(matches!(b.overlay, Overlay::Recovery(_)));
    b.resolve_recovery(true);
    assert_eq!(text(&b), "NEUint b;\n", "{:?}", b.status());
    assert!(b.docs[b.active].doc.read_only.is_none(), "restored note is editable");
}

#[test]
fn paste_with_the_notes_window_focused_edits_nothing() {
    let (_, mut a) = notes_app("paste");
    alt(&mut a, '2');
    a.handle_event(Event::Paste("EINGEFÜGT".into()));
    a.after_event();
    assert_eq!(text(&a), "int main(void) { return 0; }\n");
}

#[test]
fn hidden_notes_window_does_not_keep_the_keys() {
    let (_, mut a) = notes_app("hidden");
    alt(&mut a, '1');
    alt(&mut a, '2');
    screen(&mut a, 15, 12);
    assert_eq!(a.layout_notes().width, 0);
    assert!(!a.notes_focused(), "a window that is not shown cannot have the focus");
    assert!(a.status().is_some_and(|s| s.contains("zu schmal")), "{:?}", a.status());
}

#[test]
fn embedded_notes_are_unpacked_on_first_use() {
    let d = tmp("lazy");
    fs::create_dir_all(d.join("config")).unwrap();
    fs::write(d.join("config/config.toml"), "[lsp]\ncommand = []\n").unwrap();
    let mut a = app_at(&d);
    assert!(!a.notes.notes.decoded(), "start does not unpack");
    alt(&mut a, '2');
    assert!(a.notes.notes.decoded());
}

#[test]
fn search_sees_notes_added_after_the_start() {
    let (d, mut a) = notes_app("fresh");
    fs::write(d.join("config/notes/neu.md"), "# Neu\n").unwrap();
    key(&mut a, KeyCode::Char('n'), M::CONTROL | M::SHIFT);
    typ(&mut a, "neu.md");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(a.docs[a.active].title(), "Notiz: neu.md");
}

#[test]
fn f4_with_an_open_conflict_explains() {
    let (_, mut a) = reading_app("f4-conflict", LESEN);
    key(&mut a, KeyCode::F(4), M::NONE);
    key(&mut a, KeyCode::Char('x'), M::NONE);
    let i = a.active;
    a.docs[i].conflict = true;
    key(&mut a, KeyCode::F(4), M::NONE);
    assert!(a.status().is_some_and(|s| s.contains("Konflikt")), "{:?}", a.status());
    assert!(a.docs[i].reading.is_none(), "stays editable until the conflict is decided");
}

#[test]
fn project_notes_folder_is_listed() {
    let (d, _) = notes_app("projnotes");
    fs::create_dir_all(d.join("notes")).unwrap();
    fs::write(d.join("notes/projekt.md"), "# P\n").unwrap();
    fs::write(d.join("notes/a.md"), "# Projekt gewinnt\n").unwrap();
    // The app was built before the folder existed: a new app sees it.
    let mut a2 = App::new(Options {
        files: vec![d.join("main.c")],
        state_dir: d.join("state2"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    alt(&mut a2, '2');
    let lines = screen(&mut a2, 100, 20).join("\n");
    assert!(lines.contains("projekt.md"), "{lines}");
    assert!(lines.contains("a.md"), "{lines}");
    assert!(a2.open_note("a.md"));
    assert_eq!(a2.docs[a2.active].doc.path, d.join("notes/a.md"));
}

#[test]
fn empty_notes_hint_names_all_folders() {
    let d = tmp("hintall");
    fs::create_dir_all(d.join("config")).unwrap();
    fs::write(d.join("config/config.toml"), "[lsp]\ncommand = []\n").unwrap();
    fs::write(d.join("main.c"), "int x;\n").unwrap();
    let mut a = App::new(Options {
        files: vec![d.join("main.c")],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    alt(&mut a, '2');
    let all = screen(&mut a, 120, 20).join("\n");
    assert!(all.contains("im Projekt"), "{all}");
}
