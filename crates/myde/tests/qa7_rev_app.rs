//! QA round 7 (rev-app): regression tests for crashes, hangs and silent failures found by
//! reviewing the app crate.

use myde::app::{App, Options};
use myde::overlay::Overlay;
use myde_core::{Selection, Selections};
#[cfg(feature = "lsp")]
use myde_lsp::protocol::path_to_uri;
#[cfg(feature = "lsp")]
use myde_lsp::serde_json::{Value, json};
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers as M};
use std::fs;
use std::path::{Path, PathBuf};

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-qa7-app-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(d.join("config")).unwrap();
    fs::write(d.join("config/config.toml"), "[lsp]\ncommand = []\n").unwrap();
    d
}

fn app_with(d: &Path, name: &str, text: &str) -> App {
    fs::write(d.join(name), text).unwrap();
    App::new(Options {
        files: vec![d.join(name)],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    })
}

fn text(a: &App) -> String {
    a.docs[a.active].doc.rope().to_string()
}

/// Alt+/ with a second caret closer than the prefix length behind the same prefix: the
/// replacements would overlap (the transaction asserts) – only the primary caret completes.
#[test]
fn hippie_with_carets_closer_than_the_prefix() {
    let d = tmp("hippie");
    let mut a = app_with(&d, "a.txt", "aaaa aaab\n");
    a.docs[0].doc.set_sels(Selections::new(vec![Selection::caret(2), Selection::caret(3)], 0));
    myde::actions::dispatch(&mut a, "HippieCompletion");
    a.after_event();
    let t = text(&a);
    assert!(t.ends_with("a aaab\n") && t.len() > "aaaa aaab\n".len(), "{t:?}");
    let len = a.docs[0].doc.rope().len_chars();
    assert!(a.docs[0].doc.sels().ranges().iter().all(|s| s.head <= len));
    let _ = fs::remove_dir_all(&d);
}

fn key(a: &mut App, code: KeyCode, mods: M) {
    a.handle_event(Event::Key(KeyEvent::new(code, mods)));
    a.after_event();
}

fn typ(a: &mut App, s: &str) {
    s.chars().for_each(|c| key(a, KeyCode::Char(c), M::NONE));
}

