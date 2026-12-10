//! QA round 2: notes, reading view, media, search and navigation.
#![cfg(all(feature = "notes", feature = "media", feature = "find-in-path"))]

use myde::app::{App, Options};
use myde::overlay::Overlay;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers as M};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("myde-qa2-notes-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(d.join("config/notes")).unwrap();
    fs::create_dir_all(d.join("p")).unwrap();
    fs::write(d.join("config/config.toml"), "[lsp]\ncommand = []\n").unwrap();
    d
}

/// Project `p` with `files`; `main.c` is open.
fn app(d: &Path, files: &[(&str, &str)]) -> App {
    fs::write(d.join("p/main.c"), "int main(void) { return 0; }\n").unwrap();
    for (f, t) in files {
        let p = d.join("p").join(f);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, t).unwrap();
    }
    App::new(Options {
        files: vec![d.join("p/main.c")],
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

fn screen(a: &mut App) -> String {
    let mut term = Terminal::new(TestBackend::new(140, 30)).unwrap();
    term.draw(|f| a.render(f)).unwrap();
    myde_tui::buffer_lines(term.backend().buffer()).join("\n")
}

fn text(a: &App) -> String {
    a.docs[a.active].doc.rope().to_string()
}

fn selected(a: &App) -> (usize, usize) {
    let s = a.docs[a.active].doc.sels().primary();
    (s.from(), s.to())
}

fn wait_find(a: &mut App) {
    let t0 = Instant::now();
    loop {
        a.tick(Instant::now() + Duration::from_millis(200));
        if let Overlay::FindPath(st) = &a.overlay {
            if st.done && st.due.is_none() {
                return;
            }
        }
        assert!(t0.elapsed() < Duration::from_secs(10), "search did not finish");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn latin1_notes_open_and_are_searched() {
    let d = tmp("latin1");
    fs::write(d.join("config/notes/alt.c"), b"/* Gr\xf6\xdfe */\r\nint x;\r\n").unwrap();
    let mut a = app(&d, &[]);
    assert!(a.open_note("alt.c"), "{:?}", a.status());
    assert_eq!(text(&a), "/* Größe */\nint x;\n");
    key(&mut a, KeyCode::Char('f'), M::CONTROL | M::SHIFT);
    typ(&mut a, "größe");
    wait_find(&mut a);
    assert!(matches!(&a.overlay, Overlay::FindPath(st) if st.notes && st.hits.len() == 1));
    key(&mut a, KeyCode::Esc, M::NONE);
    a.docs.clear();
    key(&mut a, KeyCode::Char('f'), M::CONTROL | M::SHIFT);
    key(&mut a, KeyCode::Char('n'), M::ALT);
    wait_find(&mut a);
    assert!(matches!(&a.overlay, Overlay::FindPath(st) if st.notes && st.hits.len() == 1), "closed note");
}

#[test]
fn a_write_protected_note_is_not_reported_as_changed() {
    use std::os::unix::fs::PermissionsExt;
    let d = tmp("ro");
    let f = d.join("config/notes/a.txt");
    fs::write(&f, "eins\r\nzwei\r\n").unwrap();
    fs::set_permissions(&f, fs::Permissions::from_mode(0o444)).unwrap();
    let mut a = app(&d, &[]);
    assert!(a.open_note("a.txt"));
    assert_eq!(text(&a), "eins\nzwei\n");
    a.tick(Instant::now() + Duration::from_secs(5));
    assert_eq!(a.status(), None);
}

#[test]
fn embedded_notes_with_windows_line_ends_have_plain_lines() {
    let d = tmp("crlf");
    let mut a = app(&d, &[]);
    a.set_embedded_notes(vec![("w.txt".into(), b"eins\r\nzwei\r\n".to_vec())]);
    assert!(a.open_note("w.txt"));
    assert_eq!(text(&a), "eins\nzwei\n");
    key(&mut a, KeyCode::F(4), M::NONE);
    assert_eq!(fs::read(d.join("config/notes/w.txt")).unwrap(), b"eins\r\nzwei\r\n");
}

#[test]
fn a_byte_order_mark_does_not_hide_the_first_heading() {
    let d = tmp("bom");
    fs::write(d.join("config/notes/b.md"), "\u{feff}# Titel\n\nText\n").unwrap();
    let mut a = app(&d, &[]);
    assert!(a.open_note("b.md"));
    screen(&mut a);
    let r = a.docs[a.active].reading.as_ref().unwrap();
    assert_eq!(r.out.headings.len(), 1, "{:?}", r.out.texts());
}

#[test]
fn f3_in_the_reading_view_goes_on_after_the_bar_is_closed() {
    let d = tmp("f3read");
    fs::write(d.join("config/notes/r.md"), "wort\n\nx\n\nwort\n\ny\n\nwort\n").unwrap();
    let mut a = app(&d, &[]);
    assert!(a.open_note("r.md"));
    screen(&mut a);
    key(&mut a, KeyCode::Char('f'), M::CONTROL);
    typ(&mut a, "wort");
    key(&mut a, KeyCode::Esc, M::NONE);
    let mut at = Vec::new();
    for _ in 0..3 {
        key(&mut a, KeyCode::F(3), M::NONE);
        at.push(a.docs[a.active].reading.as_ref().unwrap().cursor);
    }
    assert_eq!(at, [4, 8, 0]);
    key(&mut a, KeyCode::F(3), M::SHIFT);
    assert_eq!(a.docs[a.active].reading.as_ref().unwrap().cursor, 8);
}

#[test]
fn f3_finds_a_match_right_at_the_caret() {
    let d = tmp("f3");
    let mut a = app(&d, &[]);
    key(&mut a, KeyCode::Char('f'), M::CONTROL);
    typ(&mut a, "int");
    key(&mut a, KeyCode::Esc, M::NONE);
    key(&mut a, KeyCode::Home, M::CONTROL);
    typ(&mut a, "int int ");
    key(&mut a, KeyCode::Home, M::CONTROL);
    key(&mut a, KeyCode::F(3), M::NONE);
    assert_eq!(selected(&a), (0, 3));
    key(&mut a, KeyCode::F(3), M::NONE);
    assert_eq!(selected(&a), (4, 7));
}

#[test]
fn enter_in_replace_in_path_goes_to_the_next_hit() {
    let d = tmp("next");
    let mut a = app(&d, &[("a.c", "foo;\nfoo;\n"), ("b.c", "foo;\n")]);
    key(&mut a, KeyCode::Char('r'), M::CONTROL | M::SHIFT);
    typ(&mut a, "foo");
    wait_find(&mut a);
    key(&mut a, KeyCode::Tab, M::NONE);
    typ(&mut a, "foobar");
    for _ in 0..3 {
        key(&mut a, KeyCode::Enter, M::NONE);
        wait_find(&mut a);
    }
    let of = |a: &App, n: &str| {
        a.docs.iter().find(|x| x.doc.path.ends_with(n)).map(|x| x.doc.rope().to_string()).unwrap_or_default()
    };
    assert_eq!((of(&a, "a.c"), of(&a, "b.c")), ("foobar;\nfoobar;\n".into(), "foobar;\n".into()));
}

#[test]
fn pasted_text_lands_in_the_search_popups() {
    let d = tmp("paste");
    let mut a = app(&d, &[("sub/geo.c", "int area;\n")]);
    key(&mut a, KeyCode::Char('n'), M::CONTROL | M::SHIFT);
    a.handle_event(Event::Paste("geo.c".into()));
    assert!(matches!(&a.overlay, Overlay::Goto(st) if st.field.text == "geo.c" && st.shown.len() == 1));
    key(&mut a, KeyCode::Esc, M::NONE);
    a.clipboard.set("geo.c:1".into(), false);
    key(&mut a, KeyCode::Char('n'), M::CONTROL | M::SHIFT);
    key(&mut a, KeyCode::Char('v'), M::CONTROL);
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(a.docs[a.active].title(), "geo.c");
    a.clipboard.set("1:5".into(), false);
    key(&mut a, KeyCode::Char('g'), M::CONTROL);
    key(&mut a, KeyCode::Char('v'), M::CONTROL);
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(selected(&a), (4, 4));
}

#[test]
fn back_skips_files_that_are_gone() {
    let d = tmp("back");
    let mut a = app(&d, &[("x.c", "int x;\n"), ("y.c", "int y;\n")]);
    for f in ["x.c", "y.c"] {
        key(&mut a, KeyCode::Char('n'), M::CONTROL | M::SHIFT);
        typ(&mut a, f);
        key(&mut a, KeyCode::Enter, M::NONE);
        assert_eq!(a.docs[a.active].title(), f);
    }
    let x = a.docs.iter().position(|v| v.title() == "x.c").unwrap();
    a.activate(x);
    a.close_active();
    fs::remove_file(d.join("p/x.c")).unwrap();
    let y = a.docs.iter().position(|v| v.title() == "y.c").unwrap();
    a.activate(y);
    key(&mut a, KeyCode::Left, M::CONTROL | M::ALT);
    assert_eq!(a.docs[a.active].title(), "main.c");
    assert!(!a.docs.iter().any(|v| v.title() == "x.c"), "no empty tab for a deleted file");
}

#[test]
fn a_note_can_be_chosen_to_compare_with() {
    let d = tmp("cmp");
    fs::write(d.join("config/notes/zz.txt"), "Notiz\n").unwrap();
    let mut a = app(&d, &[("zz.c", "int z;\n")]);
    assert!(myde::actions::dispatch(&mut a, "CompareTwoFiles"));
    typ(&mut a, "zz.txt");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(matches!(&a.overlay, Overlay::Diff(_)), "{:?}", a.docs[a.active].title());
}

#[test]
fn files_too_big_for_find_in_path_are_named() {
    let d = tmp("big");
    let big = format!("nadel\n{}", "x\n".repeat(600_000));
    let mut a = app(&d, &[("gross.c", &big), ("klein.c", "nadel\n")]);
    key(&mut a, KeyCode::Char('f'), M::CONTROL | M::SHIFT);
    typ(&mut a, "nadel");
    wait_find(&mut a);
    let s = screen(&mut a);
    assert!(s.contains("1 Treffer"), "{s}");
    assert!(s.contains("ausgelassen"), "{s}");
}

#[test]
fn a_pdf_without_text_does_not_ask_for_an_installed_program() {
    let d = tmp("pdf");
    fs::write(d.join("config/notes/s.pdf"), "%PDF kaputt").unwrap();
    for (cmd, hint) in [("false", false), ("true", false), ("gibt-es-nicht", true)] {
        fs::write(d.join("config/config.toml"), format!("[lsp]\ncommand = []\n[notes]\npdf_text = [\"{cmd}\"]\n"))
            .unwrap();
        let mut a = app(&d, &[]);
        assert!(a.open_note("s.pdf"));
        assert!(text(&a).contains("Kein Text für s.pdf") && text(&a).contains("F4"), "{}", text(&a));
        assert_eq!(text(&a).contains("apt: poppler-utils"), hint, "{cmd}: {}", text(&a));
    }
}

#[test]
fn a_hit_in_a_long_line_is_visible_in_the_list() {
    let d = tmp("far");
    let mut a = app(&d, &[("lang.txt", &format!("{} nadel im Heu\n", "Wort ".repeat(200)))]);
    key(&mut a, KeyCode::Char('f'), M::CONTROL | M::SHIFT);
    typ(&mut a, "nadel");
    wait_find(&mut a);
    let s = screen(&mut a);
    assert_eq!(s.matches("Wort  nadel im Heu").count(), 2, "list and preview:\n{s}");
}

#[test]
fn page_down_scrolls_the_reading_view() {
    let d = tmp("page");
    let lines: String = (0..200).map(|i| format!("- punkt{i:03}\n")).collect();
    fs::write(d.join("config/notes/l.md"), lines).unwrap();
    let mut a = app(&d, &[]);
    assert!(a.open_note("l.md"));
    assert!(screen(&mut a).contains("punkt000"));
    key(&mut a, KeyCode::PageDown, M::NONE);
    let s = screen(&mut a);
    assert!(!s.contains("punkt000") && s.contains("punkt040"), "one page on:\n{s}");
    key(&mut a, KeyCode::PageUp, M::NONE);
    assert!(screen(&mut a).contains("punkt000"));
    for _ in 0..20 {
        key(&mut a, KeyCode::PageDown, M::NONE);
    }
    let s = screen(&mut a);
    assert!(s.contains("punkt199") && s.contains("punkt180"), "the last page stays full:\n{s}");
}

#[test]
fn the_selected_note_stays_selected_when_files_appear() {
    let d = tmp("sel");
    for f in ["m.md", "n.md"] {
        fs::write(d.join("config/notes").join(f), "x\n").unwrap();
    }
    let mut a = app(&d, &[]);
    key(&mut a, KeyCode::Char('2'), M::ALT);
    key(&mut a, KeyCode::Down, M::NONE);
    assert_eq!(a.notes.rows[a.notes.selected].rel, Path::new("n.md"));
    fs::write(d.join("config/notes/a.md"), "neu\n").unwrap();
    a.tick(Instant::now() + Duration::from_secs(60));
    assert_eq!(a.notes.rows.len(), 3);
    assert_eq!(a.notes.rows[a.notes.selected].rel, Path::new("n.md"));
    // Gone: the selection stays inside the list.
    fs::remove_file(d.join("config/notes/n.md")).unwrap();
    a.tick(Instant::now() + Duration::from_secs(120));
    assert_eq!(a.notes.selected, 1);
}

#[test]
fn a_line_number_after_a_notes_name_is_used() {
    let d = tmp("noteline");
    fs::write(d.join("config/notes/beispiel.c"), "eins\nzwei\ndrei\n").unwrap();
    let mut a = app(&d, &[]);
    key(&mut a, KeyCode::Char('n'), M::CONTROL | M::SHIFT);
    typ(&mut a, "beispiel.c:3");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(text(&a).starts_with("eins"), "{}", text(&a));
    assert_eq!(selected(&a).0, 10);
}

#[test]
fn back_returns_from_goto_line() {
    let d = tmp("gline");
    let mut a = app(&d, &[]);
    let i = a.active;
    fs::write(d.join("p/l.txt"), "x\n".repeat(50)).unwrap();
    a.open(&d.join("p/l.txt"));
    assert_ne!(a.active, i);
    key(&mut a, KeyCode::Down, M::NONE);
    key(&mut a, KeyCode::Char('g'), M::CONTROL);
    typ(&mut a, "40");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(selected(&a).0, 78);
    a.nav_back();
    assert_eq!(selected(&a).0, 2);
    a.nav_forward();
    assert_eq!(selected(&a).0, 78);
}

#[test]
fn goto_line_moves_in_the_reading_view() {
    let d = tmp("gread");
    fs::write(d.join("config/notes/l.md"), "- p\n".repeat(90)).unwrap();
    let mut a = app(&d, &[]);
    assert!(a.open_note("l.md"));
    screen(&mut a);
    key(&mut a, KeyCode::Char('g'), M::CONTROL);
    typ(&mut a, "70");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(a.docs[a.active].reading.as_ref().unwrap().cursor, 69);
    assert!(screen(&mut a).contains("70:1"), "as the status bar counts");
}
