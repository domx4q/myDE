//! QA round 7 (rev-libs): hostile text must not make myde-core hang. Each check runs the work on
//! a thread with a deadline, so a hang fails the test instead of blocking the run.

use myde_core::lang::{self, Lang};
use myde_core::lexer::{LexState, lex_line};
use std::sync::mpsc;
use std::time::Duration;

/// `f` on a thread with a 2 MB stack; panics if it does not finish within `secs`.
fn within<T: Send + 'static>(secs: u64, f: impl FnOnce() -> T + Send + 'static) -> T {
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .stack_size(2 * 1024 * 1024)
        .spawn(move || {
            let _ = tx.send(f());
        })
        .unwrap();
    match rx.recv_timeout(Duration::from_secs(secs)) {
        Ok(r) => r,
        Err(mpsc::RecvTimeoutError::Timeout) => panic!("did not finish within {secs} s"),
        Err(mpsc::RecvTimeoutError::Disconnected) => panic!("the work panicked"),
    }
}

/// A language of the build; `None` when its feature is off.
fn lang_id(id: &str) -> Option<Lang> {
    lang::all().into_iter().find(|l| l.id == id)
}

// Every visible line is lexed whole on every frame: work that grows with the square of a long
// line (minified or generated text) froze the editor for good.

#[test]
fn c_hashes_after_a_long_indent() {
    let line = format!("{}{}", " ".repeat(200_000), "#".repeat(200_000));
    within(5, move || lex_line(Lang::C, &line, LexState::Normal));
    let (spans, _) = lex_line(Lang::C, "  #include <a.h>", LexState::Normal);
    assert_eq!(spans.first().map(|s| s.tok), Some(myde_core::lexer::Tok::Preproc), "{spans:?}");
}

#[test]
fn shell_many_heredoc_markers() {
    let Some(sh) = lang_id("shellscript") else { return };
    let line = "cat << a ".repeat(60_000);
    within(5, move || lex_line(sh, &line, LexState::Normal));
    // Still no here document inside `((…))`, still one after it.
    assert_eq!(lex_line(sh, "x=$(( a << 2 ))", LexState::Normal).1, LexState::Normal);
    assert!(matches!(lex_line(sh, "(( a )); cat << EOF", LexState::Normal).1, LexState::Str(_)));
    assert!(matches!(lex_line(sh, ")) (( cat << EOF", LexState::Normal).1, LexState::Str(_)), "as many (( as ))");
}

#[test]
fn shell_unclosed_command_substitutions_in_quotes() {
    let Some(sh) = lang_id("shellscript") else { return };
    let line = "\"$(".repeat(100_000);
    within(5, move || lex_line(sh, &line, LexState::Normal));
    // An unclosed string goes on in the next line, as in the shell.
    let (_, st) = lex_line(sh, "echo \"$(date \"+%F\")", LexState::Normal);
    assert!(matches!(st, LexState::Str(_)), "{st:?}");
}

#[test]
fn js_unclosed_regex_classes() {
    let Some(js) = lang_id("javascript") else { return };
    let line = "(/[".repeat(100_000);
    within(5, move || lex_line(js, &line, LexState::Normal));
}

/// A document named `name` (the extension picks the language) with one caret at `caret`.
fn doc_at(name: &str, text: &str, caret: usize) -> myde_core::Document {
    let mut d = myde_core::Document::new(std::path::PathBuf::from(name), text);
    d.set_sels(myde_core::Selections::caret(caret));
    d
}

// Enter and Complete Statement at the end of a long line with a comment behind its code (test
// data pasted into one line): the token of every comment char was searched through all spans.

#[test]
fn enter_after_a_long_line_with_a_comment() {
    let text = format!("{}// {}", "a ".repeat(100_000), "c".repeat(100_000));
    within(5, move || {
        let doc = doc_at("t.c", &text, text.chars().count());
        let _ = myde_core::edit::enter(&doc, &myde_core::Settings::default());
    });
}

#[test]
fn complete_statement_on_a_long_line_with_a_comment() {
    let text = format!("{}// {}", "a ".repeat(100_000), "c".repeat(100_000));
    within(5, move || {
        let doc = doc_at("t.c", &text, text.chars().count());
        let _ = myde_core::statement::complete_statement(&doc, &myde_core::Settings::default());
    });
}
