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

/// `f` on a thread; panics if it does not finish within `secs`.
fn within<T: Send + 'static>(secs: u64, f: impl FnOnce() -> T + Send + 'static) -> T {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(f());
    });
    rx.recv_timeout(std::time::Duration::from_secs(secs)).unwrap_or_else(|_| panic!("did not finish within {secs} s"))
}

fn tmp(name: &str) -> std::path::PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-qa7-fix-core-{name}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A FIFO at `p`; false (test skipped) without `mkfifo`.
fn fifo(p: &std::path::Path) -> bool {
    std::process::Command::new("mkfifo").arg(p).status().is_ok_and(|s| s.success())
}

/// Files read by their name must not block on a FIFO (opening waits for a writer forever) or
/// read a device without end: a note named like a PDF and build/CMakeCache.txt.
#[test]
fn fifos_in_place_of_a_note_or_the_cmake_cache_do_not_hang() {
    let d = tmp("fifo");
    std::fs::create_dir_all(d.join("build")).unwrap();
    if !fifo(&d.join("folie.pdf")) || !fifo(&d.join("build/CMakeCache.txt")) {
        return;
    }
    let dir = d.clone();
    let note = within(5, move || myde_core::notes::Notes::new(dir, Vec::new()).read("folie.pdf"));
    assert!(note.is_none());
    let dir = d.clone();
    let state = within(5, move || myde_core::build::cmake_state(&dir));
    assert!(matches!(state, myde_core::build::CMakeState::Unconfigured), "{state:?}");
}
