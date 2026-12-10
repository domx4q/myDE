//! QA round 2, Git: merges with deleted and renamed files, `git rm --cached`, amend messages,
//! error texts of a German git, foreign environments, quitting during a commit.
#![cfg(feature = "git")]

use myde::app::{App, Options};
use myde::overlay::Overlay;
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers as M};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

/// git is a separate package: without it these tests are skipped.
fn has_git() -> bool {
    let ok = Command::new("git").arg("--version").output().is_ok_and(|o| o.status.success());
    if !ok {
        eprintln!("SKIP: git not installed");
    }
    ok
}

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("myde-qa2-git-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(d.join("repo")).unwrap();
    fs::canonicalize(d).unwrap()
}

/// `git args` in `dir`: success and stdout.
fn try_git(dir: &Path, args: &[&str]) -> (bool, String) {
    let out = Command::new("git").args(args).current_dir(dir).output().unwrap();
    (out.status.success(), String::from_utf8_lossy(&out.stdout).into_owned())
}

fn git(dir: &Path, args: &[&str]) -> String {
    let (ok, out) = try_git(dir, args);
    assert!(ok, "git {args:?}");
    out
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

/// A hook script used through `core.hooksPath`.
fn hook(r: &Path, name: &str, body: &str) {
    let h = r.parent().unwrap().join("hooks");
    fs::create_dir_all(&h).unwrap();
    fs::write(h.join(name), format!("#!/bin/sh\n{body}\n")).unwrap();
    fs::set_permissions(h.join(name), fs::Permissions::from_mode(0o755)).unwrap();
    git(r, &["config", "core.hooksPath", h.to_str().unwrap()]);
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
    s.chars().for_each(|c| key(a, KeyCode::Char(c), M::NONE));
}

fn wait(a: &mut App, what: &str, done: impl Fn(&App) -> bool) {
    let start = Instant::now();
    loop {
        a.tick(Instant::now());
        if done(a) {
            return;
        }
        assert!(start.elapsed() < Duration::from_secs(20), "waiting for {what}: {:?}", a.status());
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn loaded(a: &mut App) {
    wait(a, "HEAD text", |a| a.active_doc().is_some_and(|d| myde::git::base_of(d).is_some()));
    wait(a, "status", |a| !a.git.branch.is_empty());
}

fn commit_dialog(a: &App) -> &myde::git::CommitState {
    let Overlay::Commit(c) = &a.overlay else { panic!("no commit dialog: {:?}", a.status()) };
    c
}

/// Enter in the commit dialog; the result from the status bar.
fn commit(a: &mut App) -> String {
    key(a, KeyCode::Enter, M::NONE);
    wait(a, "commit", |a| a.status().is_some_and(|s| s != "Commit …"));
    a.status().unwrap().to_string()
}

const SRC: &str = "int a;\nint b;\nint c;\nint d;\n";

#[test]
fn a_merge_that_deletes_and_renames_files_is_committed() {
    if !has_git() {
        return;
    }
    let d = tmp("merge-del");
    let long = "int eins;\nint zwei;\nint drei;\nint vier;\nint fuenf;\n";
    let r = repo(&d, &[("a.c", SRC), ("weg.c", "void weg(void);\n"), ("alt.c", long)]);
    git(&r, &["checkout", "-q", "-b", "other"]);
    git(&r, &["rm", "-q", "weg.c"]);
    git(&r, &["mv", "alt.c", "neu.c"]);
    fs::write(r.join("a.c"), "int x;\n").unwrap();
    git(&r, &["commit", "-q", "-am", "Other"]);
    git(&r, &["checkout", "-q", "main"]);
    fs::write(r.join("a.c"), "int y;\n").unwrap();
    git(&r, &["commit", "-q", "-am", "Main"]);
    assert!(!try_git(&r, &["merge", "-q", "other"]).0, "a conflict");
    fs::write(r.join("a.c"), "int xy;\n").unwrap();
    let mut a = app(&r.join("a.c"), &d);
    loaded(&mut a);
    key(&mut a, KeyCode::Char('k'), M::CONTROL);
    typing(&mut a, "Zusammen");
    let s = commit(&mut a);
    assert!(s.ends_with(": Zusammen"), "{s}");
    assert_eq!(git(&r, &["ls-tree", "--name-only", "HEAD"]), "a.c\nneu.c\n");
    assert_eq!(git(&r, &["rev-list", "--parents", "-n", "1", "HEAD"]).split_whitespace().count(), 3);
    assert_eq!(git(&r, &["status", "--porcelain"]), "");
}

#[test]
fn a_merge_without_changes_against_head_can_be_concluded() {
    if !has_git() {
        return;
    }
    let d = tmp("merge-ours");
    let r = repo(&d, &[("a.c", SRC)]);
    git(&r, &["checkout", "-q", "-b", "other"]);
    fs::write(r.join("a.c"), "int x;\n").unwrap();
    git(&r, &["commit", "-q", "-am", "Other"]);
    git(&r, &["checkout", "-q", "main"]);
    fs::write(r.join("a.c"), "int y;\n").unwrap();
    git(&r, &["commit", "-q", "-am", "Main"]);
    assert!(!try_git(&r, &["merge", "-q", "other"]).0, "a conflict");
    // Resolved to our side: nothing differs from HEAD, the merge is still open.
    git(&r, &["checkout", "-q", "--ours", "a.c"]);
    git(&r, &["add", "a.c"]);
    let mut a = app(&r.join("a.c"), &d);
    loaded(&mut a);
    key(&mut a, KeyCode::Char('k'), M::CONTROL);
    assert!(commit_dialog(&a).files.is_empty());
    typing(&mut a, "Unsere");
    let s = commit(&mut a);
    assert!(s.ends_with(": Unsere"), "{s}");
    assert_eq!(git(&r, &["rev-list", "--parents", "-n", "1", "HEAD"]).split_whitespace().count(), 3);
}

#[test]
fn a_file_taken_out_of_git_but_kept_on_disk_is_committed_as_removed() {
    if !has_git() {
        return;
    }
    let d = tmp("rm-cached");
    let r = repo(&d, &[("a.c", SRC), ("a.out", "binary\n"), ("b.c", SRC)]);
    git(&r, &["rm", "-q", "--cached", "a.out"]);
    fs::write(r.join(".git/info/exclude"), "a.out\n").unwrap();
    fs::write(r.join("a.c"), "int neu;\n").unwrap();
    // Already staged and unticked below: it would be committed along, so myDE names it first.
    fs::write(r.join("b.c"), "int b2;\n").unwrap();
    git(&r, &["add", "b.c"]);
    let mut a = app(&r.join("a.c"), &d);
    loaded(&mut a);
    key(&mut a, KeyCode::Char('k'), M::CONTROL);
    key(&mut a, KeyCode::Tab, M::NONE);
    while commit_dialog(&a).files[commit_dialog(&a).selected].entry.path != "b.c" {
        key(&mut a, KeyCode::Down, M::NONE);
    }
    key(&mut a, KeyCode::Char(' '), M::NONE);
    key(&mut a, KeyCode::Tab, M::NONE);
    typing(&mut a, "Programm raus");
    let s = commit(&mut a);
    assert!(s.starts_with("Commit fehlgeschlagen") && s.contains("a.out") && s.contains("b.c"), "{s}");
    assert_eq!(git(&r, &["log", "--format=%s"]), "First\n");
    // With every staged file ticked (as offered) the removal is committed.
    key(&mut a, KeyCode::Char('k'), M::CONTROL);
    let s = commit(&mut a);
    assert!(s.ends_with(": Programm raus"), "{s}");
    assert_eq!(git(&r, &["ls-tree", "--name-only", "HEAD"]), "a.c\nb.c\n");
    assert_eq!(git(&r, &["show", "HEAD:a.c"]), "int neu;\n");
    assert_eq!(git(&r, &["status", "--porcelain"]), "");
    assert_eq!(fs::read_to_string(r.join("a.out")).unwrap(), "binary\n", "the file stays");
}

fn amend_repo(d: &Path) -> PathBuf {
    let r = repo(d, &[("a.c", SRC)]);
    git(&r, &["commit", "-q", "--amend", "-m", "Betreff", "-m", "Langer Text\nzweite Zeile"]);
    r
}

#[test]
fn amend_switched_off_and_on_keeps_the_body_of_the_commit() {
    if !has_git() {
        return;
    }
    let d = tmp("amend-toggle");
    let r = amend_repo(&d);
    let mut a = app(&r.join("a.c"), &d);
    loaded(&mut a);
    key(&mut a, KeyCode::Char('k'), M::CONTROL);
    key(&mut a, KeyCode::Char('m'), M::ALT);
    assert_eq!(commit_dialog(&a).message.text, "Betreff");
    key(&mut a, KeyCode::Char('m'), M::ALT);
    assert_eq!(commit_dialog(&a).message.text, "", "the old message belongs to the amend only");
    key(&mut a, KeyCode::Char('m'), M::ALT);
    commit(&mut a);
    assert_eq!(git(&r, &["log", "-1", "--format=%B"]).trim(), "Betreff\n\nLanger Text\nzweite Zeile");
}

#[test]
fn an_amend_refused_by_a_hook_keeps_the_body_at_the_next_try() {
    if !has_git() {
        return;
    }
    let d = tmp("amend-hook");
    let r = amend_repo(&d);
    hook(&r, "pre-commit", "echo nein >&2; exit 1");
    let mut a = app(&r.join("a.c"), &d);
    loaded(&mut a);
    key(&mut a, KeyCode::Char('k'), M::CONTROL);
    key(&mut a, KeyCode::Char('m'), M::ALT);
    assert!(commit(&mut a).contains("nein"));
    git(&r, &["config", "core.hooksPath", "/dev/null"]);
    key(&mut a, KeyCode::Char('k'), M::CONTROL);
    key(&mut a, KeyCode::Char('m'), M::ALT);
    let s = commit(&mut a);
    assert!(s.ends_with(": Betreff"), "{s}");
    assert_eq!(git(&r, &["log", "-1", "--format=%B"]).trim(), "Betreff\n\nLanger Text\nzweite Zeile");
}

#[test]
fn esc_after_amend_does_not_offer_the_old_message_for_a_new_commit() {
    if !has_git() {
        return;
    }
    let d = tmp("amend-esc");
    let r = amend_repo(&d);
    let mut a = app(&r.join("a.c"), &d);
    loaded(&mut a);
    key(&mut a, KeyCode::Char('k'), M::CONTROL);
    key(&mut a, KeyCode::Char('m'), M::ALT);
    key(&mut a, KeyCode::Esc, M::NONE);
    key(&mut a, KeyCode::Char('k'), M::CONTROL);
    assert_eq!(commit_dialog(&a).message.text, "");
}

#[test]
fn quitting_during_a_commit_asks_first() {
    if !has_git() {
        return;
    }
    let d = tmp("quit");
    let r = repo(&d, &[("a.c", SRC)]);
    hook(&r, "pre-commit", "sleep 1; echo geprüft");
    fs::write(r.join("a.c"), "int neu;\n").unwrap();
    let mut a = app(&r.join("a.c"), &d);
    loaded(&mut a);
    key(&mut a, KeyCode::Char('k'), M::CONTROL);
    typing(&mut a, "Langsam");
    key(&mut a, KeyCode::Enter, M::NONE);
    a.request_quit();
    assert!(!a.should_exit(), "the commit is still running");
    assert!(matches!(&a.overlay, Overlay::Message(m) if m.contains("Git")), "{:?}", a.status());
    key(&mut a, KeyCode::Esc, M::NONE);
    wait(&mut a, "commit", |a| a.status().is_some_and(|s| s.ends_with(": Langsam")));
    a.request_quit();
    assert!(a.should_exit());
}

#[test]
fn files_changed_outside_myde_take_their_color() {
    if !has_git() {
        return;
    }
    let d = tmp("outside");
    let r = repo(&d, &[("a.c", SRC)]);
    let mut a = app(&r.join("a.c"), &d);
    loaded(&mut a);
    assert!(a.git.files.is_empty());
    // Another program writes the open file: the tab reloads it and shows it as changed.
    fs::write(r.join("a.c"), "int anders;\n").unwrap();
    wait(&mut a, "reload", |a| *a.active_doc().unwrap().doc.rope() == "int anders;\n");
    wait(&mut a, "color", |a| a.git.files.contains_key(&r.join("a.c")));
}

#[test]
fn the_diff_of_a_file_whose_head_text_is_not_read_yet_is_no_new_file() {
    if !has_git() {
        return;
    }
    let d = tmp("early-diff");
    let r = repo(&d, &[("a.c", SRC)]);
    let mut a = app(&r.join("a.c"), &d);
    // No tick yet: the background has not read HEAD.
    assert!(myde::actions::dispatch(&mut a, "Vcs.ShowDiff"));
    assert!(matches!(a.overlay, Overlay::None), "unchanged file shown as new");
    assert_eq!(a.status(), Some("Keine Änderungen gegenüber HEAD"));
}

#[test]
fn very_many_new_files_are_committed() {
    if !has_git() {
        return;
    }
    let d = tmp("many");
    let r = repo(&d, &[("a.c", SRC)]);
    // More path text than one command line can hold (2 MB).
    let dir = r.join("x".repeat(200)).join("y".repeat(200)).join("z".repeat(200));
    fs::create_dir_all(&dir).unwrap();
    let files: Vec<myde_core::git::Entry> = (0..3600)
        .map(|i| {
            let p = dir.join(format!("{i}.c"));
            fs::write(&p, "").unwrap();
            myde_core::git::Entry {
                path: p.strip_prefix(&r).unwrap().to_str().unwrap().to_string(),
                orig: None,
                state: myde_core::git::FileState::Untracked,
            }
        })
        .collect();
    let s = myde::git::commit_files(&r, &files, "Viele", false);
    assert!(s.as_ref().is_ok_and(|s| s.ends_with(": Viele")), "{s:?}");
    assert_eq!(git(&r, &["status", "--porcelain"]), "");
}

#[test]
fn settings_that_start_programs_stop_the_next_git_action_at_once() {
    if !has_git() {
        return;
    }
    let d = tmp("recheck");
    let r = repo(&d, &[("a.c", SRC)]);
    let mut a = app(&r.join("a.c"), &d);
    loaded(&mut a);
    let marker = d.join("ran");
    git(&r, &["config", "core.fsmonitor", &format!("touch {}", marker.display())]);
    // No tick between: the poll every 2 s has not seen the new setting.
    key(&mut a, KeyCode::Char('k'), M::CONTROL);
    assert!(a.status().is_some_and(|s| s.starts_with("Git aus")), "{:?}", a.status());
    assert!(!marker.exists(), "status ran the new fsmonitor");
}

#[test]
fn a_linked_worktree_notices_new_settings_of_its_repository() {
    if !has_git() {
        return;
    }
    let d = tmp("worktree");
    let r = repo(&d, &[("a.c", SRC)]);
    let w = d.join("zweig");
    git(&r, &["worktree", "add", "-q", "-b", "zweig", w.to_str().unwrap()]);
    let mut a = app(&w.join("a.c"), &d);
    loaded(&mut a);
    assert_eq!(a.git.branch, "zweig");
    // Written to the main repository's config, not into the worktree's own folder.
    git(&r, &["config", "core.fsmonitor", "touch /nie"]);
    key(&mut a, KeyCode::Char('k'), M::CONTROL);
    assert!(a.status().is_some_and(|s| s.starts_with("Git aus")), "{:?}", a.status());
}

#[test]
fn amend_takes_no_signature_check_into_the_message() {
    if !has_git() {
        return;
    }
    let d = tmp("signature");
    let r = repo(&d, &[("a.c", SRC)]);
    // A commit with a signature nobody can check; `log.showSignature` prints the result first.
    let raw = git(&r, &["cat-file", "commit", "HEAD"]);
    let (head, _) = raw.split_once("\n\n").unwrap();
    let sig = "gpgsig -----BEGIN SSH SIGNATURE-----\n AAAA\n -----END SSH SIGNATURE-----";
    fs::write(d.join("commit"), format!("{head}\n{sig}\n\nSigniert\n")).unwrap();
    let sha = git(&r, &["hash-object", "-t", "commit", "-w", d.join("commit").to_str().unwrap()]);
    git(&r, &["reset", "-q", "--soft", sha.trim()]);
    git(&r, &["config", "log.showSignature", "true"]);
    let mut a = app(&r.join("a.c"), &d);
    loaded(&mut a);
    key(&mut a, KeyCode::Char('k'), M::CONTROL);
    key(&mut a, KeyCode::Char('m'), M::ALT);
    assert_eq!(commit_dialog(&a).message.text, "Signiert");
}

#[test]
fn a_failed_hook_shows_its_whole_output_from_the_git_menu() {
    if !has_git() {
        return;
    }
    let d = tmp("output");
    let r = repo(&d, &[("a.c", SRC)]);
    hook(&r, "pre-commit", "echo 'a.c:1: Name zu kurz'; echo 'a.c:2: Zeile zu lang'; exit 1");
    fs::write(r.join("a.c"), "int neu;\n").unwrap();
    let mut a = app(&r.join("a.c"), &d);
    loaded(&mut a);
    key(&mut a, KeyCode::Char('k'), M::CONTROL);
    typing(&mut a, "Hook");
    let s = commit(&mut a);
    assert!(s.starts_with("Commit fehlgeschlagen: a.c:1: Name zu kurz") && s.ends_with("ganze Ausgabe"), "{s}");
    assert!(myde::actions::dispatch(&mut a, "Vcs.QuickListPopupAction"));
    key(&mut a, KeyCode::Up, M::NONE);
    key(&mut a, KeyCode::Enter, M::NONE);
    let Overlay::Doc(doc) = &a.overlay else { panic!("no output shown: {:?}", a.status()) };
    assert_eq!(doc.lines, ["a.c:1: Name zu kurz", "a.c:2: Zeile zu lang"]);
}

#[test]
fn ticked_files_equal_to_head_are_named_as_the_reason() {
    if !has_git() {
        return;
    }
    let d = tmp("nothing");
    let r = repo(&d, &[("a.c", SRC)]);
    let same = myde_core::git::parse_status(b"## main\0 M a.c\0").entries;
    let e = myde::git::commit_files(&r, &same, "Nichts", false).unwrap_err();
    assert!(e.starts_with("Commit fehlgeschlagen: nichts zu committen"), "{e}");
}

/// The environment belongs to the process, so the check runs in a second one.
#[test]
fn the_environment_of_a_hook_or_shell_does_not_mislead_git() {
    const CHILD: &str = "MYDE_QA2_GIT_REPO";
    if let Some(r) = std::env::var_os(CHILD).map(PathBuf::from) {
        let files = myde_core::git::parse_status(b"## main\0 M a.c\0").entries;
        let s = myde::git::commit_files(&r, &files, "Umgebung", false);
        assert!(s.as_ref().is_ok_and(|s| s.ends_with(": Umgebung")), "{s:?}");
        return;
    }
    if !has_git() {
        return;
    }
    let d = tmp("env");
    let r = repo(&d, &[("a.c", SRC)]);
    hook(&r, "pre-commit", "echo \"[$GPG_TTY]\" > ../tty");
    fs::write(r.join("a.c"), "int neu;\n").unwrap();
    let other = d.join("fremd");
    git(&d, &["init", "-q", "-b", "fremd", other.to_str().unwrap()]);
    let out = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "the_environment_of_a_hook_or_shell_does_not_mislead_git"])
        .env(CHILD, &r)
        .env("GIT_DIR", other.join(".git"))
        .env("GIT_INDEX_FILE", d.join("fremder-index"))
        .env("GPG_TTY", "/dev/pts/0")
        .env_remove("GIT_WORK_TREE")
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stdout));
    assert_eq!(git(&r, &["log", "-1", "--format=%s"]), "Umgebung\n");
    assert_eq!(fs::read_to_string(d.join("tty")).unwrap(), "[]\n", "pinentry must not use this terminal");
}

