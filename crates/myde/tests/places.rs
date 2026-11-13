//! M7a: recent locations, last change, header/source (Spec 12.1).

use myde::actions::dispatch;
use myde::app::{App, Options};
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers as M};
use std::fs;
use std::path::{Path, PathBuf};

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-places-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(d.join("config")).unwrap();
    fs::write(d.join("config/config.toml"), "[lsp]\ncommand = []\n").unwrap();
    d
}

fn app(d: &Path, files: &[&str]) -> App {
    App::new(Options {
        files: files.iter().map(|f| d.join(f)).collect(),
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    })
}

fn key(a: &mut App, code: KeyCode, mods: M) {
    a.handle_event(Event::Key(KeyEvent::new(code, mods)));
    a.after_event();
}

fn typ(a: &mut App, s: &str) {
    for c in s.chars() {
        key(a, KeyCode::Char(c), M::NONE);
    }
}

fn caret_line(a: &App) -> usize {
    let d = &a.docs[a.active].doc;
    d.rope().char_to_line(d.sels().primary().head)
}

fn to_line(a: &mut App, line: usize) {
    key(a, KeyCode::Home, M::CONTROL);
    for _ in 0..line {
        key(a, KeyCode::Down, M::NONE);
    }
}

fn file_name(a: &App) -> String {
    a.docs[a.active].doc.path.file_name().unwrap().to_string_lossy().into_owned()
}

fn screen(a: &mut App, w: u16, h: u16) -> Vec<String> {
    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(w, h)).unwrap();
    term.draw(|f| a.render(f)).unwrap();
    myde_tui::buffer_lines(term.backend().buffer())
}

fn lines(n: usize) -> String {
    (0..n).map(|i| format!("int v{i};\n")).collect()
}

#[test]
fn last_change_steps_back_through_edit_places() {
    let d = tmp("lastchange");
    fs::write(d.join("main.c"), lines(30)).unwrap();
    let mut a = app(&d, &["main.c"]);
    to_line(&mut a, 2);
    typ(&mut a, "x");
    to_line(&mut a, 3);
    typ(&mut a, "y"); // within 2 lines: the same place
    to_line(&mut a, 20);
    typ(&mut a, "z");
    to_line(&mut a, 10);
    assert!(dispatch(&mut a, "JumpToLastChange"));
    assert_eq!(caret_line(&a), 20);
    assert!(dispatch(&mut a, "JumpToLastChange"), "on the newest one: the one before");
    assert_eq!(caret_line(&a), 3);
    assert!(dispatch(&mut a, "JumpToLastChange"));
    assert_eq!(a.status(), Some("Keine weitere Änderung"));
    assert_eq!(caret_line(&a), 3);
    // A new edit starts again from the newest.
    typ(&mut a, "w");
    to_line(&mut a, 25);
    assert!(dispatch(&mut a, "JumpToLastChange"));
    assert_eq!(caret_line(&a), 3);
}

#[test]
fn places_follow_edits_above_them() {
    let d = tmp("follow");
    fs::write(d.join("main.c"), lines(30)).unwrap();
    let mut a = app(&d, &["main.c"]);
    to_line(&mut a, 20);
    typ(&mut a, "z");
    // A Back place at line 25.
    to_line(&mut a, 15);
    assert!(dispatch(&mut a, "ToggleBookmark1"));
    to_line(&mut a, 25);
    assert!(dispatch(&mut a, "GotoBookmark1"));
    to_line(&mut a, 0);
    key(&mut a, KeyCode::Enter, M::NONE);
    key(&mut a, KeyCode::Enter, M::NONE);
    to_line(&mut a, 10);
    // The newest edit is where the caret was after it (line 2); the older one moved from 20 to 22.
    assert!(dispatch(&mut a, "JumpToLastChange"));
    assert_eq!(caret_line(&a), 2);
    assert!(dispatch(&mut a, "JumpToLastChange"));
    assert_eq!(caret_line(&a), 22);
    // Back places move as well: back over both jumps of Ctrl+Shift+Backspace, then the bookmark jump.
    for _ in 0..3 {
        assert!(dispatch(&mut a, "Back"));
    }
    assert_eq!(caret_line(&a), 27);
}

