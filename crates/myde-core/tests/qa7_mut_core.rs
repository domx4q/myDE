//! QA round 7 (mutation testing, core editing): behaviour of every keystroke's edit that the
//! older tests left open — found by mutants of edit.rs, history.rs, transaction.rs, lines.rs and
//! diff.rs that no test noticed.

use myde_core::Settings;
use myde_core::edit::{
    backspace, copy_text, enter, indent_lines, paste, start_new_line_before, tab, type_char, unindent_lines,
};
use myde_core::testutil::{doc, run, show, st};

fn typed(s: &str, c: char) -> String {
    run(s, |d| Some(type_char(d, &st(), c)))
}

#[cfg(any(feature = "lang-sql", feature = "lang-shell", feature = "lang-rust", feature = "lang-python"))]
fn typed_in(name: &str, s: &str, c: char) -> String {
    myde_core::testutil::run_in(name, s, |d| Some(type_char(d, &st(), c)))
}

fn bs(s: &str) -> String {
    run(s, |d| Some(backspace(d, &st())))
}

fn tabs() -> Settings {
    Settings { indent_unit: "\t".into(), ..st() }
}

// ---- edit.rs: typing ----

#[test]
fn typing_the_character_after_the_caret_inserts_it_unless_it_is_a_closer() {
    assert_eq!(typed("|a", 'a'), "a|a");
    assert_eq!(typed("x|x", 'x'), "xx|x");
    assert_eq!(typed("|(", '('), "(|(");
    // Closers are stepped over.
    assert_eq!(typed("f(x|)", ')'), "f(x)|");
    assert_eq!(typed("a[1|]", ']'), "a[1]|");
    assert_eq!(typed("{|}", '}'), "{}|");
}

#[test]
fn every_caret_gets_its_own_pair_and_lands_inside_it() {
    assert_eq!(typed("| |", '('), "(|) (|)");
    assert_eq!(typed("a| b| c|", '['), "a[|] b[|] c[|]");
    assert_eq!(typed("|\n|", '{'), "{|}\n{|}");
}

#[test]
fn an_opener_pairs_only_before_blanks_and_closing_punctuation() {
    for next in [")", "]", "}", ";", ",", " x", "\n"] {
        assert_eq!(typed(&format!("|{next}"), '('), format!("(|){next}"), "before {next:?}");
    }
    assert_eq!(typed("|x", '['), "[|x");
    assert_eq!(typed("|.", '{'), "{|.");
}

#[test]
fn a_quote_after_a_word_or_backslash_stays_single() {
    assert_eq!(typed("x = abc|", '"'), "x = abc\"|");
    assert_eq!(typed("x = \\|", '"'), "x = \\\"|");
    assert_eq!(typed("x = (|", '"'), "x = (\"|\"");
    assert_eq!(typed("x = abc|", '\''), "x = abc'|");
}

#[test]
fn an_apostrophe_in_a_word_opens_no_string_but_a_string_prefix_does() {
    // geht's, 1'000: the quote after them is a new string.
    assert_eq!(typed("s = geht's |", '\''), "s = geht's '|'");
    assert_eq!(typed("n = 1'000 + |", '\''), "n = 1'000 + '|'");
    assert_eq!(typed("x = rbx'a |", '\''), "x = rbx'a '|'", "three letters are no prefix");
    // f'…', L'x', u8'…': the string is open, the quote ends it.
    assert_eq!(typed("x = f'ab |", '\''), "x = f'ab '|");
    assert_eq!(typed("x = L'a |", '\''), "x = L'a '|");
    assert_eq!(typed("x = u8'a |", '\''), "x = u8'a '|");
}

#[test]
fn inside_an_open_string_a_quote_ends_it() {
    assert_eq!(typed("x = \"ab |", '"'), "x = \"ab \"|");
    assert_eq!(typed("x = 'ab |", '\''), "x = 'ab '|");
    // A closed string before the caret does not count; a quote of the other kind does not end it.
    assert_eq!(typed("x = \"a\" + |", '"'), "x = \"a\" + \"|\"");
    assert_eq!(typed("x = \"it's |", '"'), "x = \"it's \"|");
    assert_eq!(typed("x = '\"' + |", '\''), "x = '\"' + '|'");
}

#[test]
fn an_escaped_quote_before_the_closing_one_is_text() {
    // In C the backslash escapes: the typed quote belongs to the string, it is no step over.
    assert_eq!(typed("x = \"a\\|\"", '"'), "x = \"a\\\"|\"");
    // An escaped backslash escapes nothing.
    assert_eq!(typed("x = \"a\\\\|\"", '"'), "x = \"a\\\\\"|");
}

#[test]
fn a_backslash_outside_a_string_escapes_the_quote_after_it() {
    // `\"` opens no string: the next quote opens one and gets its pair.
    assert_eq!(typed("x = \\\" + |", '"'), "x = \\\" + \"|\"");
}

#[cfg(feature = "lang-sql")]
#[test]
fn sql_strings_take_a_backslash_as_it_is() {
    assert_eq!(typed_in("t.sql", "SELECT 'a\\|'", '\''), "SELECT 'a\\'|");
}

#[cfg(feature = "lang-shell")]
#[test]
fn shell_single_quotes_take_a_backslash_as_it_is_double_quotes_do_not() {
    assert_eq!(typed_in("t.sh", "echo 'a\\|'", '\''), "echo 'a\\'|");
    assert_eq!(typed_in("t.sh", "echo \"a\\|\"", '"'), "echo \"a\\\"|\"");
}

#[cfg(feature = "lang-rust")]
#[test]
fn rust_char_literals_and_lifetimes_in_the_line_before() {
    // `'x'` is a character: the string after it opens normally.
    assert_eq!(typed_in("t.rs", "let c = 'x'; let s = |", '"'), "let c = 'x'; let s = \"|\"");
    // `'\` starts a character: a `"` inside it is text.
    assert_eq!(typed_in("t.rs", "let c = '\\|", '"'), "let c = '\\\"|");
    // A lifetime opens nothing.
    assert_eq!(typed_in("t.rs", "fn f<'a>(x: &'a str) -> |", '"'), "fn f<'a>(x: &'a str) -> \"|\"");
    // One lifetime alone opens no string either.
    assert_eq!(typed_in("t.rs", "fn f(x: &'a str) -> |", '"'), "fn f(x: &'a str) -> \"|\"");
    // Inside a character literal that is still being typed a `"` is text.
    assert_eq!(typed_in("t.rs", "let c = '\\u{1F600}|", '"'), "let c = '\\u{1F600}\"|");
    // Backspace in `'|'` (a char) takes both.
    assert_eq!(myde_core::testutil::run_in("t.rs", "'|'", |d| Some(backspace(d, &st()))), "|");
}

