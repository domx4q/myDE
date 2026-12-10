//! Vim mode: differences to nvim found by comparing thousands of generated key sequences
//! (QA round 2), and Vim mode together with the IDE.
#![cfg(feature = "vim")]

use myde::app::{App, Options};
use myde_core::testutil::{parse, show};
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers as M, MouseButton, MouseEvent, MouseEventKind};
use std::fs;
use std::path::PathBuf;

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-qa2vim-{name}-{}-{nanos}", std::process::id()));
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

/// Each case: text with the caret (`|`), keys, result. The results are those of nvim 0.13.
fn check(cases: &[(&str, &str, &str)]) {
    let bad: Vec<String> = cases
        .iter()
        .map(|&(start, k, want)| (start, k, want, run(start, k)))
        .filter(|(_, _, want, got)| got != want)
        .map(|(start, k, want, got)| format!("{start:?} {k:?}: got {got:?}, Vim gives {want:?}"))
        .collect();
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// Runs `k` on `marked` and returns the text with the caret.
fn run(marked: &str, k: &str) -> String {
    let (mut a, _) = vim_app("run", marked);
    keys(&mut a, k);
    shown(&a)
}

#[test]
fn put_over_a_selection_keeps_the_register_it_puts_from() {
    check(&[
        // `viw"0p` and `viw"ap` again and again: the replaced text goes to the unnamed register.
        ("|one two three\n", "yiwwviw\"0pwviw\"0p", "one one on|e\n"),
        ("|one two three\n", "\"ayiwwviw\"apwviw\"ap", "one one on|e\n"),
        ("|one two three\n", "yiwwviwpwviwp", "one one tw|o\n"),
        // The caret goes to the end of the new text, with whole lines to their first non-blank.
        ("|one\ntwo three\n", "yiwjviwp", "one\non|e three\n"),
        ("  |a\nb\n", "yyjVp", "  a\n  |a\n"),
        // The last line without a line break gets none.
        ("|a\nb", "yyjVp", "a\n|a"),
        ("|a b\nc", "yiwjVp", "a b\n|a"),
    ]);
}

#[test]
fn changing_nothing_keeps_the_clipboard() {
    check(&[("|foo f()\n", "yiw$ci(<C-[>p", "foo f(fo|o)\n"), ("|ab\n\nx\n", "ylj0sZ<Esc>p", "ab\nZ|a\nx\n")]);
}

#[test]
fn chars_are_put_as_they_were_taken_and_over_all_lines_of_a_block() {
    check(&[
        // Chars that end with a line break are no whole lines.
        ("abc |def\nxyz\n", "v$yjP", "abc def\nxy|def\nz\n"),
        // `p` over a block works on all its lines.
        ("|abc\nabc\nabc\n", "yl$<C-v>jp", "ab|a\naba\nabc\n"),
        ("|abc\nabc\nabc\n", "yyj<C-v>jp", "abc\nbc\nbc\n|abc\n"),
    ]);
}

#[test]
fn a_block_is_put_back_as_a_block() {
    check(&[
        ("a|bcd\nabcd\nabcd\n", "<C-v>jly$p", "abcd|bc\nabcdbc\nabcd\n"),
        ("|x1\ny2\nz3\n", "<C-v>Gd$p", "1|x\n2y\n3z\n"),
        ("a|bcd\nxy\n", "<C-v>j$y2P", "a|bcdbcdbcd\nxy  y  y\n"),
        // Rows below the last line become new lines.
        ("a|bcd\nabcd\nx", "<C-v>jlyG$p", "abcd\nabcd\nx|bc\n bc"),
        ("|ab\ncd\nef\ngh\n", "<C-v>jyjj<C-v>jp", "ab\ncd\n|af\nch\n"),
    ]);
}

#[test]
fn join_keeps_words_apart_and_closes_brackets() {
    check(&[
        ("|b\n\n\nc\n", "VGJ", "b| c\n"),
        ("f(|a,\n  b\n)\n", "JJ", "f(a, b|)\n"),
        ("f(|a,\n  b\n)\n", "VGJ", "f(a, b|)\n"),
        // The caret goes to the last line joined.
        ("|a\nb\nc\nd\n", "VjjJ", "a b| c\nd\n"),
    ]);
}

#[test]
fn dot_repeats_a_visual_command_on_as_much_text() {
    check(&[
        ("|foo bar foo\n", "viwrxw.", "xxx |xxx foo\n"),
        ("|aa bb cc dd\n", "yiwwviwpww.", "aa aa cc b|b\n"),
        ("a|bcd\nabcd\nabcd\nabcd\n", "vjdj.", "acd\na|cd\n"),
        ("|abc\nabc\nabc\nabc\n", "<C-v>jIX<Esc>jj.", "Xabc\nXabc\n|Xabc\nXabc\n"),
        ("|abc\nabc\nabc\nabc\n", "<C-v>jAX<Esc>jj.", "aXbc\naXbc\n|aXbc\naXbc\n"),
        ("|abc\nabc\nabc\nabc\n", "<C-v>jcX<Esc>jj.", "Xbc\nXbc\n|Xbc\nXbc\n"),
        ("|abc\nabc\nabc\nabc\n", "<C-v>jdjj.", "bc\nbc\n|bc\nbc\n"),
        ("|a\nb\nc\nd\ne\n", "Vdj2.", "b\n|e\n"),
        // A new count also holds for the next `.`.
        ("|a b c d e f\n", "x3..", "| e f\n"),
    ]);
}

#[test]
fn visual_block_changes_only_the_block() {
    check(&[
        // `D` and `C` go from the block to the line ends, they do not take whole lines.
        ("ab|c def\n\nabc\nx\n", "<C-v>jjD", "a|b\n\nab\nx\n"),
        ("ab|c def\n\nabc\nx\n", "<C-v>jjCy<Esc>", "ab|y\n\naby\nx\n"),
        ("a|bc\nabc\n", "<C-v>jY$p", "abc|b\nabcb\n"),
        ("a|bc\nabc\n", "<C-v>jX", "a|c\nac\n"),
        ("a|bc\nabc\nx\n", "vjX", "|x\n"),
        // `c` types nothing into lines that end before the block.
        ("ab|c\n\nabc\n", "<C-v>jjcx<Esc>", "ab|x\n\nabx\n"),
        // After `I` and `A` the caret is back at the block.
        ("a|bc\nabc\n", "<C-v>jIxyz<Esc>", "a|xyzbc\naxyzbc\n"),
        ("a|bc\nabc\n", "<C-v>jlAxyz<Esc>", "a|bcxyz\nabcxyz\n"),
        ("|a\nb\n", "V2>", "        |a\nb\n"),
    ]);
}

#[test]
fn a_command_that_fails_stops_the_macro() {
    check(&[
        // `9@a` on three lines: it stops where `j` finds no line below.
        ("|a\nb\nc\n", "qaA,<Esc>jq9@a", "a,\nb,\nc|,\n"),
        ("|a;\nb;\nc;\nd\n", "qa$xjq2@a", "a\nb\nc\n|d\n"),
        ("|x=1\ny=2\nz\n", "qaf=xjq9@a", "x1\ny|=2\nz\n"),
        ("|a b\na b\nc\n", "qa:s/a/b/<CR>jq9@a", "b b\nb b\n|c\n"),
        ("|a,b,c\n", "qaf,r;q9@a", "a;b|;c\n"),
        // A macro that calls itself ends the same way.
        ("|foo\nfoo\nfoo\n", "qaqqaxj@aq@a", "oo\noo\n|oo\n"),
    ]);
}

#[test]
fn star_takes_the_word_at_or_after_the_caret() {
    check(&[
        ("main|(void) void main\n", "*", "main(void) |void main\n"),
        ("foo| bar foo bar\n", "*", "foo bar foo |bar\n"),
        ("a )) b |))\n", "*", "a |)) b ))\n"),
    ]);
}

#[test]
fn substitute_like_vim() {
    check(&[
        // An empty pattern is the last search: `*`, then `:%s//neu/g`.
        ("|foo bar foo\n", "*:%s//X/g<CR>", "|X bar X\n"),
        ("|a, b, c\n", ":s/, /,\\r/g<CR>", "a,\nb,\n|c\n"),
        // Lines that do not exist are an error, not the last line.
        ("a|b\nab\n", ":7s/a/X/<CR>", "a|b\nab\n"),
        ("a|b\nab\n", ":1,9s/a/X/<CR>", "a|b\nab\n"),
        ("a|b\nab\n", ":9<CR>", "ab\n|ab\n"),
    ]);
    let (mut a, _) = vim_app("sub", "|ab\n");
    keys(&mut a, ":%s//x/<CR>");
    assert_eq!((text(&a).as_str(), a.status()), ("ab\n", Some("Kein vorheriges Suchmuster")));
}

#[test]
fn ranges_and_carets_like_vim() {
    check(&[
        // The final line break is not part of a selection up to the end of the text.
        ("one\n|two\n", "vwd", "one\n|\n"),
        ("one |two\n", "v$y0P", "tw|oone two\n"),
        // `u` goes back to where the command started, also after `A` `I` `o`.
        ("a |b c\n", "AX<Esc>u", "a |b c\n"),
        ("a |b c\n", "ox<Esc>u", "a |b c\n"),
        ("abc d|ef\nghi\n", "gUj", "ABC D|EF\nGHI\n"),
        ("  abc\nd|ef\n", "ygg", "  |abc\ndef\n"),
        ("a|bcdef\n", "3Rx<Esc>", "axx|xef\n"),
        // Nothing there: nothing happens.
        ("x\n\na\n|\n\n", "dap", "x\n\na\n|\n\n"),
        ("|abc\n", "dge", "|abc\n"),
        ("a\n|b\n\nc\nd\n", "d3}", "a\n|b\n\nc\nd\n"),
        ("|a\n\n", "2}", "a\n|\n"),
    ]);
}

#[test]
fn text_pasted_by_the_terminal_is_repeated() {
    let (mut a, _) = vim_app("paste", "|a\nb\nc\n");
    let paste = |a: &mut App, t: &str| {
        a.handle_event(Event::Paste(t.into()));
        a.after_event();
    };
    keys(&mut a, "iX");
    paste(&mut a, "(y\r\nz");
    keys(&mut a, "<Esc>j0.");
    assert_eq!(text(&a), "X(y\nza\nX(y\nzb\nc\n");
    keys(&mut a, "uu2iX");
    paste(&mut a, "-");
    keys(&mut a, "<Esc>");
    assert!(text(&a).contains("X-X-"), "{:?}", text(&a));
    // In a macro, also on the command line.
    let (mut a, _) = vim_app("paste2", "|a\na\na\n");
    keys(&mut a, "qaA");
    paste(&mut a, "yz");
    keys(&mut a, "<Esc>:s/a/");
    paste(&mut a, "new");
    keys(&mut a, "/<CR>jq2@a");
    assert_eq!(text(&a), "newyz\nnewyz\nnewyz\n");
}

/// An app like `vim_app` with a second tab `b.c`; the first one is active.
fn two_tabs(name: &str) -> App {
    let (mut a, f) = vim_app(name, "|abc\nabc\n");
    let g = f.with_file_name("b.c");
    fs::write(&g, "def\ndef\n").unwrap();
    keys(&mut a, &format!(":e {}<CR>", g.display()));
    key(&mut a, KeyCode::Left, M::ALT);
    assert_eq!((a.active, a.docs.len()), (0, 2));
    a
}

#[test]
fn an_insert_continued_in_another_tab_repeats_only_there() {
    for count in ["", "3"] {
        let mut a = two_tabs("tabs");
        keys(&mut a, &format!("{count}iX"));
        key(&mut a, KeyCode::Right, M::ALT);
        keys(&mut a, "Y<Esc>j0.");
        let second = a.docs[1].doc.rope().to_string();
        assert_eq!((a.active, text(&a).as_str(), second.as_str()), (1, "Xabc\nabc\n", "Ydef\nYdef\n"));
        keys(&mut a, "uu");
        assert_eq!(a.docs[1].doc.rope().to_string(), "def\ndef\n");
    }
}

#[test]
fn a_click_ends_a_started_command() {
    let click = |a: &mut App, word: &str| {
        let mut t = ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 20)).unwrap();
        t.draw(|f| a.render(f)).unwrap();
        let buf = t.backend().buffer().clone();
        let rows: Vec<String> =
            (0..20).map(|y| (0..80).map(|x| buf[(x, y)].symbol().chars().next().unwrap_or(' ')).collect()).collect();
        let (y, x) = rows
            .iter()
            .enumerate()
            .find_map(|(y, r)| r.find(word).map(|b| (y, r[..b].chars().count())))
            .unwrap_or_else(|| panic!("{word} not in {rows:#?}"));
        for kind in [MouseEventKind::Down(MouseButton::Left), MouseEventKind::Up(MouseButton::Left)] {
            a.handle_event(Event::Mouse(MouseEvent { kind, column: x as u16, row: y as u16, modifiers: M::NONE }));
            a.after_event();
        }
    };
    let (mut a, _) = vim_app("click", "|one two\nsix ten\n");
    keys(&mut a, "d");
    click(&mut a, "six");
    keys(&mut a, "w");
    assert_eq!(shown(&a), "one two\nsix |ten\n");
    // What is typed after a click is an insert of its own.
    keys(&mut a, "gg2iX");
    click(&mut a, "ten");
    keys(&mut a, "Y<Esc>0.");
    assert_eq!(shown(&a), "Xone two\n|Ysix Yten\n");
    keys(&mut a, "ggiZ");
    click(&mut a, "two");
    keys(&mut a, "<Esc>G0.");
    assert_eq!(text(&a), "ZXone two\nZYsix Yten\n");
}