#[test]
fn recent_locations_lists_jumps_and_edits() {
    let d = tmp("recent");
    fs::write(d.join("main.c"), lines(30)).unwrap();
    fs::write(d.join("other.c"), "int other_place;\n").unwrap();
    let mut a = app(&d, &["main.c", "other.c"]);
    a.open(&d.join("main.c"));
    to_line(&mut a, 5);
    typ(&mut a, "q");
    to_line(&mut a, 12);
    assert!(dispatch(&mut a, "ToggleBookmark1"));
    a.open(&d.join("other.c"));
    assert!(dispatch(&mut a, "GotoBookmark1"), "a jump from other.c records it");
    key(&mut a, KeyCode::Char('e'), M::CONTROL | M::SHIFT);
    let shown = screen(&mut a, 80, 16);
    assert!(shown.iter().any(|l| l.contains("main.c:6") && l.contains("qint v5;")), "{shown:#?}");
    assert!(shown.iter().any(|l| l.contains("other.c:1") && l.contains("other_place")), "{shown:#?}");
    // Again: only changes.
    key(&mut a, KeyCode::Char('e'), M::CONTROL | M::SHIFT);
    let shown = screen(&mut a, 80, 16);
    assert!(shown.iter().any(|l| l.contains("Zuletzt geänderte Orte")), "{shown:#?}");
    assert!(!shown.iter().any(|l| l.contains("other.c:1")), "{shown:#?}");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(file_name(&a), "main.c");
    assert_eq!(caret_line(&a), 5);
}

#[test]
fn switch_header_source_by_name() {
    let d = tmp("header");
    fs::create_dir_all(d.join("src")).unwrap();
    fs::create_dir_all(d.join("include")).unwrap();
    fs::write(d.join("list.c"), "#include \"list.h\"\n").unwrap();
    fs::write(d.join("list.h"), "void f(void);\n").unwrap();
    fs::write(d.join("src/util.cpp"), "").unwrap();
    fs::write(d.join("include/util.hpp"), "").unwrap();
    fs::write(d.join("lonely.c"), "").unwrap();
    fs::write(d.join(".git"), "").unwrap();
    let mut a = app(&d, &["list.c"]);
    key(&mut a, KeyCode::F(10), M::NONE);
    assert_eq!(file_name(&a), "list.h");
    assert!(dispatch(&mut a, "SwitchHeaderSource"));
    assert_eq!(file_name(&a), "list.c");
    a.open(&d.join("src/util.cpp"));
    assert!(dispatch(&mut a, "SwitchHeaderSource"));
    assert_eq!(file_name(&a), "util.hpp", "found elsewhere in the project");
    a.open(&d.join("lonely.c"));
    assert!(dispatch(&mut a, "SwitchHeaderSource"));
    assert_eq!(file_name(&a), "lonely.c");
    assert_eq!(a.status(), Some("Kein Gegenstück zu lonely.c gefunden"));
}

#[test]
fn ctrl_shift_enter_completes_the_statement_in_one_undo_step() {
    let d = tmp("statement");
    fs::write(d.join("main.c"), "int main(void) {\n    if (x > 0\n}\n").unwrap();
    let mut a = app(&d, &["main.c"]);
    to_line(&mut a, 1);
    key(&mut a, KeyCode::Enter, M::CONTROL | M::SHIFT);
    assert_eq!(a.docs[a.active].doc.rope().to_string(), "int main(void) {\n    if (x > 0) {\n        \n    }\n}\n");
    assert_eq!(caret_line(&a), 2);
    typ(&mut a, "y");
    key(&mut a, KeyCode::Char('z'), M::CONTROL);
    key(&mut a, KeyCode::Char('z'), M::CONTROL);
    assert_eq!(a.docs[a.active].doc.rope().to_string(), "int main(void) {\n    if (x > 0\n}\n");
}

fn text(a: &App) -> String {
    a.docs[a.active].doc.rope().to_string()
}

#[test]
fn alt_slash_completes_words_nearest_first_and_cycles() {
    let d = tmp("hippie");
    fs::write(d.join("main.c"), "int counter;\nint count_all;\n\nint country;\n").unwrap();
    fs::write(d.join("other.c"), "int countdown;\n").unwrap();
    let mut a = app(&d, &["other.c", "main.c"]);
    a.open(&d.join("main.c"));
    to_line(&mut a, 2);
    typ(&mut a, "cou");
    key(&mut a, KeyCode::Char('/'), M::ALT);
    assert_eq!(text(&a).lines().nth(2), Some("count_all"), "nearest before the caret first");
    key(&mut a, KeyCode::Char('/'), M::ALT);
    assert_eq!(text(&a).lines().nth(2), Some("counter"));
    key(&mut a, KeyCode::Char('/'), M::ALT);
    assert_eq!(text(&a).lines().nth(2), Some("country"), "then after the caret");
    key(&mut a, KeyCode::Char('/'), M::ALT);
    assert_eq!(text(&a).lines().nth(2), Some("countdown"), "then other tabs");
    key(&mut a, KeyCode::Char('/'), M::ALT | M::SHIFT);
    assert_eq!(text(&a).lines().nth(2), Some("country"), "Alt+Shift+/ goes back");
    // Any other key ends the cycle: the next Alt+/ starts from the new prefix.
    typ(&mut a, "_");
    key(&mut a, KeyCode::Char('/'), M::ALT);
    assert_eq!(a.status(), Some("Keine Vervollständigung für „country_“"));
    assert_eq!(text(&a).lines().nth(2), Some("country_"));
}

