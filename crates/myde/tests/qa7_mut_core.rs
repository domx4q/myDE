//! QA round 7 (mut-core): the settings dialog's keys and checks, pinned against surviving mutants.

use myde::app::{App, Options};
use myde::overlay::Overlay;
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers as M, MouseEvent, MouseEventKind};
use std::fs;
use std::path::PathBuf;

const TEMPLATE: &str = include_str!("../../../dist/config.toml");

fn app(name: &str) -> (PathBuf, App) {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-qa7-set-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(d.join("config")).unwrap();
    fs::write(d.join("config/config.toml"), TEMPLATE).unwrap();
    fs::write(d.join("main.c"), "int main(void) { return 0; }\n").unwrap();
    let a = App::new(Options {
        files: vec![d.join("main.c")],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    (d, a)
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

fn open(a: &mut App, filter: &str) {
    key(a, KeyCode::Char('s'), M::CONTROL | M::ALT);
    typ(a, filter);
}

fn selected(a: &App) -> usize {
    match &a.overlay {
        Overlay::Settings(st) => st.selected,
        _ => panic!("dialog closed"),
    }
}

fn config_text(d: &std::path::Path) -> String {
    fs::read_to_string(d.join("config/config.toml")).unwrap()
}

fn screen(a: &mut App) -> String {
    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(100, 30)).unwrap();
    term.draw(|f| a.render(f)).unwrap();
    let buf = term.backend().buffer().clone();
    (0..buf.area.height)
        .map(|y| (0..buf.area.width).map(|x| buf[(x, y)].symbol().to_string()).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn arrows_wrap_and_pages_stop_at_the_ends() {
    let (_, mut a) = app("nav");
    open(&mut a, "");
    key(&mut a, KeyCode::Up, M::NONE);
    let last = selected(&a);
    assert!(last > 12, "the full list has more than a page: {last}");
    key(&mut a, KeyCode::Down, M::NONE);
    assert_eq!(selected(&a), 0, "↓ on the last row goes to the first");
    key(&mut a, KeyCode::Down, M::NONE);
    assert_eq!(selected(&a), 1);
    key(&mut a, KeyCode::PageDown, M::NONE);
    assert_eq!(selected(&a), 11);
    key(&mut a, KeyCode::PageUp, M::NONE);
    assert_eq!(selected(&a), 1);
    key(&mut a, KeyCode::PageUp, M::NONE);
    assert_eq!(selected(&a), 0);
    for _ in 0..(last / 10 + 2) {
        key(&mut a, KeyCode::PageDown, M::NONE);
    }
    assert_eq!(selected(&a), last);
    key(&mut a, KeyCode::Up, M::NONE);
    assert_eq!(selected(&a), last - 1);
}

#[test]
fn the_wheel_moves_the_selection_and_stops_at_the_last_row() {
    let (_, mut a) = app("wheel");
    open(&mut a, "");
    let wheel = |a: &mut App| {
        a.handle_event(Event::Mouse(MouseEvent {
            kind: MouseEventKind::ScrollDown,
            column: 50,
            row: 10,
            modifiers: M::NONE,
        }));
        a.after_event();
    };
    wheel(&mut a);
    assert_eq!(selected(&a), 1);
    key(&mut a, KeyCode::Up, M::NONE);
    key(&mut a, KeyCode::Up, M::NONE);
    let last = selected(&a);
    wheel(&mut a);
    assert_eq!(selected(&a), last, "no wrap with the wheel");
}

#[test]
fn only_alt_delete_resets_a_setting() {
    let (d, mut a) = app("altdel");
    open(&mut a, "tab-breite");
    key(&mut a, KeyCode::Enter, M::NONE);
    typ(&mut a, "8");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(config_text(&d).contains("\ntab_width = 8\n"));
    key(&mut a, KeyCode::Delete, M::NONE);
    assert!(config_text(&d).contains("\ntab_width = 8\n"), "plain Delete edits the filter only");
    assert_eq!(a.settings.tab_width, 8);
}

#[test]
fn numbers_at_the_limits_are_taken_and_beyond_them_refused() {
    let (d, mut a) = app("limits");
    open(&mut a, "tab-breite");
    for (input, ok) in [("16", true), ("17", false), ("0", false), ("1", true)] {
        key(&mut a, KeyCode::Enter, M::NONE);
        typ(&mut a, input);
        key(&mut a, KeyCode::Enter, M::NONE);
        let written = config_text(&d).contains(&format!("\ntab_width = {input}\n"));
        assert_eq!(written, ok, "{input}: {:?}", a.status());
        if !ok {
            assert!(a.status().unwrap().contains("Erlaubt sind 1 bis 16"), "{:?}", a.status());
            key(&mut a, KeyCode::Esc, M::NONE);
        }
    }
}

#[test]
fn the_input_starts_with_the_value_and_shows_what_is_typed() {
    let (d, mut a) = app("field");
    open(&mut a, "tab-breite");
    key(&mut a, KeyCode::Enter, M::NONE);
    typ(&mut a, "1");
    key(&mut a, KeyCode::Char('2'), M::NONE);
    assert!(screen(&mut a).contains("12"), "the field is drawn while typing");
    key(&mut a, KeyCode::Esc, M::NONE);
    // Enter, Enter: the value as it stands is taken again.
    key(&mut a, KeyCode::Enter, M::NONE);
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(config_text(&d).contains("\ntab_width = 4\n"), "{:?}", a.status());
}

#[test]
fn a_text_setting_is_checked_before_it_is_written() {
    let (d, mut a) = app("text");
    open(&mut a, "klausurende");
    key(&mut a, KeyCode::Enter, M::NONE);
    typ(&mut a, "halb drei");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(a.status().unwrap().contains("keine Uhrzeit"), "{:?}", a.status());
    assert_eq!(config_text(&d), TEMPLATE);
}

#[test]
fn editing_the_file_directly_keeps_what_is_in_it() {
    let (d, mut a) = app("direct");
    open(&mut a, "direkt");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(matches!(a.overlay, Overlay::None));
    assert_eq!(config_text(&d), TEMPLATE, "an existing config.toml is opened, never emptied");
    // A missing one is created.
    let (d, mut a) = app("direct-new");
    fs::remove_file(d.join("config/config.toml")).unwrap();
    open(&mut a, "direkt");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(config_text(&d), "");
}

#[test]
fn a_config_toml_that_cannot_be_read_is_not_replaced() {
    let (d, mut a) = app("unreadable");
    let path = d.join("config/config.toml");
    // Not UTF-8 (a Latin-1 umlaut in a comment): read_to_string fails, writing would work.
    let bytes = b"# Gr\xf6\xdfe\n[editor]\ntab_width = 8\n".to_vec();
    fs::write(&path, &bytes).unwrap();
    open(&mut a, "tabs statt");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(a.status().unwrap().starts_with("config.toml: "), "{:?}", a.status());
    assert_eq!(fs::read(&path).unwrap(), bytes);
}

// ---- tools.rs ----

fn tool_app(name: &str, tools: &str) -> App {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-qa7-tool-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(d.join("config")).unwrap();
    fs::write(d.join("config/config.toml"), format!("[lsp]\ncommand = []\n\n{tools}")).unwrap();
    fs::write(d.join("a.txt"), "x\n").unwrap();
    App::new(Options {
        files: vec![d.join("a.txt")],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    })
}

fn run_tool(a: &mut App, name: &str) {
    assert!(myde::actions::dispatch(a, &format!("myDE.Tool.{name}")));
    let start = std::time::Instant::now();
    while a.tools.running().is_some() {
        assert!(start.elapsed() < std::time::Duration::from_secs(10), "{name} never ended");
        a.tick(std::time::Instant::now());
        a.after_event();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

#[test]
fn a_reason_after_kilobytes_of_blank_stderr_is_still_found() {
    let tool = "[tools.kaputt]\ncommand = [\"sh\", \"-c\", \"printf '%3000s\\\\n' '' >&2; echo kaputt >&2; echo raus; exit 3\"]\noutput = \"message\"\n";
    let mut a = tool_app("stderr", tool);
    run_tool(&mut a, "kaputt");
    let s = a.status().unwrap_or_default().to_string();
    assert!(s.contains("kaputt") && !s.contains("raus"), "{s}");
}

#[test]
fn a_message_of_some_kilobytes_is_shown_whole() {
    let tool = "[tools.lang]\ncommand = [\"sh\", \"-c\", \"echo erste; head -c 3000 /dev/zero | tr '\\\\0' b; echo\"]\noutput = \"message\"\n";
    let mut a = tool_app("message", tool);
    run_tool(&mut a, "lang");
    match &a.overlay {
        Overlay::Message(m) => assert_eq!(m, &format!("erste\n{}", "b".repeat(3000))),
        _ => panic!("no message window, status {:?}", a.status()),
    }
}

#[test]
fn exactly_ten_mebibytes_of_output_are_still_taken() {
    // 8-byte lines, 10 MiB in all: the limit itself is allowed.
    let tool = "[tools.voll]\ncommand = [\"sh\", \"-c\", \"yes bbbbbbb | head -c 10485760\"]\noutput = \"message\"\n";
    let mut a = tool_app("tenmib", tool);
    run_tool(&mut a, "voll");
    assert!(matches!(a.overlay, Overlay::Message(_)), "status {:?}", a.status());
}

#[cfg(unix)]
#[test]
fn a_flooding_tool_is_stopped_with_everything_it_started() {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let mark = std::env::temp_dir().join(format!("myde-qa7-mark-{}-{nanos}", std::process::id()));
    let script = format!("(sleep 1; touch {}) & head -c 11000000 /dev/zero | tr '\\\\0' x", mark.display());
    let tool = format!("[tools.flut]\ncommand = [\"sh\", \"-c\", \"{script}\"]\noutput = \"insert\"\n");
    let mut a = tool_app("flood", &tool);
    run_tool(&mut a, "flut");
    assert!(a.status().unwrap_or_default().contains("mehr als 10 MB"), "{:?}", a.status());
    std::thread::sleep(std::time::Duration::from_millis(2000));
    let survived = mark.exists();
    let _ = fs::remove_file(&mark);
    assert!(!survived, "the background job of the tool lived on");
}

#[cfg(unix)]
#[test]
fn a_finished_tool_takes_its_background_jobs_along() {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let mark = std::env::temp_dir().join(format!("myde-qa7-bg-{}-{nanos}", std::process::id()));
    let script = format!("(sleep 1; touch {}) & echo fertig", mark.display());
    let tool = format!("[tools.bg]\ncommand = [\"sh\", \"-c\", \"{script}\"]\noutput = \"message\"\n");
    let mut a = tool_app("background", &tool);
    run_tool(&mut a, "bg");
    std::thread::sleep(std::time::Duration::from_millis(2000));
    let survived = mark.exists();
    let _ = fs::remove_file(&mark);
    assert!(!survived, "the background job outlived the tool");
}

#[test]
fn a_tool_that_only_reports_runs_in_a_read_only_file_and_an_inserting_one_does_not() {
    let tools = "[tools.info]\ncommand = [\"echo\", \"hallo\"]\noutput = \"message\"\n\n[tools.dazu]\ncommand = [\"echo\", \"x\"]\noutput = \"insert\"\n";
    let mut a = tool_app("readonly", tools);
    let i = a.active;
    a.docs[i].doc.read_only = Some("schreibgeschützt".into());
    run_tool(&mut a, "info");
    assert_eq!(a.status(), Some("info: hallo"));
    assert!(myde::actions::dispatch(&mut a, "myDE.Tool.dazu"));
    assert!(a.status().unwrap().starts_with("Schreibgeschützt"), "{:?}", a.status());
}

#[test]
fn a_message_tool_without_output_says_so_in_the_status_bar() {
    let mut a =
        tool_app("silent", "[tools.still]\ncommand = [\"sh\", \"-c\", \"echo; echo '  '\"]\noutput = \"message\"\n");
    run_tool(&mut a, "still");
    assert_eq!(a.status(), Some("still: keine Ausgabe"));
    assert!(matches!(a.overlay, Overlay::None));
}

#[test]
fn a_long_message_does_not_push_away_an_open_dialog() {
    let mut a = tool_app(
        "dialog",
        "[tools.zwei]\ncommand = [\"sh\", \"-c\", \"sleep 0.3; printf 'erste\\\\nzweite\\\\n'\"]\noutput = \"message\"\n",
    );
    assert!(myde::actions::dispatch(&mut a, "myDE.Tool.zwei"));
    key(&mut a, KeyCode::Char('s'), M::CONTROL | M::ALT);
    assert!(matches!(a.overlay, Overlay::Settings(_)));
    let start = std::time::Instant::now();
    while a.tools.running().is_some() {
        assert!(start.elapsed() < std::time::Duration::from_secs(10));
        a.tick(std::time::Instant::now());
        a.after_event();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(matches!(a.overlay, Overlay::Settings(_)), "the dialog stays");
    assert_eq!(a.status(), Some("zwei: erste …"));
}

#[test]
fn a_message_over_64_kib_is_cut_and_says_so() {
    let tool = "[tools.riesig]\ncommand = [\"sh\", \"-c\", \"echo erste; head -c 70000 /dev/zero | tr '\\\\0' b; echo\"]\noutput = \"message\"\n";
    let mut a = tool_app("cut", tool);
    run_tool(&mut a, "riesig");
    match &a.overlay {
        Overlay::Message(m) => {
            assert!(m.ends_with("\n…"), "{}", &m[m.len() - 10..]);
            assert_eq!(m.chars().count(), 64 * 1024 + 2);
        }
        _ => panic!("no message window, status {:?}", a.status()),
    }
}

#[test]
fn replacing_the_whole_file_with_less_keeps_the_caret_inside() {
    let mut a =
        tool_app("shorter", "[tools.uniq]\ncommand = [\"sort\", \"-u\"]\ninput = \"file\"\noutput = \"replace\"\n");
    let i = a.active;
    a.docs[i].doc.replace_all("x\nx\nx\n").unwrap();
    a.docs[i].doc.set_sels(myde_core::Selections::caret(6));
    run_tool(&mut a, "uniq");
    assert_eq!(a.docs[i].doc.rope().to_string(), "x\n", "{:?}", a.status());
    assert_eq!(a.docs[i].doc.sels().primary().head, 2);
}
