//! Picture window (round ex2): a C file without an XBM array of its own shows the picture of its
//! first `#include "name.xbm"` in the same folder.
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
    let d = std::env::temp_dir().join(format!("myde-ex2-media-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(d.join("proj/sub")).unwrap();
    fs::create_dir_all(d.join("config")).unwrap();
    fs::write(d.join("config/config.toml"), "[lsp]\ncommand = []\n\n[editor]\nautosave_idle_ms = 60000\n").unwrap();
    d
}

fn app(d: &Path, file: &str) -> App {
    App::new(Options {
        files: vec![d.join("proj").join(file)],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    })
}

fn key(a: &mut App, code: KeyCode, mods: M) {
    a.handle_event(Event::Key(KeyEvent::new(code, mods)));
    a.after_event();
}

/// Ctrl+Shift+A „Bildvorschau“ Enter, with real keys.
fn preview_action(a: &mut App) {
    key(a, KeyCode::Char('a'), M::CONTROL | M::SHIFT);
    for c in "Bildvorschau".chars() {
        key(a, KeyCode::Char(c), M::NONE);
    }
    key(a, KeyCode::Enter, M::NONE);
}

fn screen(a: &mut App) -> (String, Buffer) {
    let mut term = Terminal::new(TestBackend::new(120, 30)).unwrap();
    term.draw(|f| a.render(f)).unwrap();
    let buf = term.backend().buffer().clone();
    let text = (0..buf.area.height)
        .map(|y| (0..buf.area.width).map(|x| buf[(x, y)].symbol().to_string()).collect::<String>() + "\n")
        .collect();
    (text, buf)
}

/// Colors (upper, lower pixel) of the first half-block cell of the picture.
fn first_block(buf: &Buffer) -> Option<(Color, Color)> {
    let area = buf.area;
    (0..area.height).flat_map(|y| (0..area.width).map(move |x| (x, y))).find_map(|(x, y)| {
        let c = &buf[(x, y)];
        (c.symbol() == "▀").then_some((c.fg, c.bg))
    })
}

const BLACK: Color = Color::Rgb(0, 0, 0);
const WHITE: Color = Color::Rgb(255, 255, 255);

/// 8×2, upper row white, lower row black.
const XBM: &str = "#define bild_width 8\n#define bild_height 2\nstatic unsigned char bild_bits[] = { 0x00, 0xff };\n";
/// The same inverted.
const XBM2: &str = "#define bild_width 8\n#define bild_height 2\nstatic unsigned char bild_bits[] = { 0xff, 0x00 };\n";

fn main_c(includes: &str) -> String {
    format!(
        "#include <stdio.h>\n{includes}\nint main(void)\n{{\n  printf(\"%d\\n\", bild_width);\n  \
         return bild_bits[0];\n}}\n"
    )
}

#[test]
fn a_c_file_shows_the_xbm_it_includes_and_follows_it() {
    let d = tmp("incl");
    fs::write(d.join("proj/bild.xbm"), XBM).unwrap();
    fs::write(d.join("proj/aufgabe.c"), main_c("#include \"bild.xbm\"")).unwrap();
    let mut a = app(&d, "aufgabe.c");
    preview_action(&mut a);
    let status = a.status().unwrap_or_default().to_string();
    assert!(status.contains("Bildvorschau: bild.xbm") && status.contains("#include in aufgabe.c"), "{status}");
    let (text, buf) = screen(&mut a);
    assert!(text.contains("Bildvorschau bild.xbm (Esc)") && text.contains("XBM 8×2 Pixel"), "{text}");
    assert_eq!(first_block(&buf), Some((WHITE, WHITE)), "{text}");
    // A program (or the user) rewrites the picture: the window follows the .xbm file.
    fs::write(d.join("proj/bild.xbm"), XBM2).unwrap();
    a.tick(Instant::now() + Duration::from_secs(1));
    a.after_event();
    assert_eq!(first_block(&screen(&mut a).1), Some((BLACK, BLACK)));
    // The action again in the C file closes the window.
    preview_action(&mut a);
    assert_eq!(a.status(), Some("Bildvorschau geschlossen"));
    assert_eq!(first_block(&screen(&mut a).1), None);
}

/// Exact rule: only the first `.xbm` include counts, only a plain name in the same folder, only
/// an existing file, and an XBM array of the C file's own wins. Else the C file itself as before.
#[test]
fn only_the_first_existing_xbm_include_beside_the_file_counts() {
    for (name, includes, own) in [
        ("first", "#include \"fehlt.xbm\"\n#include \"bild.xbm\"", false),
        ("folder", "#include \"sub/bild.xbm\"", false),
        ("angle", "#include <bild.xbm>", false),
        ("comment", "// #include \"bild.xbm\"", false),
        ("own", "#include \"bild.xbm\"\n#define p_width 8\n#define p_height 1\nstatic char p_bits[] = { 0x0f };", true),
    ] {
        let d = tmp(name);
        fs::write(d.join("proj/bild.xbm"), XBM).unwrap();
        fs::write(d.join("proj/sub/bild.xbm"), XBM).unwrap();
        fs::write(d.join("proj/aufgabe.c"), main_c(includes)).unwrap();
        let mut a = app(&d, "aufgabe.c");
        preview_action(&mut a);
        let (text, _) = screen(&mut a);
        assert!(text.contains("Bildvorschau aufgabe.c (Esc)"), "{name}: {text}");
        let shown = if own { "XBM 8×1 Pixel" } else { "keine PBM/PGM/PPM- oder XBM-Grafik" };
        assert!(text.contains(shown), "{name}: {text}");
    }
}

/// The include is read from the tab's unsaved text, like the picture of an XBM tab.
#[test]
fn the_include_typed_but_not_saved_counts() {
    let d = tmp("typed");
    fs::write(d.join("proj/bild.xbm"), XBM).unwrap();
    fs::write(d.join("proj/aufgabe.c"), "int main(void) { return 0; }\n").unwrap();
    let mut a = app(&d, "aufgabe.c");
    for c in "#include \"bild.xbm\"\n".chars() {
        let code = if c == '\n' { KeyCode::Enter } else { KeyCode::Char(c) };
        key(&mut a, code, M::NONE);
    }
    preview_action(&mut a);
    assert!(screen(&mut a).0.contains("Bildvorschau bild.xbm (Esc)"), "{:?}", a.status());
}

/// A typical task: the program includes the picture and prints it as text; Shift+F10 gives the
/// exact text, and the picture window from the same C file shows the included picture.
#[cfg(feature = "run")]
#[test]
fn a_program_printing_its_included_xbm_and_the_preview_agree() {
    let gcc = std::process::Command::new("gcc").arg("--version").output().is_ok_and(|o| o.status.success());
    if !gcc {
        return eprintln!("gcc fehlt – übersprungen");
    }
    let d = tmp("run");
    fs::write(d.join("proj/compile_flags.txt"), "-Wall\n").unwrap();
    // 10×3: a frame of X with a gap, LSB first, two bytes per row.
    let xbm = "#define bild_width 10\n#define bild_height 3\n\
               static unsigned char bild_bits[] = {\n   0xff, 0x03, 0x01, 0x02, 0xff, 0x03 };\n";
    fs::write(d.join("proj/bild.xbm"), xbm).unwrap();
    let src = "#include <stdio.h>\n#include \"bild.xbm\"\n\nint main(void)\n{\n  \
               int bytes = (bild_width + 7) / 8;\n  for (int y = 0; y < bild_height; y++) {\n    \
               for (int x = 0; x < bild_width; x++)\n      \
               putchar(bild_bits[y * bytes + x / 8] & (1 << (x % 8)) ? 'X' : '.');\n    putchar('\\n');\n  }\n  \
               return 0;\n}\n";
    fs::write(d.join("proj/zeigen.c"), src).unwrap();
    let mut a = app(&d, "zeigen.c");
    key(&mut a, KeyCode::F(10), M::SHIFT);
    let end = Instant::now() + Duration::from_secs(60);
    while !a.run.console.text().contains("Prozess beendet") {
        assert!(Instant::now() < end, "{}", a.run.console.text());
        std::thread::sleep(Duration::from_millis(10));
        a.tick(Instant::now());
        a.after_event();
    }
    let text = a.run.console.text();
    assert!(text.contains("XXXXXXXXXX\nX........X\nXXXXXXXXXX\n"), "{text}");
    key(&mut a, KeyCode::Esc, M::NONE);
    preview_action(&mut a);
    let (text, buf) = screen(&mut a);
    assert!(text.contains("Bildvorschau bild.xbm (Esc)") && text.contains("XBM 10×3 Pixel"), "{text}");
    assert_eq!(first_block(&buf), Some((BLACK, BLACK)), "{text}");
}

/// The included picture must really lie in the C file's folder: a link out of it is not followed
/// (a project from elsewhere could point at any file), a FIFO named `.xbm` never blocks, `../` is
/// no plain name. A link to a picture inside the folder is fine.
#[test]
fn an_include_leading_out_of_the_folder_is_not_shown() {
    let d = tmp("link");
    let outside = d.join("outside");
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("geheim.xbm"), XBM).unwrap();
    let p = d.join("proj");
    fs::write(p.join("echt.xbm"), XBM).unwrap();
    std::os::unix::fs::symlink(outside.join("geheim.xbm"), p.join("raus.xbm")).unwrap();
    std::os::unix::fs::symlink(p.join("echt.xbm"), p.join("drin.xbm")).unwrap();
    let _ = std::process::Command::new("mkfifo").arg(p.join("fifo.xbm")).status();
    for (include, shown) in [
        ("raus.xbm", None),
        ("../outside/geheim.xbm", None),
        ("fifo.xbm", None),
        ("drin.xbm", Some("drin.xbm")),
        ("echt.xbm", Some("echt.xbm")),
    ] {
        fs::write(p.join("t.c"), main_c(&format!("#include \"{include}\""))).unwrap();
        let mut a = app(&d, "t.c");
        let t = Instant::now();
        preview_action(&mut a);
        assert!(t.elapsed() < Duration::from_secs(2), "{include}");
        let st = a.status().unwrap_or_default().to_string();
        match shown {
            Some(w) => assert!(st.contains(&format!("Bildvorschau: {w}")), "{include}: {st}"),
            None => assert!(st.contains("Bildvorschau: t.c") && !st.contains(".xbm"), "{include}: {st}"),
        }
    }
}