/// A `git` that needs 3 s for blame, found first in the PATH of a second process.
#[test]
fn a_slow_annotate_does_not_block_the_editor() {
    const CHILD: &str = "MYDE_QA2_GIT_SLOW";
    if let Some(d) = std::env::var_os(CHILD).map(PathBuf::from) {
        let mut a = app(&d.join("repo/a.c"), &d);
        loaded(&mut a);
        let start = Instant::now();
        assert!(myde::actions::dispatch(&mut a, "Annotate"));
        assert!(start.elapsed() < Duration::from_millis(2500), "blocked for {:?}", start.elapsed());
        typing(&mut a, "x");
        wait(&mut a, "annotations", |a| a.docs[0].git.blame.is_some());
        return;
    }
    if !has_git() {
        return;
    }
    let d = tmp("slow");
    repo(&d, &[("a.c", SRC)]);
    let path = std::env::var("PATH").unwrap();
    let bin = d.join("bin");
    fs::create_dir_all(&bin).unwrap();
    let script = format!("#!/bin/sh\n[ \"$1\" = blame ] && sleep 3\nPATH='{path}' exec git \"$@\"\n");
    fs::write(bin.join("git"), script).unwrap();
    fs::set_permissions(bin.join("git"), fs::Permissions::from_mode(0o755)).unwrap();
    let out = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "a_slow_annotate_does_not_block_the_editor"])
        .env(CHILD, &d)
        .env("PATH", format!("{}:{path}", bin.display()))
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stdout));
}

