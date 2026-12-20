//! Own actions (`[tools.<name>]` in config.toml): Ctrl+Shift+A, keys, input and output modes,
//! placeholders, failures, timeout, undo, reload.

use myde::app::{App, Options};
use myde::goto::GotoTab;
use myde::overlay::Overlay;
use myde_core::{Selection, Selections};
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers as M};
use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-tools-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(d.join("config")).unwrap();
    d
}

/// A project with `a.txt` holding `text` and config.toml `[lsp] command = []` plus `tools`.
fn app(name: &str, text: &str, tools: &str) -> (PathBuf, App) {
    let d = tmp(name);
    fs::write(d.join("config/config.toml"), format!("[lsp]\ncommand = []\n\n{tools}")).unwrap();
    fs::write(d.join("a.txt"), text).unwrap();
    let a = App::new(Options {
        files: vec![d.join("a.txt")],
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

/// Lets background work finish until `cond` holds (at most 10 s).
fn pump(a: &mut App, cond: impl Fn(&App) -> bool) -> bool {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(10) {
        a.tick(Instant::now());
        a.after_event();
        if cond(a) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}

/// Runs the tool `name` as Ctrl+Shift+A would and waits until it is done.
fn run(a: &mut App, name: &str) {
    assert!(myde::actions::dispatch(a, &format!("myDE.Tool.{name}")));
    assert!(pump(a, |a| a.tools.running().is_none()), "{name} never ended");
}

fn text(a: &App) -> String {
    a.docs[a.active].doc.rope().to_string()
}

fn select(a: &mut App, from: usize, to: usize) {
    let i = a.active;
    a.docs[i].doc.set_sels(Selections::single(Selection::new(from, to)));
}

fn status(a: &App) -> String {
    a.status().unwrap_or_default().to_string()
}

/// Names in the Ctrl+Shift+A list with their shortcut.
fn actions(a: &mut App) -> Vec<(String, String)> {
    a.open_goto(GotoTab::Actions);
    let Overlay::Goto(st) = &a.overlay else { panic!("no popup") };
    let v = st.items.iter().map(|i| (i.name.clone(), i.detail.clone())).collect();
    a.overlay = Overlay::None;
    v
}

const SORT: &str =
    "[tools.sortieren]\ncommand = [\"sort\"]\ninput = \"selection\"\noutput = \"replace\"\nkey = \"control alt S\"\n";

#[test]
fn without_tools_nothing_changes() {
    let (_d, mut a) = app("none", "x\n", "");
    assert!(a.status().is_none(), "{:?}", a.status());
    assert!(!actions(&mut a).iter().any(|(n, _)| n.starts_with("Tool:")));
    assert!(!a.keymap.action_ids().iter().any(|id| id.starts_with("myDE.Tool.")));
    // Ctrl+Alt+S stays the settings dialog.
    key(&mut a, KeyCode::Char('s'), M::CONTROL | M::ALT);
    assert!(matches!(a.overlay, Overlay::Settings(_)));
}

#[test]
fn replace_selection_by_key_is_one_undo_step() {
    let (d, mut a) = app("sort", "kopf\nc\nb\na\nende\n", SORT);
    assert!(a.status().is_none(), "{:?}", a.status());
    select(&mut a, 5, 11); // "c\nb\na\n"
    let start = Instant::now();
    key(&mut a, KeyCode::Char('s'), M::CONTROL | M::ALT);
    assert!(start.elapsed() < Duration::from_millis(500), "never waits for the tool");
    assert!(!matches!(a.overlay, Overlay::Settings(_)), "the tool's key wins over Ctrl+Alt+S");
    assert!(pump(&mut a, |a| text(a) == "kopf\na\nb\nc\nende\n"), "{:?} {:?}", text(&a), a.status());
    assert_eq!(status(&a), "sortieren: ersetzt");
    let s = a.docs[a.active].doc.sels().primary();
    assert_eq!((s.from(), s.to()), (5, 11), "the new text stays selected");
    key(&mut a, KeyCode::Char('z'), M::CONTROL);
    assert_eq!(text(&a), "kopf\nc\nb\na\nende\n", "one Ctrl+Z undoes it");
    key(&mut a, KeyCode::Char('z'), M::CONTROL | M::SHIFT);
    assert_eq!(text(&a), "kopf\na\nb\nc\nende\n");
    // Without a selection: the whole text; a selection without a last line break keeps none.
    let i = a.active;
    a.docs[i].doc.replace_all("b\na").unwrap();
    select(&mut a, 0, 3);
    run(&mut a, "sortieren");
    assert_eq!(text(&a), "a\nb");
    a.docs[i].doc.replace_all("z\ny\n").unwrap();
    select(&mut a, 1, 1);
    run(&mut a, "sortieren");
    assert_eq!(text(&a), "y\nz\n");
    assert_eq!(a.docs[i].doc.sels().primary().head, 1, "the caret stays");
    let _ = d;
}

#[test]
fn insert_at_the_caret_with_placeholders() {
    let tools = "[tools.stelle]\ncommand = [\"echo\", \"<{word}|{line}|{column}>\"]\noutput = \"insert\"\n";
    let (_d, mut a) = app("insert", "int main;\nfoo bar\n", tools);
    select(&mut a, 13, 13); // "foo| bar"
    run(&mut a, "stelle");
    // The caret touches the end of `foo`: that is the word.
    assert_eq!(text(&a), "int main;\nfoo<foo|2|4> bar\n");
    assert_eq!(a.docs[a.active].doc.sels().primary().head, 13 + "<foo|2|4>".len(), "caret behind it");
    assert_eq!(status(&a), "stelle: eingefügt");
}

#[test]
fn every_placeholder_and_message_output() {
    let tools = r#"[tools.zeig]
command = ["printf", "%s;%s;%s;%s;%s;%s;%s;%s;{unbekannt}", "{file}", "{dir}", "{root}", "{stem}", "{line}", "{column}", "{selection}", "{word}"]
output = "message"
save = false
"#;
    let (d, mut a) = app("place", "eins zwei\ndrei\n", tools);
    select(&mut a, 5, 12); // "zwei\ndr"
    run(&mut a, "zeig");
    let file = d.join("a.txt");
    let want = format!("{};{};{};a;2;3;zwei dr;drei;{{unbekannt}}", file.display(), d.display(), a.root.display());
    // Two lines (the selection holds a line break): a window shows them.
    match &a.overlay {
        Overlay::Message(m) => assert_eq!(m.replace('\n', " "), want),
        o => panic!("{:?}", std::mem::discriminant(o)),
    }
    a.overlay = Overlay::None;
    select(&mut a, 0, 4);
    run(&mut a, "zeig");
    assert!(status(&a).starts_with(&format!("zeig: {};", file.display())), "{}", status(&a));
    assert!(status(&a).contains(";1;5;eins;eins;"), "{}", status(&a));
}

#[test]
fn input_file_none_output_and_saving_first() {
    let tools = r#"[tools.zaehlen]
command = ["wc", "-l"]
input = "file"
output = "message"

[tools.platte]
command = ["cat", "{file}"]
output = "message"
save = false

[tools.merken]
command = ["sh", "-c", "cat \"$1\" > \"$2\"", "sh", "{file}", "{dir}/kopie.txt"]
output = "none"
"#;
    let (d, mut a) = app("modes", "eins\n", tools);
    key(&mut a, KeyCode::End, M::CONTROL);
    typ(&mut a, "neu");
    run(&mut a, "platte");
    assert_eq!(status(&a), "platte: eins", "save = false: the file as it is on disk");
    key(&mut a, KeyCode::Enter, M::NONE);
    run(&mut a, "zaehlen");
    assert_eq!(status(&a), "zaehlen: 2", "the buffer on stdin");
    run(&mut a, "merken");
    assert_eq!(status(&a), "merken: fertig");
    assert_eq!(fs::read_to_string(d.join("kopie.txt")).unwrap(), "eins\nneu\n", "saved before");
    assert!(!a.docs[a.active].doc.is_dirty());
}

#[test]
fn failures_change_nothing_and_say_why() {
    let tools = r#"[tools.kaputt]
command = ["sh", "-c", "echo teil; echo 'sort: kaputt' >&2; exit 2"]
output = "replace"

[tools.leer]
command = ["true"]
output = "replace"

[tools.fehlt]
command = ["myde-gibt-es-nicht-xyz", "{file}"]
output = "message"

[tools.binaer]
command = ["printf", "a\\000b"]
output = "insert"

[tools.latin]
command = ["printf", "\\344"]
output = "insert"

[tools.still]
command = ["sh", "-c", "exit 4"]
output = "none"
"#;
    let (_d, mut a) = app("fail", "text\n", tools);
    run(&mut a, "kaputt");
    assert_eq!((text(&a).as_str(), status(&a).as_str()), ("text\n", "kaputt: sort: kaputt"));
    run(&mut a, "leer");
    assert_eq!(text(&a), "text\n", "an empty output never empties the file");
    assert!(status(&a).contains("keine Ausgabe"), "{}", status(&a));
    run(&mut a, "fehlt");
    assert!(status(&a).starts_with("myde-gibt-es-nicht-xyz nicht gefunden"), "{}", status(&a));
    run(&mut a, "binaer");
    assert_eq!(text(&a), "text\n");
    assert!(status(&a).contains("kein Text"), "{}", status(&a));
    run(&mut a, "still");
    assert_eq!(status(&a), "still: Code 4");
    // Not UTF-8: read like a file (ISO-8859-1).
    run(&mut a, "latin");
    assert_eq!(text(&a), "ätext\n");
}

#[test]
fn a_hanging_tool_is_stopped_and_never_blocks() {
    let tools =
        "[tools.haengt]\ncommand = [\"sh\", \"-c\", \"sleep 30 & sleep 30\"]\noutput = \"replace\"\ntimeout = 1\n";
    let (_d, mut a) = app("hang", "text\n", tools);
    let start = Instant::now();
    assert!(myde::actions::dispatch(&mut a, "myDE.Tool.haengt"));
    assert!(start.elapsed() < Duration::from_millis(500));
    // Typing meanwhile works; a second tool waits for the first.
    assert!(myde::actions::dispatch(&mut a, "myDE.Tool.haengt"));
    assert!(status(&a).contains("läuft noch"), "{}", status(&a));
    assert!(pump(&mut a, |a| a.tools.running().is_none()));
    assert!(start.elapsed() < Duration::from_secs(6), "{:?}", start.elapsed());
    assert!(status(&a).contains("nach 1 s abgebrochen"), "{}", status(&a));
    assert_eq!(text(&a), "text\n");
}

#[test]
fn output_goes_to_the_document_it_started_on_and_only_if_unchanged() {
    let tools = "[tools.spaet]\ncommand = [\"sh\", \"-c\", \"sleep 0.3; echo NEU\"]\noutput = \"insert\"\n";
    let (d, mut a) = app("late", "a\n", tools);
    fs::write(d.join("b.txt"), "b\n").unwrap();
    // Switched to another tab meanwhile: the first one gets it.
    assert!(myde::actions::dispatch(&mut a, "myDE.Tool.spaet"));
    a.open(&d.join("b.txt"));
    assert!(pump(&mut a, |a| a.tools.running().is_none()));
    assert_eq!(text(&a), "b\n");
    assert_eq!(a.docs[0].doc.rope().to_string(), "NEUa\n");
    // Edited meanwhile: nothing is inserted.
    a.activate(0);
    assert!(myde::actions::dispatch(&mut a, "myDE.Tool.spaet"));
    typ(&mut a, "x");
    assert!(pump(&mut a, |a| a.tools.running().is_none()));
    assert_eq!(text(&a), "NEUxa\n");
    assert!(status(&a).contains("inzwischen geändert"), "{}", status(&a));
    // Closed meanwhile.
    assert!(myde::actions::dispatch(&mut a, "myDE.Tool.spaet"));
    a.close_active();
    assert!(pump(&mut a, |a| a.tools.running().is_none()));
    assert!(status(&a).contains("nicht mehr offen"), "{}", status(&a));
}

#[test]
fn read_only_files_and_no_file_refuse_at_once() {
    let tools = "[tools.einf]\ncommand = [\"echo\", \"x\"]\noutput = \"insert\"\n";
    let (d, mut a) = app("ro", "a\n", tools);
    let i = a.active;
    a.docs[i].doc.read_only = Some("test".into());
    assert!(myde::actions::dispatch(&mut a, "myDE.Tool.einf"));
    assert!(a.tools.running().is_none(), "not even started");
    assert_eq!(status(&a), "Schreibgeschützt: test");
    a.docs[i].doc.read_only = None;
    a.close_active();
    assert!(myde::actions::dispatch(&mut a, "myDE.Tool.einf"));
    assert!(a.tools.running().is_none());
    assert!(status(&a).contains("keine Datei offen"), "{}", status(&a));
    let _ = d;
}

#[test]
fn multiple_carets_use_the_primary_one() {
    let tools = "[tools.einf]\ncommand = [\"echo\", \"X\"]\noutput = \"insert\"\n";
    let (_d, mut a) = app("carets", "ab\ncd\n", tools);
    let i = a.active;
    a.docs[i].doc.set_sels(Selections::new(vec![Selection::caret(1), Selection::caret(4)], 1));
    run(&mut a, "einf");
    assert_eq!(text(&a), "ab\ncXd\n");
}

#[test]
fn listed_in_ctrl_shift_a_and_run_from_there() {
    let (_d, mut a) = app("goto", "b\na\n", SORT);
    let list = actions(&mut a);
    assert!(list.contains(&("Tool: sortieren".into(), "Ctrl+Alt+S".into())), "{list:?}");
    a.open_goto(GotoTab::Actions);
    typ(&mut a, "Tool: sort");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(pump(&mut a, |a| text(a) == "a\nb\n"), "{:?} {:?}", text(&a), a.status());
}

#[test]
fn keymap_xml_wins_for_the_tool_and_other_keys_yield() {
    let d = tmp("keymap");
    let km = r#"<keymap version="1" name="u" parent="$default"><action id="myDE.Tool.sortieren"><keyboard-shortcut first-keystroke="control alt K"/></action></keymap>"#;
    fs::write(d.join("config/keymap.xml"), km).unwrap();
    let tools =
        format!("{SORT}\n[tools.dupl]\ncommand = [\"echo\", \"D\"]\noutput = \"insert\"\nkey = \"control D\"\n");
    fs::write(d.join("config/config.toml"), format!("[lsp]\ncommand = []\n\n{tools}")).unwrap();
    fs::write(d.join("a.txt"), "b\na\n").unwrap();
    let mut a = App::new(Options {
        files: vec![d.join("a.txt")],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    assert_eq!(a.keymap.labels("myDE.Tool.sortieren"), ["Ctrl+Alt+K"], "keymap.xml decides");
    key(&mut a, KeyCode::Char('s'), M::CONTROL | M::ALT);
    assert!(matches!(a.overlay, Overlay::Settings(_)), "Ctrl+Alt+S stays the settings dialog");
    a.overlay = Overlay::None;
    key(&mut a, KeyCode::Char('k'), M::CONTROL | M::ALT);
    assert!(pump(&mut a, |a| text(a) == "a\nb\n"), "{:?}", text(&a));
    // `key = "control D"` takes Ctrl+D from Duplicate Line.
    key(&mut a, KeyCode::Char('d'), M::CONTROL);
    assert!(pump(&mut a, |a| a.tools.running().is_none()));
    assert_eq!(text(&a), "Da\nb\n");
}

#[test]
fn the_manuals_examples_work() {
    let manual = include_str!("../../../docs/anleitung.md");
    let section = manual.split("### Eigene Aktionen").nth(1).unwrap();
    let example = section.split("```toml\n").nth(1).unwrap().split("```").next().unwrap();
    let (_d, mut a) = app("manual", "b\na\n", example);
    assert!(a.status().is_none(), "{:?}", a.status());
    let list = actions(&mut a);
    for (name, key) in [("Tool: datum", ""), ("Tool: sortieren", "Ctrl+Alt+K"), ("Tool: valgrind", "Ctrl+Alt+G")] {
        assert!(list.contains(&(name.into(), key.into())), "{name}: {list:?}");
    }
    key(&mut a, KeyCode::Char('k'), M::CONTROL | M::ALT);
    assert!(pump(&mut a, |a| text(a) == "a\nb\n"), "{:?}", text(&a));
    run(&mut a, "datum");
    let t = text(&a);
    assert!(t.len() == "dd.mm.yyyya\nb\n".len() && t.ends_with("a\nb\n") && t.as_bytes()[2] == b'.', "{t:?}");
}

#[test]
fn legacy_terminal_fallbacks_never_take_a_tool_key() {
    let tools = "[tools.neu]\ncommand = [\"echo\", \"N\"]\noutput = \"insert\"\nkey = \"alt shift N\"\n";
    let (_d, mut a) = app("legacy", "a\n", tools);
    a.use_legacy_keys();
    key(&mut a, KeyCode::Char('N'), M::ALT | M::SHIFT);
    assert!(!matches!(a.overlay, Overlay::Goto(_)), "not Go to File");
    assert!(pump(&mut a, |a| text(a) == "Na\n"), "{:?}", text(&a));
}

#[test]
fn invalid_tools_are_reported_and_not_offered() {
    let tools = r#"[tools.leer]
command = []

[tools.leerer]
command = [""]

[tools."mit punkt.x"]
command = ["true"]

[tools.ausgabe]
command = ["true"]
output = "datei"

[tools.eingabe]
command = ["true"]
input = "alles"

[tools.taste]
command = ["true"]
key = "control hyper Q"

[tools.zeit]
command = ["true"]
timeout = 0

[tools.tippfehler]
command = ["true"]
outptu = "message"

[tools.gut]
command = ["true"]
output = "none"
"#;
    let (_d, mut a) = app("invalid", "x\n", tools);
    let s = status(&a);
    for part in [
        "[tools.leer] command fehlt",
        "[tools.leerer] command fehlt",
        "[tools.mit punkt.x]: Name",
        "output „datei“",
        "input „alles“",
        "key „control hyper Q“",
        "timeout 0",
        "unbekannt: [tools.tippfehler] outptu",
    ] {
        assert!(s.contains(part), "{part}: {s}");
    }
    let list = actions(&mut a);
    let tools: Vec<&String> = list.iter().map(|(n, _)| n).filter(|n| n.starts_with("Tool:")).collect();
    assert_eq!(tools, ["Tool: gut", "Tool: tippfehler"], "an unknown key alone keeps the tool");
    assert!(myde::actions::dispatch(&mut a, "myDE.Tool.leer"));
    assert!(status(&a).contains("command fehlt"), "{}", status(&a));
    assert!(myde::actions::dispatch(&mut a, "myDE.Tool.unbekannt"));
    assert!(status(&a).contains("gibt es nicht"), "{}", status(&a));
}

#[test]
fn saving_config_toml_rebinds_the_keys() {
    let (d, mut a) = app("reload", "b\na\n", SORT);
    a.open(&d.join("config/config.toml"));
    let i = a.active;
    let new = format!("[lsp]\ncommand = []\n\n{}", SORT.replace("control alt S", "control alt J"));
    a.docs[i].doc.replace_all(&new).unwrap();
    key(&mut a, KeyCode::Char('s'), M::CONTROL);
    assert_eq!(a.keymap.labels("myDE.Tool.sortieren"), ["Ctrl+Alt+J"]);
    a.activate(0);
    key(&mut a, KeyCode::Char('s'), M::CONTROL | M::ALT);
    assert!(matches!(a.overlay, Overlay::Settings(_)), "the old key is free again");
    a.overlay = Overlay::None;
    key(&mut a, KeyCode::Char('j'), M::CONTROL | M::ALT);
    assert!(pump(&mut a, |a| text(a) == "a\nb\n"), "{:?}", text(&a));
    // Removed: the key is gone, the action too.
    a.activate(1);
    a.docs[1].doc.replace_all("[lsp]\ncommand = []\n").unwrap();
    key(&mut a, KeyCode::Char('s'), M::CONTROL);
    assert!(a.keymap.labels("myDE.Tool.sortieren").is_empty());
    assert!(!actions(&mut a).iter().any(|(n, _)| n.starts_with("Tool:")));
}

#[test]
fn saving_config_toml_rebinds_the_legacy_fallbacks_of_tools() {
    // Without kitty, a tool on Ctrl+Shift+letter gets Alt+Shift+letter; it follows the tool's key.
    let tool = |k: &str| format!("[tools.neu]\ncommand = [\"echo\", \"N\"]\noutput = \"insert\"\nkey = \"{k}\"\n");
    let (d, mut a) = app("legacy-reload", "a\n", &tool("control shift Y"));
    a.use_legacy_keys();
    assert_eq!(a.keymap.labels("myDE.Tool.neu"), ["Alt+Shift+Y", "Ctrl+Shift+Y"]);
    a.open(&d.join("config/config.toml"));
    let i = a.active;
    a.docs[i].doc.replace_all(&format!("[lsp]\ncommand = []\n\n{}", tool("control shift X"))).unwrap();
    key(&mut a, KeyCode::Char('s'), M::CONTROL);
    assert_eq!(a.keymap.labels("myDE.Tool.neu"), ["Alt+Shift+X", "Ctrl+Shift+X"], "the new key's fallback");
    a.activate(0);
    key(&mut a, KeyCode::Char('Y'), M::ALT | M::SHIFT);
    assert!(a.tools.running().is_none() && text(&a) == "a\n", "the old fallback is gone");
    key(&mut a, KeyCode::Char('X'), M::ALT | M::SHIFT);
    assert!(pump(&mut a, |a| text(a) == "Na\n"), "{:?}", text(&a));
    // Removed: no key of the tool is left.
    a.activate(1);
    a.docs[1].doc.replace_all("[lsp]\ncommand = []\n").unwrap();
    key(&mut a, KeyCode::Char('s'), M::CONTROL);
    assert!(a.keymap.labels("myDE.Tool.neu").is_empty());
    let alt_shift_x = myde_keymap::KeyStroke::parse_java("alt shift X").unwrap();
    assert_eq!(a.keymap.lookup(None, alt_shift_x), myde_keymap::Lookup::None);
}

#[test]
fn big_input_and_output() {
    let tools = "[tools.kopie]\ncommand = [\"cat\"]\ninput = \"file\"\noutput = \"replace\"\n\n[tools.flut]\ncommand = [\"sh\", \"-c\", \"head -c 11000000 /dev/zero | tr '\\\\0' x\"]\noutput = \"insert\"\n";
    let line = "0123456789abcdef".repeat(4) + "\n";
    let big = line.repeat(50_000); // 3.2 MB
    let (_d, mut a) = app("big", &big, tools);
    let i = a.active;
    a.docs[i].doc.replace_all(&big.to_uppercase()).unwrap();
    run(&mut a, "kopie");
    assert!(status(&a).contains("keine Änderung"), "{}", status(&a));
    run(&mut a, "flut");
    assert!(status(&a).contains("mehr als 10 MB"), "{}", status(&a));
    assert_eq!(text(&a).len(), big.len());
}

#[cfg(feature = "run")]
#[test]
fn run_window_output_with_stdin_stop_and_rerun() {
    let tools = r#"[tools.zeigen]
command = ["sh", "-c", "echo \"in $(basename \"$1\")\"; cat", "sh", "{file}"]
input = "selection"
output = "run"

[tools.lang]
command = ["sleep", "30"]
"#;
    let (d, mut a) = app("runwin", "hallo welt\n", tools);
    select(&mut a, 0, 5);
    assert!(myde::actions::dispatch(&mut a, "myDE.Tool.zeigen"));
    assert!(a.run.open);
    assert!(pump(&mut a, |a| a.run.phase == myde::run::Phase::Idle), "ended");
    let out = a.run.console.text();
    assert!(out.contains("in a.txt") && out.contains("hallo"), "{out}");
    assert!(!out.contains("welt"), "only the selection: {out}");
    // The temporary input file is gone.
    let left: Vec<_> = fs::read_dir(std::env::temp_dir())
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().starts_with(&format!("myde-tool-{}-", std::process::id())))
        .collect();
    assert!(left.is_empty(), "{left:?}");
    // Ctrl+F5 runs the tool again, with what is selected now.
    select(&mut a, 6, 10);
    key(&mut a, KeyCode::F(5), M::CONTROL);
    assert!(pump(&mut a, |a| a.run.phase == myde::run::Phase::Idle));
    let out = a.run.console.text();
    assert!(out.contains("welt") && !out.contains("hallo"), "{out}");
    // Stop (Ctrl+F2).
    assert!(myde::actions::dispatch(&mut a, "myDE.Tool.lang"));
    assert!(pump(&mut a, |a| a.run.phase == myde::run::Phase::Running));
    assert!(myde::actions::dispatch(&mut a, "Stop"));
    assert!(pump(&mut a, |a| a.run.phase == myde::run::Phase::Idle));
    let _ = d;
}
