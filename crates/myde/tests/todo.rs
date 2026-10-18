//! TODO list (Spec 14.5): TODO/FIXME in comments of the project, colored in the editor.

use myde::app::{App, Options};
use myde::goto::GotoTab;
use myde::overlay::Overlay;
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers as M};
use std::fs;

fn key(a: &mut App, code: KeyCode, mods: M) {
    a.handle_event(Event::Key(KeyEvent::new(code, mods)));
    a.after_event();
}

fn app() -> (std::path::PathBuf, App) {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-todo-{}-{nanos}", std::process::id()));
    fs::create_dir_all(d.join("config")).unwrap();
    fs::write(d.join("config/config.toml"), "[lsp]\ncommand = []\n").unwrap();
    fs::write(d.join("main.c"), "int main(void)\n{\n    return 0; // TODO: Rückgabe prüfen\n}\n").unwrap();
    fs::write(d.join("liste.c"), "/* FIXME: Speicher\n   freigeben */\nint x; /* todo klein */\n").unwrap();
    fs::write(d.join("notiz.txt"), "TODO ist hier kein Kommentar\n").unwrap();
    let a = App::new(Options {
        files: vec![d.join("main.c")],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    (d, a)
}

fn items(a: &App) -> Vec<(String, String)> {
    let Overlay::Goto(st) = &a.overlay else { panic!("no list") };
    assert_eq!(st.tab, GotoTab::Todo);
    st.shown.iter().map(|&i| (st.items[i].name.clone(), st.items[i].detail.clone())).collect()
}

#[test]
fn the_list_shows_todos_of_all_files_and_jumps() {
    let (d, mut a) = app();
    // Unsaved text of an open tab counts.
    key(&mut a, KeyCode::Home, M::CONTROL);
    for c in "// TODO neu\n".chars() {
        if c == '\n' { key(&mut a, KeyCode::Enter, M::NONE) } else { key(&mut a, KeyCode::Char(c), M::NONE) }
    }
    assert!(myde::actions::dispatch(&mut a, "ActivateTODOToolWindow"));
    let got = items(&a);
    assert_eq!(
        got,
        [
            ("FIXME: Speicher".to_string(), "liste.c:1".to_string()),
            ("TODO neu".to_string(), "main.c:1".to_string()),
            ("TODO: Rückgabe prüfen".to_string(), "main.c:4".to_string()),
        ]
    );
    for c in "rück".chars() {
        key(&mut a, KeyCode::Char(c), M::NONE);
    }
    assert_eq!(items(&a).len(), 1);
    key(&mut a, KeyCode::Enter, M::NONE);
    let dv = &a.docs[a.active];
    assert_eq!(dv.doc.path, d.join("main.c"));
    let head = dv.doc.sels().primary().head;
    assert_eq!(dv.doc.rope().char_to_line(head), 3);
    assert_eq!(head - dv.doc.rope().line_to_char(3), 17);
}

#[test]
fn todos_of_closed_latin1_files_read_like_the_editor() {
    let (d, mut a) = app();
    fs::write(d.join("alt.c"), b"int x; // TODO Gr\xf6\xdfe pr\xfcfen\n").unwrap();
    assert!(myde::actions::dispatch(&mut a, "ActivateTODOToolWindow"));
    assert!(items(&a).contains(&("TODO Größe prüfen".to_string(), "alt.c:1".to_string())), "{:?}", items(&a));
}

#[test]
fn todo_comments_get_their_own_color() {
    let (_d, mut a) = app();
    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(60, 10)).unwrap();
    term.draw(|f| a.render(f)).unwrap();
    let buf = term.backend().buffer();
    let row = (0..10).find(|&y| (0..60).map(|x| buf[(x, y)].symbol()).collect::<String>().contains("TODO")).unwrap();
    let line: String = (0..60).map(|x| buf[(x, row)].symbol()).collect();
    let x = line.find("TODO").unwrap();
    let x = line[..x].chars().count() as u16;
    assert_eq!(buf[(x, row)].fg, a.theme.todo);
    assert_ne!(a.theme.todo, a.theme.comment);
}

#[test]
fn many_todos_are_all_listed_and_filter_by_path() {
    let (d, mut a) = app();
    fs::create_dir_all(d.join("sub")).unwrap();
    for i in 0..250 {
        fs::write(d.join(format!("sub/f{i}.c")), "// TODO x\n").unwrap();
    }
    assert!(myde::actions::dispatch(&mut a, "ActivateTODOToolWindow"));
    assert_eq!(items(&a).len(), 252);
    for c in "sub/f249".chars() {
        key(&mut a, KeyCode::Char(c), M::NONE);
    }
    assert_eq!(items(&a), [("TODO x".to_string(), "sub/f249.c:1".to_string())]);
}
