//! Git (Spec 11.5) in throwaway repositories: change signs, rollback, commit, amend, push,
//! annotate, diff, colors.
#![cfg(feature = "git")]

use myde::app::{App, Options};
use myde::overlay::Overlay;
use myde_tui::theme::Theme;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers as M, MouseButton, MouseEvent, MouseEventKind};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-git-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(d.join("config")).unwrap();
    fs::create_dir_all(d.join("repo")).unwrap();
    fs::write(d.join("config/config.toml"), "[lsp]\ncommand = []\n").unwrap();
    d
}

/// `git args` in `dir`; panics on failure, returns stdout.
fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git").args(args).current_dir(dir).output().unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// A repository with `files` committed as "First".
fn repo(d: &Path, files: &[(&str, &str)]) -> PathBuf {
    let r = d.join("repo");
    git(&r, &["init", "-q", "-b", "main"]);
    for (k, v) in [
        ("user.name", "Ann Tester"),
        ("user.email", "ann@example.org"),
        ("commit.gpgsign", "false"),
        ("core.hooksPath", "/dev/null"),
    ] {
        git(&r, &["config", k, v]);
    }
    for (f, text) in files {
        fs::write(r.join(f), text).unwrap();
    }
    git(&r, &["add", "."]);
    git(&r, &["commit", "-q", "-m", "First"]);
    r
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
        key(a, KeyCode::Char(c), M::NONE);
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

/// Ticks until `done` (background git work), at most 10 s.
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

const SRC: &str = "int a;\nint b;\nint c;\nint d;\n";

#[test]
fn change_signs_follow_edits_and_rollback_restores_head() {
    let d = tmp("signs");
    let r = repo(&d, &[("a.c", SRC)]);
    let mut a = app(&r.join("a.c"), &d);
    loaded(&mut a);
    let t = Theme::darcula();
    // Line 2 changed, a new line after line 3, line 4 removed below.
    key(&mut a, KeyCode::Down, M::NONE);
    key(&mut a, KeyCode::End, M::NONE);
    typing(&mut a, " // x");
    key(&mut a, KeyCode::Down, M::NONE);
    key(&mut a, KeyCode::End, M::NONE);
    key(&mut a, KeyCode::Enter, M::NONE);
    typing(&mut a, "int n;");
    assert_eq!(a.active_doc().unwrap().doc.rope().to_string(), "int a;\nint b; // x\nint c;\nint n;\nint d;\n");
    let b = draw(&mut a, 40, 10);
    let l = lines(&b);
    // Gutter: breakpoint column, number, sign column.
    let sign = |row: usize| (l[row].chars().nth(2).unwrap(), b[(2, row as u16)].fg);
    assert_eq!(sign(1).0, ' ', "{l:#?}");
    assert_eq!(sign(2), ('▍', t.vcs_modified), "{l:#?}");
    assert_eq!(sign(4), ('▍', t.vcs_added), "{l:#?}");
    assert!(l.last().unwrap().contains("Git: main"), "{l:#?}");
    // Next/previous change.
    key(&mut a, KeyCode::Home, M::CONTROL);
    key(&mut a, KeyCode::Down, M::CONTROL | M::ALT | M::SHIFT);
    assert_eq!(caret_line(&a), 1);
    key(&mut a, KeyCode::Down, M::CONTROL | M::ALT | M::SHIFT);
    assert_eq!(caret_line(&a), 3);
    key(&mut a, KeyCode::Up, M::CONTROL | M::ALT | M::SHIFT);
    assert_eq!(caret_line(&a), 1);
    // Ctrl+Alt+Z on line 2: only that block goes back; Ctrl+Z brings the change back.
    key(&mut a, KeyCode::Char('z'), M::CONTROL | M::ALT);
    assert_eq!(a.active_doc().unwrap().doc.rope().to_string(), "int a;\nint b;\nint c;\nint n;\nint d;\n");
    key(&mut a, KeyCode::Char('z'), M::CONTROL);
    assert_eq!(a.active_doc().unwrap().doc.rope().to_string(), "int a;\nint b; // x\nint c;\nint n;\nint d;\n");
    // Removing the last old line next to the new one: both form one changed block.
    key(&mut a, KeyCode::End, M::CONTROL);
    key(&mut a, KeyCode::Up, M::NONE);
    key(&mut a, KeyCode::Char('y'), M::CONTROL);
    let b = draw(&mut a, 40, 10);
    let l = lines(&b);
    let row = l.iter().position(|x| x.contains("int n;")).unwrap();
    assert_eq!((l[row].chars().nth(2), b[(2, row as u16)].fg), (Some('▍'), t.vcs_modified), "{l:#?}");
}

fn caret_line(a: &App) -> usize {
    let d = &a.active_doc().unwrap().doc;
    d.rope().char_to_line(d.sels().primary().head)
}

#[test]
fn removed_lines_are_marked_and_rolled_back() {
    let d = tmp("removed");
    let r = repo(&d, &[("a.c", SRC)]);
    let mut a = app(&r.join("a.c"), &d);
    loaded(&mut a);
    key(&mut a, KeyCode::Down, M::NONE);
    key(&mut a, KeyCode::Char('y'), M::CONTROL);
    assert_eq!(a.active_doc().unwrap().doc.rope().to_string(), "int a;\nint c;\nint d;\n");
    let b = draw(&mut a, 40, 10);
    let l = lines(&b);
    assert_eq!(l[1].chars().nth(2), Some('▁'), "under line 1 (row 0 is the tab bar): {l:#?}");
    assert_eq!(b[(2, 1)].fg, Theme::darcula().vcs_deleted);
    key(&mut a, KeyCode::Up, M::NONE);
    key(&mut a, KeyCode::Char('z'), M::CONTROL | M::ALT);
    assert_eq!(a.active_doc().unwrap().doc.rope().to_string(), SRC);
}

/// Opens the commit dialog and returns the files as (path, ticked).
fn commit_files(a: &App) -> Vec<(String, bool)> {
    let Overlay::Commit(c) = &a.overlay else { panic!("no commit dialog") };
    c.files.iter().map(|f| (f.entry.path.clone(), f.on)).collect()
}

#[test]
fn commit_takes_only_the_ticked_files() {
    let d = tmp("commit");
    let r = repo(&d, &[("a.c", SRC), ("b.c", SRC)]);
    fs::write(r.join("b.c"), "int changed;\n").unwrap();
    fs::write(r.join("neu.c"), "int neu;\n").unwrap();
    let mut a = app(&r.join("a.c"), &d);
    loaded(&mut a);
    typing(&mut a, "// edit\n");
    key(&mut a, KeyCode::Char('k'), M::CONTROL);
    // Saved first: a.c shows up although its edit was only in the buffer.
    let files = commit_files(&a);
    assert_eq!(files, vec![("a.c".into(), true), ("b.c".into(), true), ("neu.c".into(), false)]);
    let s = lines(&draw(&mut a, 100, 30)).join("\n");
    assert!(s.contains("[x] M a.c") && s.contains("[ ] ? neu.c"), "{s}");
    assert!(s.contains("+ // edit"), "diff preview of a.c: {s}");
    // Tab to the list, untick b.c, tick neu.c.
    key(&mut a, KeyCode::Tab, M::NONE);
    key(&mut a, KeyCode::Down, M::NONE);
    key(&mut a, KeyCode::Char(' '), M::NONE);
    key(&mut a, KeyCode::Down, M::NONE);
    key(&mut a, KeyCode::Char(' '), M::NONE);
    assert_eq!(commit_files(&a), vec![("a.c".into(), true), ("b.c".into(), false), ("neu.c".into(), true)]);
    // Empty message: refused.
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(a.status(), Some("Commit-Nachricht fehlt"));
    key(&mut a, KeyCode::Tab, M::NONE);
    typing(&mut a, "Zweiter Stand");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(matches!(a.overlay, Overlay::None));
    wait(&mut a, "commit", |a| a.status().is_some_and(|s| s.starts_with("Commit ") && s.contains(':')));
    assert!(a.status().unwrap().ends_with(": Zweiter Stand"), "{:?}", a.status());
    assert_eq!(git(&r, &["log", "--format=%s"]), "Zweiter Stand\nFirst\n");
    assert_eq!(git(&r, &["show", "--name-only", "--format=", "HEAD"]), "a.c\nneu.c\n");
    assert_eq!(git(&r, &["status", "--porcelain"]), " M b.c\n");
    // The signs are gone once HEAD has the edit.
    wait(&mut a, "new HEAD text", |a| {
        a.active_doc().is_some_and(|d| myde::git::base_of(d).is_some_and(|b| b.starts_with("// edit")))
    });
    let l = lines(&draw(&mut a, 40, 10));
    assert!(l.iter().skip(1).take(5).all(|x| x.chars().nth(2) == Some(' ')), "{l:#?}");
}

#[test]
fn amend_starts_with_the_last_message_and_replaces_the_commit() {
    let d = tmp("amend");
    let r = repo(&d, &[("a.c", SRC)]);
    let mut a = app(&r.join("a.c"), &d);
    loaded(&mut a);
    typing(&mut a, "// more\n");
    key(&mut a, KeyCode::Char('k'), M::CONTROL);
    key(&mut a, KeyCode::Char('m'), M::ALT);
    let Overlay::Commit(c) = &a.overlay else { panic!() };
    assert!(c.amend);
    assert_eq!(c.message.text, "First");
    typing(&mut a, " erweitert");
    key(&mut a, KeyCode::Enter, M::NONE);
    wait(&mut a, "amend", |a| a.status().is_some_and(|s| s.contains("First erweitert")));
    assert_eq!(git(&r, &["log", "--format=%s"]), "First erweitert\n");
    assert!(git(&r, &["show", "HEAD:a.c"]).starts_with("// more\n"));
}

#[test]
fn esc_keeps_the_message_for_the_next_time() {
    let d = tmp("keep");
    let r = repo(&d, &[("a.c", SRC)]);
    let mut a = app(&r.join("a.c"), &d);
    loaded(&mut a);
    key(&mut a, KeyCode::Char('k'), M::CONTROL);
    typing(&mut a, "Halb fertig");
    key(&mut a, KeyCode::Esc, M::NONE);
    assert!(matches!(a.overlay, Overlay::None));
    key(&mut a, KeyCode::Char('k'), M::CONTROL);
    let Overlay::Commit(c) = &a.overlay else { panic!() };
    assert_eq!(c.message.text, "Halb fertig");
    assert!(c.files.is_empty());
}

#[test]
fn push_sets_the_upstream_and_reports() {
    let d = tmp("push");
    let r = repo(&d, &[("a.c", SRC)]);
    let bare = d.join("remote.git");
    git(&d, &["init", "-q", "--bare", "remote.git"]);
    git(&r, &["remote", "add", "origin", bare.to_str().unwrap()]);
    let mut a = app(&r.join("a.c"), &d);
    loaded(&mut a);
    key(&mut a, KeyCode::Char('k'), M::CONTROL | M::SHIFT);
    wait(&mut a, "push", |a| a.status().is_some_and(|s| s.starts_with("Push ") && !s.ends_with('…')));
    assert_eq!(a.status(), Some("Push erfolgreich"));
    assert_eq!(git(&bare, &["log", "--format=%s", "main"]), "First\n");
    assert_eq!(git(&r, &["rev-parse", "--abbrev-ref", "@{u}"]), "origin/main\n");
    // Commit and push in one go (Ctrl+Alt+K in the dialog).
    typing(&mut a, "// p\n");
    key(&mut a, KeyCode::Char('k'), M::CONTROL);
    typing(&mut a, "Mit Push");
    key(&mut a, KeyCode::Char('k'), M::CONTROL | M::ALT);
    wait(&mut a, "commit and push", |a| a.status().is_some_and(|s| s.contains("Push erfolgreich")));
    assert_eq!(git(&bare, &["log", "--format=%s", "main"]), "Mit Push\nFirst\n");
}

#[test]
fn push_without_a_remote_says_why() {
    let d = tmp("noremote");
    let r = repo(&d, &[("a.c", SRC)]);
    let mut a = app(&r.join("a.c"), &d);
    loaded(&mut a);
    key(&mut a, KeyCode::Char('k'), M::CONTROL | M::SHIFT);
    wait(&mut a, "push", |a| a.status().is_some_and(|s| s.starts_with("Push:")));
    assert!(a.status().unwrap().contains("origin"), "{:?}", a.status());
}

#[test]
fn annotate_shows_date_and_author_and_a_click_shows_the_commit() {
    let d = tmp("annotate");
    let r = repo(&d, &[("a.c", SRC)]);
    let mut a = app(&r.join("a.c"), &d);
    loaded(&mut a);
    typing(&mut a, "int neu;\n");
    assert!(myde::actions::dispatch(&mut a, "Annotate"));
    let today = git(&r, &["log", "-1", "--format=%ad", "--date=format:%Y-%m-%d"]);
    let l = lines(&draw(&mut a, 60, 10));
    // Row 0 is the tab bar.
    assert!(l[1].starts_with("               "), "the new line has no annotation: {l:#?}");
    assert!(l[2].starts_with(&format!("{} Ann", today.trim())), "{l:#?}");
    assert!(l[2].contains("int a;"), "{l:#?}");
    // Edits move the annotations with their lines.
    key(&mut a, KeyCode::Home, M::CONTROL);
    key(&mut a, KeyCode::Enter, M::NONE);
    let l = lines(&draw(&mut a, 60, 10));
    assert!(l[3].starts_with(&format!("{} Ann", today.trim())) && l[3].contains("int a;"), "{l:#?}");
    a.handle_event(Event::Mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: 2,
        row: 3,
        modifiers: M::NONE,
    }));
    let Overlay::Message(m) = &a.overlay else { panic!("no commit shown: {:?}", a.status()) };
    assert!(m.contains("Ann Tester") && m.contains("First"), "{m}");
    key(&mut a, KeyCode::Esc, M::NONE);
    assert!(myde::actions::dispatch(&mut a, "Annotate"));
    let l = lines(&draw(&mut a, 60, 10));
    assert!(l[3].starts_with(" 3 "), "annotations closed: {l:#?}");
}

