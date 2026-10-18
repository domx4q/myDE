//! Random multi-caret editing: no panics, undo/redo round trips and the change log
//! (what the crash journal stores) always reproduces the buffer.

use myde_core::{Document, Rope, Selection, Selections, Settings, Transaction, carets, edit, lines, movement};
use proptest::prelude::*;

fn apply_op(d: &mut Document, st: &Settings, op: u8) {
    let e = match op {
        0 => Some(edit::type_char(d, st, 'x')),
        1 => Some(edit::type_char(d, st, '{')),
        2 => Some(edit::type_char(d, st, '}')),
        3 => Some(edit::type_char(d, st, '"')),
        4 => Some(edit::type_char(d, st, ' ')),
        5 => Some(edit::backspace(d, st)),
        6 => Some(edit::delete(d)),
        7 => Some(edit::delete_word_left(d)),
        8 => Some(edit::delete_word_right(d)),
        9 => Some(edit::enter(d, st)),
        10 => Some(edit::start_new_line(d, st)),
        11 => Some(edit::start_new_line_before(d)),
        12 => Some(edit::split_line(d, st)),
        13 => Some(edit::tab(d, st)),
        14 => Some(edit::indent_lines(d, st)),
        15 => Some(edit::unindent_lines(d, st)),
        16 => Some(edit::paste(d, "p\nq", false)),
        17 => Some(edit::paste(d, "line\n", true)),
        18 => Some(edit::insert_text(d, "é😀\r\n")),
        19 => Some(lines::duplicate(d)),
        20 => Some(lines::delete_line(d, st)),
        21 => lines::move_lines(d, true),
        22 => lines::move_lines(d, false),
        23 => lines::join_lines(d),
        24 => Some(lines::toggle_case(d)),
        25 => lines::comment_line(d, st),
        26 => lines::comment_block(d),
        27 => Some(lines::cut(d, st).0),
        28 => {
            d.undo();
            None
        }
        29 => {
            d.redo();
            None
        }
        30 => {
            let s = carets::select_all_occurrences(d);
            if let Some(s) = s {
                d.set_sels(s);
            }
            None
        }
        31 => {
            let s = carets::clone_caret(d, st, false);
            if let Some(s) = s {
                d.set_sels(s);
            }
            None
        }
        _ => {
            let s = movement::vertical(d, st, true, 1);
            d.set_sels(s);
            None
        }
    };
    if let Some(e) = e {
        d.apply(e).unwrap();
    }
}

fn replay(base: &Rope, log: &[Vec<myde_core::Change>]) -> String {
    let mut r = base.clone();
    for changes in log {
        Transaction::new(&r, changes.clone()).apply(&mut r);
    }
    r.to_string()
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]
    #[test]
    fn multi_caret_edits_round_trip(
        text in "[ab {}()\"/\n\té😀\u{301}\u{a0}ß]{0,24}",
        ops in prop::collection::vec(
            (0u8..33, prop::collection::vec((0usize..40, 0usize..40), 1..4)),
            0..30,
        ),
        tabs in any::<bool>(),
    ) {
        let st = if tabs { Settings { indent_unit: "\t".into(), ..Settings::default() } } else { Settings::default() };
        let mut d = Document::new("t.c".into(), &text);
        let mut journal = Rope::from_str(&text);
        for (op, sels) in ops {
            let len = d.rope().len_chars();
            let ranges: Vec<Selection> = sels.iter().map(|&(a, h)| Selection::new(a.min(len), h.min(len))).collect();
            let n = ranges.len();
            d.set_sels(Selections::new(ranges, n - 1));
            apply_op(&mut d, &st, op);
            let log = d.drain_log();
            let replayed = replay(&journal, &log);
            prop_assert_eq!(&replayed, &d.rope().to_string());
            journal = Rope::from_str(&replayed);
        }
        while d.redo() {}
        let top = d.rope().to_string();
        while d.undo() {}
        prop_assert_eq!(d.rope().to_string(), text);
        while d.redo() {}
        prop_assert_eq!(d.rope().to_string(), top);
    }
}
