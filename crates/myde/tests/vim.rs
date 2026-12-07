//! Vim mode (Spec 11.6) over real key presses: motions, operators, insert, `.`, Visual,
//! registers, search, `:` commands, macros, marks, display.
#![cfg(feature = "vim")]

use myde::app::{App, Options};
use myde_core::testutil::{parse, show};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers as M};
use ratatui::style::Modifier;
use std::fs;
use std::path::PathBuf;

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-vim-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(d.join("config")).unwrap();
    fs::create_dir_all(d.join("work")).unwrap();
    fs::write(d.join("config/config.toml"), "[lsp]\ncommand = []\n[editor]\nvim = true\n").unwrap();
    d
}

/// An app with `marked` (`|` caret) in `a.c`, Vim mode on.
fn vim_app(name: &str, marked: &str) -> (App, PathBuf) {
    let d = tmp(name);
    let (text, sels) = parse(marked);
    let file = d.join("work/a.c");
    fs::write(&file, &text).unwrap();
    let mut a = App::new(Options {
        files: vec![file.clone()],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    a.docs[0].doc.set_sels(sels);
    a.after_event();
    (a, file)
}

fn key(a: &mut App, code: KeyCode, mods: M) {
    a.handle_event(Event::Key(KeyEvent::new(code, mods)));
    a.after_event();
}

/// Keys in Vim notation: plain chars, `<Esc>`, `<CR>`, `<BS>`, `<Tab>`, `<C-x>`, arrows.
fn keys(a: &mut App, s: &str) {
    let mut rest = s;
    while let Some(c) = rest.chars().next() {
        let special = ["Esc", "CR", "BS", "Tab", "Down", "Up", "Left", "Right"];
        if c == '<' {
            if let Some(end) = rest.find('>') {
                if special.contains(&&rest[1..end]) || rest[1..end].starts_with("C-") {
                    let name = &rest[1..end];
                    let (code, mods) = match name {
                        "Esc" => (KeyCode::Esc, M::NONE),
                        "CR" => (KeyCode::Enter, M::NONE),
                        "BS" => (KeyCode::Backspace, M::NONE),
                        "Tab" => (KeyCode::Tab, M::NONE),
                        "Down" => (KeyCode::Down, M::NONE),
                        "Up" => (KeyCode::Up, M::NONE),
                        "Left" => (KeyCode::Left, M::NONE),
                        "Right" => (KeyCode::Right, M::NONE),
                        n if n.starts_with("C-") => (KeyCode::Char(n.chars().nth(2).unwrap()), M::CONTROL),
                        n => panic!("unknown key {n}"),
                    };
                    key(a, code, mods);
                    rest = &rest[end + 1..];
                    continue;
                }
            }
        }
        key(a, KeyCode::Char(c), M::NONE);
        rest = &rest[c.len_utf8()..];
    }
}

fn text(a: &App) -> String {
    a.docs[0].doc.rope().to_string()
}

fn shown(a: &App) -> String {
    show(&a.docs[0].doc)
}

/// Runs `k` on `marked` and returns the text with the caret.
fn run(marked: &str, k: &str) -> String {
    let (mut a, _) = vim_app("run", marked);
    keys(&mut a, k);
    shown(&a)
}

#[test]
fn motions_move_the_caret() {
    assert_eq!(run("|foo bar baz", "w"), "foo |bar baz");
    assert_eq!(run("|foo bar baz", "2w"), "foo bar |baz");
    assert_eq!(run("|foo bar baz", "$"), "foo bar ba|z", "on the last char, not after it");
    assert_eq!(run("  foo b|ar", "0"), "|  foo bar");
    assert_eq!(run("  foo b|ar", "^"), "  |foo bar");
    assert_eq!(run("a\nb\n|c", "gg"), "|a\nb\nc");
    assert_eq!(run("|a\nb\nc\n", "G"), "a\nb\n|c\n");
    assert_eq!(run("|a\nb\nc\n", "2G"), "a\n|b\nc\n");
    assert_eq!(run("|a,b,c", "f,;"), "a,b|,c");
    assert_eq!(run("|a,b,c", "t,"), "|a,b,c", "t stops before the comma");
    assert_eq!(run("|abc\nx\nabcdef", "$jj"), "abc\nx\nabcde|f", "$ keeps the line end");
    assert_eq!(run("ab|cd\nx\nabcdef", "jj"), "abcd\nx\nab|cdef", "j keeps the column");
    assert_eq!(run("|f(a, b)", "%"), "f(a, b|)");
    assert_eq!(run("f(|a, b)", "%"), "f|(a, b)", "the first bracket after the caret");
    assert_eq!(run("|a\n\nb", "}"), "a\n|\nb");
    assert_eq!(run("|ab", "l<Right>l"), "a|b", "never after the last char");
}

#[test]
fn operators_with_motions_objects_and_lines() {
    assert_eq!(run("|foo bar", "dw"), "|bar");
    assert_eq!(run("foo |bar\nbaz", "dw"), "foo| \nbaz", "dw on the last word keeps the line break");
    assert_eq!(run("a\n|b\nc\nd", "dd"), "a\n|c\nd");
    assert_eq!(run("a\n|b\nc\nd", "2dd"), "a\n|d");
    assert_eq!(run("a\n|b", "dd"), "|a");
    assert_eq!(run("x = f(|1, 2);", "di("), "x = f(|);");
    assert_eq!(run("x = f(|1, 2);", "da("), "x = f|;");
    assert_eq!(run("int main() { f|oo();\n}", "di{"), "int main() |{\n}", "the line of the brace stays");
    assert_eq!(run("say \"he|llo\" now", "di\""), "say \"|\" now");
    assert_eq!(run("one tw|o three", "daw"), "one |three");
    assert_eq!(run("|abc", "x"), "|bc");
    assert_eq!(run("ab|c", "x"), "a|b");
    assert_eq!(run("|abc def", "D"), "|");
    assert_eq!(run("ab|cd", "X"), "a|cd");
    assert_eq!(run("|a\nb\nc", "dj"), "|c");
    assert_eq!(run("|a\n  b\n\nc", "d}"), "|\nc");
    assert_eq!(run("|int a;\nint b;", ">>"), "    |int a;\nint b;");
    assert_eq!(run("    |int a;", "<<"), "|int a;");
    assert_eq!(run("|int a;", "gcc"), "|//int a;");
    assert_eq!(run("|foo bar", "gUiw"), "|FOO bar");
    assert_eq!(run("|aBc", "~~"), "Ab|c");
    assert_eq!(run("|a\nb\nc", "J"), "a| b\nc");
    assert_eq!(run("|abc", "rx"), "|xbc");
    assert_eq!(run("|abc", "2rx"), "x|xc");
    assert_eq!(run("x = |41;", "<C-a>"), "x = 4|2;");
    assert_eq!(run("x = |41;", "5<C-x>"), "x = 3|6;");
}

#[test]
fn change_and_insert() {
    assert_eq!(run("|foo bar", "cwbaz<Esc>"), "ba|z bar", "cw changes the word only");
    assert_eq!(run("f|oo bar", "ciwx<Esc>"), "|x bar");
    assert_eq!(run("  |a\nb", "ccx<Esc>"), "  |x\nb", "cc keeps the indent");
    assert_eq!(run("ab|c", "ix<Esc>"), "ab|xc");
    assert_eq!(run("ab|c", "ax<Esc>"), "abc|x");
    assert_eq!(run("  a|b", "Ix<Esc>"), "  |xab");
    assert_eq!(run("a|b", "A;<Esc>"), "ab|;");
    assert_eq!(run("a|b\nc", "ox<Esc>"), "ab\n|x\nc");
    assert_eq!(run("a|b\nc", "Ox<Esc>"), "|x\nab\nc");
    assert_eq!(run("|ab", "3ix<Esc>"), "xx|xab");
    assert_eq!(run("|ab", "Rxyz<Esc>"), "xy|z");
    assert_eq!(run("|abc", "sX<Esc>"), "|Xbc");
    assert_eq!(run("|abc def", "Cx<Esc>"), "|x");
}

#[test]
fn a_command_with_its_typed_text_is_one_undo_step() {
    let (mut a, _) = vim_app("undo", "|foo bar");
    keys(&mut a, "cwhello world<Esc>");
    assert_eq!(text(&a), "hello world bar");
    keys(&mut a, "u");
    assert_eq!(shown(&a), "|foo bar");
    keys(&mut a, "<C-r>");
    assert_eq!(text(&a), "hello world bar");
    keys(&mut a, "3ix<Esc>u");
    assert_eq!(text(&a), "hello world bar", "3ix is one step too");
}

#[test]
fn dot_repeats_the_last_change() {
    assert_eq!(run("|a b c d", "dw."), "|c d");
    assert_eq!(run("|a b c d", "dw2."), "|d", "a count replaces the old one");
    assert_eq!(run("|foo foo foo", "ciwbar<Esc>w.w."), "bar bar ba|r");
    assert_eq!(run("|a\nb", "A;<Esc>j."), "a;\nb|;");
    assert_eq!(run("|a\nb\nc", "xj."), "\n|\nc");
}

#[test]
fn visual_modes() {
    assert_eq!(run("|abc def", "vld"), "|c def");
    assert_eq!(run("a\n|b\nc\nd", "Vjd"), "a\n|d");
    assert_eq!(run("f|oo bar", "viwd"), "| bar");
    assert_eq!(run("|ab\ncd\nef", "<C-v>jlx"), "|\n\nef");
    assert_eq!(run("|ab\ncd\nef", "<C-v>jIx<Esc>"), "|xab\nxcd\nef", "block insert on every line");
    assert_eq!(run("|abc", "vlU"), "|ABc");
    assert_eq!(run("|ab\ncd", "VJ").replace('|', ""), "ab cd");
    assert_eq!(run("|abc", "vl<Esc>"), "a|bc");
    assert_eq!(run("|a\nb\nc", "Vj>"), "    |a\n    b\nc");
    assert_eq!(run("|abc", "vlrx"), "|xxc");
}

#[test]
fn yank_and_put_use_the_clipboard_and_registers() {
    let (mut a, _) = vim_app("regs", "|one\ntwo");
    keys(&mut a, "yyjp");
    assert_eq!(shown(&a), "one\ntwo\n|one");
    assert_eq!(a.clipboard.get(), ("one\n".to_string(), true), "yy fills the clipboard as a whole line");
    keys(&mut a, "gg\"ayw");
    keys(&mut a, "G$\"ap");
    assert_eq!(text(&a), "one\ntwo\noneone");
    keys(&mut a, "ggP");
    assert_eq!(text(&a), "one\none\ntwo\noneone", "P puts the line above");
    // A deleted word can be put back elsewhere; "_ discards.
    let (mut a, _) = vim_app("regs2", "|ab cd");
    keys(&mut a, "dwwP");
    assert_eq!(text(&a), "cab d");
    let (mut a, _) = vim_app("regs3", "|ab cd");
    keys(&mut a, "yiw\"_dwP");
    assert_eq!(text(&a), "abcd");
}

#[test]
fn search_and_star() {
    assert_eq!(run("|x foo y foo", "/foo<CR>"), "x |foo y foo");
    assert_eq!(run("|x foo y foo", "/foo<CR>n"), "x foo y |foo");
    assert_eq!(run("|x foo y foo", "/foo<CR>nn"), "x |foo y foo", "wraps around");
    assert_eq!(run("|x foo y foo", "/foo<CR>N"), "x foo y |foo");
    assert_eq!(run("|ab x ab", "*"), "ab x |ab");
    assert_eq!(run("a.b axb |c", "/a\\.b<CR>"), "|a.b axb c");
    assert_eq!(run("|foobar foo", "/\\<foo\\><CR>"), "foobar |foo");
}

#[test]
fn ex_commands() {
    assert_eq!(run("|a a\na a\na", ":s/a/b/<CR>"), "|b a\na a\na");
    assert_eq!(run("|a a\na a\na", ":%s/a/b/g<CR>"), "b b\nb b\n|b");
    assert_eq!(run("|ab\nab\nab", "Vj:s/b/x/<CR>"), "ax\n|ax\nab");
    assert_eq!(run("|foo(1)", ":s/\\((\\d)\\)/[\\1]/<CR>"), "|foo[1]");
    assert_eq!(run("|a\nb\nc", ":3<CR>"), "a\nb\n|c");
    let (mut a, file) = vim_app("write", "|a");
    keys(&mut a, "x:w<CR>");
    assert_eq!(fs::read_to_string(&file).unwrap(), "");
    keys(&mut a, ":q<CR>");
    assert!(a.docs.is_empty(), ":q closes the tab");
    let (mut a, _) = vim_app("unknown", "|a");
    keys(&mut a, ":frob<CR>");
    assert_eq!(a.status(), Some("Unbekannter Befehl: :frob"));
    // Writing into another file or only some lines is refused, not done as a plain `:w`.
    let (mut a, file) = vim_app("write-other", "|a");
    keys(&mut a, "x:w other.c<CR>");
    assert_eq!(a.status(), Some(":w nur ohne Bereich und Dateiname – nichts gespeichert"));
    keys(&mut a, ":1w<CR>:wq other.c<CR>");
    assert_eq!(fs::read_to_string(&file).unwrap(), "a", "nothing saved yet");
    assert!(!file.with_file_name("other.c").exists());
    assert_eq!(a.docs.len(), 1, ":wq with a file name closes nothing");
}

#[test]
fn macros_and_marks() {
    assert_eq!(run("|a\nb\nc", "qaA;<Esc>jq@a@@"), "a;\nb;\nc|;");
    assert_eq!(run("|a\nb\nc\nd", "qaA;<Esc>jq2@a"), "a;\nb;\nc;\n|d");
    // A macro that calls itself ends.
    let (mut a, _) = vim_app("loop", "|aaaa");
    keys(&mut a, "qax@aq");
    keys(&mut a, "@a");
    assert_eq!(text(&a), "", "stops when x fails at the end");
    // Marks follow edits above them.
    assert_eq!(run("a\n|bc", "lmakggOx<Esc>`a"), "x\na\nb|c");
    assert_eq!(run("a\n  |bc", "maggd'a").as_str(), "|");
}

#[test]
fn counts_and_sizes_have_limits() {
    let (mut a, _) = vim_app("limits", "|a");
    a.clipboard.set("x".repeat(2000), false);
    keys(&mut a, "9999p");
    assert_eq!(text(&a), "a", "20 MB would not fit");
    assert!(a.status().is_some_and(|s| s.contains("10 MB")));
    keys(&mut a, "99999999x");
    assert_eq!(text(&a), "");
}

#[test]
fn ide_keys_keep_working_and_insert_mode_is_jetbrains() {
    // Ctrl+D: half page in Normal mode, duplicate line in Insert mode.
    let (mut a, _) = vim_app("ide", "|a");
    keys(&mut a, "<C-d>");
    assert_eq!(text(&a), "a");
    keys(&mut a, "i");
    key(&mut a, KeyCode::Char('d'), M::CONTROL);
    assert_eq!(text(&a), "a\na");
    // Auto-closing brackets while typing.
    keys(&mut a, "<Esc>A(<Esc>");
    assert!(text(&a).ends_with("a()"), "{}", text(&a));
}

#[test]
fn a_mouse_or_ide_selection_switches_to_visual() {
    let (mut a, _) = vim_app("sel", "|abc def");
    key(&mut a, KeyCode::Char('w'), M::CONTROL);
    assert!(a.vim_status().unwrap().ends_with("VISUAL"));
    keys(&mut a, "d");
    assert_eq!(text(&a), " def");
    assert!(a.vim_status().unwrap().ends_with("NORMAL"));
}

#[test]
fn toggle_status_and_block_caret() {
    let (mut a, _) = vim_app("show", "a|bc");
    let mut t = Terminal::new(TestBackend::new(40, 6)).unwrap();
    t.draw(|f| a.render(f)).unwrap();
    let b = t.backend().buffer().clone();
    let last: String = (0..40).map(|x| b[(x, 5)].symbol()).collect();
    assert!(last.contains("NORMAL"), "{last}");
    let at = (0..40)
        .flat_map(|x| (0..5).map(move |y| (x, y)))
        .find(|&(x, y)| b[(x, y)].modifier.contains(Modifier::REVERSED))
        .expect("block caret");
    assert_eq!(b[at].symbol(), "b");
    keys(&mut a, "/fo");
    t.draw(|f| a.render(f)).unwrap();
    let b = t.backend().buffer().clone();
    let last: String = (0..40).map(|x| b[(x, 5)].symbol()).collect();
    assert_eq!(last.trim_end(), " /fo", "the command line covers the status bar");
    keys(&mut a, "<Esc>i");
    assert!(a.vim_status().unwrap().ends_with("INSERT"));
    keys(&mut a, "<Esc>");
    myde::actions::dispatch(&mut a, "VimPluginToggle");
    assert_eq!(a.vim_status(), None);
    keys(&mut a, "x");
    assert_eq!(text(&a), "xabc", "off: keys type again");
}

#[test]
fn write_and_quit_on_files_that_cannot_be_saved() {
    use std::os::unix::fs::PermissionsExt;
    // A write-protected file: edits are refused, `:w` and `:q!` lose nothing.
    let (mut a, file) = vim_app("ro", "|abc");
    drop(a);
    fs::set_permissions(&file, fs::Permissions::from_mode(0o444)).unwrap();
    a = App::new(Options {
        files: vec![file.clone()],
        state_dir: file.parent().unwrap().parent().unwrap().join("state"),
        config_dir: file.parent().unwrap().parent().unwrap().join("config"),
        system_clipboard: false,
    });
    a.after_event();
    keys(&mut a, "x:w<CR>");
    assert_eq!(text(&a), "abc");
    keys(&mut a, ":q!<CR>");
    assert!(a.docs.is_empty(), "nothing unsaved: the tab closes");
    assert_eq!(fs::read_to_string(&file).unwrap(), "abc");
    // File and folder write-protected after opening: `:w` fails loudly, `:q!` keeps the tab once,
    // the second closes it and the journal keeps the text (Spec 11.6: `:q!` throws nothing away).
    let (mut a, file) = vim_app("rodir", "|abc");
    let dir = file.parent().unwrap().to_path_buf();
    keys(&mut a, "x");
    fs::set_permissions(&file, fs::Permissions::from_mode(0o444)).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o555)).unwrap();
    keys(&mut a, ":w<CR>");
    let failed = a.status().map(str::to_string);
    keys(&mut a, ":q!<CR>");
    let still_open = !a.docs.is_empty();
    keys(&mut a, ":q!<CR>");
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(failed.as_ref().is_some_and(|s| !s.contains("gespeichert")), "{failed:?}");
    assert!(still_open, "the first :q! keeps the unsaved tab");
    assert_eq!(fs::read_to_string(&file).unwrap(), "abc", "the file itself is untouched");
    let state = dir.parent().unwrap().join("state");
    let journaled = walk(&state).iter().any(|p| fs::read(p).is_ok_and(|b| b.windows(2).any(|w| w == b"bc")));
    assert!(a.docs.is_empty() && journaled, "closed, the edit is in the journal");
}