/// Commits what the dialog ticks at first (all but untracked files) and `also`.
fn commit_default(r: &Path, also: &[&str]) -> Result<String, String> {
    let out = git(r, &["status", "--porcelain=v1", "-z", "--branch", "-uall"]);
    let mut files = myde_core::git::parse_status(out.as_bytes()).entries;
    files.retain(|e| e.state != myde_core::git::FileState::Untracked || also.contains(&e.path.as_str()));
    myde::git::commit_files(r, &files, "Neu", false)
}

fn tree(r: &Path) -> String {
    git(r, &["ls-tree", "-r", "--name-only", "HEAD"])
}

#[test]
fn a_removed_secret_that_looks_renamed_does_not_come_back() {
    if !has_git() {
        return;
    }
    let d = tmp("secret");
    let text = "host=a\nport=1\nuser=u\nmode=x\n";
    let r = repo(&d, &[("a.c", SRC), ("cfg", text)]);
    git(&r, &["rm", "-q", "--cached", "cfg"]);
    fs::write(r.join(".git/info/exclude"), "cfg\n").unwrap();
    fs::write(r.join("cfg.example"), text).unwrap();
    git(&r, &["add", "cfg.example"]);
    assert!(git(&r, &["status", "--porcelain"]).starts_with("R "), "git sees a rename");
    commit_default(&r, &[]).unwrap();
    assert_eq!(tree(&r), "a.c\ncfg.example\n");
    assert!(r.join("cfg").exists());
}

