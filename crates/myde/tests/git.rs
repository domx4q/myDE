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

/// git is a separate package: without it these tests are skipped.
fn has_git() -> bool {
    let ok = Command::new("git").arg("--version").output().is_ok_and(|o| o.status.success());
    if !ok {
        eprintln!("git fehlt – Test übersprungen");
    }
    ok
}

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
        // A terminal sends Enter for a line break, never a Char('\n') key.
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
    if !has_git() {
        return;
    }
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
    if !has_git() {
        return;
    }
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
    if !has_git() {
        return;
    }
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
    if !has_git() {
        return;
    }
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
    if !has_git() {
        return;
    }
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
    if !has_git() {
        return;
    }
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
    if !has_git() {
        return;
    }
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
    if !has_git() {
        return;
    }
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
    if !has_git() {
        return;
    }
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
    if !has_git() {
        return;
    }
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
    // Rows scrolled into view far down the list have their colors too.
    for i in 0..30 {
        fs::write(r.join(format!("z{i:02}.c")), "").unwrap();
    }
    a.tree.tree.refresh();
    typing(&mut a, "y");
    a.save_all();
    wait(&mut a, "status of the new files", |a| a.git.files.contains_key(&r.join("z29.c")));
    a.tree.selected = a.tree.tree.rows.len() - 1;
    let b = draw(&mut a, 80, 12);
    let l = lines(&b);
    let y = l.iter().position(|row| row.contains("z29.c")).unwrap_or_else(|| panic!("{l:#?}"));
    let x = l[y].chars().position(|c| c == 'z').unwrap() as u16;
    assert_eq!(b[(x, y as u16)].fg, t.vcs_untracked, "{l:#?}");
}