#[cfg(feature = "lang-python")]
#[test]
fn python_third_quote_opens_or_closes_a_docstring() {
    assert_eq!(typed_in("t.py", "x = \"\"|", '"'), "x = \"\"\"|\"\"\"");
    assert_eq!(typed_in("t.py", "x = ''|", '\''), "x = '''|'''");
    // Inside an open `"""` string the third quote only ends it.
    assert_eq!(typed_in("t.py", "\"\"\"doc\nmore\"\"|", '"'), "\"\"\"doc\nmore\"\"\"|");
    // A long docstring before: its end is counted, wherever it stands.
    assert_eq!(typed_in("t.py", "\"\"\"abcdefghij\"\"\"\nz = \"\"|", '"'), "\"\"\"abcdefghij\"\"\"\nz = \"\"\"|\"\"\"");
    // A fourth quote is no new docstring.
    assert_eq!(typed_in("t.py", "x = \"\"\"|", '"'), "x = \"\"\"\"|");
    // Backspace in `"""|"""` takes back the third quote: an empty string stays.
    assert_eq!(myde_core::testutil::run_in("t.py", "x = \"\"\"|\"\"\"", |d| Some(backspace(d, &st()))), "x = \"\"|");
}

#[test]
fn closing_brace_dedents_by_one_level_unless_it_already_stands_under_its_opener() {
    assert_eq!(typed("{\n      |", '}'), "{\n    }|", "six blanks lose two");
    assert_eq!(typed("{\n\t\t|", '}'), "{\n\t}|");
    assert_eq!(typed("    {\n    |", '}'), "    {\n    }|", "aligned: unchanged");
    assert_eq!(typed("    {\n|", '}'), "    {\n}|", "nothing to remove");
    // Closed pairs in between are skipped: the `{` of the outer block counts.
    assert_eq!(typed("{\n    {\n    }\n    |", '}'), "{\n    {\n    }\n}|");
    assert_eq!(typed("{\n    f(a)[0];\n    |", '}'), "{\n    f(a)[0];\n}|");
    // An open `(` is no block: no alignment with it.
    assert_eq!(typed("(\n    |", '}'), "(\n}|");
    // Text before the caret: a plain brace.
    assert_eq!(typed("{\n    x|", '}'), "{\n    x}|");
    assert_eq!(typed("|", '}'), "}|", "first line");
}

#[test]
fn surrounding_keeps_the_selection_direction_inside_the_new_pair() {
    assert_eq!(typed("«ab»", '{'), "{«ab»}");
    assert_eq!(typed("»ab«", '['), "[»ab«]");
    assert_eq!(typed("x «ab» y «c»", '"'), "x \"«ab»\" y \"«c»\"");
}

// ---- edit.rs: backspace, delete ----

#[test]
fn backspace_takes_a_pair_only_when_its_opener_was_completed() {
    assert_eq!(bs("[|]"), "|");
    assert_eq!(bs("{|}"), "|");
    assert_eq!(bs("(|]"), "|]", "no pair: only the opener");
    assert_eq!(bs("a(|]").as_str(), "a|]");
    assert_eq!(bs("x = \"|\""), "x = |");
    assert_eq!(bs("x = '|'"), "x = |");
    // The quote before the caret closes a string: only it goes.
    assert_eq!(bs("\"a\"|\"b\""), "\"a|\"b\"");
    // A quote after a backslash is text.
    assert_eq!(bs("\"\\\"|\""), "\"\\|\"");
}

#[test]
fn backspace_in_blank_indentation_goes_back_one_level() {
    assert_eq!(bs("    |"), "|");
    assert_eq!(bs("     |"), "    |");
    assert_eq!(bs("  |x"), "|x");
    assert_eq!(bs("x   |"), "x  |", "blanks after text: one at a time");
    assert_eq!(bs("\t|"), "|");
    let two = Settings { indent_unit: "  ".into(), ..st() };
    assert_eq!(run("     |", |d| Some(backspace(d, &two))), "    |");
    assert_eq!(run("    |", |d| Some(backspace(d, &two))), "  |");
}

#[test]
fn backspace_with_several_carets_moves_each_by_its_own_deletion() {
    assert_eq!(bs("ab| cd| ef|"), "a| c| e|");
    assert_eq!(bs("(|) (|)"), "| |");
    assert_eq!(bs("|a\n    |b"), "|a\n|b");
}

// ---- edit.rs: Enter ----

#[test]
fn enter_after_an_opener_indents_and_a_comment_or_string_does_not() {
    let en = |s: &str| run(s, |d| Some(enter(d, &st())));
    assert_eq!(en("int a[] = {|"), "int a[] = {\n    |");
    assert_eq!(en("if (x) { // c|"), "if (x) { // c\n    |");
    assert_eq!(en("if (x) { /* c */|"), "if (x) { /* c */\n    |");
    assert_eq!(en("s = \"{|"), "s = \"{\n|");
    assert_eq!(en("// {|"), "// {\n|");
    assert_eq!(en("\tif (x) {|"), "\tif (x) {\n\t\t|", "tabs stay tabs");
    assert_eq!(en("  x = [|]"), "  x = [\n      |\n  ]");
    assert_eq!(en("{|)"), "{\n    |)", "a foreign closer is not split off");
    assert_eq!(en("|"), "\n|");
    assert_eq!(en("«ab»"), "\n|");
    assert_eq!(en("a|\nb|"), "a\n|\nb\n|");
}

#[cfg(feature = "lang-js")]
#[test]
fn enter_after_a_parenthesis_indents_outside_c() {
    let en = |s: &str| myde_core::testutil::run_in("t.js", s, |d| Some(enter(d, &st())));
    assert_eq!(en("f(|)"), "f(\n    |\n)");
    assert_eq!(en("f(|"), "f(\n    |");
}

#[cfg(feature = "lang-python")]
#[test]
fn python_colon_indents_without_a_closing_line() {
    let en = |s: &str| myde_core::testutil::run_in("t.py", s, |d| Some(enter(d, &st())));
    assert_eq!(en("if x:|)"), "if x:\n    |)");
    assert_eq!(en("x = 'a:'|"), "x = 'a:'\n|", "a colon in a string");
    assert_eq!(en("if x:  # ja|"), "if x:  # ja\n    |");
}

#[cfg(feature = "lang-shell")]
#[test]
fn shell_keywords_open_blocks() {
    let en = |s: &str| myde_core::testutil::run_in("t.sh", s, |d| Some(enter(d, &st())));
    assert_eq!(en("if true; then|"), "if true; then\n    |");
    assert_eq!(en("for i in 1 2; do|"), "for i in 1 2; do\n    |");
    assert_eq!(en("else|"), "else\n    |");
    assert_eq!(en("case $x in|"), "case $x in\n    |");
    assert_eq!(en("for i in|"), "for i in\n|", "`in` opens only a case");
    assert_eq!(en("echo done|"), "echo done\n|");
}

