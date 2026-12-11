//! QA round 7, mutation testing of the save, journal and recovery paths: tests for mutants that
//! survived the existing tests.

use myde_core::Change;
use myde_core::journal::Journal;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const EXE: &str = env!("CARGO_BIN_EXE_myde");

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-qa7-data-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(&d).unwrap();
    d
}

/// Waits until `--recover` would see the journals in `state` (see cli.rs `journals_settle`).
fn journals_settle(state: &Path) {
    let end = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while myde_core::journal::scan(&state.join("journal")).is_empty() && std::time::Instant::now() < end {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

#[test]
fn recover_names_the_real_reason_when_the_folder_is_not_writable() {
    use std::os::unix::fs::PermissionsExt;
    if unsafe { libc::geteuid() } == 0 {
        return; // root may write anything
    }
    let d = tmp("recover-ro");
    let state = d.join("state");
    let folder = d.join("abgabe");
    fs::create_dir_all(&folder).unwrap();
    let mut j = Journal::create(&state.join("journal"), &folder.join("x.c"), "text").unwrap();
    j.append(&[Change { from: 4, to: 4, text: "!".into() }]).unwrap();
    drop(j);
    journals_settle(&state);
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o555)).unwrap();
    let out = Command::new(EXE).arg("--recover").env("MYDE_STATE_DIR", &state).output().unwrap();
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o755)).unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success());
    // Not "too many .recovered files" after trying 100 names that all fail the same way.
    assert!(err.contains("os error 13"), "{err}");
    assert!(err.contains("Journal bleibt erhalten"), "{err}");
    assert_eq!(myde_core::journal::scan(&state.join("journal")).len(), 1);
}

fn app_in(dir: &Path, files: &[&str]) -> myde::app::App {
    app_with(dir, files, "")
}

fn app_with(dir: &Path, files: &[&str], config: &str) -> myde::app::App {
    fs::create_dir_all(dir.join("config")).unwrap();
    fs::write(dir.join("config/config.toml"), format!("[lsp]\ncommand = []\n{config}")).unwrap();
    myde::app::App::new(myde::app::Options {
        files: files.iter().map(|f| dir.join(f)).collect(),
        state_dir: dir.join("state"),
        config_dir: dir.join("config"),
        system_clipboard: false,
    })
}

fn insert(a: &mut myde::app::App, s: &str) {
    let i = a.active;
    let e = myde_core::edit::insert_text(&a.docs[i].doc, s);
    a.docs[i].doc.apply(e).unwrap();
    a.after_event();
}

#[test]
fn local_history_entries_carry_the_time_of_the_save() {
    // The history dialog shows how old each version is; the trash orders its entries by it.
    let d = tmp("history-time");
    fs::write(d.join("a.c"), "alt").unwrap();
    let mut a = app_in(&d, &["a.c"]);
    insert(&mut a, "neu ");
    assert!(a.save_doc(0));
    a.open_history();
    let myde::overlay::Overlay::History(h) = &a.overlay else { panic!("history expected") };
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as u64;
    assert!(h.entries.iter().all(|&t| t + 60_000 > now && t <= now), "{:?} vs {now}", h.entries);
}

#[test]
fn after_closing_a_tab_ctrl_tab_still_knows_the_others() {
    let d = tmp("mru");
    for f in ["a.c", "b.c", "c.c"] {
        fs::write(d.join(f), f).unwrap();
    }
    let mut a = app_in(&d, &["a.c", "b.c", "c.c"]);
    for i in 0..3 {
        a.activate(i);
    }
    a.close_active();
    assert_eq!(a.docs.len(), 2);
    let before = a.active;
    a.switch_recent();
    assert_ne!(a.active, before, "the recent list lost the open tabs");
}

