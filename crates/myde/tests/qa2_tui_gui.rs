//! QA round 2: messages in an 80-column terminal, pasting into dialogs, mouse in lists.

use myde::app::{App, Options};
use myde::overlay::Overlay;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers as M, MouseButton, MouseEvent, MouseEventKind};
use std::fs;
use std::path::{Path, PathBuf};

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-qa2-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(d.join("config")).unwrap();
    d
}

fn app_in(d: &Path, files: &[&str]) -> App {
    fs::write(d.join("config/config.toml"), "[lsp]\ncommand = []\n").unwrap();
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

fn screen(a: &mut App, (w, h): (u16, u16)) -> Vec<String> {
    let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
    a.handle_event(Event::Resize(w, h));
    term.draw(|f| a.render(f)).unwrap();
    myde_tui::buffer_lines(term.backend().buffer())
}

fn mouse(a: &mut App, kind: MouseEventKind, (column, row): (u16, u16)) {
    a.handle_event(Event::Mouse(MouseEvent { kind, column, row, modifiers: M::NONE }));
    a.after_event();
}

fn click(a: &mut App, at: (u16, u16)) {
    mouse(a, MouseEventKind::Down(MouseButton::Left), at);
    mouse(a, MouseEventKind::Up(MouseButton::Left), at);
}

/// Cell of the first `needle` on the screen.
fn find(lines: &[String], needle: &str) -> (u16, u16) {
    let hit =
        lines.iter().enumerate().find_map(|(y, l)| l.find(needle).map(|b| (l[..b].chars().count() as u16, y as u16)));
    hit.unwrap_or_else(|| panic!("{needle:?} not on screen:\n{}", lines.join("\n")))
}

/// The hint with the replacement keys was cut before "Q Ende" in an ordinary 80x24 terminal.
#[test]
fn the_hint_without_kitty_fits_80_columns() {
    let d = tmp("hint");
    fs::write(d.join("a.c"), "int x;\n").unwrap();
    let mut a = app_in(&d, &["a.c"]);
    a.use_legacy_keys();
    let last = screen(&mut a, (80, 24)).pop().unwrap();
    assert!(last.contains("Alt+Shift+N Datei") && last.contains("Q Ende"), "{last:?}");
    // It stays, but from the first key on only in the free room: the clock was never visible.
    key(&mut a, KeyCode::Right, M::NONE);
    let last = screen(&mut a, (80, 24)).pop().unwrap();
    assert!(last.contains("Alt+Shift+N Datei") && last.contains('…'), "{last:?}");
    let clock = last.trim_end().rsplit(' ').next().unwrap();
    assert!(last.contains("1:2  LF  UTF-8") && clock.len() == 5 && clock.contains(':'), "{last:?}");
    let _ = fs::remove_dir_all(&d);
}

/// What the focused text field of the open dialog holds.
fn field(a: &App) -> String {
    match &a.overlay {
        Overlay::GotoLine(f) => f.text.clone(),
        Overlay::Goto(st) => st.field.text.clone(),
        Overlay::Settings(st) => st.editing.as_ref().map_or(&st.filter, |(_, f)| f).text.clone(),
        Overlay::FileOp(st) => st.field.text.clone(),
        #[cfg(feature = "run")]
        Overlay::RunConfig(f) => f.fields[f.selected].text.clone(),
        _ => panic!("no dialog with a field"),
    }
}

/// Pasted text vanished in most dialogs, both with Ctrl+V and from the terminal.
#[test]
fn paste_reaches_the_field_of_every_dialog() {
    let d = tmp("paste");
    fs::write(d.join("a.c"), "int x;\nint y;\nint z;\n").unwrap();
    let mut a = app_in(&d, &["a.c"]);
    let mut dialogs = vec!["GotoLine", "GotoFile", "ShowSettings"];
    if cfg!(feature = "run") {
        dialogs.push("ChooseRunConfiguration");
    }
    for id in dialogs {
        for by_key in [true, false] {
            assert!(myde::actions::dispatch(&mut a, id), "{id}");
            if id == "ChooseRunConfiguration" && matches!(a.overlay, Overlay::Pick(_)) {
                key(&mut a, KeyCode::Down, M::NONE);
                key(&mut a, KeyCode::Enter, M::NONE);
            }
            if by_key {
                a.clipboard.set("2\nrest".into(), false);
                key(&mut a, KeyCode::Char('v'), M::CONTROL);
            } else {
                a.handle_event(Event::Paste("2\nrest".into()));
                a.after_event();
            }
            assert_eq!(field(&a), "2", "{id}, by key: {by_key}");
            a.overlay = Overlay::None;
        }
    }
    assert_eq!(a.docs[0].doc.rope().to_string(), "int x;\nint y;\nint z;\n", "nothing behind the dialog");
    // The list follows the pasted text.
    myde::actions::dispatch(&mut a, "GotoFile");
    a.handle_event(Event::Paste("gibtsnicht".into()));
    assert!(matches!(&a.overlay, Overlay::Goto(st) if st.shown.is_empty()));
    let _ = fs::remove_dir_all(&d);
}

/// Ctrl+D (duplicate line) or Ctrl+A out of habit: the first threw the unsaved text away for good.
#[test]
fn shortcuts_do_not_answer_the_recovery_dialog() {
    let d = tmp("recovery");
    fs::write(d.join("a.c"), "orig").unwrap();
    {
        let mut a = app_in(&d, &["a.c"]);
        key(&mut a, KeyCode::Char('Q'), M::SHIFT);
    }
    let mut b = app_in(&d, &["a.c"]);
    for (c, m) in [('d', M::CONTROL), ('d', M::ALT), ('D', M::ALT | M::SHIFT), ('a', M::CONTROL)] {
        key(&mut b, KeyCode::Char(c), m);
        assert!(matches!(b.overlay, Overlay::Recovery(_)), "{c} with {m:?}");
    }
    key(&mut b, KeyCode::Char('a'), M::NONE);
    assert_eq!(b.docs[0].doc.rope().to_string(), "Qorig");
    let _ = fs::remove_dir_all(&d);
}

/// A click on a row of a choice list did nothing.
#[test]
fn a_click_chooses_from_a_list() {
    let d = tmp("pick");
    fs::write(d.join("a.c"), "x = 1;\n").unwrap();
    let mut a = app_in(&d, &["a.c"]);
    myde::actions::dispatch(&mut a, "SurroundWith");
    let lines = screen(&mut a, (80, 24));
    let at = find(&lines, "do / while");
    click(&mut a, (0, 23));
    assert!(matches!(a.overlay, Overlay::Pick(_)), "a click beside the list is ignored");
    click(&mut a, at);
    assert!(matches!(a.overlay, Overlay::None));
    let text = a.docs[0].doc.rope().to_string();
    assert!(text.starts_with("do {"), "{text:?}");
    let _ = fs::remove_dir_all(&d);
}

/// The settings list ignored the wheel, unlike every other list.
#[test]
fn the_wheel_moves_through_the_settings() {
    let d = tmp("wheel");
    fs::write(d.join("a.c"), "int x;\n").unwrap();
    let mut a = app_in(&d, &["a.c"]);
    myde::actions::dispatch(&mut a, "ShowSettings");
    screen(&mut a, (80, 24));
    let selected = |a: &App| if let Overlay::Settings(st) = &a.overlay { st.selected } else { panic!("closed") };
    mouse(&mut a, MouseEventKind::ScrollUp, (40, 12));
    assert_eq!(selected(&a), 0, "stops at the top");
    for _ in 0..3 {
        mouse(&mut a, MouseEventKind::ScrollDown, (40, 12));
    }
    assert_eq!(selected(&a), 3);
    for _ in 0..200 {
        mouse(&mut a, MouseEventKind::ScrollDown, (40, 12));
    }
    let end = selected(&a);
    mouse(&mut a, MouseEventKind::ScrollDown, (40, 12));
    assert!(end > 3 && selected(&a) == end, "stops at the bottom");
    let _ = fs::remove_dir_all(&d);
}

/// Double click and drag selects whole words; the word clicked first stays selected.
#[test]
fn dragging_after_a_double_click_keeps_the_word() {
    let d = tmp("drag");
    fs::write(d.join("a.c"), "alpha beta gamma\n").unwrap();
    let mut a = app_in(&d, &["a.c"]);
    let (x, y) = find(&screen(&mut a, (80, 24)), "beta");
    click(&mut a, (x + 2, y));
    mouse(&mut a, MouseEventKind::Down(MouseButton::Left), (x + 2, y));
    let sel = |a: &App| {
        let doc = &a.docs[0].doc;
        let p = doc.sels().primary();
        doc.rope().slice(p.from()..p.to()).to_string()
    };
    assert_eq!(sel(&a), "beta");
    mouse(&mut a, MouseEventKind::Drag(MouseButton::Left), (x + 7, y));
    assert_eq!(sel(&a), "beta gamma");
    mouse(&mut a, MouseEventKind::Drag(MouseButton::Left), (x - 3, y));
    assert_eq!(sel(&a), "alpha beta");
    let _ = fs::remove_dir_all(&d);
}

/// A click on a completion entry closed the popup and moved the caret into the text behind it.
#[test]
fn a_click_takes_the_completion_entry() {
    let d = tmp("lookup");
    fs::write(d.join("a.c"), "\nint wertung_alpha, wertung_beta, wertung_gamma;\nint mehr;\nint text;\nint hier;\n")
        .unwrap();
    let mut a = app_in(&d, &["a.c"]);
    for c in "wertu".chars() {
        key(&mut a, KeyCode::Char(c), M::NONE);
    }
    myde::actions::dispatch(&mut a, "CodeCompletion");
    a.after_event();
    let lines = screen(&mut a, (80, 24));
    let shown = a.completion.as_ref().map_or(0, |c| c.shown.len());
    assert!(shown >= 3, "{shown} entries:\n{}", lines.join("\n"));
    // Row 1 is the caret's line, the popup starts below it.
    let y = (2..24).find(|&y| lines[y].contains("wertung_beta") && !lines[y].contains("alpha")).expect("entry") as u16;
    let x = find(&lines[y as usize..], "wertung_beta").0;
    click(&mut a, (x, y));
    let text = a.docs[0].doc.rope().to_string();
    assert!(text.starts_with("wertung_beta\n"), "{text:?}");
    assert!(a.completion.is_none());
    let _ = fs::remove_dir_all(&d);
}

/// Ctrl+V with an empty clipboard leaves the preselected name of a dialog alone.
#[test]
fn an_empty_clipboard_deletes_nothing() {
    let d = tmp("empty");
    fs::write(d.join("a.c"), "int x;\n").unwrap();
    let mut a = app_in(&d, &["a.c"]);
    a.overlay = Overlay::GotoLine(myde_tui::field::TextField::selected("12"));
    key(&mut a, KeyCode::Char('v'), M::CONTROL);
    assert_eq!(field(&a), "12");
    let _ = fs::remove_dir_all(&d);
}

/// Dialogs and headers named keys that a terminal without the kitty protocol cannot send.
#[test]
fn hints_name_keys_the_terminal_can_send() {
    let d = tmp("keys");
    fs::write(d.join("a.c"), "int x;\n").unwrap();
    for legacy in [false, true] {
        let (quit, places) = if legacy { ("Alt+Shift+Q", "Alt+Shift+E") } else { ("Ctrl+Shift+Q", "Ctrl+Shift+E") };
        let mut a = app_in(&d, &["a.c"]);
        if legacy {
            a.use_legacy_keys();
        }
        myde::actions::dispatch(&mut a, "RecentLocations");
        let all = screen(&mut a, (100, 30)).join("\n");
        assert!(all.contains(&format!("{places} nur Änderungen")), "{all}");
        a.overlay = Overlay::None;
        // Cannot be saved: the folder is gone and a file is in its place.
        a.docs[0].conflict = true;
        key(&mut a, KeyCode::Char('y'), M::NONE);
        a.request_quit();
        let Overlay::Message(m) = &a.overlay else { panic!("the question is expected") };
        assert!(m.contains(&format!("Erneut {quit}")), "{m}");
        let mut empty = app_in(&d, &[]);
        if legacy {
            empty.use_legacy_keys();
        }
        empty.overlay = Overlay::None;
        let all = screen(&mut empty, (100, 30)).join("\n");
        assert!(all.contains(&format!("oder {quit}")), "{all}");
    }
    let _ = fs::remove_dir_all(&d);
}

/// Frames and variables ignored both the wheel and clicks.
#[cfg(feature = "debugger")]
#[test]
fn the_mouse_works_in_the_debug_window() {
    use myde::debug::{Frame, Var, View};
    let d = tmp("debug");
    fs::write(d.join("a.c"), "int x;\n").unwrap();
    let mut a = app_in(&d, &["a.c"]);
    let vars = |a: &mut App| {
        a.debug.vars = (0..30)
            .map(|i| Var {
                depth: 0,
                name: format!("var{i:02}"),
                value: "1".into(),
                reference: 0,
                expanded: false,
                loaded: false,
                indexed: 0,
                more_from: None,
            })
            .collect();
    };
    a.debug.open = true;
    // Without a session the window starts with the console.
    a.debug.view = View::Frames;
    a.debug.frames = (0..30).map(|i| Frame { id: i, name: format!("frame{i:02}"), path: None, line: 1 }).collect();
    vars(&mut a);
    let lines = screen(&mut a, (80, 30));
    let at = find(&lines, "var01");
    for _ in 0..2 {
        mouse(&mut a, MouseEventKind::ScrollDown, at);
    }
    assert_eq!((a.debug.var, a.debug.frame), (2, 0), "wheel over the variables");
    click(&mut a, at);
    assert_eq!(a.debug.var, 1);
    assert!(a.debug.focused && a.debug.view == View::Vars);
    let at = find(&lines, "frame02");
    mouse(&mut a, MouseEventKind::ScrollDown, at);
    assert_eq!(a.debug.frame, 1, "wheel over the frames");
    mouse(&mut a, MouseEventKind::ScrollUp, at);
    mouse(&mut a, MouseEventKind::ScrollUp, at);
    assert_eq!(a.debug.frame, 0, "stops at the top");
    click(&mut a, at);
    assert_eq!(a.debug.frame, 2);
    assert!(a.debug.view == View::Frames);
    // A scrolled list: the click hits the row that is shown there.
    vars(&mut a);
    a.debug.var = 29;
    let lines = screen(&mut a, (80, 30));
    click(&mut a, find(&lines, "var28"));
    assert_eq!(a.debug.var, 28);
    let _ = fs::remove_dir_all(&d);
}