#[cfg(feature = "lang-data")]
#[test]
fn enter_in_a_makefile_rule_starts_the_recipe_with_a_tab() {
    let en = |s: &str| myde_core::testutil::run_in("Makefile", s, |d| Some(enter(d, &st())));
    assert_eq!(en("all: main.o|"), "all: main.o\n\t|");
    assert_eq!(en("CC := gcc|"), "CC := gcc\n|");
    // Not in another language.
    assert_eq!(run("all: x|", |d| Some(enter(d, &st()))), "all: x\n|");
}

#[test]
fn new_line_above_keeps_the_indentation_of_each_carets_line() {
    assert_eq!(run("  a|\n\tb|", |d| Some(start_new_line_before(d))), "  |\n  a\n\t|\n\tb");
}

// ---- edit.rs: Tab, indent, unindent ----

#[test]
fn tab_goes_to_the_next_indent_stop_or_inserts_a_tab() {
    let tb = |s: &str, st: &Settings| run(s, |d| Some(tab(d, st)));
    assert_eq!(tb("abc|", &st()), "abc |");
    assert_eq!(tb("abcd|", &st()), "abcd    |");
    assert_eq!(tb("\t|", &st()), "\t    |", "a tab counts as its width");
    assert_eq!(tb("ab|", &tabs()), "ab\t|");
    assert_eq!(tb("«ab»", &st()), "    |", "a selection in one line is replaced");
    assert_eq!(tb("a| bcdef|", &st()), "a   | bcdef |", "each caret by its column before the edit");
}

#[test]
fn indenting_lines_skips_a_selections_end_at_column_zero_and_blank_lines() {
    let il = |s: &str, st: &Settings| run(s, |d| Some(indent_lines(d, st)));
    assert_eq!(il("«a\nb\n»c", &st()), "«    a\n    b\n»c");
    assert_eq!(il("a|", &st()), "    a|");
    assert_eq!(il("|", &st()), "|    ", "one blank line is indented");
    assert_eq!(il("«a\n   \nb»", &tabs()), "«\ta\n   \n\tb»");
    assert_eq!(il("a|\nb|", &st()), "    a|\n    b|");
}

#[test]
fn unindenting_takes_at_most_one_level_or_one_tab() {
    let un = |s: &str| run(s, |d| Some(unindent_lines(d, &st())));
    assert_eq!(un("      a|"), "  a|");
    assert_eq!(un("  a|"), "a|");
    assert_eq!(un("\t    a|"), "    a|");
    assert_eq!(un("a|"), "a|");
    assert_eq!(un("«    a\nb\n  c»"), "«a\nb\nc»");
    assert_eq!(un("«    a\n»    b"), "«a\n»    b");
}

// ---- edit.rs: clipboard ----

#[test]
fn pasting_lines_onto_as_many_carets_gives_each_one_line() {
    assert_eq!(run("|a\n|b\n|c", |d| Some(paste(d, "1\n2\n3", false))), "1|a\n2|b\n3|c");
    // Another count of lines: every caret gets all of it.
    assert_eq!(run("|a\n|b", |d| Some(paste(d, "1\n2\n3", false))), "1\n2\n3|a\n1\n2\n3|b");
    // One caret: no distribution even for one line.
    assert_eq!(run("a|", |d| Some(paste(d, "x", false))), "ax|");
    // Whole lines onto carets: one line above each caret's line, carets stay in place.
    assert_eq!(run("a|b\nc|d", |d| Some(paste(d, "1\n2\n", true))), "1\na|b\n2\nc|d");
    assert_eq!(run("ab|", |d| Some(paste(d, "L\n", true))), "L\nab|");
}

#[test]
fn copying_several_selections_joins_them_by_lines_and_skips_carets() {
    assert_eq!(copy_text(&doc("«a» «bc»")), ("a\nbc".to_string(), false));
    assert_eq!(copy_text(&doc("«a» |b")), ("a".to_string(), false));
    assert_eq!(copy_text(&doc("a|\nb|\nc")), ("a\nb\n".to_string(), true));
    assert_eq!(copy_text(&doc("a||")), ("a\n".to_string(), true), "a line once");
}

#[test]
fn typing_over_a_selection_with_surround_off_replaces_and_can_be_undone() {
    let mut d = doc("«abc» x");
    let off = Settings { surround_selection: false, ..st() };
    d.apply(type_char(&d, &off, '{')).unwrap();
    assert_eq!(show(&d), "{| x");
    assert!(d.undo());
    assert_eq!(d.rope().to_string(), "abc x");
}

// ---- lines.rs ----

use myde_core::lines::{comment_block, comment_line, cut, delete_line, duplicate, join_lines, move_lines, toggle_case};

#[test]
fn carets_on_neighbouring_lines_move_as_one_block_others_alone() {
    assert_eq!(run("a|\nb|\nc", |d| move_lines(d, false)), "c\na|\nb|");
    assert_eq!(run("a|\nx\nb|\ny", |d| move_lines(d, false)), "x\na|\ny\nb|");
    assert_eq!(run("x\na|\ny\nb|", |d| move_lines(d, true)), "a|\nx\nb|\ny");
    assert_eq!(run("x\n«ab»\ny", |d| move_lines(d, true)), "«ab»\nx\ny");
    assert_eq!(run("x\n»ab«\ny", |d| move_lines(d, false)), "x\ny\n»ab«");
}

#[test]
fn deleting_several_lines_keeps_the_column_on_each_following_line() {
    assert_eq!(run("a|\nbc\nd|\nef", |d| Some(delete_line(d, &st()))), "b|c\ne|f");
    assert_eq!(run("ab\ncd|", |d| Some(delete_line(d, &st()))), "ab|");
    assert_eq!(run("abc\nde|f\ng", |d| Some(delete_line(d, &st()))), "abc\ng|");
    assert_eq!(run("a\n«b\nc»", |d| Some(delete_line(d, &st()))), "a|");
}

#[test]
fn cutting_whole_lines_of_several_carets() {
    let mut d = doc("a|\nb\nc|");
    let (e, text, whole) = cut(&d, &st());
    d.apply(e).unwrap();
    assert_eq!((text.as_str(), whole), ("a\nc\n", true));
    assert_eq!(d.rope().to_string(), "b");
}

#[test]
fn duplicating_with_several_carets() {
    assert_eq!(run("a|b\ncd|", |d| Some(duplicate(d))), "ab\na|b\ncd\ncd|");
    assert_eq!(run("»ab«", |d| Some(duplicate(d))), "ab«ab»");
}

#[test]
fn joining_lines_puts_one_blank_where_words_meet() {
    assert_eq!(run("a |\nb", join_lines), "a |b", "a blank is there already");
    assert_eq!(run("f(x|\n)", join_lines), "f(x|)");
    assert_eq!(run("a|\n", join_lines), "a|");
    assert_eq!(run("a|\n\nb", join_lines), "a|\nb");
    assert_eq!(run("«a\n\nb»", join_lines), "a| b");
    assert_eq!(run("«a\n   \n  b»", join_lines), "a| b");
    assert_eq!(run("«\nb»", join_lines), "|b");
    assert_eq!(run("a\nb|", join_lines), "a\nb|", "the last line joins nothing");
    assert_eq!(run("a|\nb\nc|\nd", join_lines), "a| b\nc| d");
}