#[test]
fn ctrl_s_leaves_a_vanished_read_only_file_alone() {
    use std::os::unix::fs::PermissionsExt;
    if unsafe { libc::geteuid() } == 0 {
        return; // root may write anything: the tab would not be read-only
    }
    let d = tmp("missing-ro");
    let p = d.join("vorgabe.c");
    fs::write(&p, "int x;\n").unwrap();
    fs::set_permissions(&p, fs::Permissions::from_mode(0o444)).unwrap();
    let mut a = app_in(&d, &["vorgabe.c"]);
    assert!(a.docs[0].doc.read_only.is_some());
    fs::remove_file(&p).unwrap();
    assert!(a.create_missing());
    assert!(!p.exists());
    assert!(!a.docs[0].doc.is_dirty(), "a read-only tab must not turn into unsaved changes");
}

fn esc(a: &mut myde::app::App) {
    use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
    a.handle_event(Event::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)));
    a.after_event();
}

fn tick_at(a: &mut myde::app::App, t: std::time::Instant) {
    a.tick(t);
    a.after_event();
}

#[test]
fn a_deferred_conflict_does_not_pop_up_again_while_working() {
    // The dialog takes the next key as its answer: `r` would reload and replace the buffer.
    // Without autosave (whose failing retries also count as typing) only the skip of open
    // conflicts keeps it away.
    let d = tmp("conflict-again");
    fs::write(d.join("a.c"), "a").unwrap();
    let mut a = app_with(&d, &["a.c"], "[editor]\nautosave_idle_ms = 3600000\n");
    insert(&mut a, "x");
    a.docs[0].last_edit = Some(std::time::Instant::now());
    fs::write(d.join("a.c"), "external work").unwrap();
    let t0 = std::time::Instant::now();
    tick_at(&mut a, t0 + std::time::Duration::from_secs(5));
    assert!(matches!(a.overlay, myde::overlay::Overlay::ExternalChange(0)));
    esc(&mut a);
    for k in 2..5 {
        tick_at(&mut a, t0 + std::time::Duration::from_secs(5 * k));
        assert!(matches!(a.overlay, myde::overlay::Overlay::None), "dialog again after {}s", 5 * k);
    }
    assert_eq!(fs::read_to_string(d.join("a.c")).unwrap(), "external work");
    assert_eq!(a.docs[0].doc.rope().to_string(), "xa");
}

#[test]
fn a_writable_binary_file_stays_read_only() {
    // Only "write-protected" ends when the file becomes writable; a binary or cut-off buffer
    // saved back would destroy the file.
    let d = tmp("binary-ro");
    fs::write(d.join("prog"), b"\x7fELF\x00\x01\x02text").unwrap();
    let mut a = app_in(&d, &["prog"]);
    assert!(a.docs[0].doc.read_only.is_some());
    tick_at(&mut a, std::time::Instant::now() + std::time::Duration::from_secs(5));
    assert!(a.docs[0].doc.read_only.is_some(), "the binary tab became editable");
}

#[test]
fn an_unreadable_folder_is_not_reported_as_deleted() {
    use std::os::unix::fs::PermissionsExt;
    if unsafe { libc::geteuid() } == 0 {
        return; // root reads every folder
    }
    let d = tmp("unreadable");
    fs::create_dir_all(d.join("sub")).unwrap();
    fs::write(d.join("sub/a.c"), "int x;\n").unwrap();
    let mut a = app_in(&d, &["sub/a.c"]);
    fs::set_permissions(d.join("sub"), fs::Permissions::from_mode(0o000)).unwrap();
    tick_at(&mut a, std::time::Instant::now() + std::time::Duration::from_secs(5));
    fs::set_permissions(d.join("sub"), fs::Permissions::from_mode(0o755)).unwrap();
    let status = a.status().unwrap_or_default().to_string();
    assert!(!status.contains("gelöscht"), "{status}");
}