#[test]
fn an_old_name_used_again_is_not_committed_unticked() {
    if !has_git() {
        return;
    }
    let d = tmp("reused");
    let r = repo(&d, &[("a.c", SRC)]);
    git(&r, &["mv", "a.c", "alt.c"]);
    fs::write(r.join("a.c"), "ganz neu\n").unwrap();
    commit_default(&r, &[]).unwrap();
    assert_eq!(tree(&r), "alt.c\n");
    assert_eq!(git(&r, &["status", "--porcelain"]), "?? a.c\n");
}

#[test]
fn files_and_folders_that_change_places_are_committed() {
    if !has_git() {
        return;
    }
    let d = tmp("places");
    let r = repo(&d, &[("a", "datei\n"), ("z", SRC)]);
    // A file becomes a folder, once without and once with its new content ticked.
    fs::remove_file(r.join("a")).unwrap();
    fs::create_dir(r.join("a")).unwrap();
    fs::write(r.join("a/b"), "neu\n").unwrap();
    fs::write(r.join("z"), "int z;\n").unwrap();
    commit_default(&r, &[]).unwrap();
    assert_eq!(tree(&r), "z\n");
    commit_default(&r, &["a/b"]).unwrap();
    assert_eq!(tree(&r), "a/b\nz\n");
    // The folder becomes a file.
    fs::remove_dir_all(r.join("a")).unwrap();
    fs::write(r.join("a"), "wieder Datei\n").unwrap();
    commit_default(&r, &["a"]).unwrap();
    assert_eq!(tree(&r), "a\nz\n");
    assert_eq!(git(&r, &["status", "--porcelain"]), "");
}