#[test]
fn ctrl_shift_v_pastes_from_the_history() {
    let d = tmp("history");
    fs::write(d.join("main.c"), "one\ntwo\nthree\n").unwrap();
    let mut a = app(&d, &["main.c"]);
    for _ in 0..3 {
        key(&mut a, KeyCode::Char('c'), M::CONTROL); // whole line
        key(&mut a, KeyCode::Down, M::NONE);
    }
    key(&mut a, KeyCode::Char('v'), M::CONTROL | M::SHIFT);
    let shown = screen(&mut a, 60, 14);
    let rows: Vec<&String> = shown.iter().filter(|l| l.contains("1 Zeile")).collect();
    assert_eq!(rows.len(), 3, "{shown:#?}");
    assert!(rows[0].contains("three") && rows[2].contains("one"), "newest first: {shown:#?}");
    key(&mut a, KeyCode::Down, M::NONE);
    key(&mut a, KeyCode::Delete, M::NONE); // two; the selection stays on the next one: one
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(text(&a), "one\ntwo\nthree\none\n", "two was removed, one pasted as a line");
    key(&mut a, KeyCode::Char('v'), M::CONTROL | M::SHIFT);
    let shown = screen(&mut a, 60, 14);
    assert_eq!(shown.iter().filter(|l| l.contains("1 Zeile")).count(), 2, "{shown:#?}");
}

#[cfg(feature = "templates")]
#[test]
fn alt_slash_leaves_a_live_template_intact() {
    let d = tmp("hippie-tpl");
    fs::write(d.join("main.c"), "\nint kount;\n").unwrap();
    let mut a = app(&d, &["main.c"]);
    typ(&mut a, "fori");
    key(&mut a, KeyCode::Tab, M::NONE);
    typ(&mut a, "k");
    key(&mut a, KeyCode::Char('/'), M::ALT);
    assert!(text(&a).starts_with("for (int k = 0; k < n; k++)"), "{}", text(&a));
    assert!(a.status().is_some_and(|s| s.contains("Vorlage")), "{:?}", a.status());
    typ(&mut a, "x");
    assert!(text(&a).starts_with("for (int kx = 0; kx < n; kx++)"), "the template still works: {}", text(&a));
}

#[cfg(feature = "vim")]
#[test]
fn vim_deletes_stay_out_of_the_clipboard_history() {
    let d = tmp("vim-history");
    fs::write(d.join("config/config.toml"), "[lsp]\ncommand = []\n[editor]\nvim = true\n").unwrap();
    fs::write(d.join("main.c"), "abc\nkeep\n").unwrap();
    let mut a = app(&d, &["main.c"]);
    typ(&mut a, "jyy");
    typ(&mut a, "kxx");
    key(&mut a, KeyCode::Char('v'), M::CONTROL | M::SHIFT);
    let shown = screen(&mut a, 60, 12);
    assert_eq!(shown.iter().filter(|l| l.contains("Zeile")).count(), 1, "only the yank: {shown:#?}");
    assert!(shown.iter().any(|l| l.contains("keep")));
}

// ---- M9f: snippet and across restarts (Spec 14.6) ----

#[test]
fn recent_locations_show_a_snippet_of_the_selected_place() {
    let d = tmp("snippet");
    fs::write(d.join("a.c"), lines(20)).unwrap();
    let mut a = app(&d, &["a.c"]);
    to_line(&mut a, 10);
    typ(&mut a, "x");
    assert!(dispatch(&mut a, "RecentLocations"));
    let s = screen(&mut a, 100, 30);
    let at = |t: &str| s.iter().position(|l| l.contains(t));
    let (before, here, after) = (at("10  int v9;"), at("›   11  xint v10;"), at("12  int v11;"));
    assert!(before.is_some() && here.is_some() && after.is_some(), "{s:#?}");
    assert!(before < here && here < after, "{s:#?}");
}