#[test]
fn saving_an_editorconfig_updates_the_other_tabs_at_once() {
    // Not only on the next tab switch (that saves the active tab and would hide a missed update).
    let d = tmp("editorconfig-save");
    fs::write(d.join(".editorconfig"), "root = true\n[*]\nindent_size = 2\n").unwrap();
    fs::write(d.join("a.c"), "x;\n").unwrap();
    let mut a = app_in(&d, &["a.c", ".editorconfig"]);
    assert_eq!(a.docs[0].editorconfig.size, Some(2));
    a.docs[1].doc.replace_all("root = true\n[*]\nindent_size = 5\n").unwrap();
    assert!(a.save_doc(1));
    assert_eq!(a.docs[0].editorconfig.size, Some(5));
}

#[test]
fn a_signal_saves_the_open_files_and_ends() {
    // force_quit runs for SIGTERM, SIGHUP and a lost terminal: nobody can answer a dialog there.
    let d = tmp("force-quit");
    fs::write(d.join("a.c"), "a").unwrap();
    let mut a = app_in(&d, &["a.c"]);
    insert(&mut a, "x");
    a.force_quit();
    assert!(a.should_exit());
    assert_eq!(fs::read_to_string(d.join("a.c")).unwrap(), "xa");
}

#[test]
fn only_a_writable_deleted_file_gets_the_ctrl_s_hint() {
    use std::os::unix::fs::PermissionsExt;
    let d = tmp("gone-hint");
    fs::write(d.join("a.c"), "a").unwrap();
    let mut a = app_in(&d, &["a.c"]);
    fs::remove_file(d.join("a.c")).unwrap();
    tick_at(&mut a, std::time::Instant::now() + std::time::Duration::from_secs(5));
    let status = a.status().unwrap_or_default().to_string();
    assert!(status.contains("a.c – Ctrl+S legt neu an"), "{status}");
    if unsafe { libc::geteuid() } == 0 {
        return; // root writes everything: no read-only tab
    }
    fs::write(d.join("b.c"), "b").unwrap();
    fs::set_permissions(d.join("b.c"), fs::Permissions::from_mode(0o444)).unwrap();
    let mut a = app_in(&d, &["b.c"]);
    fs::remove_file(d.join("b.c")).unwrap();
    tick_at(&mut a, std::time::Instant::now() + std::time::Duration::from_secs(5));
    let status = a.status().unwrap_or_default().to_string();
    assert!(status.contains("Extern gelöscht") && !status.contains("Ctrl+S"), "{status}");
}

#[test]
fn the_quit_warning_names_only_changes_without_a_journal() {
    use std::os::unix::fs::PermissionsExt;
    if unsafe { libc::geteuid() } == 0 {
        return; // root can save anywhere
    }
    let d = tmp("quit-warning");
    fs::create_dir_all(d.join("ro")).unwrap();
    fs::write(d.join("ro/a.c"), "a").unwrap();
    fs::write(d.join("b.c"), "b").unwrap();
    let mut a = app_in(&d, &["ro/a.c", "b.c"]);
    a.activate(0);
    insert(&mut a, "x");
    // Saving fails now: no temp file in the folder, no writing in place.
    fs::set_permissions(d.join("ro/a.c"), fs::Permissions::from_mode(0o444)).unwrap();
    fs::set_permissions(d.join("ro"), fs::Permissions::from_mode(0o555)).unwrap();
    a.request_quit();
    fs::set_permissions(d.join("ro"), fs::Permissions::from_mode(0o755)).unwrap();
    assert!(!a.should_exit());
    let myde::overlay::Overlay::Message(m) = &a.overlay else { panic!("no warning: {:?}", a.status()) };
    assert!(m.contains("bleiben im Journal") && !m.contains("ACHTUNG"), "{m}");
}

#[test]
fn rename_preselects_the_stem_of_files_only() {
    // Typing replaces the selection: a folder `conf.d` or a dotfile must not lose its name part.
    use myde::overlay::{FileOpKind, Overlay};
    let d = tmp("rename-stem");
    fs::create_dir_all(d.join("conf.d")).unwrap();
    fs::write(d.join(".bashrc"), "").unwrap();
    fs::write(d.join("main.c"), "").unwrap();
    let mut a = app_in(&d, &[]);
    for (name, from, to) in [("conf.d", 0, 6), (".bashrc", 0, 7), ("main.c", 0, 4)] {
        a.open_file_op(FileOpKind::Rename(d.join(name)));
        let Overlay::FileOp(st) = &a.overlay else { panic!("no dialog for {name}") };
        assert_eq!((st.field.sel_from, st.field.cursor), (from, to), "{name}");
    }
}