#[test]
fn toggling_case_keeps_direction_and_caret() {
    assert_eq!(run("»aBc«", |d| Some(toggle_case(d))), "»ABC«");
    assert_eq!(run("«ABc»", |d| Some(toggle_case(d))), "«ABC»");
    assert_eq!(run("«AB1»", |d| Some(toggle_case(d))), "«ab1»");
    assert_eq!(run("x Fo|o y", |d| Some(toggle_case(d))), "x FO|O y");
    assert_eq!(run("a|b c|d", |d| Some(toggle_case(d))), "A|B C|D");
}

#[test]
fn line_comments_with_several_carets_and_blank_lines() {
    let cl = |s: &str| run(s, |d| comment_line(d, &st()));
    assert_eq!(cl("a|\nb|"), "//a|\n//b|");
    assert_eq!(cl("//a|\nb|"), "////a|\n//b|", "not all commented: all get one more");
    assert_eq!(cl("«//a\n  //b»"), "«a\n  b»");
    // Only blank lines: they are commented.
    assert_eq!(cl("«\n\n»x"), "«//\n//\n»x");
    assert_eq!(cl("\tx|\ny"), "//\tx\ny|");
}

#[test]
fn block_comment_around_the_caret_is_removed() {
    assert_eq!(run("a /* x| */ b", comment_block), "a  x|  b");
    assert_eq!(run("/*a*/ x| /*b*/", comment_block), "/*a*/ x/*|*/ /*b*/", "outside: a new one");
    assert_eq!(run("s = \"/* |*/\";", comment_block), "s = \"/* /*|*/*/\";", "not in a string");
    assert_eq!(run("«/**/»", comment_block), "|");
    assert_eq!(run("«/*»", comment_block), "«/*/**/»", "too short to be a comment");
    assert_eq!(run("a| b|", comment_block), "a/*|*/ b/*|*/");
}

// ---- history.rs ----

use myde_core::history::{EditKind, History};
use myde_core::{Change, Rope, Selections, Transaction};
use std::time::{Duration, Instant};

/// Records typing `c` at `pos` (carets before/after) at `t`.
fn rec(h: &mut History, pos: usize, c: char, kind: EditKind, t: Instant) {
    let r = Rope::from_str(&" ".repeat(pos));
    let tx = Transaction::new(&r, vec![Change { from: pos, to: pos, text: c.to_string() }]);
    let typed = (kind == EditKind::Typing).then_some(c);
    h.record(tx.clone(), tx.invert(), Selections::caret(pos), Selections::caret(pos + 1), kind, typed, t);
}

fn undo_steps(h: &mut History) -> Vec<usize> {
    std::iter::from_fn(|| h.undo().map(|(txs, _)| txs.len())).collect()
}

#[test]
fn typing_within_the_merge_window_is_one_step_and_restores_both_carets() {
    let mut h = History::default();
    let t = Instant::now();
    rec(&mut h, 0, 'a', EditKind::Typing, t);
    rec(&mut h, 1, 'b', EditKind::Typing, t + Duration::from_millis(900));
    rec(&mut h, 2, 'c', EditKind::Typing, t + Duration::from_millis(1800));
    let (txs, before) = h.undo().unwrap();
    // Undone in reverse order: the inverse of the last step first.
    assert_eq!(txs.len(), 3);
    assert_eq!(txs[0].changes()[0].from, 2);
    assert_eq!(txs[2].changes()[0].from, 0);
    assert_eq!(before, Selections::caret(0));
    let (txs, after) = h.redo().unwrap();
    assert_eq!(txs.iter().map(|t| t.changes()[0].from).collect::<Vec<_>>(), [0, 1, 2]);
    assert_eq!(after, Selections::caret(3));
    assert!(h.redo().is_none());
}

#[test]
fn typing_does_not_merge_with_other_edits_or_after_a_word_break() {
    let mut h = History::default();
    let t = Instant::now();
    rec(&mut h, 0, 'a', EditKind::Other, t);
    rec(&mut h, 1, 'b', EditKind::Typing, t);
    rec(&mut h, 2, 'c', EditKind::Other, t);
    assert_eq!(undo_steps(&mut h), [1, 1, 1]);
    let mut h = History::default();
    // A blank merges into the word before it; the next word starts a new step.
    rec(&mut h, 0, 'a', EditKind::Typing, t);
    rec(&mut h, 1, ' ', EditKind::Typing, t);
    rec(&mut h, 2, ' ', EditKind::Typing, t);
    rec(&mut h, 3, 'b', EditKind::Typing, t);
    assert_eq!(undo_steps(&mut h), [1, 3]);
}

#[test]
fn a_redone_or_broken_group_takes_no_more_typing() {
    let mut h = History::default();
    let t = Instant::now();
    rec(&mut h, 0, 'a', EditKind::Typing, t);
    h.undo().unwrap();
    h.redo().unwrap();
    rec(&mut h, 1, 'b', EditKind::Typing, t);
    h.break_group();
    rec(&mut h, 2, 'c', EditKind::Typing, t);
    assert_eq!(undo_steps(&mut h), [1, 1, 1]);
}

#[test]
fn a_new_edit_drops_what_could_be_redone() {
    let mut h = History::default();
    let t = Instant::now();
    rec(&mut h, 0, 'a', EditKind::Other, t);
    h.undo().unwrap();
    rec(&mut h, 0, 'b', EditKind::Other, t);
    assert!(h.redo().is_none());
    h.undo().unwrap();
    let r = Rope::from_str("");
    let tx = Transaction::new(&r, vec![Change { from: 0, to: 0, text: "\n".into() }]);
    h.append(tx.clone(), tx.invert(), Selections::caret(0), t);
    assert!(h.redo().is_none(), "append clears redo too");
}

#[test]
fn an_appended_step_undoes_with_the_last_group_or_alone() {
    let t = Instant::now();
    let r = Rope::from_str("");
    let nl = Transaction::new(&r, vec![Change { from: 0, to: 0, text: "\n".into() }]);
    let mut h = History::default();
    h.append(nl.clone(), nl.invert(), Selections::caret(0), t);
    let (txs, sels) = h.undo().unwrap();
    assert_eq!((txs.len(), sels), (1, Selections::caret(0)));
    assert!(h.undo().is_none());
    let mut h = History::default();
    rec(&mut h, 0, 'a', EditKind::Typing, t);
    h.append(nl.clone(), nl.invert(), Selections::caret(1), t);
    assert_eq!(undo_steps(&mut h), [2]);
    // An appended group is closed: typing after it starts a new one.
    let mut h = History::default();
    h.append(nl.clone(), nl.invert(), Selections::caret(0), t);
    rec(&mut h, 0, 'a', EditKind::Typing, t);
    assert_eq!(undo_steps(&mut h), [1, 1]);
}

