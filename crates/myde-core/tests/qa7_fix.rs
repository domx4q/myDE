//! QA round 7, corrections after the cross-check (myde-core). Shell tests need the feature
//! `lang-shell` (`cargo test -p myde-core --all-features`); without it they return at once.

use myde_core::lang::{self, Lang};
use myde_core::lexer::{LexState, lex_line};

/// A language of the build; `None` when its feature is off.
fn lang_id(id: &str) -> Option<Lang> {
    lang::all().into_iter().find(|l| l.id == id)
}

/// The state after each line, starting in `Normal`.
fn states(lang: Lang, lines: &[&str]) -> Vec<LexState> {
    let mut st = LexState::Normal;
    lines
        .iter()
        .map(|l| {
            st = lex_line(lang, l, st).1;
            st
        })
        .collect()
}

/// L1 regression (424d414): a `"` whose `$(` does not close on its line was taken as a string
/// going on in the next line. makepkg's gettext texts continued over lines with `\` (as in
/// /usr/bin/makepkg, pacman-key, repo-add) then left the rest of the file as a string.
#[test]
fn l1_a_gettext_text_continued_over_lines_ends_where_it_ends() {
    let Some(sh) = lang_id("shellscript") else { return };
    let lines = [
        "\tprintf -- \"$(gettext \"\\",
        "This is free software; see the source for copying conditions.\\n\\",
        "There is NO WARRANTY, to the extent permitted by law.\\n\")\"",
        "}",
        "echo \"$HOME\"",
    ];
    assert_eq!(states(sh, &lines), vec![LexState::Normal; 5]);
    // An unclosed string still goes on in the next line, as in the shell.
    let (_, st) = lex_line(sh, "echo \"$(date \"+%F\")", LexState::Normal);
    assert!(matches!(st, LexState::Str(_)), "{st:?}");
}