#[test]
fn a_file_name_that_is_not_utf8_is_refused_not_skipped() {
    use std::os::unix::ffi::OsStrExt;
    if !has_git() {
        return;
    }
    let d = tmp("bytes");
    let r = repo(&d, &[("a.c", SRC)]);
    // Some file systems only take UTF-8 names: nothing to test there.
    if fs::write(r.join(std::ffi::OsStr::from_bytes(b"gr\xf6.c")), "x\n").is_err() {
        return;
    }
    let files = myde_core::git::parse_status(b"## main\0?? gr\xf6.c\0").entries;
    let e = myde::git::commit_files(&r, &files, "Name", false).unwrap_err();
    assert!(e.contains("kein UTF-8"), "{e}");
}

#[test]
fn a_new_message_replaces_the_old_one_after_a_successful_amend() {
    if !has_git() {
        return;
    }
    let d = tmp("amend-new");
    let r = amend_repo(&d);
    let mut a = app(&r.join("a.c"), &d);
    loaded(&mut a);
    key(&mut a, KeyCode::Char('k'), M::CONTROL);
    key(&mut a, KeyCode::Char('m'), M::ALT);
    commit(&mut a);
    key(&mut a, KeyCode::Char('k'), M::CONTROL);
    typing(&mut a, "Ganz anders");
    key(&mut a, KeyCode::Char('m'), M::ALT);
    commit(&mut a);
    assert_eq!(git(&r, &["log", "-1", "--format=%B"]).trim(), "Ganz anders");
}