#[test]
fn history_keeps_the_newest_thousand_steps() {
    let mut h = History::default();
    let t = Instant::now();
    for i in 0..1001 {
        rec(&mut h, i, 'x', EditKind::Other, t);
    }
    let mut n = 0;
    let mut first = None;
    while let Some((txs, _)) = h.undo() {
        first = Some(txs[0].changes()[0].from);
        n += 1;
    }
    assert_eq!((n, first), (1000, Some(1)), "the oldest step went");
}

#[test]
fn a_joined_group_starts_at_the_carets_of_begin_join() {
    let mut h = History::default();
    let t = Instant::now();
    rec(&mut h, 0, 'a', EditKind::Typing, t);
    h.begin_join(Selections::caret(7));
    rec(&mut h, 1, 'b', EditKind::Typing, t);
    rec(&mut h, 2, ' ', EditKind::Other, t);
    rec(&mut h, 3, 'c', EditKind::Typing, t);
    h.end_join();
    rec(&mut h, 4, 'd', EditKind::Typing, t);
    let (txs, _) = h.undo().unwrap();
    assert_eq!(txs.len(), 1, "after end_join a new group");
    let (txs, before) = h.undo().unwrap();
    assert_eq!((txs.len(), before), (3, Selections::caret(7)));
    assert_eq!(undo_steps(&mut h), [1]);
}

// ---- transaction.rs ----

use myde_core::{Assoc, map_through};

fn ch(from: usize, to: usize, text: &str) -> Change {
    Change { from, to, text: text.into() }
}

#[test]
fn a_transaction_remembers_what_it_removed_and_inverts_with_shifted_positions() {
    let mut r = Rope::from_str("abcdef");
    let tx = Transaction::new(&r, vec![ch(4, 6, ""), ch(0, 1, "XYZ"), ch(2, 2, "")]);
    assert_eq!(tx.changes(), [ch(0, 1, "XYZ"), ch(4, 6, "")], "sorted, empty change dropped");
    assert_eq!(tx.removed(), ["a", "ef"]);
    tx.apply(&mut r);
    assert_eq!(r.to_string(), "XYZbcd");
    let inv = tx.invert();
    // The second change sits two characters later in the new text.
    assert_eq!(inv.changes(), [ch(0, 3, "a"), ch(6, 6, "ef")]);
    assert_eq!(inv.removed(), ["XYZ", ""]);
    inv.apply(&mut r);
    assert_eq!(r.to_string(), "abcdef");
    assert!(!tx.is_empty());
    // Adjacent changes are no overlap.
    assert_eq!(Transaction::new(&r, vec![ch(1, 2, "x"), ch(0, 1, "y")]).changes().len(), 2);
}

#[test]
fn positions_map_before_inside_and_after_a_replacement() {
    let r = Rope::from_str("0123456789");
    let tx = Transaction::new(&r, vec![ch(2, 5, "ab")]);
    assert_eq!(tx.map_pos(2, Assoc::Before), 2);
    assert_eq!(tx.map_pos(2, Assoc::After), 4);
    assert_eq!(tx.map_pos(3, Assoc::Before), 2, "inside: to the start");
    assert_eq!(tx.map_pos(4, Assoc::After), 4, "inside: to the end of the new text");
    assert_eq!(tx.map_pos(5, Assoc::Before), 4, "at the end: behind the new text");
    assert_eq!(tx.map_pos(9, Assoc::Before), 8);
    // A deletion: positions after it move back by its length.
    let del = Transaction::new(&r, vec![ch(0, 3, "")]);
    assert_eq!(del.map_pos(1, Assoc::After), 0);
    assert_eq!(del.map_pos(7, Assoc::Before), 4);
    assert_eq!(map_through(&[vec![ch(0, 3, "")], vec![ch(0, 0, "xy")]], 7, Assoc::Before), 6);
}

// ---- edit.rs: survivors of the second pass ----

#[test]
fn a_brace_far_below_its_opener_and_after_nested_pairs_finds_it() {
    // The opener is several lines up: the whole range above is searched.
    assert_eq!(typed("x\ny\nz\n    {\n    |", '}'), "x\ny\nz\n    {\n    }|");
    // Closed pairs in between are skipped, the aligned outer opener counts.
    assert_eq!(typed("    {\n        {\n        }\n    |", '}'), "    {\n        {\n        }\n    }|");
    assert_eq!(typed("    {\n        f(a, (b));\n    |", '}'), "    {\n        f(a, (b));\n    }|");
}

#[test]
fn backspace_between_quotes_in_c_takes_one_pair_only() {
    // C has no triple quotes.
    assert_eq!(bs("x = \"\"\"|\"\"\""), "x = \"\"|\"\"");
    assert_eq!(bs("'a'|'b'"), "'a|'b'");
    // Typing a third quote in C is no docstring either.
    assert_eq!(typed("x = \"\"|", '"'), "x = \"\"\"|\"");
}

#[cfg(feature = "lang-rust")]
#[test]
fn backspace_after_a_closed_rust_string_takes_one_quote() {
    assert_eq!(myde_core::testutil::run_in("t.rs", "\"a\"|\"b\"", |d| Some(backspace(d, &st()))), "\"a|\"b\"");
}

#[cfg(feature = "lang-python")]
#[test]
fn python_backspace_takes_three_closers_only_after_three_openers() {
    let bsp = |s: &str| myde_core::testutil::run_in("t.py", s, |d| Some(backspace(d, &st())));
    assert_eq!(bsp("x = \"\"\"|\"\"\" + y"), "x = \"\"| + y");
    assert_eq!(bsp("\"|\"\"\""), "|\"\"");
    // A colon right after a string still opens the block.
    assert_eq!(
        myde_core::testutil::run_in("t.py", "if x == \"a\":|", |d| Some(enter(d, &st()))),
        "if x == \"a\":\n    |"
    );
}

#[test]
fn shell_block_words_mean_nothing_in_c() {
    let en = |s: &str| run(s, |d| Some(enter(d, &st())));
    assert_eq!(en("} else|"), "} else\n|");
    assert_eq!(en("do|"), "do\n|");
}

#[test]
fn a_rule_ends_only_at_a_line_that_is_neither_recipe_blank_nor_comment() {
    use myde_core::edit::make_space_recipes;
    // Tab recipes, blank lines and comments keep the rule open; an assignment ends it.
    let mk = "all: x\n\tok\n\n# c\n  bad\nX = 1\n  not\n";
    assert_eq!(make_space_recipes(mk), vec![5]);
}

#[test]
fn typing_a_full_second_after_the_last_key_starts_a_new_step() {
    let mut h = History::default();
    let t = Instant::now();
    rec(&mut h, 0, 'a', EditKind::Typing, t);
    rec(&mut h, 1, 'b', EditKind::Typing, t + Duration::from_secs(1));
    assert_eq!(undo_steps(&mut h), [1, 1]);
}