#[test]
fn full_diff_of_the_file_and_from_the_commit_dialog() {
    let d = tmp("diff");
    let r = repo(&d, &[("a.c", SRC)]);
    let mut a = app(&r.join("a.c"), &d);
    loaded(&mut a);
    key(&mut a, KeyCode::Down, M::NONE);
    typing(&mut a, "x");
    assert!(myde::actions::dispatch(&mut a, "Vcs.ShowDiff"));
    let s = lines(&draw(&mut a, 60, 12)).join("\n");
    assert!(s.contains("Diff: a.c") && s.contains("- int b;") && s.contains("+ xint b;"), "{s}");
    key(&mut a, KeyCode::Esc, M::NONE);
    assert!(matches!(a.overlay, Overlay::None));
    key(&mut a, KeyCode::Char('k'), M::CONTROL);
    key(&mut a, KeyCode::Char('d'), M::CONTROL);
    assert!(matches!(a.overlay, Overlay::Diff(_)));
    key(&mut a, KeyCode::Esc, M::NONE);
    assert!(matches!(a.overlay, Overlay::Commit(_)), "back to the dialog");
}

#[test]
fn tree_and_tabs_take_git_colors() {
    let d = tmp("colors");
    let r = repo(&d, &[("a.c", SRC)]);
    fs::create_dir_all(r.join("src")).unwrap();
    fs::write(r.join("src/neu.c"), "int n;\n").unwrap();
    let mut a = app(&r.join("a.c"), &d);
    loaded(&mut a);
    typing(&mut a, "x");
    a.save_all();
    wait(&mut a, "status after save", |a| a.git.files.contains_key(&r.join("a.c")));
    a.tree.open = true;
    let t = Theme::darcula();
    let b = draw(&mut a, 80, 12);
    let l = lines(&b);
    // (column, row) of `name` in rows `from..`, left of column `before`.
    let find = |name: &str, from: usize, before: usize| {
        (from..l.len())
            .find_map(|y| {
                let row: Vec<char> = l[y].chars().collect();
                let n: Vec<char> = name.chars().collect();
                (0..row.len().saturating_sub(n.len()))
                    .find(|&x| row[x..x + n.len()] == n[..] && (x < before) == (before > 0))
                    .map(|x| (x as u16, y as u16))
            })
            .unwrap_or_else(|| panic!("{name}: {l:#?}"))
    };
    // The left column is a third of the width (at most 30).
    let tree_w = 80 / 3;
    assert_eq!(b[find("src", 1, tree_w)].fg, t.vcs_untracked, "{l:#?}");
    assert_eq!(b[find("a.c", 1, tree_w)].fg, t.vcs_modified, "{l:#?}");
    let (x, y) = find("a.c", 0, 0);
    assert_eq!(y, 0, "the tab: {l:#?}");
    assert_eq!(b[(x, y)].fg, t.vcs_modified, "{l:#?}");
}