#[test]
fn esc_closes_the_rename_dialog_and_renames_nothing() {
    use myde::overlay::{FileOpKind, Overlay};
    let d = tmp("rename-esc");
    fs::write(d.join("main.c"), "x").unwrap();
    let mut a = app_in(&d, &[]);
    a.open_file_op(FileOpKind::Rename(d.join("main.c")));
    esc(&mut a);
    assert!(matches!(a.overlay, Overlay::None));
    assert!(d.join("main.c").exists());
}

#[test]
fn a_cut_file_moved_by_dialog_is_no_longer_on_the_tree_clipboard() {
    // Name clash on paste opens the Move dialog; once it moved the file, Ctrl+V has nothing left.
    use myde::overlay::{FileOpKind, Overlay};
    use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
    let key = |a: &mut myde::app::App, code: KeyCode, m: KeyModifiers| {
        a.handle_event(Event::Key(KeyEvent::new(code, m)));
        a.after_event();
    };
    let d = tmp("cut-move");
    fs::create_dir_all(d.join("sub")).unwrap();
    fs::write(d.join("main.c"), "x").unwrap();
    fs::write(d.join("other.c"), "y").unwrap();
    let mut a = app_in(&d, &["other.c"]); // the project root comes from the opened file
    key(&mut a, KeyCode::Char('1'), KeyModifiers::ALT);
    a.tree.tree.reveal(Path::new("main.c"));
    a.tree.selected = a.tree.tree.index_of(Path::new("main.c")).unwrap();
    key(&mut a, KeyCode::Char('x'), KeyModifiers::CONTROL);
    a.open_file_op(FileOpKind::Move(d.join("main.c")));
    let Overlay::FileOp(st) = &mut a.overlay else { panic!("no dialog") };
    st.field = myde_tui::field::TextField::new("sub/main.c");
    key(&mut a, KeyCode::Enter, KeyModifiers::NONE);
    assert!(d.join("sub/main.c").is_file(), "{:?}", a.status());
    key(&mut a, KeyCode::Char('v'), KeyModifiers::CONTROL);
    assert_eq!(a.status(), Some("Nichts zum Einfügen"));
}

#[test]
fn a_full_trash_keeps_what_ctrl_z_can_still_bring_back() {
    // The trash holds 50 MB; past that it drops the oldest entries, but never one on the undo stack.
    use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
    let d = tmp("trash-keep");
    fs::write(d.join("a.c"), "keep me").unwrap();
    for big in ["b.bin", "c.bin"] {
        let f = fs::File::create(d.join(big)).unwrap();
        f.set_len(30 << 20).unwrap(); // sparse: counts 30 MB, uses no disk
    }
    fs::write(d.join("other.c"), "").unwrap();
    let mut a = app_in(&d, &["other.c"]);
    for name in ["a.c", "b.bin", "c.bin"] {
        a.ask_delete(d.join(name));
        a.handle_event(Event::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)));
        a.after_event();
        assert!(!d.join(name).exists(), "{name}: {:?}", a.status());
    }
    for _ in 0..3 {
        a.undo_file_op();
    }
    assert_eq!(fs::read_to_string(d.join("a.c")).unwrap(), "keep me", "{:?}", a.status());
    assert!(d.join("b.bin").exists() && d.join("c.bin").exists());
}