#[cfg_attr(not(feature = "lsp"), allow(dead_code))]
fn pump(a: &mut App, cond: impl Fn(&App) -> bool) -> bool {
    for _ in 0..500 {
        a.tick(std::time::Instant::now());
        a.poll_lsp();
        a.after_event();
        if cond(a) {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    false
}

/// `examples/fake_lsp` answering with `script`, `a.c` open and the server ready.
#[cfg(feature = "lsp")]
fn lsp_app(d: &Path, script: &Value) -> App {
    let bin = Path::new(env!("CARGO_BIN_EXE_myde")).with_file_name("examples/fake_lsp");
    fs::write(d.join("script.json"), script.to_string()).unwrap();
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
    assert!(pump(&mut a, |a| a.lsp.is_ready()));
    a
}

#[cfg(feature = "lsp")]
fn lsp_range(l: u32, a: u32, b: u32) -> Value {
    json!({"start": {"line": l, "character": a}, "end": {"line": l, "character": b}})
}

/// Replace in Path (Ctrl+Shift+R, Enter) on a hit near the end of b.c while an in-place rename
/// of a name that b.c also uses is still being typed: the rename goes on first and lengthens
/// b.c, which the "go on behind the new text" position did not count (ropey panicked).
#[cfg(all(feature = "lsp", feature = "find-in-path"))]
#[test]
fn replace_in_path_during_an_inplace_rename_of_the_same_file() {
    let d = tmp("replace-rename");
    fs::write(d.join("a.c"), "int total = 1;\nint f(void) { return total; }\n").unwrap();
    fs::write(d.join("b.c"), "int g(void) { return total; }\nzz\n").unwrap();
    let (ua, ub) = (path_to_uri(&d.join("a.c")), path_to_uri(&d.join("b.c")));
    let refs = json!([{"uri": ub, "range": lsp_range(0, 21, 26)}, {"uri": ua, "range": lsp_range(1, 21, 26)},
                      {"uri": ua, "range": lsp_range(0, 4, 9)}]);
    let mut a = lsp_app(
        &d,
        &json!({"textDocument/prepareRename": {"range": lsp_range(0, 4, 9), "placeholder": "total"},
                "textDocument/references": refs}),
    );
    a.docs[0].doc.set_sels(Selections::caret(5));
    key(&mut a, KeyCode::F(6), M::SHIFT);
    assert!(pump(&mut a, |a| a.docs[0].rename.is_some()));
    typ(&mut a, "totalsum");
    myde::actions::dispatch(&mut a, "ReplaceInPath");
    typ(&mut a, "zz");
    key(&mut a, KeyCode::Tab, M::NONE);
    typ(&mut a, "y");
    assert!(pump(
        &mut a,
        |a| matches!(&a.overlay, Overlay::FindPath(st) if st.done && st.due.is_none() && st.hits.len() == 1)
    ));
    key(&mut a, KeyCode::Enter, M::NONE);
    let b = a.docs.iter().find(|x| x.doc.path == d.join("b.c")).map(|x| x.doc.rope().to_string());
    assert_eq!(b.as_deref(), Some("int g(void) { return totalsum; }\ny\n"));
    assert_eq!(a.docs[0].doc.rope().to_string(), "int totalsum = 1;\nint f(void) { return totalsum; }\n");
    let _ = fs::remove_dir_all(&d);
}

/// The save failed and Ctrl+Shift+Q warned that the text is only in memory. Another key closes
/// the warning: a later Ctrl+Shift+Q must warn again instead of quitting at once.
#[test]
fn quit_warning_closed_by_another_key_needs_a_new_confirmation() {
    use std::os::unix::fs::PermissionsExt;
    let d = tmp("quit-armed");
    let proj = d.join("proj");
    fs::create_dir_all(proj.join("config")).unwrap();
    fs::write(proj.join("config/config.toml"), "[lsp]\ncommand = []\n").unwrap();
    let mut a = app_with(&proj, "a.c", "a");
    typ(&mut a, "x");
    fs::set_permissions(proj.join("a.c"), fs::Permissions::from_mode(0o444)).unwrap();
    fs::set_permissions(&proj, fs::Permissions::from_mode(0o555)).unwrap();
    let quit = |a: &mut App| key(a, KeyCode::Char('q'), M::CONTROL | M::SHIFT);
    quit(&mut a);
    let warned = matches!(a.overlay, Overlay::Message(_)) && !a.should_exit();
    key(&mut a, KeyCode::Down, M::NONE);
    quit(&mut a);
    let quit_at_once = a.should_exit();
    let warned_again = matches!(a.overlay, Overlay::Message(_));
    // Right after the warning, Ctrl+Shift+Q still quits.
    quit(&mut a);
    let quit_when_confirmed = a.should_exit();
    fs::set_permissions(&proj, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(warned);
    assert!(!quit_at_once, "quit without a new warning");
    assert!(warned_again);
    assert!(quit_when_confirmed);
    let _ = fs::remove_dir_all(&d);
}

/// Ctrl+F found matches in a new file; Alt+1 and Ctrl+Z in the tree trash it and close its tab,
/// so another file with the same version takes its tab index. The matches must not be taken for
/// that file's (Enter would select and then replace text at the old file's places).
#[test]
fn find_matches_do_not_move_to_the_tab_that_takes_a_closed_one_s_place() {
    let d = tmp("find-close");
    let mut a = app_with(&d, "a.c", "int a;\n");
    a.open_new_file();
    // The field holds the target folder; the name goes behind it.
    typ(&mut a, "n.c");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(a.active_doc().unwrap().doc.path, d.join("n.c"));
    typ(&mut a, "xxxx xxxx xxxx");
    a.save_all();
    fs::write(d.join("b.c"), "int b = 12345678;\n").unwrap();
    a.open(&d.join("b.c"));
    // n.c's version must equal the untouched b.c's: reopen it fresh, between a.c and b.c.
    a.active = a.docs.iter().position(|x| x.doc.path == d.join("n.c")).unwrap();
    myde::actions::dispatch(&mut a, "CloseContent");
    a.open(&d.join("n.c"));
    let n = a.docs.iter().position(|x| x.doc.path == d.join("n.c")).unwrap();
    a.docs.swap(n, 1);
    a.active = 1;
    assert_eq!(a.docs.iter().map(|x| x.doc.version()).collect::<Vec<_>>(), [0, 0, 0]);
    myde::actions::dispatch(&mut a, "Find");
    typ(&mut a, "x");
    a.after_event();
    assert!(matches!(&a.overlay, Overlay::Find(f) if f.matches.len() == 12));
    key(&mut a, KeyCode::Char('1'), M::ALT);
    a.undo_file_op();
    a.after_event();
    assert!(!d.join("n.c").exists(), "trashed");
    assert_eq!(a.active_doc().unwrap().doc.path, d.join("b.c"));
    if let Overlay::Find(f) = &a.overlay {
        assert!(f.matches.is_empty(), "n.c's matches taken for b.c: {:?}", f.matches);
    }
    let _ = fs::remove_dir_all(&d);
}

/// Shift+F6 on `a`, Esc before the server answered, Shift+F6 on `b` and the new name typed at
/// once: the late answer for `a` ended the waiting rename of `b` and dropped the typed name.
#[cfg(feature = "lsp")]
#[test]
fn a_late_answer_for_a_given_up_rename_keeps_the_new_one() {
    let d = tmp("rename-late");
    fs::write(d.join("a.c"), "int a = 1;\nint b = 2;\n").unwrap();
    let ua = path_to_uri(&d.join("a.c"));
    let mut a = lsp_app(
        &d,
        &json!({"textDocument/prepareRename": {"defaultBehavior": true},
                "textDocument/references": [{"uri": ua, "range": lsp_range(1, 4, 5)}]}),
    );
    a.docs[0].doc.set_sels(Selections::caret(4));
    key(&mut a, KeyCode::F(6), M::SHIFT);
    key(&mut a, KeyCode::Esc, M::NONE);
    a.docs[0].doc.set_sels(Selections::caret(15));
    key(&mut a, KeyCode::F(6), M::SHIFT);
    typ(&mut a, "neu");
    key(&mut a, KeyCode::Enter, M::NONE);
    pump(&mut a, |a| text(a) != "int a = 1;\nint b = 2;\n" && a.docs[0].rename.is_none());
    assert_eq!(text(&a), "int a = 1;\nint neu = 2;\n", "status {:?}", a.status());
    let _ = fs::remove_dir_all(&d);
}

/// A make build with two programs ends while another dialog is open (here Ctrl+G with a typed
/// line; a commit message is just the same): the "which program" list replaced it and the typed
/// text was gone.
#[cfg(feature = "run")]
#[test]
fn a_build_ending_meanwhile_does_not_replace_an_open_dialog() {
    let has = |c: &str| std::process::Command::new(c).arg("--version").output().is_ok_and(|o| o.status.success());
    if !has("make") || !has("gcc") {
        return;
    }
    let d = tmp("pick-over-dialog");
    fs::write(d.join("compile_flags.txt"), "-Wall\n").unwrap();
    fs::write(
        d.join("Makefile"),
        "all: prog_a prog_b\nprog_a: main.c\n\tsleep 0.3 && gcc main.c -o prog_a\nprog_b: main.c\n\tgcc main.c -o prog_b\n",
    )
    .unwrap();
    let mut a = app_with(&d, "main.c", "int main(void) { return 0; }\n");
    key(&mut a, KeyCode::F(10), M::SHIFT);
    myde::actions::dispatch(&mut a, "GotoLine");
    typ(&mut a, "1");
    let end = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while (a.run.phase != myde::run::Phase::Idle || a.run.console.running()) && std::time::Instant::now() < end {
        std::thread::sleep(std::time::Duration::from_millis(10));
        a.tick(std::time::Instant::now());
        a.after_event();
    }
    assert!(d.join("prog_a").exists() && d.join("prog_b").exists(), "built: {}", a.run.console.text());
    assert!(matches!(&a.overlay, Overlay::GotoLine(f) if f.text == "1"), "the dialog was replaced");
    assert!(a.status().is_some_and(|s| s.contains("Programm")), "{:?}", a.status());
    let _ = fs::remove_dir_all(&d);
}

/// Shift+F10 ran a Python script; Shift+F9 in a C header (no main) then planned "the last
/// program" again and ran the script in the Run window without a debugger and without a word.
#[cfg(all(feature = "debugger", feature = "lang-python"))]
#[test]
fn debugging_from_a_header_never_runs_a_script_target() {
    let has = |c: &str| std::process::Command::new(c).arg("--version").output().is_ok_and(|o| o.status.success());
    if !has("gdb") || !has("python3") {
        return;
    }
    let d = tmp("debug-header");
    fs::write(d.join("compile_flags.txt"), "-Wall\n").unwrap();
    fs::write(d.join("h.h"), "int x;\n").unwrap();
    let mut a = app_with(&d, "s.py", "print('hallo')\n");
    let wait = |a: &mut App| {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while (a.run.phase != myde::run::Phase::Idle || a.run.console.running()) && std::time::Instant::now() < end {
            std::thread::sleep(std::time::Duration::from_millis(10));
            a.tick(std::time::Instant::now());
            a.after_event();
        }
    };
    key(&mut a, KeyCode::F(10), M::SHIFT);
    wait(&mut a);
    assert!(a.run.console.text().contains("hallo"), "{}", a.run.console.text());
    a.open(&d.join("h.h"));
    a.run.console.print("--\n");
    key(&mut a, KeyCode::F(9), M::SHIFT);
    wait(&mut a);
    let after = a.run.console.text();
    assert!(!after.rsplit("--").next().unwrap_or("").contains("hallo"), "the script ran again: {after}");
    assert!(a.status().is_some_and(|s| s.contains("C und C++") || s.contains("main()")), "{:?}", a.status());
    let _ = fs::remove_dir_all(&d);
}

#[cfg(feature = "run")]
/// `f(root)` in a thread; `None` when it did not return within 3 s (it hangs).
fn within_3s<T: Send + 'static>(root: &Path, f: fn(&Path) -> T) -> Option<T> {
    let (tx, rx) = std::sync::mpsc::channel();
    let root = root.to_path_buf();
    std::thread::spawn(move || {
        let _ = tx.send(f(&root));
    });
    rx.recv_timeout(std::time::Duration::from_secs(3)).ok()
}

/// A project's `.myde/run.toml` and `.myde/build.toml` that are FIFOs (a packed exam folder can
/// carry anything): reading them blocked the UI thread forever on Shift+F10 / Ctrl+F9.
#[cfg(feature = "run")]
#[test]
fn project_settings_that_are_fifos_do_not_hang() {
    let d = tmp("fifo");
    fs::create_dir_all(d.join(".myde")).unwrap();
    for name in ["run.toml", "build.toml"] {
        let p = d.join(".myde").join(name);
        let c = std::ffi::CString::new(p.as_os_str().as_encoded_bytes()).unwrap();
        // SAFETY: a valid NUL-terminated path.
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o644) }, 0, "mkfifo");
    }
    let run = within_3s(&d, myde::runconfig::load).expect("run.toml: hangs");
    assert!(run.0.is_empty() && run.1.is_some(), "{run:?}");
    let build = within_3s(&d, myde::buildopts::load).expect("build.toml: hangs");
    assert!(build.1.is_some(), "{build:?}");
    let _ = fs::remove_dir_all(&d);
}