#[test]
fn a_changed_subject_keeps_the_body_through_toggling_and_esc() {
    if !has_git() {
        return;
    }
    let d = tmp("amend-subject");
    let r = amend_repo(&d);
    let mut a = app(&r.join("a.c"), &d);
    loaded(&mut a);
    key(&mut a, KeyCode::Char('k'), M::CONTROL);
    key(&mut a, KeyCode::Char('m'), M::ALT);
    typing(&mut a, " neu");
    key(&mut a, KeyCode::Char('m'), M::ALT);
    key(&mut a, KeyCode::Esc, M::NONE);
    // Looked at once without amend.
    key(&mut a, KeyCode::Char('k'), M::CONTROL);
    key(&mut a, KeyCode::Esc, M::NONE);
    key(&mut a, KeyCode::Char('k'), M::CONTROL);
    key(&mut a, KeyCode::Char('m'), M::ALT);
    let subject = commit_dialog(&a).message.text.clone();
    assert!(subject.contains("neu") && subject.contains("Betreff"), "{subject}");
    commit(&mut a);
    assert_eq!(git(&r, &["log", "-1", "--format=%B"]).trim(), format!("{subject}\n\nLanger Text\nzweite Zeile"));
}

#[test]
fn settings_of_one_worktree_are_checked_too() {
    if !has_git() {
        return;
    }
    let d = tmp("config-worktree");
    let r = repo(&d, &[("a.c", SRC)]);
    git(&r, &["config", "extensions.worktreeConfig", "true"]);
    let mut a = app(&r.join("a.c"), &d);
    loaded(&mut a);
    let marker = d.join("ran");
    git(&r, &["config", "--worktree", "core.fsmonitor", &format!("touch {}", marker.display())]);
    key(&mut a, KeyCode::Char('k'), M::CONTROL);
    assert!(a.status().is_some_and(|s| s.starts_with("Git aus")), "{:?}", a.status());
    assert!(!marker.exists());
}

