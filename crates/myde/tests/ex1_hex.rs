//! Read-only hex view (round ex1): binary files open in it, `myDE.HexView` switches any tab, and
//! nothing of the dump ever reaches the file, the journal, Local History or a language server.

use myde::app::{App, Options};
use myde::overlay::Overlay;
use myde_lsp::serde_json::json;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers as M};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-ex1hex-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(d.join("config")).unwrap();
    d
}

/// `extra` goes below `[lsp] command = []` in config.toml (e.g. an `[editor]` section).
fn app_cfg(d: &Path, files: &[&str], extra: &str) -> App {
    fs::write(d.join("config/config.toml"), format!("[lsp]\ncommand = []\n{extra}")).unwrap();
    App::new(Options {
        files: files.iter().map(|f| d.join(f)).collect(),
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

fn ctrl(a: &mut App, c: char) {
    key(a, KeyCode::Char(c), M::CONTROL);
}

/// Ctrl+Shift+A „Hex-Ansicht“ Enter, as the user does it.
fn toggle(a: &mut App) {
    key(a, KeyCode::Char('a'), M::CONTROL | M::SHIFT);
    assert!(matches!(a.overlay, Overlay::Goto(_)), "Ctrl+Shift+A opens the action list");
    typ(a, "Hex-Ansicht");
    key(a, KeyCode::Enter, M::NONE);
    assert!(matches!(a.overlay, Overlay::None));
}

fn text(a: &App) -> String {
    a.docs[a.active].doc.rope().to_string()
}

fn screen(a: &mut App, w: u16, h: u16) -> Vec<String> {
    let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
    t.draw(|f| a.render(f)).unwrap();
    let buf = t.backend().buffer().clone();
    (0..h).map(|y| (0..w).map(|x| buf[(x, y)].symbol().to_string()).collect()).collect()
}

/// A P4 image as an exam program writes it: header text, then packed bits with NUL bytes.
const PBM: &[u8] = b"P4\n14 14\n\0\0?\xf0@\x08\x80\x04\xff\xd9";

/// Every place myDE keeps text of a file besides the file itself.
fn journal_and_history_empty(d: &Path) -> bool {
    let files = |p: PathBuf| fs::read_dir(p).map(|r| r.count()).unwrap_or(0);
    files(d.join("state/journal")) == 0 && files(d.join("state/history")) == 0
}

#[test]
fn a_binary_file_opens_in_the_hex_view() {
    let d = tmp("open");
    fs::write(d.join("test.pbm"), PBM).unwrap();
    let mut a = app_cfg(&d, &["test.pbm"], "");
    let dv = &a.docs[0];
    assert!(dv.hex.is_some());
    assert_eq!(dv.doc.path, d.join("test.pbm"), "the real path stays (image preview, lookups)");
    assert_eq!(
        text(&a).lines().next().unwrap(),
        "00000000  50 34 0a 31 34 20 31 34  0a 00 00 3f f0 40 08 80  |P4.14 14...?.@..|"
    );
    assert!(text(&a).ends_with("\n00000013"), "total length last");
    assert_eq!(dv.title(), "test.pbm [hex]");
    assert!(a.status().is_some_and(|s| s.contains("Hex-Ansicht (schreibgeschützt), 19 Bytes")), "{:?}", a.status());
    let rows = screen(&mut a, 100, 12);
    assert!(rows[0].contains("test.pbm [hex]"), "tab label: {rows:?}");
    ctrl(&mut a, 'g');
    key(&mut a, KeyCode::Esc, M::NONE);
    let rows = screen(&mut a, 100, 12);
    assert!(rows.last().unwrap().contains("Hex-Ansicht (schreibgeschützt)"), "status bar: {rows:?}");
    assert!(!rows.last().unwrap().contains("[schreibgeschützt]"), "said once: {rows:?}");
    // 80 columns: the line is cut at the right edge like any long line, nothing breaks.
    let rows = screen(&mut a, 80, 12);
    assert!(rows.iter().any(|r| r.contains("00000000  50 34 0a")), "{rows:?}");
    let _ = fs::remove_dir_all(&d);
}

/// A P4 image whose pixel bytes hold no NUL is still an image, not ISO-8859-1 text.
#[test]
fn a_p4_image_without_nul_bytes_opens_in_the_hex_view_too() {
    let d = tmp("p4");
    fs::write(d.join("b.pbm"), b"P4\n14 2\n\xff\xfc\x81\x84").unwrap();
    let a = app_cfg(&d, &["b.pbm"], "");
    assert!(a.docs[0].hex.is_some());
    assert!(text(&a).starts_with("00000000  50 34 0a 31 34 20 32 0a  ff fc 81 84"), "{}", text(&a));
    // Switched off: the lossy text, read-only like any binary (see a_raw_p4_without_the_hex_view…).
    let a = app_cfg(&d, &["b.pbm"], "[editor]\nhex_view_binary = false\n");
    assert!(a.docs[0].hex.is_none() && a.docs[0].doc.read_only.as_deref() == Some("Binärdatei"));
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn hex_view_binary_false_keeps_the_lossy_text() {
    let d = tmp("off");
    fs::write(d.join("test.pbm"), PBM).unwrap();
    let a = app_cfg(&d, &["test.pbm"], "[editor]\nhex_view_binary = false\n");
    assert!(a.docs[0].hex.is_none());
    assert_eq!(a.docs[0].doc.read_only.as_deref(), Some("Binärdatei"));
    assert!(text(&a).starts_with("P4\n14 14\n"));
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn a_binary_toggles_to_its_lossy_text_and_back() {
    let d = tmp("bin-toggle");
    fs::write(d.join("test.pbm"), PBM).unwrap();
    let mut a = app_cfg(&d, &["test.pbm"], "");
    toggle(&mut a);
    assert!(a.docs[0].hex.is_none());
    assert!(text(&a).starts_with("P4\n14 14\n"));
    assert_eq!(a.docs[0].doc.read_only.as_deref(), Some("Binärdatei"));
    toggle(&mut a);
    assert!(a.docs[0].hex.is_some());
    assert!(text(&a).starts_with("00000000  50 34"));
    assert_eq!(a.docs.len(), 1, "one tab all along");
    assert_eq!(fs::read(d.join("test.pbm")).unwrap(), PBM);
    let _ = fs::remove_dir_all(&d);
}

/// A text file: the dump shows the bytes as saved (ü = c3 bc, CRLF = 0d 0a); typed text is saved
/// first, and the editor comes back with its undo history and marks.
#[test]
fn a_text_file_toggles_to_its_saved_bytes_and_back_with_undo_and_bookmarks() {
    let d = tmp("text-toggle");
    fs::write(d.join("a.c"), "int ü;\r\n").unwrap();
    let mut a = app_cfg(&d, &["a.c"], "");
    key(&mut a, KeyCode::F(11), M::NONE);
    assert_eq!(a.docs[0].doc.bookmarks().len(), 1);
    typ(&mut a, "x");
    assert!(a.docs[0].doc.is_dirty());
    toggle(&mut a);
    assert_eq!(fs::read(d.join("a.c")).unwrap(), "xint ü;\r\n".as_bytes(), "saved before");
    assert!(a.docs[0].hex.is_some());
    assert!(text(&a).starts_with("00000000  78 69 6e 74 20 c3 bc 3b  0d 0a"), "{}", text(&a));
    assert_eq!(a.docs[0].title(), "a.c [hex]");
    toggle(&mut a);
    assert!(a.docs[0].hex.is_none());
    assert_eq!(text(&a), "xint ü;\n");
    assert_eq!(a.docs[0].doc.bookmarks().len(), 1, "bookmark kept");
    ctrl(&mut a, 'z');
    assert_eq!(text(&a), "int ü;\n", "undo history kept");
    let _ = fs::remove_dir_all(&d);
}

/// The data-safety promise: no key, save, autosave, quit or signal path writes the dump to the
/// file, the journal or Local History. Checked for a binary file and a text file shown in hex.
#[test]
fn nothing_writes_the_dump_anywhere() {
    for (name, bytes, toggled) in [("test.pbm", PBM, false), ("a.c", b"int a;\n".as_slice(), true)] {
        for end in ["quit", "sigterm"] {
            let d = tmp("safe");
            fs::write(d.join(name), bytes).unwrap();
            fs::write(d.join("b.c"), "int b;\n").unwrap();
            let mut a = app_cfg(&d, &[name, "b.c"], "");
            a.activate(0);
            if toggled {
                toggle(&mut a);
            }
            assert!(a.docs[0].hex.is_some(), "{name}");
            let before = text(&a);
            // Typing, deleting, pasting, cutting, line actions, undo, format, completion.
            typ(&mut a, "zz\n");
            key(&mut a, KeyCode::Backspace, M::NONE);
            key(&mut a, KeyCode::Delete, M::NONE);
            key(&mut a, KeyCode::Enter, M::NONE);
            key(&mut a, KeyCode::Tab, M::NONE);
            ctrl(&mut a, 'a');
            ctrl(&mut a, 'c');
            ctrl(&mut a, 'v');
            ctrl(&mut a, 'x');
            ctrl(&mut a, 'd');
            ctrl(&mut a, 'y');
            ctrl(&mut a, 'z');
            key(&mut a, KeyCode::Char('z'), M::CONTROL | M::SHIFT);
            key(&mut a, KeyCode::Char('/'), M::CONTROL);
            key(&mut a, KeyCode::Char('l'), M::CONTROL | M::ALT);
            #[cfg(feature = "format")]
            assert!(a.status().is_some_and(|s| s.contains("Hex-Ansicht")), "{name}: format refused: {:?}", a.status());
            key(&mut a, KeyCode::Char(' '), M::CONTROL);
            assert_eq!(text(&a), before, "{name}: the dump is unchanged");
            assert!(!a.docs[0].doc.is_dirty());
            // Save, Save All, autosave, switching tabs.
            ctrl(&mut a, 's');
            a.save_all();
            a.tick(Instant::now() + Duration::from_secs(10));
            a.activate(1);
            a.activate(0);
            assert_eq!(fs::read(d.join(name)).unwrap(), bytes, "{name}: unchanged on disk");
            assert!(!matches!(a.overlay, Overlay::ExternalChange(_)), "{name}: no conflict");
            match end {
                "quit" => {
                    a.request_quit();
                    assert!(a.should_exit(), "{name}: quits without a question");
                }
                _ => a.force_quit(),
            }
            assert_eq!(fs::read(d.join(name)).unwrap(), bytes, "{name} {end}: unchanged on disk");
            assert!(journal_and_history_empty(&d), "{name} {end}: no journal, no Local History version");
            // The next start recovers nothing and opens the file as before.
            let a = app_cfg(&d, &[name], "");
            assert!(matches!(a.overlay, Overlay::None), "{name}: no recovery dialog");
            assert_eq!(fs::read(d.join(name)).unwrap(), bytes);
            let _ = fs::remove_dir_all(&d);
        }
    }
}

/// A tool with `output = "replace"` must never put its output into the hex view.
#[test]
fn a_replacing_tool_leaves_the_hex_view_alone() {
    let d = tmp("tool");
    fs::write(d.join("test.pbm"), PBM).unwrap();
    let tools = "[tools.ersetzen]\ncommand = [\"echo\", \"neu\"]\noutput = \"replace\"\n";
    let mut a = app_cfg(&d, &["test.pbm"], tools);
    let before = text(&a);
    myde::actions::dispatch(&mut a, "myDE.Tool.ersetzen");
    a.after_event();
    assert_eq!(text(&a), before);
    assert_eq!(fs::read(d.join("test.pbm")).unwrap(), PBM);
    let _ = fs::remove_dir_all(&d);
}

/// Language actions, bookmarks and breakpoints would take the dump's places for the file's.
#[test]
fn source_actions_are_refused_with_a_hint() {
    let d = tmp("refuse");
    fs::write(d.join("a.c"), "int a;\n").unwrap();
    let mut a = app_cfg(&d, &["a.c"], "");
    toggle(&mut a);
    for id in ["RenameElement", "GotoDeclaration", "ReformatCode", "ToggleBookmark", "ToggleLineBreakpoint", "Annotate"]
    {
        // A feature left out of this build leaves the key to others (Spec 11.1).
        if !a.action_on(id) {
            continue;
        }
        a.set_status("");
        assert!(myde::actions::dispatch(&mut a, id), "{id}: the key is used");
        assert!(a.status().is_some_and(|s| s.starts_with("Hex-Ansicht: nicht für den Dump")), "{id}: {:?}", a.status());
    }
    key(&mut a, KeyCode::F(11), M::NONE);
    assert!(a.docs[0].doc.bookmarks().is_empty());
    assert!(a.docs[0].doc.mark_lines().is_empty());
    let _ = fs::remove_dir_all(&d);
}

/// The language server forgets the file while the dump is shown and gets the text back after.
#[cfg(feature = "lsp")]
#[test]
fn the_language_server_never_sees_the_dump() {
    let d = tmp("lsp");
    fs::write(d.join("a.c"), "int a;\n").unwrap();
    let bin = Path::new(env!("CARGO_BIN_EXE_myde")).with_file_name("examples/fake_lsp");
    if !bin.exists() {
        eprintln!("skipped: examples/fake_lsp not built (cargo build -p myde --examples)");
        return;
    }
    let record = d.join("record.txt");
    fs::write(d.join("script.json"), json!({"record": record.display().to_string()}).to_string()).unwrap();
    let cfg = format!(
        "[lsp]\ncommand = [{:?}, {:?}]\n",
        bin.display().to_string(),
        d.join("script.json").display().to_string()
    );
    fs::write(d.join("config/config.toml"), cfg).unwrap();
    let mut a = App::new(Options {
        files: vec![d.join("a.c")],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    let log = || fs::read_to_string(&record).unwrap_or_default();
    assert!(pump(&mut a, |_| log().contains("textDocument/didOpen")), "{}", log());
    toggle(&mut a);
    assert!(pump(&mut a, |_| log().contains("textDocument/didClose")), "{}", log());
    typ(&mut a, "x");
    myde::actions::dispatch(&mut a, "CodeCompletion");
    toggle(&mut a);
    assert!(pump(&mut a, |_| log().matches("textDocument/didOpen").count() == 2), "{}", log());
    let l = log();
    assert!(!l.contains("00000000"), "no dump text sent: {l}");
    assert!(!l.contains("textDocument/completion"), "{l}");
    let _ = fs::remove_dir_all(&d);
}

#[cfg(feature = "lsp")]
fn pump(a: &mut App, cond: impl Fn(&App) -> bool) -> bool {
    for _ in 0..500 {
        a.poll_lsp();
        a.after_event();
        if cond(a) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}

/// The program rewrote the file: the view follows without a question (it is read-only).
#[test]
fn the_hex_view_reloads_when_the_file_changes() {
    let d = tmp("reload");
    fs::write(d.join("test.pbm"), PBM).unwrap();
    let mut a = app_cfg(&d, &["test.pbm"], "");
    key(&mut a, KeyCode::Down, M::NONE);
    fs::write(d.join("test.pbm"), b"P4\n1 1\n\0\x80").unwrap();
    a.tick(Instant::now() + Duration::from_secs(3));
    assert!(matches!(a.overlay, Overlay::None), "no conflict question");
    assert!(a.docs[0].hex.is_some() && a.docs[0].doc.read_only.is_some());
    assert!(text(&a).starts_with("00000000  50 34 0a 31 20 31 0a 00  80"), "{}", text(&a));
    assert!(a.status().is_some_and(|s| s.contains("neu geladen")), "{:?}", a.status());
    // A text file in hex: the editor tab waiting inside gets the new text when it comes back.
    fs::write(d.join("a.c"), "alt\n").unwrap();
    let mut a = app_cfg(&d, &["a.c"], "");
    toggle(&mut a);
    fs::write(d.join("a.c"), "neu!\n").unwrap();
    a.tick(Instant::now() + Duration::from_secs(3));
    assert!(text(&a).contains("6e 65 75 21"), "{}", text(&a));
    toggle(&mut a);
    assert_eq!(text(&a), "neu!\n");
    assert!(!a.docs[0].doc.is_dirty());
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn a_big_file_shows_its_start_up_to_the_cap() {
    let d = tmp("cap");
    let mut big = vec![0u8; (1 << 20) + 10];
    big[(1 << 20) - 1] = 0xab;
    fs::write(d.join("big.bin"), &big).unwrap();
    let a = app_cfg(&d, &["big.bin"], "[editor]\nhex_view_max_mib = 1\n");
    assert!(text(&a).ends_with("ab  |................|\n00100000"), "{}", &text(&a)[text(&a).len() - 100..]);
    assert!(a.status().is_some_and(|s| s.contains("nur die ersten 1048576 von 1048586 Bytes")), "{:?}", a.status());
    // Odd values: the default (16 MiB) and a report.
    for bad in ["0", "65", "-1"] {
        let (c, problem) = myde::config::Config::read(&d.join("config")).unwrap();
        assert_eq!(c.editor.hex_view_cap(), 1 << 20);
        assert_eq!(problem, None);
        fs::write(d.join("config/config.toml"), format!("[editor]\nhex_view_max_mib = {bad}\n")).unwrap();
        let (c, problem) = myde::config::Config::read(&d.join("config")).unwrap();
        assert_eq!(c.editor.hex_view_cap(), 16 << 20, "{bad}");
        assert!(problem.is_some_and(|p| p.contains("hex_view_max_mib") && p.contains(bad)), "{bad}");
        fs::write(d.join("config/config.toml"), "[editor]\nhex_view_max_mib = 1\n").unwrap();
    }
    let _ = fs::remove_dir_all(&d);
}

/// Ctrl+F `ff d9` finds the bytes also across the gap and the line end; Ctrl+G takes `0x…`;
/// marking and Ctrl+C copy the dump text.
#[test]
fn find_goto_offset_and_copy() {
    let d = tmp("find");
    let mut b = vec![0x41u8; 40];
    b[7] = 0xff;
    b[8] = 0xd9;
    b[15] = 0xff;
    b[16] = 0xd9;
    fs::write(d.join("x.jpg"), [b.as_slice(), b"\0"].concat()).unwrap();
    let mut a = app_cfg(&d, &["x.jpg"], "");
    ctrl(&mut a, 'f');
    typ(&mut a, "ff d9");
    let Overlay::Find(fs_) = &a.overlay else { panic!("find bar") };
    assert_eq!(fs_.matches.len(), 2, "{:?}", fs_.matches);
    let marked = |a: &App| {
        let p = a.docs[0].doc.sels().primary();
        text(a)[p.from()..p.to()].to_string()
    };
    assert_eq!(marked(&a), "ff  d9", "the first one, across the gap");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(marked(&a), "ff  |AAAAAAA..AAAAAA.|\n00000010  d9", "the next one, across the line end");
    key(&mut a, KeyCode::Esc, M::NONE);
    // Text search still works for anything else (the ASCII column).
    ctrl(&mut a, 'f');
    key(&mut a, KeyCode::Backspace, M::CONTROL);
    typ(&mut a, "AAAA");
    let Overlay::Find(fs_) = &a.overlay else { panic!("find bar") };
    assert!(!fs_.matches.is_empty());
    key(&mut a, KeyCode::Esc, M::NONE);
    // Ctrl+G 0x10: the first byte of the second line.
    ctrl(&mut a, 'g');
    typ(&mut a, "0x10");
    key(&mut a, KeyCode::Enter, M::NONE);
    let head = a.docs[0].doc.sels().primary().head;
    assert_eq!(&text(&a)[head..head + 12], "d9 41 41 41 ");
    assert!(text(&a)[..head].ends_with("00000010  "));
    // Mark the line and copy it.
    key(&mut a, KeyCode::Home, M::NONE);
    key(&mut a, KeyCode::End, M::SHIFT);
    ctrl(&mut a, 'c');
    assert!(a.clipboard.get().0.starts_with("00000010  d9 41"), "{:?}", a.clipboard.get().0);
    let _ = fs::remove_dir_all(&d);
}

/// A bookmark of a file shown as hex view is listed with the file's text and can be removed.
#[test]
fn bookmarks_of_a_file_in_hex_stay_the_files() {
    let d = tmp("bm-list");
    fs::write(d.join("a.c"), "int a;\nint b;\n").unwrap();
    let mut a = app_cfg(&d, &["a.c"], "");
    key(&mut a, KeyCode::Down, M::NONE);
    key(&mut a, KeyCode::F(11), M::NONE);
    toggle(&mut a);
    key(&mut a, KeyCode::F(11), M::SHIFT);
    let Overlay::Goto(st) = &a.overlay else { panic!("bookmark list") };
    let detail = st.current().map(|i| i.detail.clone()).unwrap_or_default();
    assert_eq!(detail, "int b;");
    key(&mut a, KeyCode::Delete, M::NONE);
    key(&mut a, KeyCode::Esc, M::NONE);
    toggle(&mut a);
    assert!(a.docs[0].doc.bookmarks().is_empty(), "removed from the list");
    let _ = fs::remove_dir_all(&d);
}

/// Closing the hex view of a text file keeps its bookmarks for the next opening.
#[test]
fn closing_the_hex_view_keeps_the_files_bookmarks() {
    let d = tmp("close");
    fs::write(d.join("a.c"), "int a;\nint b;\n").unwrap();
    let mut a = app_cfg(&d, &["a.c"], "");
    key(&mut a, KeyCode::Down, M::NONE);
    key(&mut a, KeyCode::F(11), M::NONE);
    toggle(&mut a);
    a.close_active();
    assert!(a.docs.is_empty());
    a.open(&d.join("a.c"));
    assert_eq!(a.docs[0].doc.bookmarks().len(), 1);
    assert_eq!(fs::read_to_string(d.join("a.c")).unwrap(), "int a;\nint b;\n");
    let _ = fs::remove_dir_all(&d);
}

/// A notes tab and a file that does not exist yet have no hex view; nothing breaks.
#[test]
fn no_hex_view_of_a_missing_file() {
    let d = tmp("missing");
    let mut a = app_cfg(&d, &["neu.c"], "");
    toggle(&mut a);
    assert!(a.docs[0].hex.is_none());
    assert!(a.status().is_some_and(|s| s.starts_with("Hex-Ansicht:")), "{:?}", a.status());
    assert!(!d.join("neu.c").exists(), "not created by the toggle");
    let _ = fs::remove_dir_all(&d);
}

/// Opening a 6 MB binary and moving through its 30 MB dump stays fast (no per-key work over it).
#[test]
fn a_six_megabyte_binary_stays_fast() {
    let d = tmp("big6");
    let big: Vec<u8> = (0..6_000_000u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8).collect();
    fs::write(d.join("a.out"), &big).unwrap();
    let s = Instant::now();
    let mut a = app_cfg(&d, &["a.out"], "");
    let mut t = Terminal::new(TestBackend::new(100, 30)).unwrap();
    t.draw(|f| a.render(f)).unwrap();
    assert!(a.docs[0].hex.is_some());
    assert!(s.elapsed() < Duration::from_secs(10), "open took {:?}", s.elapsed());
    let mut slowest = Duration::ZERO;
    for (code, mods) in [
        (KeyCode::Down, M::NONE),
        (KeyCode::PageDown, M::NONE),
        (KeyCode::End, M::CONTROL),
        (KeyCode::Up, M::NONE),
        (KeyCode::Char('x'), M::NONE),
        (KeyCode::Home, M::CONTROL),
    ] {
        let s = Instant::now();
        key(&mut a, code, mods);
        t.draw(|f| a.render(f)).unwrap();
        slowest = slowest.max(s.elapsed());
    }
    assert!(slowest < Duration::from_secs(1), "a key took {slowest:?}");
    let _ = fs::remove_dir_all(&d);
}

/// Replace in Path over a file in the hex view: skipped, and the message names why.
#[cfg(feature = "find-in-path")]
#[test]
fn replace_in_path_names_the_hex_view_as_the_reason_to_skip() {
    let d = tmp("rip");
    fs::write(d.join("a.c"), "int count;\n").unwrap();
    fs::write(d.join("b.c"), "int count;\n").unwrap();
    let mut a = app_cfg(&d, &["a.c", "b.c"], "");
    toggle(&mut a);
    assert!(a.docs[1].hex.is_some() && a.docs[0].hex.is_none());
    key(&mut a, KeyCode::Char('r'), M::CONTROL | M::SHIFT);
    typ(&mut a, "count");
    let t0 = Instant::now();
    while !matches!(&a.overlay, Overlay::FindPath(st) if st.done && st.due.is_none() && st.hits.len() == 2) {
        assert!(t0.elapsed() < Duration::from_secs(10), "search finishes");
        a.tick(Instant::now() + Duration::from_secs(1));
        std::thread::sleep(Duration::from_millis(5));
    }
    key(&mut a, KeyCode::Tab, M::NONE);
    typ(&mut a, "total");
    key(&mut a, KeyCode::Enter, M::CONTROL | M::ALT);
    key(&mut a, KeyCode::Enter, M::NONE);
    let msg = a.status().unwrap_or_default().to_string();
    assert!(msg.starts_with("1 Treffer in 1 Datei ersetzt"), "{msg}");
    assert!(msg.contains("1 übersprungen – Hex-Ansicht (schreibgeschützt)") && !msg.contains("geändert"), "{msg}");
    assert_eq!(fs::read_to_string(d.join("b.c")).unwrap(), "int count;\n", "the file in the hex view is untouched");
    let _ = fs::remove_dir_all(&d);
}

/// A raw P4 without NUL bytes opened in the hex view: its text view stays read-only, or a CR/LF in
/// the pixel bytes would be changed by a save.
#[test]
fn a_binary_without_nul_stays_read_only_out_of_the_hex_view() {
    let d = tmp("p4-ro");
    let raw = b"P4\n16 2\n\x0d\x0a\x81\x84";
    fs::write(d.join("b.pbm"), raw).unwrap();
    let mut a = app_cfg(&d, &["b.pbm"], "");
    assert!(a.docs[0].hex.is_some());
    toggle(&mut a);
    assert!(a.docs[0].hex.is_none());
    assert_eq!(a.docs[0].doc.read_only.as_deref(), Some("Binärdatei"));
    typ(&mut a, "x");
    ctrl(&mut a, 's');
    assert_eq!(fs::read(d.join("b.pbm")).unwrap(), raw, "the file is untouched");
    // A program writes it again: the reloaded text stays read-only.
    let raw2 = b"P4\n16 2\n\x0a\x0d\x81\x84\x01";
    fs::write(d.join("b.pbm"), raw2).unwrap();
    let t0 = Instant::now();
    while !text(&a).ends_with('\u{1}') {
        assert!(t0.elapsed() < Duration::from_secs(10), "reloaded");
        a.tick(Instant::now() + Duration::from_secs(5));
        a.after_event();
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(a.docs[0].doc.read_only.as_deref(), Some("Binärdatei"));
    let _ = fs::remove_dir_all(&d);
}

/// Parameter info without a server reads a declaration from a file in the hex view on disk.
#[cfg(feature = "lsp")]
#[test]
fn parameter_info_reads_a_file_in_the_hex_view_from_disk() {
    let d = tmp("sig");
    fs::write(d.join("Makefile"), "all:\n").unwrap();
    fs::write(d.join("helfer.c"), "int helfer(int x)\n{\n    return 2 * x;\n}\n").unwrap();
    fs::write(d.join("main.c"), "int main(void)\n{\n    return 0;\n}\n").unwrap();
    let mut a = app_cfg(&d, &["main.c", "helfer.c"], "");
    toggle(&mut a);
    assert!(a.docs[1].hex.is_some());
    a.activate(0);
    key(&mut a, KeyCode::Down, M::NONE);
    key(&mut a, KeyCode::End, M::NONE);
    key(&mut a, KeyCode::Enter, M::NONE);
    typ(&mut a, "helfer(");
    let label = a.signature.as_ref().and_then(|s| s.sig.as_ref()).map(|s| s.label.clone());
    assert_eq!(label.as_deref(), Some("int helfer(int x)"));
    let _ = fs::remove_dir_all(&d);
}

/// A write-protected raw P4 without NUL bytes, toggled to its text view: still a binary after
/// `chmod +w`, so typing and Ctrl+S never rewrite it.
#[test]
fn a_protected_raw_p4_stays_binary_after_chmod() {
    use std::os::unix::fs::PermissionsExt;
    let d = tmp("p4-0444");
    let raw: &[u8] = b"P4\n16 2\n\x0d\x0a\x81\x84";
    let f = d.join("b.pbm");
    fs::write(&f, raw).unwrap();
    fs::set_permissions(&f, fs::Permissions::from_mode(0o444)).unwrap();
    let mut a = app_cfg(&d, &["b.pbm"], "");
    assert!(a.docs[0].hex.is_some());
    toggle(&mut a);
    assert_eq!(a.docs[0].doc.read_only.as_deref(), Some("Binärdatei"));
    fs::set_permissions(&f, fs::Permissions::from_mode(0o644)).unwrap();
    for _ in 0..5 {
        a.tick(Instant::now() + Duration::from_secs(5));
        a.after_event();
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(a.docs[0].doc.read_only.as_deref(), Some("Binärdatei"));
    key(&mut a, KeyCode::End, M::CONTROL);
    typ(&mut a, "x");
    ctrl(&mut a, 's');
    a.force_quit();
    assert_eq!(fs::read(&f).unwrap(), raw, "the file is untouched");
    let _ = fs::remove_dir_all(&d);
}

/// `hex_view_binary = false`: a raw P4 without NUL opens as lossy text, read-only like any binary.
#[test]
fn a_raw_p4_without_the_hex_view_is_read_only_too() {
    let d = tmp("p4-nohex");
    let raw: &[u8] = b"P4\n16 2\n\x0d\x0a\x81\x84";
    let f = d.join("b.pbm");
    fs::write(&f, raw).unwrap();
    let mut a = app_cfg(&d, &["b.pbm"], "[editor]\nhex_view_binary = false\n");
    assert!(a.docs[0].hex.is_none());
    assert_eq!(a.docs[0].doc.read_only.as_deref(), Some("Binärdatei"));
    typ(&mut a, "x");
    ctrl(&mut a, 's');
    a.force_quit();
    assert_eq!(fs::read(&f).unwrap(), raw, "the file is untouched");
    let _ = fs::remove_dir_all(&d);
}

/// Text that only starts like a raw netpbm header stays editable text, with and without the hex
/// view (Latin-1 as Latin-1); plain P1–P3 too.
#[test]
fn text_starting_like_a_netpbm_header_stays_editable() {
    let d = tmp("n2");
    let cases: &[(&str, &[u8])] = &[
        ("plan.txt", b"P4 2024 Projektplan\n- Aufgabe 1\n"),
        ("punkte.txt", b"P5 3 Punkte fuer Aufgabe 2\nP6 4 Punkte\n"),
        ("notiz.md", b"P6\n# Ueberschrift\nText\n"),
        ("daten.txt", b"P4 12 13 14\nP5 1 2 3\n"),
        ("liste.csv", b"P4\t17\tMueller\n"),
        ("readme.txt", b"P4 Projektplan\n"),
        ("latin1.txt", b"P5 2 \xc4pfel\n"),
        ("main.c", b"P4\n#include <stdio.h>\nint main(void) { return 0; }\n"),
        ("a.pbm", b"P1\n2 2\n0 1\n1 0\n"),
        ("b.pgm", b"P2\n2 1\n255\n0 255\n"),
        ("c.ppm", b"P3 1 1 255 1 2 3\n"),
    ];
    for extra in ["", "[editor]\nhex_view_binary = false\n"] {
        for (n, t) in cases {
            fs::write(d.join(n), t).unwrap();
        }
        let names: Vec<&str> = cases.iter().map(|c| c.0).collect();
        let mut a = app_cfg(&d, &names, extra);
        for (n, t) in cases {
            let i = a.docs.iter().position(|dv| dv.doc.path.ends_with(n)).unwrap();
            assert!(
                a.docs[i].hex.is_none() && a.docs[i].doc.read_only.is_none(),
                "{n} {extra:?}: {:?}",
                a.docs[i].doc.read_only
            );
            if *n == "latin1.txt" {
                assert!(a.docs[i].doc.contents().contains("Äpfel"), "{n}: read as Latin-1");
            }
            a.activate(i);
            key(&mut a, KeyCode::Home, M::CONTROL);
            typ(&mut a, "Z");
            ctrl(&mut a, 's');
            let mut want = b"Z".to_vec();
            want.extend_from_slice(t);
            assert_eq!(fs::read(d.join(n)).unwrap(), want, "{n} {extra:?}: saved as typed");
        }
        a.force_quit();
    }
    let _ = fs::remove_dir_all(&d);
}

/// Real raw images (also P5/P6 and a P4 with a comment) stay read-only on every way in, also the
/// background tab Replace in Path opens.
#[test]
fn real_raw_netpbm_images_stay_read_only_in_background_tabs() {
    let d = tmp("n4");
    let cases: &[(&str, &[u8])] = &[
        ("a.pgm", b"P5\n2 1\n255\n\x0d\x0a"),
        ("b.ppm", b"P6 1 1 255\n\x0d\x0a\x41"),
        ("c.pbm", b"P4\n# c\n8 1\n\x0a"),
    ];
    for (n, t) in cases {
        fs::write(d.join(n), t).unwrap();
    }
    let mut a = app_cfg(&d, &[], "[editor]\nhex_view_binary = false\n");
    for (n, t) in cases {
        let i = a.open_background(&d.join(n)).unwrap();
        assert_eq!(a.docs[i].doc.read_only.as_deref(), Some("Binärdatei"), "{n}");
        a.activate(i);
        typ(&mut a, "Z");
        a.save_all();
        assert_eq!(fs::read(d.join(n)).unwrap(), *t, "{n}");
    }
    a.force_quit();
    let _ = fs::remove_dir_all(&d);
}

/// Reload after an external change: a tab becomes read-only only when a netpbm file (by name)
/// really became a raw image. A text file stays editable, even with a whole raw header in it.
#[test]
fn a_reloaded_text_tab_becomes_binary_only_for_a_real_image() {
    let d = tmp("reload-p5");
    fs::write(d.join("notizen.txt"), "Notizen\n").unwrap();
    fs::write(d.join("bild.pgm"), "P2 2 1 255\n0 255\n").unwrap();
    let mut a = app_cfg(&d, &["notizen.txt", "bild.pgm"], "");
    let reload_to = |a: &mut App, i: usize, bytes: &[u8]| {
        std::thread::sleep(Duration::from_millis(20));
        fs::write(&a.docs[i].doc.path, bytes).unwrap();
        let t0 = Instant::now();
        while a.docs[i].doc.contents().as_bytes() != bytes && a.docs[i].doc.read_only.is_none() {
            assert!(t0.elapsed() < Duration::from_secs(10), "reloaded");
            a.tick(Instant::now() + Duration::from_secs(5));
            a.after_event();
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    assert_eq!(a.docs[1].doc.read_only, None, "plain P2 is text");
    for new in ["P5 3 Punkte\nNotizen\nmehr\n", "P5 2 1 255\nab"] {
        reload_to(&mut a, 0, new.as_bytes());
        assert_eq!(a.docs[0].doc.contents(), new);
        assert_eq!(a.docs[0].doc.read_only, None, "still editable text: {new:?}");
    }
    a.activate(0);
    key(&mut a, KeyCode::End, M::CONTROL);
    typ(&mut a, "X");
    ctrl(&mut a, 's');
    assert_eq!(fs::read_to_string(d.join("notizen.txt")).unwrap(), "P5 2 1 255\nabX");
    // A program writes a real raw image into the .pgm: now it is a binary.
    reload_to(&mut a, 1, b"P5\n2 1\n255\n\x0d\x0a");
    assert_eq!(a.docs[1].doc.read_only.as_deref(), Some("Binärdatei"));
    a.force_quit();
    let _ = fs::remove_dir_all(&d);
}

/// Review round 4: only a netpbm file name makes a NUL-free file a raw image. Text whose first
/// line is a valid-looking header stays editable under any other name; the same bytes named
/// `.pbm`/`.PGM`/`.ppm` – also a cut image – are read-only and keep their bytes.
#[test]
fn only_a_netpbm_name_makes_a_header_a_raw_image() {
    let d = tmp("rev4");
    let text: &[(&str, &[u8])] = &[
        ("punkte.txt", b"P4 12 13 14\nP5 1 2 3\nP6 7 8 9\nSumme: 42 Punkte fuer alle Aufgaben\n"),
        ("koord.csv", b"P4 3 4\nP5 2 2\nP6 1 1\n"),
        ("notiz.md", b"P6 2 1 3\nTeilaufgabe b\n"),
        ("notizen.txt", b"P4 8 2\nNotizen zur Aufgabe\n"),
        ("abc.c", b"P4 3 2\nabc\n"),
        ("liste", b"P5 1 1 9\nAufgabe\n"),
    ];
    let image: &[(&str, &[u8])] = &[
        ("full.pbm", b"P4\n8 4\n\x0d\x0a\x81\x84"),
        ("cut.pbm", b"P4\n8 4\n\x0d\x0a\x81"),
        ("komm.PBM", b"P4 8 # w\n4\n\x0d\x0a\x81\x84"),
        ("grau.pgm", b"P5 2 2 65535\n\x0d\x0a\x81\x84"),
        ("riesig.ppm", b"P6 4294967295 4294967295 255\n\x0d\x0a"),
        ("any.pnm", b"P4 8 2\nNotizen zur Aufgabe\n"),
    ];
    for (n, t) in text.iter().chain(image) {
        fs::write(d.join(n), t).unwrap();
    }
    let names: Vec<&str> = text.iter().chain(image).map(|c| c.0).collect();
    let mut a = app_cfg(&d, &names, "[editor]\nhex_view_binary = false\n");
    for (n, t) in text.iter().chain(image) {
        let i = a.docs.iter().position(|dv| dv.doc.path.ends_with(n)).unwrap();
        let is_image = image.iter().any(|c| c.0 == *n);
        let want = is_image.then_some("Binärdatei");
        assert_eq!(a.docs[i].doc.read_only.as_deref(), want, "{n}");
        a.activate(i);
        key(&mut a, KeyCode::Home, M::CONTROL);
        typ(&mut a, "Z");
        ctrl(&mut a, 's');
        let mut typed = b"Z".to_vec();
        typed.extend_from_slice(t);
        let want: &[u8] = if is_image { t } else { &typed };
        assert_eq!(fs::read(d.join(n)).unwrap(), want, "{n}");
    }
    a.force_quit();
    let _ = fs::remove_dir_all(&d);
}