// ---- diff.rs ----

use myde_core::diff::{Hunk, Tag, diff_lines, hunks, rollback};

/// `n` numbered lines of seven bytes each ("l00042\n"), the k-th one with `ä` instead of `l`
/// when `umlaut` (two bytes: block ends may fall inside it).
fn numbered(n: usize, umlaut: Option<usize>) -> String {
    (0..n).map(|i| if Some(i) == umlaut { format!("ä{i:05}\n") } else { format!("l{i:05}\n") }).collect()
}

fn splice(new: &str, (from, to, text): (usize, usize, String)) -> String {
    let mut chars: Vec<char> = new.chars().collect();
    chars.splice(from..to, text.chars());
    chars.into_iter().collect()
}

#[test]
fn big_equal_starts_and_ends_around_block_boundaries_give_the_exact_change() {
    // 3000 lines of 7 bytes: the common start and end span several 4096-byte blocks. Lines 585
    // and 1170 hold the bytes 4095..4102 and 8190..8197.
    let n = 3000;
    let old = numbered(n, None);
    for k in [0, 1, 584, 585, 586, 1169, 1170, 1171, 1500, n - 1171, n - 1170, n - 586, n - 585, n - 2, n - 1] {
        let mut lines: Vec<String> = old.lines().map(String::from).collect();
        lines[k] = format!("X{k:05}");
        let new = lines.join("\n") + "\n";
        let want = vec![Hunk { old: k..k + 1, new: k..k + 1 }];
        assert_eq!(hunks(&old, &new), want, "line {k}");
        assert_eq!(hunks(&new, &old), want, "back, line {k}");
        let d = diff_lines(&old, &new);
        assert_eq!(d.len(), n + 1, "line {k}");
        assert_eq!((d[k].tag, d[k + 1].tag), (Tag::Delete, Tag::Insert), "line {k}");
        assert_eq!(splice(&new, rollback(&old, &new, &want[0])), old, "line {k}");
    }
}

#[test]
fn a_two_byte_character_across_a_block_boundary_is_compared_whole() {
    // Old and new differ only in the second byte of `ä`/`ö` at byte 4096.
    let n = 2000;
    let k = 585; // bytes 4095..4102: `ä` takes 4095 and 4096
    let old = numbered(n, Some(k));
    let new = old.replacen(&format!("ä{k:05}"), &format!("ö{k:05}"), 1);
    assert_eq!(old.len(), new.len());
    assert_eq!(hunks(&old, &new), vec![Hunk { old: k..k + 1, new: k..k + 1 }]);
    // The same at the end: the common end starts inside a character.
    let k = n - 586;
    let old = numbered(n, Some(k));
    let new = old.replacen(&format!("ä{k:05}"), &format!("ö{k:05}"), 1);
    assert_eq!(hunks(&old, &new), vec![Hunk { old: k..k + 1, new: k..k + 1 }]);
}

#[test]
fn lines_added_or_removed_inside_big_equal_text() {
    let n = 3000;
    let old = numbered(n, None);
    let k = 1170;
    let cut = old.replacen(&format!("l{k:05}\n"), "", 1);
    assert_eq!(hunks(&old, &cut), vec![Hunk { old: k..k + 1, new: k..k }]);
    assert_eq!(hunks(&cut, &old), vec![Hunk { old: k..k, new: k..k + 1 }]);
    // Only the line break at the very end differs.
    let no_end = old.strip_suffix('\n').unwrap();
    assert!(hunks(&old, no_end).is_empty());
    assert!(diff_lines(no_end, &old).iter().all(|d| d.tag == Tag::Equal));
}

#[test]
fn line_commands_place_carets_from_the_right_line() {
    // Duplicating below another line: the caret keeps its column in the copy.
    assert_eq!(run("ab\nc|d\nef", |d| Some(duplicate(d))), "ab\ncd\nc|d\nef");
    let dl = |s: &str| run(s, |d| Some(delete_line(d, &st())));
    // The column is taken on the line that follows, not on the deleted one.
    assert_eq!(dl("abc|\nx\nyyyy"), "x|\nyyyy");
    // Deleting the last line: the caret goes to the line before, after earlier deletions.
    assert_eq!(dl("ab\ncd\nef|"), "ab\ncd|");
    assert_eq!(dl("a|\nb\ncccc\nxy|"), "b|\ncc|cc");
    assert_eq!(dl("ab\n«c\nxyz»"), "ab|");
    // A first block that does not start the text.
    assert_eq!(dl("x\na|\nbc\nd|\nef"), "x\nb|c\ne|f");
    // Blocks with neighbours of different length move by their own neighbour.
    assert_eq!(run("a|\nxx\nb|\nyyy", |d| move_lines(d, false)), "xx\na|\nyyy\nb|");
}

#[test]
fn rolling_back_a_block_at_the_end_keeps_the_old_final_line_break() {
    let rolled = |old: &str, new: &str| {
        let h = hunks(old, new);
        assert_eq!(h.len(), 1, "{old:?} → {new:?}");
        splice(new, rollback(old, new, &h[0]))
    };
    assert_eq!(rolled("a\n", "b"), "a\n");
    assert_eq!(rolled("a", "b\n"), "a");
    assert_eq!(rolled("x\na\n", "x\nb"), "x\na\n");
    assert_eq!(rolled("x\na", "x\nb\n"), "x\na");
    assert_eq!(rolled("x\n", "x\nb"), "x\n");
    assert_eq!(rolled("x\nb", "x\n"), "x\nb");
}

#[test]
fn joining_after_a_trailing_blank_or_indented_lines_moves_later_carets_right() {
    // A later line ending in a blank needs no other one.
    assert_eq!(run("«a\nb \nc»", join_lines), "a| b c");
    // The indentation taken from the first join shifts the second block's caret.
    assert_eq!(run("a|\n    b\nc|\nd", join_lines), "a| b\nc| d");
}

#[test]
fn block_comments_on_later_lines_and_of_four_characters() {
    assert_eq!(run("x\na /* y| */ b", comment_block), "x\na  y|  b");
    assert_eq!(run("xxxxxxxxxx\n/* y| */", comment_block), "xxxxxxxxxx\n y| ");
    assert_eq!(run("«abcd»", comment_block), "«/*abcd*/»");
    assert_eq!(run("«/*/»", comment_block), "«/*/*/*/»", "`/*/` is no whole comment");
}

#[cfg(feature = "lang-data")]
#[test]
fn markdown_block_comments_have_marks_of_four_and_three() {
    let cb = |s: &str| myde_core::testutil::run_in("t.md", s, comment_block);
    assert_eq!(cb("«abc»"), "«<!--abc-->»");
    assert_eq!(cb("«abc» x"), "«<!--abc-->» x");
    assert_eq!(cb("«<!--abc-->»"), "«abc»");
    assert_eq!(cb("«<!---->»"), "|");
    assert_eq!(cb("«<!--->»"), "«<!--<!--->-->»", "seven characters are needed");
    assert_eq!(cb("x |"), "x <!--|-->");
}