#[test]
fn a_commit_that_outlives_git_being_switched_off_is_reported() {
    if !has_git() {
        return;
    }
    let d = tmp("off");
    let r = repo(&d, &[("a.c", SRC)]);
    hook(&r, "pre-commit", "sleep 1");
    fs::write(r.join("a.c"), "int neu;\n").unwrap();
    let mut a = app(&r.join("a.c"), &d);
    loaded(&mut a);
    key(&mut a, KeyCode::Char('k'), M::CONTROL);
    typing(&mut a, "Lang");
    key(&mut a, KeyCode::Enter, M::NONE);
    git(&r, &["config", "alias.st", "status"]);
    // Any git action notices the setting at once.
    key(&mut a, KeyCode::Char('k'), M::CONTROL);
    assert!(a.git.repo.is_none());
    wait(&mut a, "commit", |a| a.status().is_some_and(|s| s.ends_with(": Lang")));
    assert_eq!(a.git.message, "");
    a.request_quit();
    assert!(a.should_exit());
}

#[test]
fn each_commit_holds_up_quitting_once() {
    if !has_git() {
        return;
    }
    let d = tmp("quit-again");
    let r = repo(&d, &[("a.c", SRC)]);
    hook(&r, "pre-commit", "sleep 1");
    let mut a = app(&r.join("a.c"), &d);
    loaded(&mut a);
    // Amends: no edit in between that would ask again anyway.
    for round in 1..=2 {
        key(&mut a, KeyCode::Char('k'), M::CONTROL);
        key(&mut a, KeyCode::Char('m'), M::ALT);
        key(&mut a, KeyCode::Enter, M::NONE);
        a.request_quit();
        assert!(!a.should_exit(), "round {round}");
        // Closed with any key, not Esc.
        key(&mut a, KeyCode::Down, M::NONE);
        wait(&mut a, "commit", |a| a.status().is_some_and(|s| s.ends_with(": First")));
    }
}

