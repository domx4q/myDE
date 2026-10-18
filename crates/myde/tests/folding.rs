//! M7b: code folding (Spec 12.2).

use myde::actions::dispatch;
use myde::app::{App, Options};
use myde_core::Selections;
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers as M, MouseButton, MouseEvent, MouseEventKind};
use std::fs;
use std::path::{Path, PathBuf};

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-fold-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(d.join("config")).unwrap();
    fs::write(d.join("config/config.toml"), "[lsp]\ncommand = []\n").unwrap();
    d
}

fn app(d: &Path, text: &str) -> App {
    fs::write(d.join("main.c"), text).unwrap();
    App::new(Options {
        files: vec![d.join("main.c")],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    })
}

fn key(a: &mut App, code: KeyCode, mods: M) {
    a.handle_event(Event::Key(KeyEvent::new(code, mods)));
    a.after_event();
}

fn click(a: &mut App, x: u16, y: u16) {
    for kind in [MouseEventKind::Down(MouseButton::Left), MouseEventKind::Up(MouseButton::Left)] {
        a.handle_event(Event::Mouse(MouseEvent { kind, column: x, row: y, modifiers: M::NONE }));
        a.after_event();
    }
}

fn screen(a: &mut App, w: u16, h: u16) -> Vec<String> {
    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(w, h)).unwrap();
    term.draw(|f| a.render(f)).unwrap();
    myde_tui::buffer_lines(term.backend().buffer())
}

fn caret_line(a: &App) -> usize {
    let d = &a.docs[a.active].doc;
    d.rope().char_to_line(d.sels().primary().head)
}

fn to_line(a: &mut App, line: usize) {
    let d = &mut a.docs[a.active].doc;
    let p = d.rope().line_to_char(line);
    d.set_sels(Selections::caret(p));
    a.after_event();
}

/// Editor rows of the screen (without tab bar and status line), trimmed.
fn rows(a: &mut App) -> Vec<String> {
    let s = screen(a, 50, 14);
    s[1..s.len() - 1].iter().map(|l| l.trim_end().to_string()).filter(|l| !l.is_empty()).collect()
}

const CODE: &str = "int main(void) {\n    if (x) {\n        a();\n        b();\n    }\n    c();\n}\nint z;\n";

#[test]
fn ctrl_minus_folds_the_block_and_ctrl_equals_opens_it() {
    let d = tmp("basic");
    let mut a = app(&d, CODE);
    to_line(&mut a, 2);
    key(&mut a, KeyCode::Char('-'), M::CONTROL);
    assert_eq!(caret_line(&a), 1, "the caret leaves the hidden lines");
    assert_eq!(rows(&mut a), [" 1 int main(void) {", " 2     if (x) { …}", " 6     c();", " 7 }", " 8 int z;", " 9"]);
    key(&mut a, KeyCode::Down, M::NONE);
    assert_eq!(caret_line(&a), 5, "↓ skips the fold");
    key(&mut a, KeyCode::Up, M::NONE);
    assert_eq!(caret_line(&a), 1);
    // Again: the next outer block.
    key(&mut a, KeyCode::Char('-'), M::CONTROL);
    assert_eq!(rows(&mut a), [" 1 int main(void) { …}", " 8 int z;", " 9"]);
    key(&mut a, KeyCode::Char('='), M::CONTROL);
    assert_eq!(rows(&mut a).len(), 6, "the outer opens, the inner stays folded");
    to_line(&mut a, 1);
    key(&mut a, KeyCode::Char('+'), M::CONTROL);
    assert_eq!(rows(&mut a).len(), 9);
}

#[test]
fn all_regions_and_levels() {
    let d = tmp("all");
    let mut a = app(&d, CODE);
    assert!(dispatch(&mut a, "CollapseAllRegions"));
    assert_eq!(rows(&mut a), [" 1 int main(void) { …}", " 8 int z;", " 9"]);
    assert!(dispatch(&mut a, "ExpandAllRegions"));
    assert_eq!(rows(&mut a).len(), 9);
    assert!(dispatch(&mut a, "ExpandAllToLevel1"));
    assert_eq!(rows(&mut a), [" 1 int main(void) {", " 2     if (x) { …}", " 6     c();", " 7 }", " 8 int z;", " 9"]);
}