// ---- carets.rs ----

use myde_core::carets::{select_all_occurrences, select_next_occurrence};

fn sels_after(s: &str, f: impl Fn(&myde_core::Document) -> Option<Selections>) -> String {
    let mut d = doc(s);
    if let Some(n) = f(&d) {
        d.set_sels(n);
    }
    show(&d)
}

#[test]
fn next_occurrence_selects_as_long_as_the_selection_wherever_it_stands() {
    assert_eq!(sels_after("x «foo» foo bar baz qux", select_next_occurrence), "x «foo» «foo» bar baz qux");
    assert_eq!(sels_after("ab «cd» x cd", select_next_occurrence), "ab «cd» x «cd»");
    // Several carets: Alt+J does nothing (no word to start from).
    assert_eq!(sels_after("fo|o b|ar", select_next_occurrence), "fo|o b|ar");
    // A caret outside a word selects nothing: no new selection at all.
    assert_eq!(sels_after("a | b", select_next_occurrence), "a | b");
    assert!(select_next_occurrence(&doc("a | b")).is_none());
}

#[test]
fn all_occurrences_keep_their_length_and_the_one_at_the_caret_is_primary() {
    assert_eq!(sels_after("x f|oo y foo", select_all_occurrences), "x «foo» y «foo»");
    let d = doc("foo x f|oo y foo");
    let s = select_all_occurrences(&d).unwrap();
    assert_eq!(s.len(), 3);
    assert_eq!((s.primary().from(), s.primary().to()), (6, 9));
}

// ---- expand.rs ----

/// Ctrl+W `n` times from the marked selection.
fn widen(s: &str, n: usize) -> Vec<String> {
    let mut d = doc(s);
    (0..n)
        .map(|_| {
            let br = myde_core::brackets::scan(d.rope(), d.lang);
            let sel = myde_core::expand::expand(&d, &br, &[], d.sels().primary());
            d.set_sels(Selections::single(sel));
            show(&d)
        })
        .collect()
}

#[test]
fn widening_goes_word_string_content_string_line() {
    assert_eq!(
        widen("s = \"a b|c d\";", 4),
        ["s = \"a «bc» d\";", "s = \"«a bc d»\";", "s = «\"a bc d\"»;", "«s = \"a bc d\";»"]
    );
    // An empty string has no content to select: the quotes come at once.
    assert_eq!(widen("s = \"|\";", 1), ["s = «\"\"»;"]);
    // Inside brackets on a later line.
    assert_eq!(widen("x\nf(\"a|\")", 4), ["x\nf(\"«a»\")", "x\nf(«\"a\"»)", "x\nf«(\"a\")»", "x\n«f(\"a\")»"]);
}

#[test]
fn widening_lines_takes_the_text_then_the_line_with_its_break() {
    assert_eq!(widen("a\n  b|b  \nc", 3), ["a\n  «bb»  \nc", "a\n  «bb  »\nc", "a\n«  bb  \n»c"]);
    // The last line has no break: the whole line, then the document.
    assert_eq!(widen("a\n  b|", 3), ["a\n  «b»", "a\n«  b»", "«a\n  b»"]);
    // Whole lines selected (ending at the next line start): no line of their own any more.
    assert_eq!(widen("«a\nb\n»c\nd", 1), ["«a\nb\nc\nd»"]);
    assert_eq!(widen("«a\nb»\nc\nd", 1), ["«a\nb\n»c\nd"]);
}

#[test]
fn widening_nested_brackets_goes_out_one_pair_at_a_time() {
    assert_eq!(widen("f((a|), b)", 5), ["f((«a»), b)", "f(«(a)», b)", "f(«(a), b»)", "f«((a), b)»", "«f((a), b)»"]);
}

// ---- document.rs ----

use myde_core::fileio::Stamp;

fn stamp() -> Stamp {
    Stamp { mtime: std::time::SystemTime::UNIX_EPOCH, len: 0 }
}

fn type_at_end(d: &mut myde_core::Document, c: char) {
    let len = d.rope().len_chars();
    d.set_sels(Selections::caret(len));
    d.apply(type_char(d, &st(), c)).unwrap();
}

#[test]
fn every_change_undo_and_redo_counts_as_a_new_version_and_makes_the_text_dirty() {
    let mut d = doc("a|");
    assert_eq!((d.version(), d.is_dirty()), (0, false));
    type_at_end(&mut d, 'b');
    assert_eq!((d.version(), d.is_dirty()), (1, true));
    d.mark_saved(stamp());
    assert!(!d.is_dirty());
    assert!(d.undo());
    assert_eq!((d.version(), d.is_dirty()), (2, true), "undo after saving: dirty again");
    assert!(d.redo());
    assert_eq!(d.version(), 3);
    // A caret move alone is no change.
    d.set_sels(Selections::caret(0));
    assert_eq!(d.version(), 3);
}

#[test]
fn a_missing_file_is_dirty_until_written_or_its_creation_failed() {
    let mut d = doc("x|");
    d.mark_saved(stamp());
    assert!(d.stamp.is_some());
    d.mark_missing();
    assert!(d.is_dirty(), "the next save writes it");
    assert!(d.stamp.is_none());
    d.unmark_missing();
    assert!(!d.is_dirty());
    d.mark_missing();
    d.mark_saved(stamp());
    assert!(!d.is_dirty());
}

#[test]
fn a_final_line_break_is_added_once_and_undone_with_the_last_edit() {
    let mut d = doc("a|");
    type_at_end(&mut d, 'b');
    let v = d.version();
    assert!(d.ensure_final_newline());
    assert_eq!(show(&d), "ab|\n", "the caret stays");
    assert_eq!(d.version(), v + 1);
    assert!(d.is_dirty());
    assert!(!d.ensure_final_newline(), "already there");
    assert_eq!(d.rope().to_string(), "ab\n");
    assert!(d.undo());
    assert_eq!(d.rope().to_string(), "a", "one step with the typing");
    // Nothing to end, or not allowed to.
    let mut empty = doc("|");
    assert!(!empty.ensure_final_newline());
    assert_eq!(empty.version(), 0);
    let mut ro = doc("x|");
    ro.read_only = Some("schreibgeschützt".into());
    assert!(!ro.ensure_final_newline());
    assert_eq!(ro.rope().to_string(), "x");
    // Only a line break at the very end counts.
    let mut mid = doc("a\nb|");
    assert!(mid.ensure_final_newline());
    assert_eq!(mid.rope().to_string(), "a\nb\n");
}

#[test]
fn marks_and_bookmarks_past_the_end_are_dropped() {
    let mut d = doc("a\nb|");
    d.set_mark_lines(&[1, 2, 7]);
    assert_eq!(d.mark_lines(), [1]);
    d.set_mark_lines(&[2]);
    assert!(d.mark_lines().is_empty(), "line 2 does not exist");
    d.set_bookmark(2, Some('1'));
    assert!(d.bookmarks().is_empty());
    assert_eq!(d.bookmark_at(2), None);
    assert_eq!(d.remove_bookmark(2), None);
    d.set_bookmark(1, None);
    assert_eq!(d.bookmarks(), [(1, None)]);
}