#[test]
fn outside_a_repository_git_actions_say_so() {
    let d = tmp("none");
    fs::write(d.join("repo/a.c"), SRC).unwrap();
    let mut a = app(&d.join("repo/a.c"), &d);
    key(&mut a, KeyCode::Char('k'), M::CONTROL);
    assert_eq!(a.status(), Some("Kein Git-Repository"));
    assert!(matches!(a.overlay, Overlay::None));
    let l = lines(&draw(&mut a, 40, 6));
    assert!(!l.last().unwrap().contains("Git:"));
}

#[test]
fn a_repository_whose_settings_start_programs_gets_no_git() {
    let d = tmp("unsafe");
    let r = repo(&d, &[("a.c", SRC)]);
    let marker = d.join("ran");
    git(&r, &["config", "core.fsmonitor", &format!("touch {}", marker.display())]);
    fs::write(r.join("a.c"), "int changed;\n").unwrap();
    let mut a = app(&r.join("a.c"), &d);
    assert!(a.status().is_some_and(|s| s.starts_with("Git aus") && s.contains("core.fsmonitor")), "{:?}", a.status());
    for _ in 0..30 {
        a.tick(Instant::now());
        std::thread::sleep(Duration::from_millis(10));
    }
    key(&mut a, KeyCode::Char('k'), M::CONTROL);
    assert!(matches!(a.overlay, Overlay::None));
    assert!(a.status().is_some_and(|s| s.starts_with("Git aus")), "{:?}", a.status());
    assert!(!marker.exists(), "git status ran the repository's fsmonitor");
    // The same repository with git's own monitor is fine.
    git(&r, &["config", "core.fsmonitor", "false"]);
    let mut a = app(&r.join("a.c"), &d);
    loaded(&mut a);
}