#[test]
fn ctrl_z_in_the_tree_goes_back_twenty_file_operations() {
    // Renames: their undo adds no new step (undoing a creation would, as Ctrl+Z brings it back).
    use myde::overlay::{FileOpKind, Overlay};
    use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
    let d = tmp("undo-depth");
    fs::write(d.join("other.c"), "").unwrap();
    fs::write(d.join("m0"), "").unwrap();
    let mut a = app_in(&d, &["other.c"]);
    for i in 1..=21 {
        a.open_file_op(FileOpKind::Rename(d.join(format!("m{}", i - 1))));
        let Overlay::FileOp(st) = &mut a.overlay else { panic!("no dialog") };
        st.field = myde_tui::field::TextField::new(&format!("m{i}"));
        a.handle_event(Event::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)));
        a.after_event();
        assert!(d.join(format!("m{i}")).is_file(), "{:?}", a.status());
    }
    for _ in 0..20 {
        a.undo_file_op();
    }
    assert!(d.join("m1").is_file(), "twenty steps back: {:?}", a.status());
    a.undo_file_op();
    assert_eq!(a.status(), Some("Nichts rückgängig zu machen"));
}

#[test]
fn renaming_an_open_file_switches_its_language() {
    use myde::overlay::{FileOpKind, Overlay};
    use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
    let d = tmp("rename-lang");
    fs::write(d.join("a.c"), "int x;\n").unwrap();
    let mut a = app_in(&d, &["a.c"]);
    let c = a.docs[0].doc.lang;
    a.open_file_op(FileOpKind::Rename(d.join("a.c")));
    let Overlay::FileOp(st) = &mut a.overlay else { panic!("no dialog") };
    st.field = myde_tui::field::TextField::new("a.md");
    a.handle_event(Event::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)));
    a.after_event();
    let md = myde_core::Lang::from_path(&d.join("a.md"));
    assert_ne!(c, md);
    assert_eq!(a.docs[0].doc.path, d.join("a.md"));
    assert_eq!(a.docs[0].doc.lang, md);
}

#[test]
fn after_deleting_an_open_file_ctrl_tab_still_knows_the_others() {
    use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
    let d = tmp("mru-trash");
    for f in ["a.c", "b.c", "c.c"] {
        fs::write(d.join(f), f).unwrap();
    }
    let mut a = app_in(&d, &["a.c", "b.c", "c.c"]);
    for i in 0..3 {
        a.activate(i);
    }
    a.ask_delete(d.join("c.c"));
    a.handle_event(Event::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)));
    a.after_event();
    assert_eq!(a.docs.len(), 2, "{:?}", a.status());
    let before = a.active;
    a.switch_recent();
    assert_ne!(a.active, before, "the recent list lost the open tabs");
}

#[test]
fn deleting_another_open_file_keeps_the_active_tab() {
    use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
    let d = tmp("trash-active");
    for f in ["a.c", "b.c", "c.c"] {
        fs::write(d.join(f), f).unwrap();
    }
    let mut a = app_in(&d, &["a.c", "b.c", "c.c"]);
    a.activate(1);
    a.ask_delete(d.join("c.c"));
    a.handle_event(Event::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)));
    a.after_event();
    assert_eq!(a.docs.len(), 2, "{:?}", a.status());
    assert_eq!(a.docs[a.active].doc.path, d.join("b.c"));
}

#[test]
fn a_file_too_big_for_the_trash_is_deleted_for_good_after_asking() {
    use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
    let d = tmp("delete-big");
    fs::write(d.join("other.c"), "").unwrap();
    fs::File::create(d.join("big.bin")).unwrap().set_len(60 << 20).unwrap(); // sparse
    let mut a = app_in(&d, &["other.c"]);
    a.ask_delete(d.join("big.bin"));
    let myde::overlay::Overlay::Confirm(c) = &a.overlay else { panic!("no question") };
    assert!(c.text.contains("ENDGÜLTIG"), "{}", c.text);
    a.handle_event(Event::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)));
    a.after_event();
    assert!(!d.join("big.bin").exists(), "{:?}", a.status());
}

