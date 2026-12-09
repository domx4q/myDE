//! QA: Git in repositories in odd states (no commits, detached HEAD, conflicts, SHA-256, odd file
//! names, ISO-8859-1 files) and Replace in Path on files as they are on disk.
#![cfg(all(feature = "git", feature = "find-in-path"))]

use myde::app::{App, Options};
use myde::overlay::Overlay;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers as M};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

fn has_git() -> bool {
    let ok = Command::new("git").arg("--version").output().is_ok_and(|o| o.status.success());
    if !ok {
        eprintln!("git fehlt – Test übersprungen");
    }
    ok
}

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-qa-gnn-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(d.join("config")).unwrap();
    fs::create_dir_all(d.join("repo")).unwrap();
    fs::write(d.join("config/config.toml"), "[lsp]\ncommand = []\n").unwrap();
    d
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git").args(args).current_dir(dir).output().unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// An empty repository (`init` with `extra` arguments) with a user and no hooks.
fn init(d: &Path, extra: &[&str]) -> PathBuf {
    let r = d.join("repo");
    git(&r, &[&["init", "-q", "-b", "main"][..], extra].concat());
    for (k, v) in [
        ("user.name", "Ann Tester"),
        ("user.email", "ann@example.org"),
        ("commit.gpgsign", "false"),
        ("core.hooksPath", "/dev/null"),
    ] {
        git(&r, &["config", k, v]);
    }
    r
}

fn commit_all(r: &Path, msg: &str) {
    git(r, &["add", "-A"]);
    git(r, &["commit", "-q", "-m", msg]);
}

fn app(file: &Path, d: &Path) -> App {
    App::new(Options {
        files: vec![file.to_path_buf()],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    })
}

fn key(a: &mut App, code: KeyCode, mods: M) {
    a.handle_event(Event::Key(KeyEvent::new(code, mods)));
    a.after_event();
}

fn typing(a: &mut App, s: &str) {
    for c in s.chars() {
        if c == '\n' { key(a, KeyCode::Enter, M::NONE) } else { key(a, KeyCode::Char(c), M::NONE) }
    }
}

fn draw(a: &mut App, w: u16, h: u16) -> Buffer {
    let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
    t.draw(|f| a.render(f)).unwrap();
    t.backend().buffer().clone()
}

fn lines(b: &Buffer) -> Vec<String> {
    (0..b.area.height).map(|y| (0..b.area.width).map(|x| b[(x, y)].symbol()).collect()).collect()
}