#[test]
fn file_names_are_not_patterns() {
    let d = tmp("literal");
    let r = repo(&d, &[("a.c", SRC), ("b.c", SRC)]);
    fs::write(r.join("a.c"), "int a2;\n").unwrap();
    fs::write(r.join("*.c"), "int star;\n").unwrap();
    let mut a = app(&r.join("b.c"), &d);
    loaded(&mut a);
    key(&mut a, KeyCode::Char('k'), M::CONTROL);
    assert_eq!(commit_files(&a), vec![("a.c".into(), true), ("*.c".into(), false)]);
    // Only the file named `*.c`.
    key(&mut a, KeyCode::Tab, M::NONE);
    key(&mut a, KeyCode::Char(' '), M::NONE);
    key(&mut a, KeyCode::Down, M::NONE);
    key(&mut a, KeyCode::Char(' '), M::NONE);
    key(&mut a, KeyCode::Tab, M::NONE);
    typing(&mut a, "Stern");
    key(&mut a, KeyCode::Enter, M::NONE);
    wait(&mut a, "commit", |a| a.status().is_some_and(|s| s.contains("Stern") || s.contains("fehl")));
    assert_eq!(git(&r, &["show", "--name-only", "--format=", "HEAD"]), "*.c\n", "{:?}", a.status());
    assert_eq!(git(&r, &["status", "--porcelain"]), " M a.c\n");
}