fn walk(d: &std::path::Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for e in fs::read_dir(d).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() { out.extend(walk(&p)) } else { out.push(p) }
    }
    out
}

#[test]
fn command_line_cursor_counts_cells() {
    let (mut a, _) = vim_app("cmdcells", "|a");
    let mut t = Terminal::new(TestBackend::new(20, 6)).unwrap();
    keys(&mut a, "/日本");
    t.draw(|f| a.render(f)).unwrap();
    let last: String = (0..20).map(|x| t.backend().buffer()[(x, 5)].symbol().to_string()).collect();
    assert!(last.starts_with(" /日"), "{last:?}");
    assert_eq!(t.get_cursor_position().unwrap(), (6, 5).into(), "after `/` and two wide chars");
    // Longer than the bar: the end with the cursor stays in view.
    keys(&mut a, &"本".repeat(20));
    t.draw(|f| a.render(f)).unwrap();
    let pos = t.get_cursor_position().unwrap();
    assert!(pos.x < 20 && pos.y == 5, "{pos:?}");
}

#[test]
fn random_keys_never_crash() {
    const ALPHABET: &str = "hjklwbeWBE0^$gGfFtT;,%{}xXdcypPuJ~r.iaIAoOvV<>q@m`'\"*#nN/?:sSCDYR123 _-+zZ(){}";
    let texts = ["", "\n", "a", "int main() {\n    return 0;\n}\n", "a b\n\n  c(d, \"e\")\n\tx\n", "äöü 日本\n<>[]"];
    // More with MYDE_FUZZ_STEPS / MYDE_FUZZ_SEED.
    let env = |k: &str| std::env::var(k).ok().and_then(|v| v.parse::<u64>().ok());
    let steps = env("MYDE_FUZZ_STEPS").unwrap_or(4000);
    let mut seed: u64 = env("MYDE_FUZZ_SEED").unwrap_or(0x2545_f491_4f6c_dd1d);
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    let alphabet: Vec<char> = ALPHABET.chars().collect();
    let mut t = Terminal::new(TestBackend::new(30, 8)).unwrap();
    for (n, text) in texts.iter().enumerate() {
        let (mut a, file) = vim_app(&format!("fuzz{n}"), &format!("|{text}"));
        for step in 0..steps {
            let r = next();
            match r % 23 {
                0 => key(&mut a, KeyCode::Esc, M::NONE),
                1 => key(&mut a, KeyCode::Enter, M::NONE),
                2 => key(&mut a, KeyCode::Backspace, M::NONE),
                3 => {
                    let c = ['r', 'v', 'd', 'u', 'a', 'x', 'o', 'w'][(r >> 8) as usize % 8];
                    key(&mut a, KeyCode::Char(c), M::CONTROL);
                }
                4 => key(&mut a, KeyCode::Char('j'), M::ALT),
                _ => key(&mut a, KeyCode::Char(alphabet[(r >> 8) as usize % alphabet.len()]), M::NONE),
            }
            if a.docs.is_empty() {
                a.open(&file);
            }
            let d = &a.docs[0].doc;
            let len = d.rope().len_chars();
            assert!(d.sels().ranges().iter().all(|s| s.head <= len && s.anchor <= len), "caret out of text");
            if step % 50 == 0 {
                t.draw(|f| a.render(f)).unwrap();
            }
        }
    }
}