#[test]
fn outside_a_repository_git_actions_say_so() {
    if !has_git() {
        return;
    }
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
    if !has_git() {
        return;
    }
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
fn a_repository_working_outside_the_project_gets_no_git() {
    if !has_git() {
        return;
    }
    // The project's own .git names the folder above as its working tree: status would list
    // (and commit take) files beside the project.
    let d = tmp("worktree");
    let r = repo(&d, &[("a.c", SRC)]);
    fs::write(d.join("geheim.txt"), "x").unwrap();
    git(&r, &["config", "core.worktree", d.to_str().unwrap()]);
    let mut a = app(&r.join("a.c"), &d);
    assert!(a.status().is_some_and(|s| s.starts_with("Git aus") && s.contains("außerhalb")), "{:?}", a.status());
    key(&mut a, KeyCode::Char('k'), M::CONTROL);
    assert!(matches!(a.overlay, Overlay::None));
    // A project inside a repository (the usual case) keeps its Git.
    git(&r, &["config", "--unset", "core.worktree"]);
    fs::create_dir(r.join("sub")).unwrap();
    fs::write(r.join("sub/b.c"), SRC).unwrap();
    git(&r, &["add", "sub/b.c"]);
    git(&r, &["commit", "-q", "-m", "sub"]);
    fs::write(r.join("sub/b.c"), "int changed;\n").unwrap();
    fs::write(r.join("sub/Makefile"), "").unwrap();
    let mut a = app(&r.join("sub/b.c"), &d);
    loaded(&mut a);
}

#[test]
fn a_huge_head_version_is_not_read_into_memory() {
    if !has_git() {
        return;
    }
    // 64 MB of zeros are 64 KB in the repository; the file itself is small again.
    let d = tmp("huge");
    let r = repo(&d, &[("a.c", SRC)]);
    fs::write(r.join("big.c"), vec![0u8; 64 << 20]).unwrap();
    git(&r, &["add", "big.c"]);
    git(&r, &["commit", "-q", "-m", "big"]);
    fs::write(r.join("big.c"), SRC).unwrap();
    let mut a = App::new(Options {
        files: vec![r.join("big.c"), r.join("a.c")],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    // Both HEAD texts come in one go; the big one stays out.
    let small = |a: &App| a.docs.iter().any(|dv| dv.doc.path.ends_with("a.c") && myde::git::base_of(dv).is_some());
    wait(&mut a, "HEAD text of a.c", small);
    let big = a.docs.iter().find(|dv| dv.doc.path.ends_with("big.c")).unwrap();
    assert_eq!(myde::git::base_of(big), None);
}

#[test]
fn opening_a_file_of_a_partial_clone_fetches_nothing() {
    if !has_git() {
        return;
    }
    let d = tmp("partial");
    let src = repo(&d, &[("a.c", SRC)]);
    git(&src, &["config", "uploadpack.allowFilter", "true"]);
    let url = format!("file://{}", src.display());
    let clone = d.join("clone");
    git(&d, &["clone", "-q", "--filter=blob:none", "--no-checkout", &url, clone.to_str().unwrap()]);
    fs::write(clone.join("a.c"), "int changed;\n").unwrap();
    let blob = git(&src, &["rev-parse", "HEAD:a.c"]);
    let present = || {
        Command::new("git")
            .args(["cat-file", "-e", blob.trim()])
            .current_dir(&clone)
            .env("GIT_NO_LAZY_FETCH", "1")
            .status()
            .unwrap()
            .success()
    };
    assert!(!present(), "the clone lacks the blob");
    let mut a = app(&clone.join("a.c"), &d);
    wait(&mut a, "status", |a| !a.git.branch.is_empty());
    for _ in 0..50 {
        a.tick(Instant::now());
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!present(), "myDE fetched from the remote the repository names");
}

#[test]
fn file_names_are_not_patterns() {
    if !has_git() {
        return;
    }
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

/// A hook script in `dir/hooks`, used through `core.hooksPath`.
fn hook(r: &Path, name: &str, body: &str) {
    use std::os::unix::fs::PermissionsExt;
    let dir = r.join(".git/myhooks");
    fs::create_dir_all(&dir).unwrap();
    let f = dir.join(name);
    fs::write(&f, format!("#!/bin/sh\n{body}\n")).unwrap();
    fs::set_permissions(&f, fs::Permissions::from_mode(0o755)).unwrap();
    git(r, &["config", "core.hooksPath", dir.to_str().unwrap()]);
}

#[test]
fn a_hook_that_leaves_a_process_behind_does_not_hold_the_commit() {
    if !has_git() {
        return;
    }
    let d = tmp("bghook");
    let r = repo(&d, &[("a.c", SRC)]);
    hook(&r, "post-commit", "sleep 6 &");
    fs::write(r.join("a.c"), "int x;\n").unwrap();
    let e = myde_core::git::parse_status(b"## main\0 M a.c\0").entries;
    let start = Instant::now();
    let m = myde::git::commit_files(&r, &e, "Hook", false).unwrap();
    assert!(m.starts_with("Commit "), "{m}");
    assert!(start.elapsed() < Duration::from_secs(4), "{:?}", start.elapsed());
}

#[test]
fn a_command_over_its_limit_leaves_no_index_lock() {
    if !has_git() {
        return;
    }
    let d = tmp("lock");
    let r = repo(&d, &[("a.c", SRC)]);
    hook(&r, "pre-commit", "sleep 30");
    fs::write(r.join("a.c"), "int x;\n").unwrap();
    let out = myde::git::git(&r, &["commit", "-qam", "x"], None, Duration::from_millis(500));
    assert!(out.is_err());
    assert!(!r.join(".git/index.lock").exists(), "git was killed without a chance to clean up");
    assert_eq!(git(&r, &["status", "--porcelain"]), " M a.c\n");
}

#[test]
fn hooks_see_glob_pathspecs_as_globs() {
    if !has_git() {
        return;
    }
    let d = tmp("hookglob");
    let r = repo(&d, &[("a.c", SRC)]);
    let seen = d.join("seen");
    hook(&r, "pre-commit", &format!("git ls-files -- '*.c' > {}", seen.display()));
    fs::write(r.join("a.c"), "int x;\n").unwrap();
    let e = myde_core::git::parse_status(b"## main\0 M a.c\0").entries;
    myde::git::commit_files(&r, &e, "Glob", false).unwrap();
    assert_eq!(fs::read_to_string(&seen).unwrap(), "a.c\n");
}

#[test]
fn settings_are_checked_again_after_a_checkout() {
    if !has_git() {
        return;
    }
    let d = tmp("recheck");
    let r = repo(&d, &[("a.c", SRC)]);
    let mut a = app(&r.join("a.c"), &d);
    loaded(&mut a);
    // The repository gains a hook through its settings while myDE runs.
    git(&r, &["checkout", "-q", "-b", "other"]);
    fs::write(r.join("a.c"), "int y;\n").unwrap();
    // Set last: git's own commands here would run it too.
    let marker = d.join("ran");
    git(&r, &["config", "core.fsmonitor", &format!("touch {}", marker.display())]);
    std::thread::sleep(Duration::from_millis(50));
    wait(&mut a, "settings check", |a| a.status().is_some_and(|s| s.starts_with("Git aus")));
    for _ in 0..30 {
        a.tick(Instant::now());
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!marker.exists(), "status ran the new fsmonitor");
    assert!(a.git.branch.is_empty() && a.git.files.is_empty());
}

#[test]
fn amend_without_files_keeps_staged_changes_out_and_keeps_the_body() {
    if !has_git() {
        return;
    }
    let d = tmp("amendonly");
    let r = repo(&d, &[("a.c", SRC), ("b.c", SRC)]);
    git(&r, &["commit", "-q", "--amend", "-m", "Titel\n\nWichtiger Absatz."]);
    fs::write(r.join("b.c"), "int staged;\n").unwrap();
    git(&r, &["add", "b.c"]);
    let mut a = app(&r.join("a.c"), &d);
    loaded(&mut a);
    key(&mut a, KeyCode::Char('k'), M::CONTROL);
    // b.c is listed and ticked; untick it, amend with nothing.
    key(&mut a, KeyCode::Tab, M::NONE);
    key(&mut a, KeyCode::Char(' '), M::NONE);
    key(&mut a, KeyCode::Tab, M::NONE);
    key(&mut a, KeyCode::Char('m'), M::ALT);
    typing(&mut a, " neu");
    key(&mut a, KeyCode::Enter, M::NONE);
    wait(&mut a, "amend", |a| a.status().is_some_and(|s| s.contains(':')));
    assert_eq!(git(&r, &["log", "--format=%B", "-1"]), "Titel neu\n\nWichtiger Absatz.\n\n");
    assert_eq!(git(&r, &["status", "--porcelain"]), "M  b.c\n", "b.c stays staged, not committed");
}

#[test]
fn ctrl_k_stops_when_a_file_cannot_be_saved() {
    if !has_git() {
        return;
    }
    let d = tmp("nosave");
    let r = repo(&d, &[("a.c", SRC)]);
    let mut a = app(&r.join("a.c"), &d);
    loaded(&mut a);
    typing(&mut a, "x");
    // Changed outside while the buffer has edits: saving asks first.
    std::thread::sleep(Duration::from_millis(20));
    fs::write(r.join("a.c"), "int extern_;\n").unwrap();
    key(&mut a, KeyCode::Char('k'), M::CONTROL);
    assert!(matches!(a.overlay, Overlay::ExternalChange(_)), "the conflict question stays");
}

#[test]
fn the_preview_does_not_follow_links_into_devices() {
    if !has_git() {
        return;
    }
    let d = tmp("link");
    let r = repo(&d, &[("a.c", SRC)]);
    std::os::unix::fs::symlink("/dev/zero", r.join("zero")).unwrap();
    let mut a = app(&r.join("a.c"), &d);
    loaded(&mut a);
    key(&mut a, KeyCode::Char('k'), M::CONTROL);
    let Overlay::Commit(c) = &a.overlay else { panic!() };
    assert_eq!(c.files[0].entry.path, "zero");
    assert!(c.note.as_deref().is_some_and(|n| n.contains("/dev/zero")), "{:?}", c.note);
}

#[test]
fn a_failed_commit_keeps_the_message() {
    if !has_git() {
        return;
    }
    let d = tmp("failmsg");
    let r = repo(&d, &[("a.c", SRC)]);
    hook(&r, "pre-commit", "exit 1");
    let mut a = app(&r.join("a.c"), &d);
    loaded(&mut a);
    typing(&mut a, "x");
    key(&mut a, KeyCode::Char('k'), M::CONTROL);
    typing(&mut a, "Bleibt");
    key(&mut a, KeyCode::Enter, M::NONE);
    wait(&mut a, "failed commit", |a| a.status().is_some_and(|s| s.starts_with("Commit fehlgeschlagen")));
    key(&mut a, KeyCode::Char('k'), M::CONTROL);
    let Overlay::Commit(c) = &a.overlay else { panic!() };
    assert_eq!(c.message.text, "Bleibt");
}

#[test]
fn a_resolved_merge_is_committed_as_a_merge_commit() {
    if !has_git() {
        return;
    }
    let d = tmp("merge");
    let r = repo(&d, &[("a.c", SRC), ("b.c", SRC)]);
    git(&r, &["checkout", "-q", "-b", "other"]);
    fs::write(r.join("a.c"), "int x;\nint b;\nint c;\nint d;\n").unwrap();
    fs::write(r.join("neu.c"), "int neu;\n").unwrap();
    git(&r, &["add", "."]);
    git(&r, &["commit", "-q", "-m", "Other"]);
    git(&r, &["checkout", "-q", "main"]);
    fs::write(r.join("a.c"), "int y;\nint b;\nint c;\nint d;\n").unwrap();
    git(&r, &["commit", "-q", "-am", "Main"]);
    let out = Command::new("git").args(["merge", "-q", "other"]).current_dir(&r).output().unwrap();
    assert!(!out.status.success(), "a conflict");
    // Resolved by hand; b.c has an unrelated change that stays out.
    fs::write(r.join("a.c"), "int xy;\nint b;\nint c;\nint d;\n").unwrap();
    fs::write(r.join("b.c"), "int changed;\n").unwrap();
    let mut a = app(&r.join("a.c"), &d);
    loaded(&mut a);
    key(&mut a, KeyCode::Char('k'), M::CONTROL);
    let ticked: Vec<String> = commit_files(&a).into_iter().filter(|f| f.1).map(|f| f.0).collect();
    assert!(ticked.contains(&"a.c".to_string()), "{ticked:?}");
    // Untick b.c.
    key(&mut a, KeyCode::Tab, M::NONE);
    for (path, on) in commit_files(&a) {
        if path == "b.c" && on {
            key(&mut a, KeyCode::Char(' '), M::NONE);
        }
        key(&mut a, KeyCode::Down, M::NONE);
    }
    key(&mut a, KeyCode::Tab, M::NONE);
    typing(&mut a, "Zusammengeführt");
    key(&mut a, KeyCode::Enter, M::NONE);
    wait(&mut a, "merge commit", |a| a.status().is_some_and(|s| s.starts_with("Commit") && s != "Commit …"));
    assert!(a.status().unwrap().ends_with(": Zusammengeführt"), "{:?}", a.status());
    let parents = git(&r, &["rev-list", "--parents", "-n", "1", "HEAD"]);
    assert_eq!(parents.split_whitespace().count(), 3, "two parents: {parents}");
    assert_eq!(git(&r, &["log", "-1", "--format=%s"]), "Zusammengeführt\n");
    assert_eq!(git(&r, &["show", "HEAD:a.c"]), "int xy;\nint b;\nint c;\nint d;\n");
    assert_eq!(git(&r, &["show", "HEAD:neu.c"]), "int neu;\n");
    assert_eq!(git(&r, &["status", "--porcelain"]), " M b.c\n");
}
