//! Round ex1, area media: PBM/PGM/PPM/XBM pictures as block graphics — the picture window
//! (`myDE.ImagePreview`, Ctrl+Shift+A „Bildvorschau“) and picture notes in the notes panel.
#![cfg(feature = "media")]

use myde::app::{App, Options};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers as M};
use ratatui::style::Color;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-ex1-media-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(d.join("proj")).unwrap();
    fs::create_dir_all(d.join("config/notes")).unwrap();
    d
}

/// myDE on `proj/<files>` (config and state outside the project); `config` is added to config.toml.
fn app(d: &Path, files: &[&str], config: &str) -> App {
    fs::write(
        d.join("config/config.toml"),
        format!("[lsp]\ncommand = []\n\n[editor]\nautosave_idle_ms = 60000\n\n{config}\n"),
    )
    .unwrap();
    App::new(Options {
        files: files.iter().map(|f| d.join("proj").join(f)).collect(),
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    })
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

/// Ctrl+Shift+A „Bildvorschau“ Enter, with real keys.
fn preview_action(a: &mut App) {
    key(a, KeyCode::Char('a'), M::CONTROL | M::SHIFT);
    typ(a, "Bildvorschau");
    key(a, KeyCode::Enter, M::NONE);
}

/// The next poll of the picture window (and of everything else on the tick).
fn poll(a: &mut App, after: Duration) {
    a.tick(Instant::now() + after);
    a.after_event();
}

fn draw(a: &mut App, w: u16, h: u16) -> Buffer {
    let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
    term.draw(|f| a.render(f)).unwrap();
    term.backend().buffer().clone()
}

fn row(buf: &Buffer, y: u16) -> String {
    (0..buf.area.width).map(|x| buf[(x, y)].symbol().to_string()).collect()
}

fn screen(buf: &Buffer) -> String {
    (0..buf.area.height).map(|y| row(buf, y) + "\n").collect()
}

/// The half-block cells, row by row: (x, y, upper pixel, lower pixel).
fn blocks(buf: &Buffer) -> Vec<(u16, u16, Color, Color)> {
    let mut v = Vec::new();
    for y in 0..buf.area.height {
        for x in 0..buf.area.width {
            let c = &buf[(x, y)];
            if c.symbol() == "▀" {
                v.push((x, y, c.fg, c.bg));
            }
        }
    }
    v
}

const BLACK: Color = Color::Rgb(0, 0, 0);
const WHITE: Color = Color::Rgb(255, 255, 255);

#[test]
fn preview_follows_the_file_a_program_rewrites() {
    let d = tmp("follow");
    // Black top left, white top right: the first block cell is black.
    fs::write(d.join("proj/test.pbm"), "P1\n2 2\n1 0\n0 1\n").unwrap();
    let mut a = app(&d, &["test.pbm"], "");
    preview_action(&mut a);
    assert!(a.status().unwrap_or_default().contains("Bildvorschau: test.pbm"), "{:?}", a.status());
    let buf = draw(&mut a, 100, 30);
    let text = screen(&buf);
    assert!(text.contains("Bildvorschau test.pbm (Esc)"), "{text}");
    assert!(text.contains("PBM 2×2 Pixel, vergrößert"), "{text}");
    let first = blocks(&buf)[0];
    assert_eq!((first.2, first.3), (BLACK, BLACK), "{text}");
    assert!(first.0 >= 50, "at the right side of the screen: {first:?}");

    // The program writes the file again (now raw P4 and inverted): the window follows.
    fs::write(d.join("proj/test.pbm"), b"P4\n2 2\n\x40\x80").unwrap();
    poll(&mut a, Duration::from_secs(1));
    let buf = draw(&mut a, 100, 30);
    let first = blocks(&buf)[0];
    assert_eq!((first.2, first.3), (WHITE, WHITE), "{}", screen(&buf));
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn xbm_in_the_editor_is_shown_from_the_unsaved_text() {
    let d = tmp("xbm");
    let src = "#define p_width 8\n#define p_height 2\nstatic unsigned char p_bits[] = { 0x00, ";
    fs::write(d.join("proj/bild.c"), src).unwrap();
    let mut a = app(&d, &["bild.c"], "");
    preview_action(&mut a);
    let text = screen(&draw(&mut a, 140, 30));
    assert!(text.contains("XBM 8×2 Pixel – Datei unvollständig (8 von 16 Pixeln)"), "{text}");

    key(&mut a, KeyCode::End, M::CONTROL);
    typ(&mut a, "0xff };");
    poll(&mut a, Duration::from_secs(1));
    let buf = draw(&mut a, 100, 30);
    let text = screen(&buf);
    assert!(text.contains("XBM 8×2 Pixel,"), "complete now: {text}");
    // Upper row white, lower row black (enlarged: several cell rows each).
    let b = blocks(&buf);
    let (first, last) = (b[0], b[b.len() - 1]);
    assert_eq!((first.2, first.3, last.2, last.3), (WHITE, WHITE, BLACK, BLACK));
    assert_eq!(fs::read_to_string(d.join("proj/bild.c")).unwrap(), src, "nothing was saved: the tab's text counts");
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn esc_closes_the_window_and_the_action_toggles_it() {
    let d = tmp("esc");
    fs::write(d.join("proj/test.pbm"), "P1 1 1 1").unwrap();
    let mut a = app(&d, &["test.pbm"], "");
    preview_action(&mut a);
    assert!(!blocks(&draw(&mut a, 80, 24)).is_empty());
    key(&mut a, KeyCode::Esc, M::NONE);
    assert!(blocks(&draw(&mut a, 80, 24)).is_empty(), "Esc closes it");
    preview_action(&mut a);
    assert!(!blocks(&draw(&mut a, 80, 24)).is_empty());
    // Keys go on to the editor while it is open.
    typ(&mut a, "x");
    assert!(a.docs[a.active].doc.rope().to_string().starts_with("xP1"));
    preview_action(&mut a);
    assert!(blocks(&draw(&mut a, 80, 24)).is_empty(), "the same file again closes it");
    assert_eq!(a.status(), Some("Bildvorschau geschlossen"));
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn file_selected_in_the_project_tree_and_a_file_not_written_yet() {
    let d = tmp("tree");
    fs::write(d.join("proj/a.c"), "int main(void) { return 0; }\n").unwrap();
    fs::write(d.join("proj/test.pbm"), "P2 1 1 255 0").unwrap();
    let mut a = app(&d, &["a.c"], "");
    key(&mut a, KeyCode::Char('1'), M::ALT);
    while a.tree_selected_path().is_some_and(|p| !p.ends_with("test.pbm")) {
        let before = a.tree_selected_path();
        key(&mut a, KeyCode::Down, M::NONE);
        assert_ne!(before, a.tree_selected_path(), "test.pbm is in the tree");
    }
    preview_action(&mut a);
    let text = screen(&draw(&mut a, 100, 30));
    assert!(text.contains("Bildvorschau test.pbm") && text.contains("PGM 1×1 Pixel"), "{text}");

    // The program has not written it yet: the window waits for it.
    fs::remove_file(d.join("proj/test.pbm")).unwrap();
    poll(&mut a, Duration::from_secs(1));
    let text = screen(&draw(&mut a, 100, 30));
    assert!(text.contains("test.pbm gibt es (noch) nicht"), "{text}");
    fs::write(d.join("proj/test.pbm"), "P1 3 1 1 1 1").unwrap();
    poll(&mut a, Duration::from_secs(2));
    let text = screen(&draw(&mut a, 100, 30));
    assert!(text.contains("PBM 3×1 Pixel"), "{text}");
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn broken_and_huge_files_say_why() {
    let d = tmp("broken");
    fs::write(d.join("proj/gross.pbm"), "P4 100000 100000\n").unwrap();
    fs::write(d.join("proj/kurz.pgm"), "P2 4 4 15 1 2 3").unwrap();
    let mut a = app(&d, &["gross.pbm", "kurz.pgm"], "[media]\nmax_megapixels = 1\n");
    preview_action(&mut a);
    let text = screen(&draw(&mut a, 120, 30));
    assert!(text.contains("Datei unvollständig (3 von 16 Pixeln)"), "{text}");
    key(&mut a, KeyCode::Esc, M::NONE);
    key(&mut a, KeyCode::Left, M::ALT);
    assert!(a.docs[a.active].doc.path.ends_with("gross.pbm"));
    preview_action(&mut a);
    let text = screen(&draw(&mut a, 120, 30));
    assert!(text.contains("Bild zu groß: 100000×100000 Pixel (höchstens 1000000)"), "{text}");
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn picture_notes_are_drawn_in_the_notes_panel() {
    let d = tmp("note");
    let xbm = "#define s_width 2\n#define s_height 2\nstatic char s_bits[] = { 0x01, 0x02 };\n";
    fs::write(d.join("config/notes/smiley.xbm"), xbm).unwrap();
    let mut a = app(&d, &[], "");
    assert!(a.open_note("smiley.xbm"));
    let buf = draw(&mut a, 100, 30);
    let text = screen(&buf);
    assert!(text.contains("XBM 2×2 Pixel, vergrößert"), "{text}");
    let b = blocks(&buf);
    assert_eq!((b[0].2, b[0].3), (BLACK, BLACK), "{text}");

    // Switched off: the note is text again, as before.
    let d2 = tmp("note-off");
    fs::write(d2.join("config/notes/smiley.xbm"), xbm).unwrap();
    let mut a = app(&d2, &[], "[media]\npreview = false\n");
    assert!(a.open_note("smiley.xbm"));
    assert!(a.docs[a.active].doc.rope().to_string().contains("s_bits"));
    assert!(blocks(&draw(&mut a, 100, 30)).is_empty());
    preview_action(&mut a);
    assert_eq!(a.status(), Some("Bildvorschau ist aus ([media] preview = false in config.toml)"));
    let _ = fs::remove_dir_all(&d);
    let _ = fs::remove_dir_all(&d2);
}

#[test]
fn odd_media_values_are_reported_and_fall_back() {
    let d = tmp("config");
    let a = app(&d, &[], "[media]\nrefresh_ms = 5\n");
    assert!(a.status().unwrap_or_default().contains("[media] refresh_ms = 5 geht nicht"), "{:?}", a.status());
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn a_fifo_or_device_in_place_of_the_picture_never_blocks() {
    let d = tmp("fifo");
    let fifo = d.join("proj/test.pbm");
    let c = std::ffi::CString::new(fifo.to_str().unwrap()).unwrap();
    // SAFETY: a valid path; nobody opens the FIFO for writing.
    assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
    std::os::unix::fs::symlink("/dev/zero", d.join("proj/null.pbm")).unwrap();
    fs::write(d.join("proj/a.c"), "int x;\n").unwrap();
    let mut a = app(&d, &["a.c"], "");
    let t = Instant::now();
    key(&mut a, KeyCode::Char('1'), M::ALT);
    for name in ["null.pbm", "test.pbm"] {
        for _ in 0..20 {
            if a.tree_selected_path().is_some_and(|p| p.ends_with(name)) {
                break;
            }
            let before = a.tree_selected_path();
            key(&mut a, KeyCode::Down, M::NONE);
            if before == a.tree_selected_path() {
                key(&mut a, KeyCode::Home, M::NONE);
            }
        }
        assert!(a.tree_selected_path().is_some_and(|p| p.ends_with(name)), "{name} is in the tree");
        preview_action(&mut a);
        poll(&mut a, Duration::from_secs(1));
        let text = screen(&draw(&mut a, 120, 30));
        assert!(text.contains("keine normale Datei"), "{name}: {text}");
    }
    assert!(t.elapsed() < Duration::from_secs(10), "{:?}", t.elapsed());
    let _ = fs::remove_dir_all(&d);
}

/// Ctrl+Shift+A „Hex-Ansicht“ Enter.
fn hex_toggle(a: &mut App) {
    key(a, KeyCode::Char('a'), M::CONTROL | M::SHIFT);
    typ(a, "Hex-Ansicht");
    key(a, KeyCode::Enter, M::NONE);
}

#[test]
fn xbm_tab_in_the_hex_view_is_shown_from_the_file() {
    let d = tmp("xbm-hex");
    fs::write(
        d.join("proj/bild.xbm"),
        "#define p_width 8\n#define p_height 2\nstatic char p_bits[] = { 0x00, 0xff };\n",
    )
    .unwrap();
    let mut a = app(&d, &["bild.xbm"], "");
    // Hex view first, then the picture: from the file, not from the dump.
    hex_toggle(&mut a);
    assert!(a.docs[a.active].hex.is_some());
    preview_action(&mut a);
    let text = screen(&draw(&mut a, 140, 30));
    assert!(text.contains("XBM 8×2 Pixel,"), "{text}");
    // Back to the editor; picture first (from the tab's text), then the hex view: still the picture.
    preview_action(&mut a);
    hex_toggle(&mut a);
    assert!(a.docs[a.active].hex.is_none());
    preview_action(&mut a);
    hex_toggle(&mut a);
    poll(&mut a, Duration::from_secs(1));
    let text = screen(&draw(&mut a, 140, 30));
    assert!(text.contains("XBM 8×2 Pixel,"), "{text}");
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn plain_netpbm_in_the_editor_is_shown_from_the_unsaved_text() {
    let d = tmp("p1-tab");
    fs::write(d.join("proj/test.pbm"), "P1\n2 1\n1 ").unwrap();
    let mut a = app(&d, &["test.pbm"], "");
    preview_action(&mut a);
    assert!(a.status().unwrap_or_default().contains("folgt dem Text"), "{:?}", a.status());
    let text = screen(&draw(&mut a, 140, 30));
    assert!(text.contains("Datei unvollständig (1 von 2 Pixeln)"), "{text}");
    key(&mut a, KeyCode::End, M::CONTROL);
    typ(&mut a, "0");
    poll(&mut a, Duration::from_secs(1));
    let text = screen(&draw(&mut a, 140, 30));
    assert!(text.contains("PBM 2×1 Pixel,"), "complete now: {text}");
    assert_eq!(fs::read_to_string(d.join("proj/test.pbm")).unwrap(), "P1\n2 1\n1 ", "nothing was saved");
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn the_picture_window_belongs_to_the_notes_part() {
    use myde::health::{Part, RenderFault};
    let d = tmp("health");
    fs::write(d.join("proj/test.pbm"), "P1 1 1 1").unwrap();
    let mut a = app(&d, &["test.pbm"], "");
    // A failure of the notes part starts it fresh: the picture window is gone with it.
    preview_action(&mut a);
    assert!(!blocks(&draw(&mut a, 80, 24)).is_empty());
    a.health.inject(Part::Notes, 1);
    poll(&mut a, Duration::from_secs(1));
    assert_eq!(a.health.failures(Part::Notes), 1);
    assert!(blocks(&draw(&mut a, 80, 24)).is_empty(), "reset closes the picture window");

    // A render that keeps failing while it is shown: the window is closed, not the whole screen.
    preview_action(&mut a);
    a.health.inject_render(Some(RenderFault::WhileOpen(Part::Notes)));
    let mut term = Terminal::new(TestBackend::new(80, 24)).unwrap();
    for _ in 0..2 {
        term.draw(|f| a.render_safe(f)).unwrap();
    }
    assert!(!a.health.emergency(), "{}", screen(term.backend().buffer()));
    assert!(a.status().unwrap_or_default().starts_with("Notizen: interner Fehler"), "{:?}", a.status());
    a.health.inject_render(None);
    assert!(blocks(&draw(&mut a, 80, 24)).is_empty(), "the picture window was closed");
    let _ = fs::remove_dir_all(&d);
}

/// An XBM at the top of a C file whose next lines run under the picture window.
fn long_xbm_app(name: &str) -> (PathBuf, App) {
    let d = tmp(name);
    let long = format!("// {}", "x".repeat(90));
    let src =
        format!("#define p_width 8\n#define p_height 2\nstatic char p_bits[] = {{ 0x00, 0xff }};\n{long}\n{long}\n");
    fs::write(d.join("proj/m.c"), src).unwrap();
    let mut a = app(&d, &["m.c"], "");
    preview_action(&mut a);
    (d, a)
}

#[test]
fn a_click_on_the_picture_window_does_not_reach_the_code_below() {
    use ratatui::crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
    let (d, mut a) = long_xbm_app("click");
    let buf = draw(&mut a, 100, 30);
    let (x, y, _, _) = blocks(&buf)[0];
    let before = a.docs[a.active].doc.sels().primary().head;
    for kind in [MouseEventKind::Down(MouseButton::Left), MouseEventKind::Up(MouseButton::Left)] {
        a.handle_event(Event::Mouse(MouseEvent { kind, column: x, row: y, modifiers: M::NONE }));
        a.after_event();
    }
    assert_eq!(a.docs[a.active].doc.sels().primary().head, before, "the caret stays: {}", screen(&buf));
    assert!(!blocks(&draw(&mut a, 100, 30)).is_empty(), "the window stays open");
    // Beside it the click moves the caret as always.
    std::thread::sleep(Duration::from_millis(450));
    for kind in [MouseEventKind::Down(MouseButton::Left), MouseEventKind::Up(MouseButton::Left)] {
        a.handle_event(Event::Mouse(MouseEvent { kind, column: 20, row: y, modifiers: M::NONE }));
        a.after_event();
    }
    assert_ne!(a.docs[a.active].doc.sels().primary().head, before);
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn the_terminal_cursor_is_not_drawn_into_the_picture() {
    use ratatui::backend::Backend;
    let (d, mut a) = long_xbm_app("cursor");
    // Where the cursor was before the frame: unchanged means the frame hid it.
    let cursor = |a: &mut App| {
        let mut term = Terminal::new(TestBackend::new(100, 30)).unwrap();
        term.backend_mut().set_cursor_position((99, 29)).unwrap();
        term.draw(|f| a.render(f)).unwrap();
        let p = term.backend_mut().get_cursor_position().unwrap();
        (p != (99, 29).into()).then_some(p)
    };
    assert!(cursor(&mut a).is_some(), "the caret at the start is beside the picture");
    key(&mut a, KeyCode::Down, M::NONE);
    key(&mut a, KeyCode::Down, M::NONE);
    key(&mut a, KeyCode::Down, M::NONE);
    key(&mut a, KeyCode::End, M::NONE);
    let buf = draw(&mut a, 100, 30);
    assert_eq!(cursor(&mut a), None, "the caret under the picture: {}", screen(&buf));
    key(&mut a, KeyCode::Esc, M::NONE);
    assert!(cursor(&mut a).is_some(), "the window closed: the cursor is back");
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn f4_on_an_xbm_note_shows_its_source() {
    let d = tmp("note-src");
    let xbm = "#define s_width 2\n#define s_height 2\nstatic char s_bits[] = { 0x01, 0x02 };\n";
    fs::write(d.join("config/notes/smiley.xbm"), xbm).unwrap();
    fs::write(d.join("config/notes/roh.pbm"), b"P4\n2 2\n\x40\x80").unwrap();
    let mut a = app(&d, &[], "");
    assert!(a.open_note("smiley.xbm"));
    let text = screen(&draw(&mut a, 100, 30));
    assert!(text.contains("F4 zeigt den Quelltext"), "{text}");
    key(&mut a, KeyCode::F(4), M::NONE);
    let tabs: Vec<_> = a.docs.iter().filter(|d| d.doc.path.ends_with("smiley.xbm")).collect();
    assert_eq!(tabs.len(), 1, "the picture tab gave way");
    assert_eq!(a.docs[a.active].doc.rope().to_string(), xbm, "the C source is readable");
    assert!(a.docs[a.active].doc.read_only.is_some(), "read-only like any note until F4 again");
    assert!(blocks(&draw(&mut a, 100, 30)).is_empty(), "no picture over the text");
    // The picture window shows it from this text.
    preview_action(&mut a);
    assert!(screen(&draw(&mut a, 100, 30)).contains("XBM 2×2 Pixel"));
    // Raw P4 has no source to read: F4 stays the viewer.
    assert!(a.open_note("roh.pbm"));
    assert!(!screen(&draw(&mut a, 100, 30)).contains("F4 zeigt den Quelltext"));
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn the_find_bar_keeps_its_cursor_beside_the_picture_window() {
    use ratatui::backend::Backend;
    let (d, mut a) = long_xbm_app("find-cursor");
    assert!(!blocks(&draw(&mut a, 80, 24)).is_empty());
    key(&mut a, KeyCode::Char('f'), M::CONTROL);
    typ(&mut a, &"q".repeat(50));
    let mut term = Terminal::new(TestBackend::new(80, 24)).unwrap();
    term.backend_mut().set_cursor_position((79, 23)).unwrap();
    term.draw(|f| a.render(f)).unwrap();
    let p = term.backend_mut().get_cursor_position().unwrap();
    assert_ne!(p, (79, 23).into(), "the find bar's cursor is drawn: {}", screen(term.backend().buffer()));
    let _ = fs::remove_dir_all(&d);
}