#[test]
fn review_word_motion_at_line_end_and_empty_deletes() {
    assert_eq!(run("foo |bar\n    baz", "dw"), "foo| \n    baz", "dw stays on its line before indented code");
    assert_eq!(run("foo |bar\n  baz", "yw0P"), "ba|rfoo bar\n  baz");
    // On an empty line `dw` takes the line break (as in nvim), `cw` takes nothing.
    assert_eq!(run("a\n|\nb c", "dw"), "a\n|b c");
    assert_eq!(run("a\n|\n  b", "dw"), "a\n  |b");
    assert_eq!(run("a\n|\n   \nb", "dw"), "a\n  | \nb");
    // With a count `w` crosses empty lines as words; the rest of nvim's results.
    assert_eq!(run("one\n|\n\nthree four\n", "2dw"), "one\n|three four\n");
    assert_eq!(run("  |foo bar\n  baz\nx", "3dw"), "|x");
    assert_eq!(run("a\n|b\n\n", "jdw"), "a\nb\n|\n", "the last empty line stays");
    assert_eq!(run("a\n|\n\nb", "dw"), "a\n|\nb");
    assert_eq!(run("a\n|\nb c", "cwX<Esc>"), "a\n|X\nb c");
    assert_eq!(run("a\n|\nb c", "2dw"), "a\n|c");
    assert_eq!(run("a\n|b\n", "dw"), "a\n|\n");
    assert_eq!(run("a\n|b\n", "dw."), "a\n|\n", "the last line stays");
    // The row after a final line break is no line: M and L pick among a and b.
    assert_eq!(run("|a\nb\n", "M"), "|a\nb\n");
    assert_eq!(run("|a\nb\n", "L"), "a\n|b\n");
    assert_eq!(run("|a\nb\nc\n", "M"), "a\n|b\nc\n");
    // A delete over lines from the indent to a line end takes whole lines (results of nvim).
    assert_eq!(run("a\nb\n|c\nd\ne\n", "de"), "a\nb\n|e\n");
    assert_eq!(run("|ab\ncd\nef\n", "d2e"), "|ef\n");
    assert_eq!(run("a|b\ncd\nef\n", "d2e"), "|a\n", "not from the indent: chars");
    assert_eq!(run("|a\nb\nc\n", "2d$"), "|c\n");
    assert_eq!(run("  |{\n  x\n  }\ny\n", "d%"), "|y\n");
    assert_eq!(run("a |{\n  x\n}  \ny\n", "d%"), "a |  \ny\n");
    assert_eq!(run("|a\nc\nd e\n", "jde"), "a\n| e\n");
    assert_eq!(run("|ab\ncd\nef\n", "y2eP"), "|ab\ncdab\ncd\nef\n", "yank stays charwise");
    // `c2w` on the last word keeps the final line break; `>>` leaves an empty line empty.
    assert_eq!(run("a\n|}\n", "c2wZ<Esc>"), "a\n|Z\n");
    assert_eq!(run("bar |äb\n", "c2wZ<Esc>"), "bar |Z\n");
    assert_eq!(run("a\n|\nb\n", ">>"), "a\n|\nb\n");
    assert_eq!(run("a\n|  \nb\n", ">>"), "a\n     | \nb\n");
    // `ciw` on an empty line inserts; the typed text is no command (`dd` here).
    assert_eq!(run("a\n|\nb", "ciwdd<Esc>"), "a\nd|d\nb");
    assert_eq!(run("a\n|\nb", "caWx<Esc>"), "a\n|x\nb");
    assert_eq!(run("a\n|\nb", "diw"), "a\n|\nb");
    // The last line joins nothing: the final line break stays.
    assert_eq!(run("a\n|b\n", "J"), "a\n|b\n");
    assert_eq!(run("a\n|b\n", "VJ"), "a\n|b\n");
    assert_eq!(run("|a\nb\n", "5J"), "a| b\n");
    assert_eq!(run("a\n|b", "J"), "a\n|b");
    // Doubled case operators go back to the first non-blank (as in Vim), not forward to it.
    assert_eq!(run("    abc D|EF", "guu"), "    |abc def");
    assert_eq!(run("  | abc DEF", "gUU"), "  | ABC DEF");
    assert_eq!(run("  ab\n  c|d", "g~~"), "  ab\n  |CD");
    // x on an empty line deletes nothing and keeps the clipboard.
    let (mut a, _) = vim_app("emptyx", "abc\n|\nx");
    keys(&mut a, "kyyjx");
    assert_eq!(a.clipboard.get(), ("abc\n".to_string(), true));
    keys(&mut a, "0X");
    assert_eq!(a.clipboard.get(), ("abc\n".to_string(), true));
}