#[test]
fn landing_in_hidden_lines_opens_the_fold() {
    let d = tmp("land");
    let mut a = app(&d, CODE);
    to_line(&mut a, 2);
    key(&mut a, KeyCode::Char('-'), M::CONTROL);
    to_line(&mut a, 3); // like a search hit, Go to Line or an error jump
    assert_eq!(rows(&mut a).len(), 9);
    // A selection over the fold keeps it folded and copies the hidden text too.
    to_line(&mut a, 2);
    key(&mut a, KeyCode::Char('-'), M::CONTROL);
    key(&mut a, KeyCode::Home, M::NONE);
    key(&mut a, KeyCode::Down, M::SHIFT);
    key(&mut a, KeyCode::Char('c'), M::CONTROL);
    assert_eq!(rows(&mut a).len(), 6, "still folded");
    key(&mut a, KeyCode::End, M::NONE);
    key(&mut a, KeyCode::Char('v'), M::CONTROL);
    assert!(a.docs[a.active].doc.rope().to_string().matches("a();").count() == 2);
}

#[test]
fn deleting_the_closing_bracket_drops_the_fold() {
    let d = tmp("drop");
    let mut a = app(&d, CODE);
    to_line(&mut a, 2);
    key(&mut a, KeyCode::Char('-'), M::CONTROL);
    // Line 4 (`    }`) is hidden; delete its `}` through the document.
    let rope = a.docs[a.active].doc.rope().clone();
    let close = rope.line_to_char(4) + 4;
    let tx =
        myde_core::Transaction::new(&rope, vec![myde_core::Change { from: close, to: close + 1, text: String::new() }]);
    a.docs[a.active].doc.apply(myde_core::Edit::new(tx, Selections::caret(0))).unwrap();
    a.after_event();
    assert_eq!(rows(&mut a).len(), 9);
}

#[test]
fn mouse_below_a_fold_and_on_the_placeholder() {
    let d = tmp("mouse");
    let mut a = app(&d, CODE);
    to_line(&mut a, 2);
    key(&mut a, KeyCode::Char('-'), M::CONTROL);
    screen(&mut a, 50, 14);
    click(&mut a, 6, 3); // screen row 3 = editor row 2 = line 6 (`    c();`)
    assert_eq!(caret_line(&a), 5);
    // The placeholder `…}` after `    if (x) {` (gutter 3 columns, text 12 columns).
    click(&mut a, 3 + 14, 2);
    assert_eq!(rows(&mut a).len(), 9, "a click on the placeholder opens the fold");
}

#[test]
fn ctrl_period_folds_the_selection() {
    let d = tmp("selection");
    let mut a = app(&d, "a\nb\nc\nd\ne\n");
    key(&mut a, KeyCode::Down, M::SHIFT);
    key(&mut a, KeyCode::Down, M::SHIFT);
    key(&mut a, KeyCode::End, M::SHIFT);
    key(&mut a, KeyCode::Char('.'), M::CONTROL);
    assert_eq!(rows(&mut a), [" 1 a …", " 4 d", " 5 e", " 6"]);
    to_line(&mut a, 0);
    key(&mut a, KeyCode::Char('.'), M::CONTROL);
    assert_eq!(rows(&mut a).len(), 6, "Ctrl+. on such a fold opens it");
}

#[cfg(feature = "debugger")]
#[test]
fn gutter_click_after_a_fold_sets_the_right_breakpoint() {
    let d = tmp("gutter");
    let mut a = app(&d, CODE);
    to_line(&mut a, 2);
    key(&mut a, KeyCode::Char('-'), M::CONTROL);
    screen(&mut a, 50, 14);
    click(&mut a, 0, 3);
    assert_eq!(a.docs[a.active].doc.mark_lines(), vec![5]);
}