#[test]
fn a_mark_in_a_replaced_block_follows_its_line_or_keeps_its_number() {
    let mark_after = |text: &str, line: usize, from: usize, to: usize, new: &str| {
        let mut d = doc(&format!("{text}|"));
        d.set_mark_lines(&[line]);
        let tx = Transaction::new(d.rope(), vec![Change { from, to, text: new.into() }]);
        d.apply(myde_core::Edit::new(tx, Selections::caret(0))).unwrap();
        d.mark_lines()
    };
    // Lines inserted above inside the replaced range: the marked line moves down with its text.
    assert_eq!(mark_after("a\nb\nc\n", 1, 0, 6, "x\ny\na\nb\nc\n"), [3]);
    // Its text is gone: the mark keeps its line number in the block.
    assert_eq!(mark_after("a\nb\nc\n", 1, 0, 6, "p\nq\nr\n"), [1]);
    // Fewer lines than the number: the last line of the new block.
    assert_eq!(mark_after("a\nb\nc\nd\nz", 2, 0, 7, "p\nq"), [1]);
    // Longer lines: the line is counted by its line breaks, not its characters.
    assert_eq!(mark_after("aa\nbb\ncc\n", 1, 0, 9, "x\ny\naa\nbb\ncc\n"), [3]);
    // A mark at the start of the replaced range is in it; one at its end is behind it.
    assert_eq!(mark_after("a\nb\nc\n", 1, 2, 4, "x\ny\nb\n"), [3]);
    assert_eq!(mark_after("a\nb\nc\n", 2, 2, 4, "B\n"), [2]);
    assert_eq!(mark_after("a\nb\nc\n", 2, 2, 4, "c\n"), [2], "even when the new block has its text");
    // The line right after a changed part of the block is unchanged: it follows the diff,
    // not the first equal line of the new text.
    assert_eq!(mark_after("a\n}\nz", 1, 0, 4, "}\nb\n}\n"), [2]);
    // A line moved within the block (Ctrl+Shift+↓ on a range) takes its mark along.
    assert_eq!(mark_after("a\nb\nc\n", 0, 0, 6, "b\na\nc\n"), [1]);
}

#[test]
fn widening_picks_the_string_around_the_selection_and_skips_unclosed_ones() {
    // The second of two strings.
    assert_eq!(widen("f(\"ab\", \"c|d\")", 2), ["f(\"ab\", \"«cd»\")", "f(\"ab\", «\"cd\"»)"]);
    // An unclosed string has no quotes to select: the line follows the word.
    assert_eq!(widen("s = \"ab c|", 2), ["s = \"ab «c»", "«s = \"ab c»"]);
    assert_eq!(widen("s = \"|", 1), ["«s = \"»"]);
    // A string further down the text: its start counts from the start of its line.
    assert_eq!(widen("aaaa\nbc = \"d e|f\"", 2), ["aaaa\nbc = \"d «ef»\"", "aaaa\nbc = \"«d ef»\""]);
    // A caret at the very start of the text.
    assert_eq!(widen("|ab\ncd", 2), ["«ab»\ncd", "«ab\n»cd"]);
    // Whole lines with more lines below: straight to the document.
    assert_eq!(widen("«a\nb\n»c\nd\ne", 1), ["«a\nb\nc\nd\ne»"]);
}

// ---- movement.rs ----

#[test]
fn word_moves_jump_over_runs_of_punctuation() {
    use myde_core::movement::{word_left, word_right};
    use myde_core::testutil::run_sels;
    assert_eq!(run_sels("x ==|", |d| word_left(d, false)), "x |==");
    assert_eq!(run_sels("f(a);  |", |d| word_left(d, false)), "f(a|);  ");
    assert_eq!(run_sels("|== x", |d| word_right(d, false)), "==| x");
    assert_eq!(run("x += 1;|", |d| Some(myde_core::edit::delete_word_left(d))), "x += 1|");
}

// ---- selection.rs ----

#[test]
fn removing_a_caret_keeps_the_primary_one_primary() {
    use myde_core::Selection;
    let three = Selections::new(vec![Selection::caret(1), Selection::caret(4), Selection::caret(7)], 2);
    // A caret before the primary one: the primary index moves down with it.
    assert_eq!(three.without(0).unwrap().primary(), Selection::caret(7));
    assert_eq!(three.without(1).unwrap().primary(), Selection::caret(7));
    // The primary one itself: the one before it.
    assert_eq!(three.without(2).unwrap().primary(), Selection::caret(4));
    let first = Selections::new(vec![Selection::caret(1), Selection::caret(4), Selection::caret(7)], 0);
    assert_eq!(first.without(1).unwrap().primary(), Selection::caret(1));
    assert_eq!(first.without(0).unwrap().primary(), Selection::caret(4));
    assert!(three.without(3).is_none());
    // With a caret after the primary one the index must really drop by one.
    let four = Selections::new((0..4).map(|i| Selection::caret(3 * i)).collect(), 2);
    assert_eq!(four.without(0).unwrap().primary(), Selection::caret(6));
    assert!(!four.is_empty());
}

#[test]
fn the_word_at_the_very_end_of_the_text_counts() {
    use myde_core::text::word_at;
    let r = ropey::Rope::from_str("x ab");
    assert_eq!(word_at(&r, 4), (2, 4));
    let r = ropey::Rope::from_str("ab c");
    assert_eq!(word_at(&r, 2), (0, 2));
    assert_eq!(sels_after("x foo|", select_next_occurrence), "x «foo»");
}

// ---- text.rs ----

#[test]
fn an_operator_after_a_value_is_binary_even_across_spaces() {
    use myde_core::text::unary_operator;
    let at = |s: &str| {
        let r = ropey::Rope::from_str(s);
        let pos = s.chars().position(|c| matches!(c, '-' | '&' | '*')).unwrap();
        unary_operator(&r, pos)
    };
    assert!(!at("x - 1"));
    assert!(!at("x  -1"), "several spaces");
    assert!(!at("(a) - b"));
    assert!(!at("a[0] * b"));
    assert!(at("-1"));
    assert!(at("  -1"));
    assert!(at("f(-1)"));
    assert!(at("x = &y"));
    assert!(at("return -1"), "a keyword at the very start");
    assert!(at("y = sizeof *p"));
    assert!(!at("ab - c"), "a plain word at the very start");
}

#[test]
fn a_closing_bracket_after_the_caret_does_not_hide_the_open_brace_above() {
    // Only the lines above count: the `)` behind the caret is not looked at.
    assert_eq!(typed("    if (x) {\n    |x)", '}'), "    if (x) {\n    }|x)");
}