#[test]
fn review_change_inside_empty_pairs_inserts() {
    assert_eq!(run("f(|)", "ci(X<Esc>"), "f(|X)");
    assert_eq!(run("s = \"|\";", "ci\"X<Esc>"), "s = \"|X\";");
    assert_eq!(run("f() {|\n}", "ci{X<Esc>"), "f() {|X\n}");
}

#[test]
fn review_ide_multi_selections_switch_to_insert() {
    let (mut a, _) = vim_app("multi", "|foo foo foo");
    for _ in 0..3 {
        key(&mut a, KeyCode::Char('j'), M::ALT);
    }
    assert_eq!(a.docs[0].doc.sels().len(), 3);
    assert!(a.vim_status().unwrap().ends_with("INSERT"));
    keys(&mut a, "x<Esc>");
    assert_eq!(text(&a), "x x x");
    assert!(a.vim_status().unwrap().ends_with("NORMAL"));
}

#[test]
fn review_smaller_findings() {
    assert_eq!(run("|a\nb", ":%s/$/;/<CR>"), "a;\n|b;");
    assert_eq!(run("|ab\ncd\nef", "<C-v>jjc-<Esc>"), "|-b\n-d\n-f", "one caret after a block change");
    // Block I/A over a shorter line (nvim's results): I leaves it, A pads it, $A appends.
    let text_of = |m: &str, k: &str| run(m, k).replace('|', "");
    assert_eq!(text_of("abc|def\nab\nabcdef\n", "<C-v>jjIZ<Esc>"), "abcZdef\nab\nabcZdef\n");
    assert_eq!(text_of("abc|def\nab\nabcdef\n", "<C-v>jjAZ<Esc>"), "abcdZef\nab  Z\nabcdZef\n");
    assert_eq!(text_of("abc|def\nab\nabcdef\n", "<C-v>jj$AZ<Esc>"), "abcdefZ\nabZ\nabcdefZ\n");
    assert_eq!(text_of("ab|c\nab\nabc\n", "<C-v>jjIZ<Esc>"), "abZc\nabZ\nabZc\n", "a line ending at the block");
    assert_eq!(text_of("|abc\n\nabc\n", "<C-v>jjI//<Esc>"), "//abc\n//\n//abc\n");
    assert_eq!(run("|x", "Rabc<BS><BS><Esc>"), "|a", "backspace in Replace restores");
    assert_eq!(run("|xyz", "Rab<BS><BS><Esc>"), "|xyz");
    // After a key that moved the caret the saved chars belong elsewhere: Backspace only moves.
    assert_eq!(text_of("|abc", "Rx<CR><BS><Esc>"), "x\nbc");
    assert_eq!(text_of("|abc", "Rxy<Left><BS><Esc>"), "xyc");
    // More matches than the highlight list holds: `n` still finds the next one, not the first.
    let (mut a, _) = vim_app("search-many", &format!("{}|x;\n{}", "x;\n".repeat(10_003), "x;\n".repeat(5)));
    keys(&mut a, "/x<CR>");
    let d = &a.docs[a.active].doc;
    assert_eq!(d.rope().char_to_line(d.sels().primary().head), 10_004);
    keys(&mut a, "NN");
    let d = &a.docs[a.active].doc;
    assert_eq!(d.rope().char_to_line(d.sels().primary().head), 10_002);
    // A read-only file: `dd` keeps the clipboard, `:s` reports the refusal, not a success.
    let (mut a, _) = vim_app("ro-regs", "|ab\ncd\n");
    keys(&mut a, "yy");
    a.docs[a.active].doc.read_only = Some("gesperrt".into());
    keys(&mut a, "jddcc<Esc>");
    assert_eq!(text(&a), "ab\ncd\n");
    assert_eq!(a.clipboard.get().0, "ab\n", "nothing was deleted");
    keys(&mut a, ":s/c/x/<CR>");
    assert!(!a.status().unwrap_or("").contains("Ersetzung"), "{:?}", a.status());
    let (mut a, _) = vim_app("put-crlf", "|x");
    a.clipboard.set("a\r\nb\r\n".into(), false);
    keys(&mut a, "p");
    assert_eq!(text(&a), "x\na\nb", "a CRLF clipboard puts plain lines, as the IDE paste does");
    let (mut a, _) = vim_app("cut", "|abc");
    keys(&mut a, "vl<C-x>");
    assert_eq!(text(&a), "c", "Ctrl+X cuts a Visual selection");
    assert_eq!(a.clipboard.get().0, "ab");
    // AltGr (reported as Ctrl+Alt) types Vim's symbols.
    let (mut a, _) = vim_app("altgr", "|a\n\nb");
    key(&mut a, KeyCode::Char('}'), M::CONTROL | M::ALT);
    assert_eq!(shown(&a), "a\n|\nb");
}