#[cfg(feature = "vim")]
#[test]
fn vim_z_commands() {
    let d = tmp("vim");
    fs::write(d.join("config/config.toml"), "[lsp]\ncommand = []\n[editor]\nvim = true\n").unwrap();
    let mut a = app(&d, CODE);
    to_line(&mut a, 2);
    for c in "zc".chars() {
        key(&mut a, KeyCode::Char(c), M::NONE);
    }
    assert_eq!(rows(&mut a).len(), 6);
    for c in "zo".chars() {
        key(&mut a, KeyCode::Char(c), M::NONE);
    }
    assert_eq!(rows(&mut a).len(), 9);
    for c in "zM".chars() {
        key(&mut a, KeyCode::Char(c), M::NONE);
    }
    assert_eq!(rows(&mut a).len(), 3);
    for c in "zR".chars() {
        key(&mut a, KeyCode::Char(c), M::NONE);
    }
    assert_eq!(rows(&mut a).len(), 9);
}

#[cfg(feature = "vim")]
#[test]
fn vim_j_and_k_step_over_a_fold() {
    let d = tmp("vim-jk");
    fs::write(d.join("config/config.toml"), "[lsp]\ncommand = []\n[editor]\nvim = true\n").unwrap();
    let mut a = app(&d, CODE);
    to_line(&mut a, 2);
    for c in "zcj".chars() {
        key(&mut a, KeyCode::Char(c), M::NONE);
    }
    assert_eq!(caret_line(&a), 5);
    key(&mut a, KeyCode::Char('k'), M::NONE);
    assert_eq!(caret_line(&a), 1);
    assert_eq!(rows(&mut a).len(), 6, "still folded");
}

#[test]
fn page_top_keeps_the_column_with_folds_and_horizontal_scroll() {
    let d = tmp("pagetop");
    let long = format!("{}\n", "a".repeat(300)).repeat(6);
    let mut a = app(&d, &format!("{long}int f() {{\n    x();\n    y();\n}}\n"));
    to_line(&mut a, 7);
    key(&mut a, KeyCode::Char('-'), M::CONTROL);
    to_line(&mut a, 2);
    let at = a.docs[a.active].doc.rope().line_to_char(2) + 100;
    a.docs[a.active].doc.set_sels(Selections::caret(at));
    a.docs[a.active].view.follow = true;
    screen(&mut a, 50, 14);
    assert!(myde::actions::dispatch(&mut a, "EditorMoveToPageTop"));
    let d0 = &a.docs[a.active].doc;
    assert_eq!(d0.sels().primary().head, 100, "line 0, column 100");
}

#[test]
fn a_click_past_the_placeholder_places_the_caret() {
    let d = tmp("pastph");
    let mut a = app(&d, CODE);
    to_line(&mut a, 2);
    key(&mut a, KeyCode::Char('-'), M::CONTROL);
    screen(&mut a, 50, 14);
    click(&mut a, 3 + 30, 2);
    assert_eq!(rows(&mut a).len(), 6, "still folded");
    let d0 = &a.docs[a.active].doc;
    assert_eq!(d0.sels().primary().head, d0.rope().line_to_char(1) + 12, "end of the header");
}

#[test]
fn many_folds_stay_fast() {
    let d = tmp("many");
    let text: String =
        (0..10_000).map(|i| format!("int f{i}(void) {{\n    if (x) {{\n        y();\n    }}\n}}\n")).collect();
    let mut a = app(&d, &text);
    let t = std::time::Instant::now();
    assert!(dispatch(&mut a, "CollapseAllRegions"));
    a.after_event();
    for _ in 0..20 {
        key(&mut a, KeyCode::Down, M::NONE);
        screen(&mut a, 80, 30);
    }
    typ_line(&mut a);
    let took = t.elapsed();
    assert_eq!(caret_line(&a), 100, "20 folded functions down");
    assert!(took < std::time::Duration::from_secs(10), "{took:?} (quadratic work?)");
}

fn typ_line(a: &mut App) {
    key(a, KeyCode::End, M::NONE);
    key(a, KeyCode::Char(' '), M::NONE);
}
