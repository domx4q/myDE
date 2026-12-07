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
        if let Overlay::FindPath(st) = &a.overlay {
            if st.done && st.due.is_none() {
                break;
            }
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

/// Notes search (Ctrl+Shift+F from the notes window) for `query`: names of the files with hits.
fn notes_search(a: &mut App, query: &str) -> Vec<String> {
    key(a, KeyCode::Char('2'), M::ALT);
    key(a, KeyCode::Char('f'), M::CONTROL | M::SHIFT);
    for c in query.chars() {
        key(a, KeyCode::Char(c), M::NONE);
    }
    let t0 = Instant::now();
    loop {
        a.tick(Instant::now() + Duration::from_secs(1));
        if let Overlay::FindPath(st) = &a.overlay {
            if st.done && st.due.is_none() {
                assert!(st.notes, "notes scope");
                let mut names: Vec<String> =
                    st.hits.iter().map(|h| h.path.file_name().unwrap().to_string_lossy().into_owned()).collect();
                names.dedup();
                return names;
            }
        }
        assert!(t0.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn notes_search_skips_image_info_and_huge_files() {
    let (d, mut a) = media_app("search-img", "pdf_text = [\"myde-gibt-es-nicht\"]");
    fs::write(d.join("config/notes/bild.png"), png(4, 4)).unwrap();
    fs::write(d.join("config/notes/riesig.txt"), "Betrachter\n".repeat(1_000_000)).unwrap();
    fs::write(d.join("config/notes/klein.md"), "Betrachter\n").unwrap();
    assert!(a.open_note("bild.png"));
    assert_eq!(notes_search(&mut a, "Betrachter"), ["klein.md"], "not the info line of the open picture");
}

#[test]
fn notes_search_hit_in_the_reading_view_goes_to_that_occurrence() {
    let (d, mut a) = media_app("search-nth", "pdf_text = [\"myde-gibt-es-nicht\"]");
    fs::write(d.join("config/notes/z.md"), "# Titel\n\nErst Zombie hier.\n\nText\n\nDann **Zombie** dort.\n").unwrap();
    assert_eq!(notes_search(&mut a, "Zombie"), ["z.md"]);
    key(&mut a, KeyCode::Down, M::NONE);
    key(&mut a, KeyCode::Enter, M::NONE);
    draw(&mut a);
    let r = a.docs[a.active].reading.as_ref().expect("reading view");
    let line = &r.out.texts()[r.cursor];
    assert!(line.contains("Dann"), "second hit, not the first line with the word: {line:?}");
}

// ---- images (Task 2) ----

/// A PNG header claiming `w`×`h` pixels (enough for the info line and kitty, which decodes it).
fn png(w: u32, h: u32) -> Vec<u8> {
    let mut v = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
    v.extend_from_slice(&w.to_be_bytes());
    v.extend_from_slice(&h.to_be_bytes());
    v.extend_from_slice(&[8, 6, 0, 0, 0]);
    v.extend(std::iter::repeat_n(0u8, 3000));
    v
}

fn draw(a: &mut App) {
    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(100, 30)).unwrap();
    term.draw(|f| a.render(f)).unwrap();
}

#[test]
fn image_note_info_line() {
    let (d, mut a) = media_app("img-info", "");
    fs::write(d.join("config/notes/bild.png"), png(800, 600)).unwrap();
    fs::write(d.join("config/notes/foto.jpg"), b"\xff\xd8\xff\xe0 jpeg").unwrap();
    assert!(a.open_note("bild.png"));
    assert_eq!(a.docs[a.active].title(), "Notiz: bild.png");
    let t = text(&a);
    assert!(t.contains("PNG") && t.contains("800×600 Pixel") && t.contains("F4"), "{t}");
    assert!(a.open_note("foto.jpg"));
    assert!(text(&a).contains("JPG"), "{}", text(&a));
}

#[test]
fn graphics_only_on_change_and_deleted_on_leave() {
    let (d, mut a) = media_app("img-kitty", "");
    fs::write(d.join("config/notes/bild.png"), png(80, 40)).unwrap();
    fs::write(d.join("config/notes/foto.jpg"), b"\xff\xd8\xff\xe0 jpeg").unwrap();
    fs::write(d.join("config/notes/text.md"), "# T\n").unwrap();
    a.graphics = true;
    assert!(a.open_note("bild.png"));
    draw(&mut a);
    let first = String::from_utf8(a.graphics_update().expect("image sent")).unwrap();
    assert!(first.contains("\x1b_Ga=T,f=100"), "{first:?}");
    draw(&mut a);
    assert_eq!(a.graphics_update(), None, "unchanged: nothing sent");
    assert!(a.open_note("foto.jpg"));
    draw(&mut a);
    let gone = String::from_utf8(a.graphics_update().expect("deleted")).unwrap();
    assert!(gone.contains("a=d") && !gone.contains("a=T"), "JPEG: no image, old one deleted: {gone:?}");
    assert!(a.open_note("bild.png"));
    draw(&mut a);
    assert!(a.graphics_update().is_some());
    key(&mut a, KeyCode::Char('n'), M::CONTROL | M::SHIFT);
    draw(&mut a);
    assert!(String::from_utf8(a.graphics_update().expect("popup hides the image")).unwrap().contains("a=d"));
    let mut b = media_app("img-nokitty", "").1;
    fs::write(d.join("config/notes/bild.png"), png(80, 40)).unwrap();
    b.open_note("doc.pdf");
    draw(&mut b);
    assert_eq!(b.graphics_update(), None, "graphics off: never anything");
}

// ---- F4: the original in the viewer (Task 3) ----

fn wait_file(p: &Path) -> String {
    let t0 = Instant::now();
    loop {
        if let Ok(s) = fs::read_to_string(p) {
            if !s.is_empty() {
                return s;
            }
        }
        assert!(t0.elapsed() < Duration::from_secs(5), "{} not written", p.display());
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn f4_opens_the_original_in_the_viewer() {
    let d0 = tmp("viewer-scripts");
    let cmd = fake(&d0, "viewer", "");
    let (d, mut a) = media_app("viewer", &format!("pdf_text = [\"myde-gibt-es-nicht\"]\nviewer = {cmd}"));
    assert!(a.open_note("doc.pdf"));
    key(&mut a, KeyCode::F(4), M::NONE);
    assert_eq!(wait_file(&d0.join("viewer.args")), format!("{}\n", d.join("config/notes/doc.pdf").display()));
    assert!(a.status().unwrap().contains("Betrachter"), "{:?}", a.status());
    assert!(a.docs[a.active].doc.read_only.is_some(), "the text tab stays as it is");
}

#[test]
fn embedded_media_is_copied_privately() {
    let d0 = tmp("viewer-embedded");
    let cmd = fake(&d0, "viewer", "");
    let (_, mut a) = media_app("viewer-emb", &format!("pdf_text = [\"myde-gibt-es-nicht\"]\nviewer = {cmd}"));
    a.set_embedded_notes(vec![("folien.pdf".into(), PDF.to_vec())]);
    assert!(a.open_note("folien.pdf"));
    key(&mut a, KeyCode::F(4), M::NONE);
    let copy = PathBuf::from(wait_file(&d0.join("viewer.args")).trim_end());
    assert_eq!(copy.file_name().unwrap(), "folien.pdf");
    assert!(copy.starts_with(std::env::temp_dir()), "{}", copy.display());
    assert_eq!(fs::read(&copy).unwrap(), PDF);
}

#[test]
fn missing_own_viewer_points_to_the_setting() {
    let (_, mut a) = media_app("noviewer", "pdf_text = [\"myde-gibt-es-nicht\"]\nviewer = [\"myde-kein-betrachter\"]");
    assert!(a.open_note("doc.pdf"));
    key(&mut a, KeyCode::F(4), M::NONE);
    assert!(a.status().unwrap().contains("[notes] viewer"), "{:?}", a.status());
}

#[test]
fn pdf_with_only_page_breaks_explains_f4() {
    let (d, mut a) = media_app("scan", "pdf_text = [\"myde-gibt-es-nicht\"]");
    fs::create_dir_all(d.join("config/notes/.text")).unwrap();
    fs::write(d.join("config/notes/.text/doc.pdf.txt"), "\x0c\x0c\x0c").unwrap();
    assert!(a.open_note("doc.pdf"));
    assert!(text(&a).contains("Kein Text für doc.pdf"), "a scan has no text layer: {:?}", text(&a));
}