/// Random complete commands on random text: each command that changes the text is one undo
/// step that `u` takes back exactly and Ctrl+R brings back; no panic at any window size, with
/// soft wrap and folds. More with MYDE_FUZZ_STEPS / MYDE_FUZZ_SEED.
#[test]
fn random_commands_undo_exactly() {
    const COMMANDS: &[&str] = &[
        "x",
        "X",
        "dd",
        "99999999dd",
        "3dw",
        "D",
        "C<Esc>",
        "cwxy<Esc>",
        "ciwz<Esc>",
        "di(",
        "da\"",
        "ci{<Esc>",
        "yyp",
        "\"ayy\"ap",
        "\"Ayy",
        "\"_dd",
        "\"bp",
        "P",
        "99999999P",
        "J",
        "5J",
        "99999999J",
        "~",
        "50~",
        "g~~",
        "gUiw",
        "guu",
        ">>",
        "<<",
        "5>>",
        "gcc",
        "gc3j",
        "r日",
        "5rx",
        "99999999rx",
        "R ab<BS><Esc>",
        "R日本<BS><Esc>",
        "o new<Esc>",
        "Ohi<Esc>",
        "3ia<Esc>",
        "99ia b<Esc>",
        "A;<Esc>",
        "i<CR><Esc>",
        "a<Tab>x<BS><Esc>",
        ".",
        "3.",
        "<C-a>",
        "5<C-x>",
        "99999999<C-a>",
        "vjd",
        "vjy",
        "Vjd",
        "Vj>",
        "V<",
        "Vjc-<Esc>",
        "vU",
        "v~",
        "VJ",
        "vp",
        "<C-v>jjd",
        "<C-v>jj$Ax<Esc>",
        "<C-v>jjIy<Esc>",
        "<C-v>2jlcz<Esc>",
        "<C-v>jjr#",
        "<C-v>3jo$d",
        "<C-v>jjy",
        "<C-v>jj~",
        "vipd",
        "vapy",
        "dap",
        "yiwP",
        "dgg",
        "dG",
        "d}",
        "d%",
        "dfx",
        "dt)",
        "d/a<CR>",
        "c$q<Esc>",
        "S<Esc>",
        "s日<Esc>",
        ":s/a/b/g<CR>",
        ":%s/\\w/&&/g<CR>",
        ":%s/x*/-/g<CR>",
        ":2,1s/^/#/<CR>",
        ":$-99999,.+99999s/$/;/<CR>",
        ":'<,'>s/a/b/<CR>",
        ":99999999999999999999999<CR>",
        ":s/(/[/<CR>",
        ":s/a/\\0\\9/<CR>",
        ":%s/\\n//g<CR>",
        ":%s/^/日/<CR>",
        ":g/x/d<CR>",
        ":<CR>",
        ":noh<CR>",
        ":s#a#\\##<CR>",
        ":.,$s/./&\\n/g<CR>",
        ":%s/$/\\t/<CR>",
        ":5<CR>",
        ":-3<CR>",
        "w",
        "b",
        "e",
        "ge",
        "W",
        "B",
        "$",
        "0",
        "^",
        "gg",
        "G",
        "99999999G",
        "%",
        "50%",
        "}",
        "{",
        "fx",
        "t)",
        ";",
        ",",
        "H",
        "M",
        "L",
        "<C-d>",
        "<C-u>",
        "*",
        "#",
        "n",
        "N",
        "/a<CR>",
        "?b<CR>",
        "/[<CR>",
        "j",
        "k",
        "5j",
        "99999999j",
        "h",
        "l",
        "99999999l",
        "ma",
        "'a",
        "`a",
        "d'a",
        "y`a",
        "zc",
        "zo",
        "zM",
        "zR",
        "za",
        "zz",
        "zt",
        "zb",
        "u",
        "<C-r>",
        "gv",
        "v<Esc>",
    ];
    let texts = [
        "",
        "a",
        "int main() {\n    if (x) {\n        f(a, \"b\");\n    }\n    return 0;\n}\n",
        "a b\n\n  c(d, \"e\")\n\tx\n\n\nlast",
        "äöü 日本語 👍🏽 e\u{301}\n\t<>[]{}()\nxx\tyy x\n日\n\n",
        "x\nxx\nxxx\nxxxx\n",
    ];
    let env = |k: &str| std::env::var(k).ok().and_then(|v| v.parse::<u64>().ok());
    let steps = env("MYDE_FUZZ_STEPS").unwrap_or(150);
    let mut seed: u64 = env("MYDE_FUZZ_SEED").unwrap_or(0x5851_f42d_4c95_7f2d) | 1;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    let sizes = [(1, 1), (10, 3), (12, 4), (30, 8), (80, 24)];
    for (n, t) in texts.iter().enumerate() {
        let (mut a, file) = vim_app(&format!("undo{n}"), &format!("|{t}"));
        let mut size = (30, 8);
        let mut term = Terminal::new(TestBackend::new(size.0, size.1)).unwrap();
        let mut history = Vec::new();
        for step in 0..steps {
            let r = next();
            match r % 40 {
                0 => {
                    myde::actions::dispatch(&mut a, "EditorToggleUseSoftWraps");
                }
                1 => {
                    size = sizes[(r >> 8) as usize % sizes.len()];
                    term = Terminal::new(TestBackend::new(size.0, size.1)).unwrap();
                }
                _ => {}
            }
            keys(&mut a, "<Esc>");
            let cmd = COMMANDS[(r >> 16) as usize % COMMANDS.len()];
            history.push(cmd);
            let before = text(&a);
            keys(&mut a, cmd);
            assert!(!a.docs.is_empty(), "no command here closes the tab");
            let after = text(&a);
            let len = a.docs[0].doc.rope().len_chars();
            let sels = a.docs[0].doc.sels();
            assert!(sels.ranges().iter().all(|s| s.head <= len && s.anchor <= len), "caret out of text");
            let normal = a.vim_status().as_deref() == Some("NORMAL");
            if normal && before != after && !matches!(cmd, "u" | "<C-r>") {
                let tail: Vec<&str> = history.iter().rev().take(6).rev().copied().collect();
                keys(&mut a, "u");
                assert_eq!(text(&a), before, "text {n} step {step}: `u` after {cmd:?} (last {tail:?})");
                keys(&mut a, "<C-r>");
                assert_eq!(text(&a), after, "text {n} step {step}: Ctrl+R after {cmd:?} (last {tail:?})");
            }
            if step % 3 == 0 {
                term.draw(|f| a.render(f)).unwrap();
            }
        }
        let _ = fs::remove_dir_all(file.parent().unwrap().parent().unwrap());
    }
}
