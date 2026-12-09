//! A program's output of any escape sequences, at any window size (also 0 and 1 rows or
//! columns) and between resizes and scrolling, never panics and keeps the row bookkeeping sane.

use myde_term::console::Console;
use proptest::prelude::*;

fn cases(n: u32) -> u32 {
    std::env::var("PROPTEST_CASES").ok().and_then(|v| v.parse().ok()).unwrap_or(n)
}

/// Output pieces: text, wide and combining chars, controls and the sequences vt100 handles
/// specially (scroll regions, insert/delete lines and cells, alternate screen, wrap, tabs,
/// cursor moves past the edges, OSC strings, resets), with random counts.
fn output() -> impl Strategy<Value = String> {
    let count = prop_oneof![
        Just(String::new()),
        (0u32..5).prop_map(|n| n.to_string()),
        any::<u16>().prop_map(|n| n.to_string()),
        Just("99999999999".to_string())
    ];
    let piece = prop_oneof![
        3 => "[a-z ]{0,30}",
        1 => prop::sample::select(vec![
            "\n", "\r", "\r\n", "\t", "\x08", "\x07", "日本語", "👍🏽", "e\u{301}", "\u{200d}", "\x1bc", "\x1b7", "\x1b8",
            "\x1bM", "\x1bD", "\x1bE", "\x1b[?1049h", "\x1b[?1049l", "\x1b[?47h", "\x1b[?7l", "\x1b[?7h", "\x1b[?6h",
            "\x1b[?25l", "\x1b[?2004h", "\x1b]0;title\x07", "\x1b]52;c;SGFjaw==\x07", "\x1b]8;;http://x\x1b\\",
            "\x1b[0m", "\x1b[1;31;48;5;200;38;2;1;2;3m", "\x18", "\x1a", "\x1b", "\x1b[", "\u{9b}", "\x00", "\x7f",
        ]).prop_map(str::to_string),
        2 => (count.clone(), count, prop::sample::select(vec!['A', 'B', 'C', 'D', 'E', 'F', 'G', 'H', 'J', 'K', 'L', 'M', 'P', 'S', 'T', 'X', '@', 'b', 'd', 'f', 'r', 'n', 'c', 'm', 'h', 'l', 'g', 's', 'u', 't']))
            .prop_map(|(a, b, c)| format!("\x1b[{a};{b}{c}")),
    ];
    prop::collection::vec(piece, 0..30).prop_map(|v| v.concat())
}

#[derive(Clone, Debug)]
enum Step {
    Print(String),
    Resize(u16, u16),
    Scroll(isize),
    Show(usize),
}

fn step() -> impl Strategy<Value = Step> {
    prop_oneof![
        6 => output().prop_map(Step::Print),
        2 => (0u16..8, 0u16..12).prop_map(|(r, c)| Step::Resize(r, c)),
        1 => (0u16..300, 0u16..300).prop_map(|(r, c)| Step::Resize(r, c)),
        1 => (-50isize..50).prop_map(Step::Scroll),
        1 => any::<isize>().prop_map(Step::Scroll),
        1 => (0usize..6000).prop_map(Step::Show),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig { cases: cases(256), ..ProptestConfig::default() })]

    #[test]
    fn any_output_at_any_size(rows in 0u16..40, cols in 0u16..100, steps in prop::collection::vec(step(), 1..25)) {
        let mut c = Console::new(rows, cols);
        for s in steps {
            match s.clone() {
                Step::Print(t) => c.print(&t),
                Step::Resize(r, k) => c.resize(r, k),
                Step::Scroll(d) => c.scroll(d),
                Step::Show(r) => c.show_row(r),
            }
            let (rows, _) = c.size();
            let lines = c.lines();
            prop_assert!(lines.len() >= usize::from(rows), "{} lines, {rows} rows", lines.len());
            let top = c.top_row();
            prop_assert!(top + usize::from(rows) <= lines.len(), "top {top} + {rows} > {}", lines.len());
            prop_assert!(c.cursor_row() < lines.len());
            prop_assert!(!c.text().contains("[Anzeige zurückgesetzt]"), "vt100 panicked");
            let _ = c.paste_bytes(&format!("{s:?}"));
        }
    }
}

/// Found by the property test: a resize that cut a wide char in half left its first half in the
/// last column; printing there panicked in vt100 and the console reset (output lost).
#[test]
fn narrowing_through_a_wide_char_keeps_the_output() {
    // Second row: 30 a, then 日 in columns 30-31, 本 in 32-33, 語; the cursor behind it.
    let mut c = Console::new(2, 62);
    c.print(&format!("{}日本語", "a".repeat(92)));
    // 33 columns cut 本 in half; the cursor moves to the last column, onto its first half.
    c.resize(2, 33);
    c.print("bc");
    let text = c.text();
    assert!(!text.contains("[Anzeige zurückgesetzt]"), "{text:?}");
    assert!(text.contains("aaaa"), "{text:?}");
}
