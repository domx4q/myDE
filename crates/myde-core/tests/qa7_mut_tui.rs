//! QA round 7 (mutation testing of the parsers that see untrusted input): lexer, Markdown view.

use myde_core::lexer::{LexState, lex_line};

#[cfg(feature = "lang-shell")]
fn shell() -> myde_core::lang::Lang {
    myde_core::lang::all().into_iter().find(|l| l.id == "shellscript").unwrap()
}

/// Every `<<` counted the `((` before it from the line start again: a shell line full of
/// here-document starts took seconds per lexing (and the editor lexes visible lines per frame).
#[cfg(feature = "lang-shell")]
#[test]
fn many_heredoc_starts_on_one_line_stay_linear() {
    for pat in ["<<a ", "<<-a ", "((<<a "] {
        let line = pat.repeat(30_000 / pat.len());
        let t = std::time::Instant::now();
        let (spans, state) = lex_line(shell(), &line, LexState::Normal);
        assert!(t.elapsed() < std::time::Duration::from_secs(2), "{pat:?}: {:?}", t.elapsed());
        assert!(!spans.is_empty());
        // Inside an open `((` there is no here-document, else the last one wins.
        assert_eq!(matches!(state, LexState::Str(_)), !pat.starts_with("(("), "{pat:?}: {state:?}");
    }
}

/// The `((` count stays exact when it is counted on from call to call: a shift inside `((…))`
/// is none, a `<<` after the closing `))` is one again, as is one after an unclosed `((`'s pair.
#[cfg(feature = "lang-shell")]
#[test]
fn heredoc_needs_closed_double_parens_before_it() {
    let sh = shell();
    let doc = |line: &str| matches!(lex_line(sh, line, LexState::Normal).1, LexState::Str(_));
    assert!(doc("cat <<EOF"));
    assert!(!doc("echo $(( 1 <<EOF"));
    assert!(doc("x=$(( 1 << 2 )); cat <<EOF"));
    assert!(!doc("x=$(( 1 << 2 )); y=$(( 3 <<EOF"));
    assert!(doc("a=$(( (1) )) <<x; b=$(( 2 )) cat <<EOF"));
    assert!(!doc("3 <<EOF"), "a line starting with a number is arithmetic");
}