#[test]
fn chatty_hooks_do_not_hide_the_reason() {
    if !has_git() {
        return;
    }
    let d = tmp("chatty");
    let r = repo(&d, &[("a.c", SRC)]);
    hook(&r, "pre-commit", "echo 'lint ... Passed'");
    let same = myde_core::git::parse_status(b"## main\0 M a.c\0").entries;
    let e = myde::git::commit_files(&r, &same, "Nichts", false).unwrap_err();
    assert!(e.starts_with("Commit fehlgeschlagen: nichts zu committen"), "{e}");
    git(&d, &["init", "-q", "--bare", "b.git"]);
    git(&r, &["remote", "add", "origin", d.join("b.git").to_str().unwrap()]);
    hook(&r, "pre-push", "echo '3 Tests rot'; exit 1");
    let e = myde::git::push_branch(&r).unwrap_err();
    assert!(e.starts_with("Push fehlgeschlagen: 3 Tests rot"), "{e}");
}

#[test]
fn a_file_created_outside_myde_takes_its_color_in_the_tree() {
    if !has_git() {
        return;
    }
    let d = tmp("tree");
    let r = repo(&d, &[("a.c", SRC)]);
    let mut a = app(&r.join("a.c"), &d);
    loaded(&mut a);
    key(&mut a, KeyCode::Char('1'), M::ALT);
    assert!(a.tree.open);
    wait(&mut a, "status", |a| a.git.files.is_empty());
    fs::write(r.join("neu.c"), "int neu;\n").unwrap();
    wait(&mut a, "color", |a| a.git.files.contains_key(&r.join("neu.c")));
}
