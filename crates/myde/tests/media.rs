//! M5d: PDFs and images in the notes (Spec 7.6).

use myde::app::{App, Options};
use myde::overlay::Overlay;
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers as M};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-media-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(&d).unwrap();
    d
}

fn key(a: &mut App, code: KeyCode, mods: M) {
    a.handle_event(Event::Key(KeyEvent::new(code, mods)));
    a.after_event();
}

fn text(a: &App) -> String {
    a.docs[a.active].doc.rope().to_string()
}

const PDF: &[u8] = b"%PDF-1.4\n\x00\x01binary";

/// Notes folder with doc.pdf; `notes_toml` goes into config.toml under [notes].
fn media_app(name: &str, notes_toml: &str) -> (PathBuf, App) {
    let d = tmp(name);
    fs::create_dir_all(d.join("config/notes")).unwrap();
    fs::write(d.join("config/config.toml"), format!("[lsp]\ncommand = []\n\n[notes]\n{notes_toml}\n")).unwrap();
    fs::write(d.join("config/notes/doc.pdf"), PDF).unwrap();
    let a = App::new(Options {
        files: vec![],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    (d, a)
}

/// A fake program run as `sh <script>`: records its arguments, prints `out`.
fn fake(d: &Path, name: &str, out: &str) -> String {
    let script = d.join(name);
    let record = d.join(format!("{name}.args"));
    fs::write(&script, format!("printf '%s\\n' \"$@\" > '{}'\nprintf '{out}'\n", record.display())).unwrap();
    format!("[\"sh\", {:?}]", script.display().to_string())
}

#[test]
fn pdf_note_shows_prepared_text() {
    let (d, mut a) = media_app("prepared", "pdf_text = [\"myde-gibt-es-nicht\"]");
    fs::create_dir_all(d.join("config/notes/.text")).unwrap();
    fs::write(d.join("config/notes/.text/doc.pdf.txt"), "Seite eins\n\x0cSeite zwei\n\x0c").unwrap();
    assert!(a.open_note("doc.pdf"));
    assert_eq!(a.docs[a.active].title(), "Notiz: doc.pdf");
    assert_eq!(text(&a), "Seite eins\n── Seite 2 ──\nSeite zwei\n");
    key(&mut a, KeyCode::Char('x'), M::NONE);
    assert_eq!(text(&a), "Seite eins\n── Seite 2 ──\nSeite zwei\n");
    assert!(a.status().unwrap().contains("F4 öffnet das Original"), "{:?}", a.status());
}

#[test]
fn pdf_note_text_from_the_extractor() {
    let d0 = tmp("extractor-scripts");
    let cmd = fake(&d0, "pdftotext", "Aus pdftotext\\n\\fZwei\\n\\f");
    let (d, mut a) = media_app("extractor", &format!("pdf_text = {cmd}"));
    assert!(a.open_note("doc.pdf"));
    assert_eq!(text(&a), "Aus pdftotext\n── Seite 2 ──\nZwei\n");
    let args = fs::read_to_string(d0.join("pdftotext.args")).unwrap();
    assert_eq!(args, format!("{}\n-\n", d.join("config/notes/doc.pdf").display()));
}

#[test]
fn pdf_without_text_explains_f4() {
    let (_, mut a) = media_app("notext", "pdf_text = [\"myde-gibt-es-nicht\"]");
    assert!(a.open_note("doc.pdf"));
    assert!(text(&a).contains("Kein Text für doc.pdf"), "{}", text(&a));
    assert!(text(&a).contains("F4 öffnet das Original"));
    assert!(text(&a).contains("apt: poppler-utils"));
}

#[test]
fn pdf_note_is_not_reloaded_as_binary() {
    let (d, mut a) = media_app("noreload", "pdf_text = [\"myde-gibt-es-nicht\"]");
    fs::create_dir_all(d.join("config/notes/.text")).unwrap();
    fs::write(d.join("config/notes/.text/doc.pdf.txt"), "Text\n").unwrap();
    assert!(a.open_note("doc.pdf"));
    fs::write(d.join("config/notes/doc.pdf"), b"%PDF-1.5 neu\x00\x02 laenger").unwrap();
    a.tick(Instant::now() + Duration::from_secs(2));
    assert_eq!(text(&a), "Text\n");
    assert!(a.docs[a.active].doc.read_only.is_some());
}

#[test]
fn notes_search_finds_pdf_text() {
    let (d, mut a) = media_app("search", "pdf_text = [\"myde-gibt-es-nicht\"]");
    fs::create_dir_all(d.join("config/notes/.text")).unwrap();
    fs::write(d.join("config/notes/.text/doc.pdf.txt"), "Eins\n\x0cZombieprozess hier\n\x0c").unwrap();
    key(&mut a, KeyCode::Char('2'), M::ALT);
    key(&mut a, KeyCode::Char('f'), M::CONTROL | M::SHIFT);
    for c in "Zombie".chars() {
        key(&mut a, KeyCode::Char(c), M::NONE);
    }
    let t0 = Instant::now();
    loop {
        a.tick(Instant::now() + Duration::from_secs(1));
        if let Overlay::FindPath(st) = &a.overlay
            && st.done
            && st.due.is_none()
        {
            break;
        }
        assert!(t0.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(5));
    }
    let hits: Vec<(String, usize)> = match &a.overlay {
        Overlay::FindPath(st) => {
            st.hits.iter().map(|h| (h.path.file_name().unwrap().to_string_lossy().into_owned(), h.line)).collect()
        }
        _ => Vec::new(),
    };
    assert_eq!(hits, [("doc.pdf".to_string(), 2)], "line 2 of the shown text (after the page line)");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(a.docs[a.active].title(), "Notiz: doc.pdf");
    let dv = &a.docs[a.active];
    assert_eq!(dv.doc.rope().char_to_line(dv.doc.sels().primary().from()), 2);
}