fn wait(a: &mut App, what: &str, done: impl Fn(&App) -> bool) {
    let start = Instant::now();
    loop {
        a.tick(Instant::now());
        if done(a) {
            return;
        }
        assert!(start.elapsed() < Duration::from_secs(10), "waiting for {what}: {:?}", a.status());
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn loaded(a: &mut App) {
    wait(a, "HEAD text", |a| a.active_doc().is_some_and(|d| myde::git::base_of(d).is_some()));
    wait(a, "status", |a| !a.git.branch.is_empty());
}

fn text(a: &App) -> String {
    a.active_doc().unwrap().doc.rope().to_string()
}

/// Gutter sign column of the first `n` text rows (row 0 is the tab bar).
fn signs(a: &mut App, n: usize) -> Vec<char> {
    let l = lines(&draw(a, 60, 12));
    l.iter().skip(1).take(n).map(|x| x.chars().nth(2).unwrap_or(' ')).collect()
}

#[test]
fn an_unchanged_latin1_file_has_no_change_signs_and_rollback_keeps_its_umlauts() {
    if !has_git() {
        return;
    }
    let d = tmp("latin1");
    let r = init(&d, &[]);
    // "/* Größe */" from an old Windows editor: ISO-8859-1, not UTF-8.
    fs::write(r.join("a.c"), b"/* Gr\xf6\xdfe */\nint a;\nint b;\n").unwrap();
    commit_all(&r, "First");
    let mut a = app(&r.join("a.c"), &d);
    loaded(&mut a);
    assert_eq!(text(&a), "/* Größe */\nint a;\nint b;\n");
    assert_eq!(myde::git::base_of(a.active_doc().unwrap()), Some("/* Größe */\nint a;\nint b;\n"));
    assert_eq!(signs(&mut a, 3), [' ', ' ', ' '], "nothing is changed");
    // Change line 2 and the line with the umlauts, then roll both back.
    key(&mut a, KeyCode::Down, M::NONE);
    key(&mut a, KeyCode::End, M::NONE);
    typing(&mut a, " // x");
    key(&mut a, KeyCode::Home, M::CONTROL);
    key(&mut a, KeyCode::End, M::NONE);
    typing(&mut a, "!");
    key(&mut a, KeyCode::Home, M::CONTROL | M::SHIFT);
    key(&mut a, KeyCode::End, M::CONTROL | M::SHIFT);
    key(&mut a, KeyCode::Char('z'), M::CONTROL | M::ALT);
    assert_eq!(text(&a), "/* Größe */\nint a;\nint b;\n");
    key(&mut a, KeyCode::Char('s'), M::CONTROL);
    assert_eq!(fs::read(r.join("a.c")).unwrap(), b"/* Gr\xf6\xdfe */\nint a;\nint b;\n");
    // Annotate sends the bytes as saved: the umlaut line is the committed one.
    assert!(myde::actions::dispatch(&mut a, "Annotate"));
    let today = git(&r, &["log", "-1", "--format=%ad", "--date=format:%Y-%m-%d"]);
    let l = lines(&draw(&mut a, 60, 10));
    assert!(l[1].starts_with(&format!("{} Ann", today.trim())) && l[1].contains("Größe"), "{l:#?}");
}

#[test]
fn the_commit_preview_of_a_latin1_file_shows_only_the_changed_line() {
    if !has_git() {
        return;
    }
    let d = tmp("latin1-preview");
    let r = init(&d, &[]);
    fs::write(r.join("a.c"), b"/* Gr\xf6\xdfe */\nint a;\n").unwrap();
    commit_all(&r, "First");
    fs::write(r.join("a.c"), b"/* Gr\xf6\xdfe */\nint b;\n").unwrap();
    let mut a = app(&r.join("a.c"), &d);
    loaded(&mut a);
    key(&mut a, KeyCode::Char('k'), M::CONTROL);
    let Overlay::Commit(c) = &a.overlay else { panic!("no commit dialog: {:?}", a.status()) };
    let changed: Vec<(myde_core::diff::Tag, &str)> =
        c.diff.iter().filter(|l| l.tag != myde_core::diff::Tag::Equal).map(|l| (l.tag, l.text.as_str())).collect();
    assert_eq!(changed, [(myde_core::diff::Tag::Delete, "int a;"), (myde_core::diff::Tag::Insert, "int b;")]);
    assert!(c.diff.iter().any(|l| l.text == "/* Größe */"), "{:?}", c.diff);
}

#[test]
fn annotate_works_in_a_sha256_repository() {
    if !has_git() {
        return;
    }
    let d = tmp("sha256");
    let r = d.join("repo");
    // Older git cannot make one: nothing to test there.
    let ok = Command::new("git")
        .args(["init", "-q", "--object-format=sha256", "-b", "main"])
        .current_dir(&r)
        .status()
        .is_ok_and(|s| s.success());
    if !ok {
        eprintln!("git ohne SHA-256 – Test übersprungen");
        return;
    }
    let r = init(&d, &[]);
    fs::write(r.join("a.c"), "int a;\nint b;\n").unwrap();
    commit_all(&r, "First");
    let mut a = app(&r.join("a.c"), &d);
    loaded(&mut a);
    assert!(myde::actions::dispatch(&mut a, "Annotate"));
    let today = git(&r, &["log", "-1", "--format=%ad", "--date=format:%Y-%m-%d"]);
    let l = lines(&draw(&mut a, 60, 10));
    assert!(l[1].starts_with(&format!("{} Ann", today.trim())), "{l:#?}");
}

#[test]
fn a_repository_without_commits_shows_the_branch_and_commits_the_first_files() {
    if !has_git() {
        return;
    }
    let d = tmp("nocommit");
    let r = init(&d, &[]);
    fs::write(r.join("a.c"), "int a;\n").unwrap();
    let mut a = app(&r.join("a.c"), &d);
    wait(&mut a, "status", |a| !a.git.branch.is_empty());
    assert_eq!(a.git.branch, "main");
    assert_eq!(myde::git::base_of(a.active_doc().unwrap()), None);
    assert_eq!(signs(&mut a, 1), [' '], "no HEAD: no signs");
    // The diff against no HEAD: the whole file is new.
    assert!(myde::actions::dispatch(&mut a, "Vcs.ShowDiff"));
    assert!(matches!(a.overlay, Overlay::Diff(_)), "{:?}", a.status());
    key(&mut a, KeyCode::Esc, M::NONE);
    // Annotate says why it cannot.
    assert!(myde::actions::dispatch(&mut a, "Annotate"));
    assert!(a.status().is_some_and(|s| s.starts_with("Annotate:")), "{:?}", a.status());
    // Commit the untracked file.
    key(&mut a, KeyCode::Char('k'), M::CONTROL);
    let Overlay::Commit(c) = &a.overlay else { panic!("{:?}", a.status()) };
    assert_eq!(c.files.len(), 1);
    key(&mut a, KeyCode::Tab, M::NONE);
    key(&mut a, KeyCode::Char(' '), M::NONE);
    key(&mut a, KeyCode::Tab, M::NONE);
    typing(&mut a, "Anfang");
    key(&mut a, KeyCode::Enter, M::NONE);
    wait(&mut a, "commit", |a| a.status().is_some_and(|s| s.starts_with("Commit ") && s.contains(':')));
    assert!(a.status().unwrap().ends_with(": Anfang"), "{:?}", a.status());
    assert_eq!(git(&r, &["log", "--format=%s"]), "Anfang\n");
    wait(&mut a, "HEAD text", |a| a.active_doc().is_some_and(|d| myde::git::base_of(d).is_some()));
}

#[test]
fn a_detached_head_shows_head_and_push_says_why_it_fails() {
    if !has_git() {
        return;
    }
    let d = tmp("detached");
    let r = init(&d, &[]);
    fs::write(r.join("a.c"), "int a;\n").unwrap();
    commit_all(&r, "First");
    git(&r, &["checkout", "-q", "--detach"]);
    let mut a = app(&r.join("a.c"), &d);
    loaded(&mut a);
    assert_eq!(a.git.branch, "HEAD");
    assert!(myde::actions::dispatch(&mut a, "Vcs.Push"));
    wait(&mut a, "push", |a| a.status().is_some_and(|s| s.starts_with("Push:") || s.starts_with("Push fehl")));
}

#[test]
fn a_commit_during_an_unresolved_conflict_is_refused_with_the_reason() {
    if !has_git() {
        return;
    }
    let d = tmp("conflict");
    let r = init(&d, &[]);
    fs::write(r.join("a.c"), "int a;\n").unwrap();
    commit_all(&r, "First");
    git(&r, &["checkout", "-q", "-b", "other"]);
    fs::write(r.join("a.c"), "int other;\n").unwrap();
    commit_all(&r, "Other");
    git(&r, &["checkout", "-q", "main"]);
    fs::write(r.join("a.c"), "int mine;\n").unwrap();
    commit_all(&r, "Mine");
    let merge = Command::new("git").args(["merge", "-q", "other"]).current_dir(&r).output().unwrap();
    assert!(!merge.status.success(), "a conflict is expected");
    let mut a = app(&r.join("a.c"), &d);
    loaded(&mut a);
    assert!(text(&a).contains("<<<<<<<"));
    key(&mut a, KeyCode::Char('k'), M::CONTROL);
    let Overlay::Commit(c) = &a.overlay else { panic!("{:?}", a.status()) };
    let states: Vec<_> = c.files.iter().map(|f| (f.entry.path.as_str(), f.entry.state)).collect();
    assert_eq!(states, [("a.c", myde_core::git::FileState::Conflict)]);
    // The conflict is still in the file: git refuses, and the message is kept.
    // (`git add` of the ticked file would mark it resolved: the markers would be committed.)
    typing(&mut a, "Merge");
    key(&mut a, KeyCode::Enter, M::NONE);
    wait(&mut a, "commit", |a| a.status().is_some_and(|s| s.starts_with("Commit") && s != "Commit …"));
    let log = git(&r, &["log", "-1", "--format=%s"]);
    assert_eq!(log, "Mine\n", "nothing committed with the conflict markers: {:?}", a.status());
    assert!(a.status().unwrap().starts_with("Commit fehlgeschlagen"), "{:?}", a.status());
    assert_eq!(a.git.message, "Merge");
}

#[test]
fn files_with_newlines_dashes_and_unicode_in_their_names_are_committed() {
    if !has_git() {
        return;
    }
    let d = tmp("names");
    let r = init(&d, &[]);
    fs::write(r.join("a.c"), "int a;\n").unwrap();
    commit_all(&r, "First");
    let names = ["neu\nzeile.c", "-n.c", "Übung 1 (Kopie).c", "😀.c", "a\\b.c", "\"q\".c", "[x].c"];
    for n in names {
        fs::write(r.join(n), "int x;\n").unwrap();
    }
    let mut a = app(&r.join("a.c"), &d);
    loaded(&mut a);
    key(&mut a, KeyCode::Char('k'), M::CONTROL);
    let Overlay::Commit(c) = &a.overlay else { panic!("{:?}", a.status()) };
    let mut listed: Vec<&str> = c.files.iter().map(|f| f.entry.path.as_str()).collect();
    listed.sort_unstable();
    let mut want = names.to_vec();
    want.sort_unstable();
    assert_eq!(listed, want);
    key(&mut a, KeyCode::Tab, M::NONE);
    key(&mut a, KeyCode::Char('a'), M::CONTROL);
    key(&mut a, KeyCode::Tab, M::NONE);
    typing(&mut a, "Namen");
    key(&mut a, KeyCode::Enter, M::NONE);
    wait(&mut a, "commit", |a| a.status().is_some_and(|s| s.starts_with("Commit") && s != "Commit …"));
    assert!(a.status().unwrap().ends_with(": Namen"), "{:?}", a.status());
    let st = git(&r, &["status", "--porcelain", "-z"]);
    assert_eq!(st, "", "everything committed");
}

fn wait_find(a: &mut App) {
    let t0 = Instant::now();
    loop {
        a.tick(Instant::now() + Duration::from_secs(1));
        if let Overlay::FindPath(st) = &a.overlay {
            if st.done && st.due.is_none() {
                return;
            }
        }
        assert!(t0.elapsed() < Duration::from_secs(10), "search did not finish");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn replace_all_in_path_takes_special_characters_literally_and_keeps_line_ends_and_encodings() {
    let d = tmp("rip");
    let r = d.join("repo");
    fs::write(r.join("main.c"), "int x; // a.b*(c)\n").unwrap();
    fs::write(r.join("crlf.c"), "a.b*(c)\r\naXb*(c)\r\n").unwrap();
    fs::write(r.join("lat.c"), b"/* \xe4 */ a.b*(c)\n").unwrap();
    fs::write(r.join("bin.dat"), b"a.b*(c)\0\x01").unwrap();
    let mut a = app(&r.join("main.c"), &d);
    key(&mut a, KeyCode::Char('r'), M::CONTROL | M::SHIFT);
    typing(&mut a, "a.b*(c)");
    wait_find(&mut a);
    let Overlay::FindPath(st) = &a.overlay else { panic!("{:?}", a.status()) };
    let mut files: Vec<String> =
        st.hits.iter().map(|h| h.path.file_name().unwrap().to_string_lossy().into_owned()).collect();
    files.sort();
    assert_eq!(files, ["crlf.c", "lat.c", "main.c"], "literal text, binary file left out");
    key(&mut a, KeyCode::Tab, M::NONE);
    typing(&mut a, "$1\\ä");
    key(&mut a, KeyCode::Enter, M::CONTROL | M::ALT);
    assert!(matches!(a.overlay, Overlay::Confirm(_)), "asks first: {:?}", a.status());
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(a.status().is_some_and(|s| s.starts_with("3 Treffer in 3 Dateien")), "{:?}", a.status());
    key(&mut a, KeyCode::Esc, M::NONE);
    key(&mut a, KeyCode::Char('s'), M::CONTROL);
    assert_eq!(fs::read_to_string(r.join("main.c")).unwrap(), "int x; // $1\\ä\n");
    assert_eq!(fs::read_to_string(r.join("crlf.c")).unwrap(), "$1\\ä\r\naXb*(c)\r\n");
    assert_eq!(fs::read(r.join("lat.c")).unwrap(), b"/* \xe4 */ $1\\\xe4\n");
    assert_eq!(fs::read(r.join("bin.dat")).unwrap(), b"a.b*(c)\0\x01");
    // Each file undoes on its own.
    let i = a.docs.iter().position(|dv| dv.doc.path == r.join("crlf.c")).expect("opened as tab");
    a.active = i;
    key(&mut a, KeyCode::Char('z'), M::CONTROL);
    assert_eq!(text(&a), "a.b*(c)\naXb*(c)\n");
}
