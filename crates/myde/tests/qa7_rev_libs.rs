//! QA round 7 (rev-libs): files from disk must not be able to crash or hang myDE.

use myde::editorconfig;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

fn project(name: &str, editorconfig: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("myde-qa7-libs-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(".editorconfig"), editorconfig).unwrap();
    dir
}

/// `properties` of `file` on a thread with the main thread's stack, within `limit`.
fn properties_in_time(file: &Path, limit: Duration) -> Option<usize> {
    let (tx, rx) = mpsc::channel();
    let file = file.to_path_buf();
    std::thread::Builder::new()
        .stack_size(8 * 1024 * 1024)
        .spawn(move || {
            let _ = tx.send(editorconfig::properties(&file).len());
        })
        .unwrap();
    rx.recv_timeout(limit).ok()
}

/// A `.editorconfig` with odd sections (generated, or broken by an editor) is read on opening
/// every file below it: section globs must cost neither memory nor time without bound, and
/// must not recurse once per character.
#[test]
fn hostile_editorconfig_globs_neither_hang_nor_overflow() {
    let file_name = format!("{}.c", "a".repeat(40));
    let cases = [
        // 2^22 alternatives.
        ("braces", "{a,b}".repeat(22)),
        // Backtracking over every way to split the name.
        ("stars", format!("{}b", "*a".repeat(14))),
        ("globstars", format!("{}b", "**a".repeat(14))),
        // One recursion per pattern character.
        ("long", format!("{}b", "*".repeat(200_000))),
        ("nested", format!("{}x{}", "{a,".repeat(20_000), "}".repeat(20_000))),
        // Each bound alone is not enough: 1024 alternatives of 900 stars each, in many sections.
        ("multiplied", format!("{}{}b]\nindent_size = 3\n[", "{a,b}".repeat(10), "*".repeat(900)).repeat(50) + "x"),
    ];
    for (name, glob) in cases {
        let dir = project(name, &format!("root = true\n[*.c]\ntab_width = 5\n[{glob}]\nindent_size = 3\n"));
        let got = properties_in_time(&dir.join(&file_name), Duration::from_secs(3));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(got, Some(1), "{name}: the plain section still applies, in time");
    }
}