#[cfg(feature = "vim")]
mod vim {
    use super::*;

    fn vim_app(text: &str) -> (PathBuf, App) {
        let d = tmp("vim");
        fs::write(d.join("config/config.toml"), "[lsp]\ncommand = []\n[editor]\nvim = true\n").unwrap();
        let a = app_with(&d, "a.txt", text);
        (d, a)
    }

    /// Plain chars plus `<Esc>` and `<C-v>`.
    fn keys(a: &mut App, s: &str) {
        let s = s.replace("<Esc>", "\u{1b}").replace("<C-v>", "\u{16}");
        for c in s.chars() {
            let k = match c {
                '\u{1b}' => KeyEvent::new(KeyCode::Esc, M::NONE),
                '\u{16}' => KeyEvent::new(KeyCode::Char('v'), M::CONTROL),
                c => KeyEvent::new(KeyCode::Char(c), M::NONE),
            };
            a.handle_event(Event::Key(k));
            a.after_event();
        }
    }

    /// Visual mode up to the end, `/` opens the search line, the file shrinks on disk and is
    /// reloaded meanwhile: Enter searched from the stale Visual end past the text (ropey panicked).
    #[test]
    fn search_from_visual_mode_after_the_text_shrank_meanwhile() {
        let (d, mut a) = vim_app("abc def\nghi abc\nlast line here\n");
        keys(&mut a, "vG$/");
        fs::write(d.join("a.txt"), "abc\n").unwrap();
        a.tick(std::time::Instant::now() + std::time::Duration::from_secs(2));
        a.after_event();
        assert_eq!(text(&a), "abc\n", "reloaded");
        keys(&mut a, "abc");
        key(&mut a, KeyCode::Enter, M::NONE);
        let len = a.docs[0].doc.rope().len_chars();
        assert!(a.docs[0].doc.sels().ranges().iter().all(|s| s.head <= len && s.anchor <= len));
        let _ = fs::remove_dir_all(&d);
    }