#[test]
fn places_survive_a_restart() {
    let d = tmp("restart");
    fs::write(d.join("a.c"), lines(30)).unwrap();
    fs::write(d.join("b.c"), "int b;\r\nint c;\r\nint d;\r\n").unwrap();
    let mut a = app(&d, &["a.c", "b.c"]);
    to_line(&mut a, 2);
    typ(&mut a, "y");
    a.open(&d.join("a.c"));
    to_line(&mut a, 20);
    typ(&mut a, "x");
    a.request_quit();
    assert!(a.should_exit());
    drop(a);
    // Opened without those files: the places are back, read from disk.
    fs::write(d.join("c.c"), "int main(void) { return 0; }\n").unwrap();
    let mut a = app(&d, &["c.c"]);
    assert!(dispatch(&mut a, "RecentLocations"));
    let s = screen(&mut a, 100, 30);
    assert!(s.iter().any(|l| l.contains("a.c:21") && l.contains("xint v20;")), "{s:#?}");
    assert!(s.iter().any(|l| l.contains("b.c:3") && l.contains("yint d;")), "{s:#?}");
    // Enter on the newest (a.c:21) opens the file at that place.
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(file_name(&a), "a.c");
    assert_eq!(caret_line(&a), 20);
}

#[test]
fn saving_with_many_places_in_a_big_file_is_quick() {
    let d = tmp("many-places");
    fs::write(d.join("a.c"), lines(200_000)).unwrap();
    let mut a = app(&d, &["a.c"]);
    for k in 0..100 {
        let r = a.docs[a.active].doc.rope().clone();
        let at = r.line_to_char(199_000 - k * 10);
        a.docs[a.active].doc.set_sels(myde_core::Selections::caret(at));
        typ(&mut a, "x");
    }
    let t = std::time::Instant::now();
    a.save_all();
    assert!(t.elapsed().as_millis() < 1000, "every autosave writes the places: {:?}", t.elapsed());
}

#[test]
fn places_of_vanished_files_are_dropped_and_lines_clamped() {
    let d = tmp("vanish");
    fs::write(d.join("a.c"), lines(30)).unwrap();
    fs::write(d.join("b.c"), lines(30)).unwrap();
    let mut a = app(&d, &["a.c", "b.c"]);
    to_line(&mut a, 25);
    typ(&mut a, "x");
    a.open(&d.join("a.c"));
    to_line(&mut a, 25);
    typ(&mut a, "x");
    a.request_quit();
    drop(a);
    fs::remove_file(d.join("b.c")).unwrap();
    fs::write(d.join("a.c"), "kurz\n").unwrap();
    fs::write(d.join("c.c"), "int c;\n").unwrap();
    let mut a = app(&d, &["c.c"]);
    assert!(dispatch(&mut a, "RecentLocations"));
    let s = screen(&mut a, 100, 30);
    assert!(!s.iter().any(|l| l.contains("b.c")), "{s:#?}");
    assert!(s.iter().any(|l| l.contains("a.c:")), "{s:#?}");
}

#[test]
fn places_in_latin1_files_survive_a_restart() {
    let d = tmp("latin1");
    // "Größe" in ISO-8859-1: not UTF-8.
    let mut bytes = b"int a;\n/* Gr\xf6\xdfe */\n".to_vec();
    bytes.extend(lines(10).into_bytes());
    fs::write(d.join("a.c"), &bytes).unwrap();
    let mut a = app(&d, &["a.c"]);
    to_line(&mut a, 2);
    typ(&mut a, "x");
    a.request_quit();
    drop(a);
    fs::write(d.join("c.c"), "int c;\n").unwrap();
    let mut a = app(&d, &["c.c"]);
    assert!(dispatch(&mut a, "RecentLocations"));
    let s = screen(&mut a, 100, 30);
    assert!(s.iter().any(|l| l.contains("a.c:3") && l.contains("xint v0;")), "{s:#?}");
    assert!(s.iter().any(|l| l.contains("Größe")), "snippet decoded like the editor: {s:#?}");
}

#[test]
fn a_damaged_places_file_keeps_at_most_the_newest_places() {
    let d = tmp("damaged");
    fs::write(d.join("a.c"), lines(10)).unwrap();
    let mut a = app(&d, &["a.c"]);
    to_line(&mut a, 1);
    typ(&mut a, "x");
    a.request_quit();
    drop(a);
    let file = fs::read_dir(d.join("state/places")).unwrap().flatten().map(|e| e.path()).next().unwrap();
    let a_c = d.join("a.c").display().to_string();
    let mut text = String::from("Unsinn\n\t\t\t\nj\tx\t0\tnirgends\n");
    for i in 0..5000 {
        text.push_str(&format!("j\t{}\t0\t{a_c}\n", i % 10));
    }
    fs::write(&file, text).unwrap();
    let mut a = app(&d, &["a.c"]);
    assert!(dispatch(&mut a, "RecentLocations"));
    let s = screen(&mut a, 100, 40);
    assert!(s.iter().any(|l| l.contains("a.c:10")), "{s:#?}");
    a.request_quit();
    drop(a);
    let kept = fs::read_to_string(&file).unwrap().lines().count();
    assert!(kept <= 100, "{kept} places kept");
}
