//! QA round 2, terminal: what programs built on the terminfo entry `xterm-256color` send, and
//! output that must survive a resize.

use myde_term::console::Console;

fn console(rows: u16, cols: u16, out: &str) -> Console {
    let mut c = Console::new(rows, cols);
    c.print(out);
    c
}

#[test]
fn ncurses_frames_are_lines_not_letters() {
    // `smacs`/`rmacs` of xterm-256color, as box() and whiptail send them.
    let mut c = console(4, 12, "\x1b(0lqqk\x1b(B\r\n\x1b(0x\x1b(Bq \x1b(0x\r\nmqqj\x1b(B q");
    assert_eq!(c.text(), "┌──┐\n│q │\n└──┘ q");
    // Shift out/in with the line drawing set in G1, and a full reset in between.
    c = console(3, 12, "\x1b)0a\x0eq\x0fq\x0eq\x1bcq");
    assert_eq!(c.text(), "q", "reset ends the character set");
    c = console(3, 12, "\x1b)0a\x0eq\x0fqä");
    assert_eq!(c.text(), "a─qä");
}

#[test]
fn repeated_characters_are_drawn() {
    // `rep`: ncurses shortens runs of one character to `A ESC [ 9 b`.
    assert_eq!(console(3, 20, "A\x1b[9bB").text(), "AAAAAAAAAAB");
    assert_eq!(console(3, 20, "\x1b(0q\x1b[2b\x1b(B|ä\x1b[b").text(), "───|ää");
    // Nothing to repeat, and a count no screen can hold.
    assert_eq!(console(3, 20, "\x1b[5bx").text(), "x");
    let t = std::time::Instant::now();
    let mut c = Console::new(50, 200);
    for _ in 0..20 {
        c.print("z\x1b[65535b");
    }
    assert!(t.elapsed() < std::time::Duration::from_secs(4), "took {:?}", t.elapsed());
}

#[test]
fn common_cursor_sequences_move_the_cursor() {
    assert_eq!(console(3, 30, "0123456789\x1b[Zx").text(), "01234567x9", "back to the tab stop");
    assert_eq!(console(3, 30, "0123456789\x1b[2Zx").text(), "x123456789");
    assert_eq!(console(3, 30, "a\x1b[2;3fb").text(), "a\n  b", "HVP is CUP");
    assert_eq!(console(3, 30, "ab\x1b[sc\x1b[3;1Hd\x1b[uX").text(), "abX\n\nd", "save and restore");
}

#[test]
fn a_smaller_window_keeps_the_newest_output() {
    let mut c = console(6, 20, "1\n2\n3\n4\n5\n6\n7\n$ ");
    c.resize(3, 20);
    assert_eq!(c.text(), "1\n2\n3\n4\n5\n6\n7\n$");
    assert_eq!(c.screen().contents(), "6\n7\n$ ");
    c.print("ls\nx");
    assert_eq!(c.text(), "1\n2\n3\n4\n5\n6\n7\n$ ls\nx");
    // Room below the cursor goes first: nothing moves away without need.
    let mut c = console(6, 20, "1\n2");
    c.resize(3, 20);
    assert_eq!((c.text().as_str(), c.top_row()), ("1\n2", 0));
}

#[test]
fn a_smaller_window_during_a_full_screen_program_keeps_the_shell_output() {
    let mut c = console(6, 20, "1\n2\n3\n4\n5\n$ vim\x1b[?1049h\x1b[Hdatei");
    c.resize(3, 20);
    c.print("\x1b[?1049l");
    assert_eq!(c.text(), "1\n2\n3\n4\n5\n$ vim");
}

#[test]
fn a_narrower_window_does_not_cut_the_output_of_a_finished_program() {
    let long = "main.c:3:5: error: expected ';' before 'return'";
    let mut c = console(4, 60, long);
    c.reflow(4, 20);
    assert_eq!(c.text(), long);
    c.reflow(4, 70);
    assert_eq!(c.text(), long);
    c.print("\nweiter");
    assert!(c.text().ends_with("\nweiter"));
}

#[test]
fn line_drawing_goes_on_after_a_resize_and_ends_with_the_program() {
    for set in ["\x1b(0", "\x1b)0\x0e"] {
        let mut c = console(4, 60, &format!("{set}q"));
        c.reflow(4, 20).unwrap();
        c.print("q");
        assert_eq!(c.text(), "──", "{set:?}");
        // A program killed while it draws a frame: what myDE writes below is text.
        c.settle();
        c.print("\nquit");
        assert_eq!(c.text(), "──\nquit", "{set:?}");
    }
}
