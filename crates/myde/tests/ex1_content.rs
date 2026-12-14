//! Exam content (round ex1): the glossary topics for the shell/network/crypto and hardware courses
//! found with real keys, and the exam templates (Markdown answer file, PBM/XBM in C) expanded by
//! abbreviation + Tab; the C ones are compiled and run.

use myde::app::{App, Options};
use myde::overlay::Overlay;
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers as M};
use std::fs;
use std::path::{Path, PathBuf};

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-ex1c-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(d.join("config")).unwrap();
    fs::write(d.join("config/config.toml"), "[lsp]\ncommand = []\n").unwrap();
    d
}

fn app(d: &Path, file: &str, text: &str) -> App {
    fs::write(d.join(file), text).unwrap();
    App::new(Options {
        files: vec![d.join(file)],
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

fn text(a: &App) -> String {
    a.docs[a.active].doc.rope().to_string()
}

fn has(tool: &str) -> bool {
    std::process::Command::new(tool).arg("--version").output().is_ok_and(|o| o.status.success())
}

/// Shift+F1, a German description, Enter: the entry opens and Ctrl+C copies it.
#[test]
fn glossary_finds_exam_topics_with_real_keys() {
    for (query, title, copied) in [
        ("netzmaske", "Netz · CIDR / Netzmaske", "255.255.240.0"),
        ("datei minus löschen", "Bash · rm -- / rm ./-datei", "rm ./'-r *'"),
        ("port weiterleiten", "Netz · ssh -L / -R / -D (Port weiterleiten)", "ssh -R"),
        ("struct größe padding", "HP · struct-Padding / Alignment", "sizeof 24"),
        ("rsa schlüssel berechnen", "Krypto · RSA", "e·d ≡ 1 (mod φ)"),
    ] {
        let d = tmp("glossary");
        let mut a = app(&d, "a.c", "int x;\n");
        key(&mut a, KeyCode::F(1), M::SHIFT);
        assert!(matches!(&a.overlay, Overlay::Goto(_)), "glossary popup");
        typ(&mut a, query);
        key(&mut a, KeyCode::Enter, M::NONE);
        let Overlay::Doc(s) = &a.overlay else { panic!("{query}: no entry window") };
        assert_eq!(s.title, title, "{query}");
        key(&mut a, KeyCode::Char('c'), M::CONTROL);
        assert!(a.clipboard.get().0.contains(copied), "{query}: {:?}", a.clipboard.get().0);
    }
}

/// `kl` + Tab in a Markdown file: the fields come in order title, name, Matrikelnummer.
#[cfg(feature = "templates")]
#[test]
fn kl_template_lays_out_an_answer_file() {
    let d = tmp("kl");
    let mut a = app(&d, "antworten.md", "");
    if a.docs[a.active].doc.lang.id != "markdown" {
        return eprintln!("Markdown nicht eingebaut – übersprungen");
    }
    typ(&mut a, "kl");
    key(&mut a, KeyCode::Tab, M::NONE);
    assert!(a.in_template(), "field session:\n{}", text(&a));
    typ(&mut a, "Datenbanken");
    key(&mut a, KeyCode::Tab, M::NONE);
    typ(&mut a, "Erika Muster");
    key(&mut a, KeyCode::Tab, M::NONE);
    typ(&mut a, "1234567");
    key(&mut a, KeyCode::Tab, M::NONE);
    typ(&mut a, "Antwort a");
    let t = text(&a);
    for want in [
        "# Klausur Datenbanken\n",
        "- Name: Erika Muster\n",
        "- Matrikelnummer: 1234567\n",
        "## Aufgabe 1\n\n### (a)\n\nAntwort a\n\n### (b)\n",
        "```c\n",
    ] {
        assert!(t.contains(want), "{want:?} missing in:\n{t}");
    }
    assert!(!t.contains('$'), "a field marker is left:\n{t}");
}

/// Expands `abbr` + Tab in an empty C file and returns the text.
#[cfg(feature = "templates")]
fn expand_c(name: &str, abbr: &str) -> (PathBuf, String) {
    let d = tmp(name);
    let mut a = app(&d, "bild.c", "");
    typ(&mut a, abbr);
    key(&mut a, KeyCode::Tab, M::NONE);
    let t = text(&a);
    assert_ne!(t, abbr, "{abbr} did not expand");
    (d, t)
}

/// Compiles `src` with warnings as errors and runs it in `d`; None when gcc is missing.
#[cfg(feature = "templates")]
fn compile_and_run(d: &Path, src: &str) -> Option<Vec<u8>> {
    if !has("gcc") {
        eprintln!("gcc fehlt – übersprungen");
        return None;
    }
    fs::write(d.join("t.c"), src).unwrap();
    let out = std::process::Command::new("gcc")
        .args(["-std=c99", "-Wall", "-Wextra", "-Werror", "t.c", "-o", "t"])
        .current_dir(d)
        .output()
        .unwrap();
    assert!(out.status.success(), "gcc:\n{}\n{src}", String::from_utf8_lossy(&out.stderr));
    let run = std::process::Command::new(d.join("t")).current_dir(d).output().unwrap();
    assert!(run.status.success(), "{}", String::from_utf8_lossy(&run.stderr));
    Some(run.stdout)
}

/// `pbm` + Tab: the functions write a P4 file, MSB first, each row padded to whole bytes.
#[cfg(feature = "templates")]
#[test]
fn pbm_template_writes_a_correct_p4_image() {
    let (d, t) = expand_c("pbm", "pbm");
    let main = "\nint main(void) {\n    pbm_open(10, 3, \"t.pbm\");\n    pbm_line(\"X        X\");\n    \
                pbm_line(\" XX    XX \");\n    pbm_line(\"XXXXXXXXXX\");\n    pbm_close();\n    return 0;\n}\n";
    if compile_and_run(&d, &(t + main)).is_none() {
        return;
    }
    let mut want = b"P4\n10 3\n".to_vec();
    want.extend([0x80, 0x40, 0x61, 0x80, 0xff, 0xc0]);
    assert_eq!(fs::read(d.join("t.pbm")).unwrap(), want);
}

/// `xbm` + Tab: an XBM array (LSB first) printed as text.
#[cfg(feature = "templates")]
#[test]
fn xbm_template_prints_the_image_as_text() {
    let (d, t) = expand_c("xbm", "xbm");
    let main = "\nstatic unsigned char t_bits[] = { 0x01, 0x02, 0x86, 0x01, 0xff, 0x03 };\n\
                int main(void) {\n    xbm_print(10, 3, t_bits);\n    return 0;\n}\n";
    let Some(out) = compile_and_run(&d, &(t + main)) else { return };
    assert_eq!(String::from_utf8(out).unwrap(), "X        X\n XX    XX \nXXXXXXXXXX\n");
}
