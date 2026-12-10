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