#[test]
fn a_cut_and_pasted_file_leaves_the_tree_clipboard() {
    use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
    let key = |a: &mut myde::app::App, c: char, m: KeyModifiers| {
        a.handle_event(Event::Key(KeyEvent::new(KeyCode::Char(c), m)));
        a.after_event();
    };
    let select = |a: &mut myde::app::App, rel: &str| {
        a.tree.tree.reveal(Path::new(rel));
        a.tree.selected = a.tree.tree.index_of(Path::new(rel)).unwrap();
    };
    let d = tmp("cut-paste");
    fs::create_dir_all(d.join("sub")).unwrap();
    fs::write(d.join("main.c"), "x").unwrap();
    fs::write(d.join("other.c"), "").unwrap();
    let mut a = app_in(&d, &["other.c"]);
    key(&mut a, '1', KeyModifiers::ALT);
    select(&mut a, "main.c");
    key(&mut a, 'x', KeyModifiers::CONTROL);
    select(&mut a, "sub");
    key(&mut a, 'v', KeyModifiers::CONTROL);
    assert!(d.join("sub/main.c").is_file(), "{:?}", a.status());
    key(&mut a, 'v', KeyModifiers::CONTROL);
    assert_eq!(a.status(), Some("Nichts zum Einfügen"));
}

#[test]
fn when_the_side_area_loses_its_last_tab_the_last_main_tab_gets_the_focus() {
    // Spec 7.7: the area keeps the focus while it has tabs, then the other area's shown tab.
    use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
    for delete in [false, true] {
        let d = tmp("side-focus");
        for f in ["a.c", "b.c", "c.c"] {
            fs::write(d.join(f), f).unwrap();
        }
        let mut a = app_in(&d, &["a.c", "b.c", "c.c"]);
        a.activate(1);
        a.docs[2].side = true;
        a.activate(2);
        if delete {
            a.ask_delete(d.join("c.c"));
            a.handle_event(Event::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)));
            a.after_event();
        } else {
            a.close_active();
        }
        assert_eq!(a.docs.len(), 2, "{:?}", a.status());
        assert_eq!(a.docs[a.active].doc.path, d.join("b.c"), "delete: {delete}");
    }
}

#[test]
fn cpp_and_shell_scratch_files_start_from_their_template() {
    use myde::overlay::Overlay;
    use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
    // (menu row, extension, start of the text, caret: chars before it on its line)
    for (row, ext, start, col) in [("C++", "cpp", "#include <iostream>\n", 4), ("Shell", "sh", "#!/bin/sh\n\n", 0)] {
        let d = tmp("scratch-template");
        let mut a = app_in(&d, &[]);
        a.new_scratch_menu();
        let Overlay::Pick(st) = &a.overlay else { panic!("no menu") };
        let Some(i) = st.rows.iter().position(|r| r == row) else { continue }; // language off
        for _ in 0..i {
            a.handle_event(Event::Key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE)));
        }
        a.handle_event(Event::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)));
        a.after_event();
        let dv = &a.docs[a.active];
        assert!(dv.doc.path.extension().is_some_and(|e| e == ext), "{:?}", dv.doc.path);
        let text = dv.doc.rope().to_string();
        assert!(text.starts_with(start), "{text:?}");
        let caret = dv.doc.sels().primary().head;
        let r = dv.doc.rope();
        assert_eq!(caret - r.line_to_char(r.char_to_line(caret)), col, "{row}: caret");
        assert!(caret > 0, "{row}: caret after the first line");
    }
}

#[test]
fn a_scratch_file_that_cannot_be_written_names_the_real_reason() {
    use std::os::unix::fs::PermissionsExt;
    if unsafe { libc::geteuid() } == 0 {
        return; // root writes into any folder
    }
    let d = tmp("scratch-ro");
    let mut a = app_in(&d, &[]);
    let dir = d.join("config/scratches");
    fs::create_dir_all(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o555)).unwrap();
    a.new_scratch_menu();
    a.handle_event(ratatui::crossterm::event::Event::Key(ratatui::crossterm::event::KeyEvent::new(
        ratatui::crossterm::event::KeyCode::Enter,
        ratatui::crossterm::event::KeyModifiers::NONE,
    )));
    a.after_event();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
    let status = a.status().unwrap_or_default().to_string();
    assert!(status.contains("os error 13"), "{status}");
}