    /// `p` of lines ending in an empty line below a last line without a line break keeps the
    /// empty line (all trailing line breaks were dropped).
    #[test]
    fn put_lines_below_a_last_line_without_line_break_keeps_empty_lines() {
        let (d, mut a) = vim_app("x\n\na");
        keys(&mut a, "yjGp");
        assert_eq!(text(&a), "x\n\na\nx\n");
        let _ = fs::remove_dir_all(&d);
    }

    /// A charwise register put over a block of 30 rows 10000 times: 30 MB, not the 1 MB the
    /// register check saw – refused like any put over 10 MB.
    #[test]
    fn put_over_a_block_counts_every_row() {
        let first = "x".repeat(100);
        let start = format!("{first}\n{}", "ab\n".repeat(40));
        let (d, mut a) = vim_app(&start);
        keys(&mut a, "y$<C-v>29j10000p");
        assert!(text(&a) == start, "the text changed: {} chars", text(&a).len());
        assert!(a.status().is_some_and(|s| s.contains("10 MB")), "{:?}", a.status());
        let _ = fs::remove_dir_all(&d);
    }

    /// A block register of 30 rows padded to 100 columns, put 10000 times: 30 MB, refused.
    #[test]
    fn put_block_counts_the_padded_rows() {
        let start = format!("{}\n{}", "x".repeat(100), "\n".repeat(40));
        let (d, mut a) = vim_app(&start);
        keys(&mut a, "<C-v>29j$y10000p");
        assert!(text(&a) == start, "the text changed: {} chars", text(&a).len());
        assert!(a.status().is_some_and(|s| s.contains("10 MB")), "{:?}", a.status());
        let _ = fs::remove_dir_all(&d);
    }
}
