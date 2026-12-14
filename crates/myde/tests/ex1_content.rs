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
        ("struct größe padding", "Hardware · struct-Padding / Alignment", "sizeof 24"),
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

/// `pbm` + Tab: one call writes a whole P4 file from text rows, MSB first, each row padded to
/// whole bytes; a row of the wrong length is refused.
#[cfg(feature = "templates")]
#[test]
fn pbm_template_writes_a_correct_p4_image() {
    let (d, t) = expand_c("pbm", "pbm");
    let main = "\nint main(void) {\n    const char *rahmen[] = { \"#.........#\", \".#.......#.\", \
                \"###########\" };\n    if (bild_schreiben(\"t.pbm\", 11, 3, rahmen) != 0)\n        return 1;\n    \
                const char *kurz[] = { \"##\" };\n    return bild_schreiben(\"u.pbm\", 3, 1, kurz) == -1 ? 0 : 2;\n}\n";
    if compile_and_run(&d, &(t + main)).is_none() {
        return;
    }
    let mut want = b"P4\n11 3\n".to_vec();
    want.extend([0x80, 0x20, 0x40, 0x40, 0xff, 0xe0]);
    assert_eq!(fs::read(d.join("t.pbm")).unwrap(), want);
}

/// `pxbm` + Tab: an XBM array (LSB first) printed as text.
#[cfg(feature = "templates")]
#[test]
fn xbm_template_prints_the_image_as_text() {
    let (d, t) = expand_c("xbm", "pxbm");
    let main = "\nstatic unsigned char t_bits[] = { 0x01, 0x02, 0x86, 0x01, 0xff, 0x03 };\n\
                int main(void) {\n    xbm_print(10, 3, t_bits);\n    return 0;\n}\n";
    let Some(out) = compile_and_run(&d, &(t + main)) else { return };
    assert_eq!(String::from_utf8(out).unwrap(), "X        X\n XX    XX \nXXXXXXXXXX\n");
}

/// The `[tools.abgabe]` block of the manual's "Eigene Aktionen".
fn abgabe_block() -> String {
    let manual = include_str!("../../../docs/anleitung.md");
    let rest = manual.split("```toml\n[tools.abgabe]\n").nth(1).expect("abgabe block in the manual");
    format!("[tools.abgabe]\n{}", rest.split("```").next().unwrap())
}

/// Runs the block's command like the tool would, but with HOME in `home` (no real home touched).
fn run_abgabe(home: &Path, root: &Path) -> std::process::Output {
    let cfg: toml::Table = abgabe_block().parse().unwrap();
    let argv: Vec<String> = cfg["tools"]["abgabe"]["command"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().replace("{root}", &root.display().to_string()))
        .collect();
    std::process::Command::new(&argv[0]).args(&argv[1..]).env("HOME", home).output().unwrap()
}

/// The hand-in example of the manual is a valid tool, and its script packs sources and answers
/// (spaces, a file named `-r *`, a symlink) without build output, programs and old archives,
/// and prints SHA-256 and MD5 of the archive.
#[test]
fn manual_abgabe_tool_packs_the_project_and_prints_both_checksums() {
    let d = tmp("abgabe");
    fs::write(d.join("config/config.toml"), format!("[lsp]\ncommand = []\n\n{}", abgabe_block())).unwrap();
    let mut a = app(&d, "a.c", "int x;\n");
    assert!(a.status().is_none(), "{:?}", a.status());
    a.open_goto(myde::goto::GotoTab::Actions);
    let Overlay::Goto(st) = &a.overlay else { panic!("no action list") };
    assert!(st.items.iter().any(|i| i.name == "Tool: abgabe"), "not in Ctrl+Shift+A");
    if !["bash", "tar", "gzip", "sha256sum", "md5sum"].iter().all(|t| has(t)) {
        return eprintln!("bash/tar/gzip/coreutils fehlen – übersprungen");
    }
    let home = d.join("home");
    let p = home.join("klausur/mein projekt");
    for dir in ["build", ".myde", ".git", "sub"] {
        fs::create_dir_all(p.join(dir)).unwrap();
    }
    for (f, body) in [
        ("a 1.c", &b"int main(void) { return 0; }\n"[..]),
        ("-r *", b"x\n"),
        ("antwort.md", b"# Klausur\n"),
        ("sub/build", b"echo kein Ordner\n"),
        ("build/prog", b"\x7fELF.."),
        ("prog", b"\x7fELF.."),
        ("a.o", b"o"),
        (".myde/session", b"s"),
        (".git/HEAD", b"h"),
        ("abgabe-alt.tar.gz", b"alt"),
        // Binary data starting with NUL bytes, and almost an ELF header: both are packed.
        ("daten.bin", b"\0\0\0\x01"),
        ("fast", b"\x7fELX"),
    ] {
        fs::write(p.join(f), body).unwrap();
    }
    std::os::unix::fs::symlink("a 1.c", p.join("link.c")).unwrap();
    let out = run_abgabe(&home, &p);
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    assert!(out.status.success(), "{stdout}{}", String::from_utf8_lossy(&out.stderr));
    assert!(out.stderr.is_empty(), "no warning in the result window: {}", String::from_utf8_lossy(&out.stderr));
    let archive: Vec<PathBuf> = fs::read_dir(&home)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|f| f.file_name().unwrap().to_string_lossy().starts_with("abgabe-mein projekt-"))
        .collect();
    assert_eq!(archive.len(), 1, "{archive:?}\n{stdout}");
    let list = std::process::Command::new("tar").arg("-tzf").arg(&archive[0]).output().unwrap();
    let mut names: Vec<String> = String::from_utf8_lossy(&list.stdout).lines().map(String::from).collect();
    names.sort();
    let want = ["-r *", "a 1.c", "antwort.md", "daten.bin", "fast", "link.c", "sub/build"]
        .map(|f| format!("./mein projekt/{f}"));
    let mut want = want.to_vec();
    want.sort();
    assert_eq!(names, want, "{stdout}");
    let sum = |tool: &str| {
        let o = std::process::Command::new(tool).arg(&archive[0]).output().unwrap();
        String::from_utf8_lossy(&o.stdout).split(' ').next().unwrap().to_string()
    };
    assert!(stdout.contains(&format!("sha256: {}\n", sum("sha256sum"))), "{stdout}");
    assert!(stdout.contains(&format!("md5:    {}\n", sum("md5sum"))), "{stdout}");
    assert!(stdout.contains("  ./mein projekt/-r *\n"), "content listed: {stdout}");

    // An empty project says so; the home folder itself is refused.
    fs::create_dir_all(home.join("leer")).unwrap();
    let out = run_abgabe(&home, &home.join("leer"));
    assert!(out.status.success() && String::from_utf8_lossy(&out.stdout).contains("(leer"), "{out:?}");
    let out = run_abgabe(&home, &home);
    assert!(!out.status.success() && String::from_utf8_lossy(&out.stdout).contains("Abbruch"), "{out:?}");
}

/// Every table row of the manual is one line (a `'\n'` written with a real line break split one).
#[test]
fn manual_table_rows_are_whole() {
    let manual = include_str!("../../../docs/anleitung.md");
    let mut code = false;
    for (i, line) in manual.lines().enumerate() {
        code ^= line.starts_with("```");
        if !code && line.starts_with('|') {
            assert!(line.trim_end().ends_with('|'), "line {}: table row broken: {line}", i + 1);
        }
    }
}