/// The texts Local History keeps for `file` (the history folder of the only project in `d`).
fn history_texts(d: &Path, file: &Path) -> Vec<String> {
    let root = fs::read_dir(d.join("state/history")).unwrap().flatten().next().unwrap().path();
    let h = myde_core::local_history::LocalHistory::new(root, 50, 1 << 30);
    h.list(file).unwrap().into_iter().map(|t| h.load(file, t).unwrap()).collect()
}

#[test]
fn restoring_a_journal_keeps_the_newer_disk_version_in_local_history() {
    // The restored text replaces the buffer and is saved over the file: what was on disk must
    // stay reachable, also when the tab was clean.
    let d = tmp("restore-keeps-disk");
    fs::write(d.join("a.c"), "orig").unwrap();
    {
        let mut a = app_in(&d, &["a.c"]);
        insert(&mut a, "x");
        // dropped without saving: a crash
    }
    fs::write(d.join("a.c"), "newer on disk").unwrap();
    let mut b = app_in(&d, &[]);
    assert!(matches!(b.overlay, myde::overlay::Overlay::Recovery(_)));
    b.resolve_recovery(true);
    assert_eq!(b.docs[b.active].doc.rope().to_string(), "xorig");
    assert!(history_texts(&d, &d.join("a.c")).iter().any(|t| t == "newer on disk"), "{:?}", b.status());
}

#[test]
fn a_failed_reload_is_reported_once_not_every_second() {
    use std::os::unix::fs::PermissionsExt;
    if unsafe { libc::geteuid() } == 0 {
        return; // root reads unreadable files
    }
    let d = tmp("reload-fails");
    fs::write(d.join("a.c"), "a").unwrap();
    let mut a = app_in(&d, &["a.c"]);
    fs::write(d.join("a.c"), "changed").unwrap();
    fs::set_permissions(d.join("a.c"), fs::Permissions::from_mode(0o000)).unwrap();
    let t0 = std::time::Instant::now();
    tick_at(&mut a, t0 + std::time::Duration::from_secs(5));
    let first = a.status().unwrap_or_default().to_string();
    a.set_status("");
    tick_at(&mut a, t0 + std::time::Duration::from_secs(10));
    let again = a.status().unwrap_or_default().to_string();
    fs::set_permissions(d.join("a.c"), fs::Permissions::from_mode(0o644)).unwrap();
    assert!(first.contains("Neu laden fehlgeschlagen"), "{first}");
    assert!(!again.contains("Neu laden fehlgeschlagen"), "{again}");
    assert_eq!(a.docs[0].doc.rope().to_string(), "a");
}

#[test]
fn the_recovery_dialog_shows_the_changes_of_the_next_entry_too() {
    let d = tmp("recovery-diff");
    fs::write(d.join("a.c"), "a").unwrap();
    fs::write(d.join("b.c"), "b").unwrap();
    {
        let mut a = app_in(&d, &["a.c", "b.c"]);
        // Not through a tab switch: that saves the tab left behind.
        for (i, t) in ["xa", "xb"].iter().enumerate() {
            a.docs[i].doc.replace_all(t).unwrap();
        }
        a.after_event();
        // dropped without saving: a crash
    }
    let mut b = app_in(&d, &[]);
    let myde::overlay::Overlay::Recovery(st) = &b.overlay else { panic!("no recovery") };
    assert_eq!(st.items.len(), 2);
    assert!(!st.diff.is_empty());
    b.resolve_recovery(false);
    let myde::overlay::Overlay::Recovery(st) = &b.overlay else { panic!("second entry gone") };
    assert!(!st.diff.is_empty(), "no changes shown for the second file");
}
