//! Round ex1, area doc: Ctrl+Q's number inspector, man pages beyond section 3 and the actions
//! „Wert untersuchen“ / „Handbuch öffnen…“. Driven with real key events; man is a fake script.

use myde::app::{App, Options};
use myde::overlay::Overlay;
use myde_core::{Selection, Selections};
use myde_lsp::serde_json::{Value, json};
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers as M};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-ex1doc-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(d.join("config")).unwrap();
    d
}

/// App on `dir/file` (written with `content`) with config.toml = `[lsp] command = []` + `config`.
fn app_with(dir: &Path, file: Option<(&str, &str)>, config: &str) -> App {
    fs::write(dir.join("config/config.toml"), format!("[lsp]\ncommand = []\n{config}")).unwrap();
    let files = match file {
        Some((name, content)) => {
            fs::write(dir.join(name), content).unwrap();
            vec![dir.join(name)]
        }
        None => Vec::new(),
    };
    App::new(Options { files, state_dir: dir.join("state"), config_dir: dir.join("config"), system_clipboard: false })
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

fn ctrl_q(a: &mut App) {
    key(a, KeyCode::Char('q'), M::CONTROL);
}

/// Caret on the first char of `needle` (+ `off`).
fn caret_at(a: &mut App, needle: &str, off: usize) {
    let t = a.docs[a.active].doc.rope().to_string();
    let byte = t.find(needle).expect("needle in text");
    let at = t[..byte].chars().count() + off;
    a.docs[a.active].doc.set_sels(Selections::caret(at));
}

fn select(a: &mut App, needle: &str) {
    let t = a.docs[a.active].doc.rope().to_string();
    let byte = t.find(needle).expect("needle in text");
    let from = t[..byte].chars().count();
    let to = from + needle.chars().count();
    a.docs[a.active].doc.set_sels(Selections::single(Selection::new(from, to)));
}

fn doc_lines(a: &App) -> Vec<String> {
    match &a.overlay {
        Overlay::Doc(d) => d.lines.clone(),
        _ => panic!("no Doc popup; status: {:?}", a.status()),
    }
}

fn has(lines: &[String], s: &str) -> bool {
    lines.iter().any(|l| l.contains(s))
}

// ---- number inspector ----

#[test]
fn ctrl_q_on_an_integer_in_c_shows_its_bytes_without_a_server() {
    let d = tmp("int-c");
    let mut a = app_with(&d, Some(("a.c", "uint32_t a = 1819042120;\nprintf(\"%s\", (char *)&a);\n")), "");
    caret_at(&mut a, "1819042120", 3);
    ctrl_q(&mut a);
    let l = doc_lines(&a);
    assert!(has(&l, "0x6C6C6148"), "{l:#?}");
    assert!(has(&l, "48 61 6C 6C") && has(&l, "„Hall“"), "{l:#?}");
    // Esc closes like every Doc popup.
    key(&mut a, KeyCode::Esc, M::NONE);
    assert!(matches!(a.overlay, Overlay::None));
}

#[test]
fn ctrl_q_at_the_end_of_a_number_and_on_a_minus_inspects_it() {
    let d = tmp("int-neg");
    let mut a = app_with(&d, Some(("a.c", "int8_t x = -1;\n")), "");
    caret_at(&mut a, "-1", 0);
    ctrl_q(&mut a);
    let l = doc_lines(&a);
    assert!(has(&l, "0xFF"), "{l:#?}");
    key(&mut a, KeyCode::Esc, M::NONE);
    caret_at(&mut a, "-1", 2);
    ctrl_q(&mut a);
    assert!(has(&doc_lines(&a), "0xFF"));
}

#[test]
fn ctrl_q_in_markdown_on_a_subnet_shows_network_and_broadcast() {
    let d = tmp("ip-md");
    let mut a = app_with(&d, Some(("antwort.md", "Das Netz 192.168.192.0/25 hat …\n")), "");
    caret_at(&mut a, "192.168", 5);
    ctrl_q(&mut a);
    let l = doc_lines(&a);
    assert!(has(&l, "255.255.255.128"), "{l:#?}");
    assert!(has(&l, "192.168.192.127"), "{l:#?}");
    assert!(has(&l, "126"), "{l:#?}");
}

#[test]
fn ctrl_q_on_a_marked_hex_string_shows_the_text() {
    let d = tmp("hex-sel");
    let hex = "44696573206973742065696e20546573742e0a";
    let mut a = app_with(&d, Some(("aufgabe.txt", &format!("Ausgabe: {hex}\n"))), "");
    select(&mut a, hex);
    ctrl_q(&mut a);
    let l = doc_lines(&a);
    assert!(has(&l, "Dies ist ein Test.\\n"), "{l:#?}");
}

#[test]
fn ctrl_q_on_a_marked_array_reads_it_as_little_endian_text() {
    let d = tmp("array");
    let src = "uint16_t numbers[] = { 25928, 27756, 11375, 30496, 29295, 25708, 33 };\n";
    let mut a = app_with(&d, Some(("a.c", src)), "");
    select(&mut a, "25928, 27756, 11375, 30496, 29295, 25708, 33");
    ctrl_q(&mut a);
    let l = doc_lines(&a);
    assert!(has(&l, "Hello, world!"), "{l:#?}");
}

#[test]
fn ctrl_q_on_a_float_shows_the_stored_value() {
    let d = tmp("float");
    let mut a = app_with(&d, Some(("a.c", "float f = 0.1f;\n")), "");
    caret_at(&mut a, "0.1f", 1);
    ctrl_q(&mut a);
    let l = doc_lines(&a);
    assert!(has(&l, "0x3DCCCCCD"), "{l:#?}");
    assert!(has(&l, "0.100000001490116119384765625"), "{l:#?}");
}

#[test]
fn inspect_numbers_off_gives_ctrl_q_back_to_hover_and_man() {
    let d = tmp("off");
    let mut a = app_with(&d, Some(("a.c", "int x = 42;\n")), "[doc]\ninspect_numbers = false\nman_command = []\n");
    assert_eq!(a.status(), None, "the knobs are known");
    caret_at(&mut a, "42", 0);
    ctrl_q(&mut a);
    assert!(matches!(a.overlay, Overlay::None));
    assert_eq!(a.status(), Some("Keine Dokumentation gefunden"));
}

#[test]
fn inspect_value_is_found_with_ctrl_shift_a_even_when_ctrl_q_leaves_numbers_alone() {
    let d = tmp("action");
    let mut a = app_with(&d, Some(("a.sh", "echo $((0x2A))\n")), "[doc]\ninspect_numbers = false\n");
    caret_at(&mut a, "0x2A", 2);
    key(&mut a, KeyCode::Char('a'), M::CONTROL | M::SHIFT);
    typ(&mut a, "wert untersuchen");
    key(&mut a, KeyCode::Enter, M::NONE);
    let l = doc_lines(&a);
    assert!(has(&l, "42") && has(&l, "0010 1010"), "{l:#?}");
}

#[test]
fn inspect_value_without_a_value_says_so() {
    let d = tmp("action-none");
    let mut a = app_with(&d, Some(("a.c", "int main\n")), "");
    caret_at(&mut a, "main", 1);
    assert!(myde::actions::dispatch(&mut a, "myDE.InspectValue"));
    assert!(matches!(a.overlay, Overlay::None));
    assert!(a.status().unwrap_or_default().contains("Kein Wert"), "{:?}", a.status());
}

/// Uses `examples/fake_lsp` with `script` (run `cargo build -p myde --examples` first).
fn fake_lsp_app(d: &Path, content: &str, script: &Value) -> App {
    let bin = Path::new(env!("CARGO_BIN_EXE_myde")).with_file_name("examples/fake_lsp");
    let mut script = script.clone();
    script["record"] = json!(d.join("record.txt").display().to_string());
    fs::write(d.join("script.json"), script.to_string()).unwrap();
    fs::write(
        d.join("config/config.toml"),
        format!(
            "[lsp]\ncommand = [{:?}, {:?}]\n",
            bin.display().to_string(),
            d.join("script.json").display().to_string()
        ),
    )
    .unwrap();
    fs::write(d.join("a.c"), content).unwrap();
    App::new(Options {
        files: vec![d.join("a.c")],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    })
}

fn pump(a: &mut App, cond: impl Fn(&App) -> bool) -> bool {
    for _ in 0..500 {
        a.poll_lsp();
        a.after_event();
        if cond(a) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}

#[test]
fn with_a_server_the_inspector_comes_first_and_the_hover_below() {
    let d = tmp("lsp");
    let hover = json!({"textDocument/hover": {"contents": {"kind": "plaintext", "value": "Hover: Value = 42"}}});
    let mut a = fake_lsp_app(&d, "int x = 42;\n", &hover);
    assert!(pump(&mut a, |a| a.lsp.is_ready()));
    caret_at(&mut a, "42", 1);
    ctrl_q(&mut a);
    let l = doc_lines(&a);
    assert!(has(&l, "0x2A"), "shown at once, before the server answers: {l:#?}");
    assert!(pump(&mut a, |a| matches!(&a.overlay, Overlay::Doc(d) if has(&d.lines, "Hover: Value = 42"))));
    let l = doc_lines(&a);
    let (inspector, hover) =
        (l.iter().position(|x| x.contains("0x2A")).unwrap(), l.iter().position(|x| x.contains("Hover:")).unwrap());
    assert!(inspector < hover, "{l:#?}");
}

#[test]
fn two_late_hovers_for_one_reopened_inspector_are_shown_once() {
    let d = tmp("lsp-twice");
    let hover = json!({"textDocument/hover": {"contents": {"kind": "plaintext", "value": "Hover: Value = 42"}}});
    let mut a = fake_lsp_app(&d, "int x = 42;\n", &hover);
    assert!(pump(&mut a, |a| a.lsp.is_ready()));
    caret_at(&mut a, "42", 1);
    // Ctrl+Q, Ctrl+Q (closes), Ctrl+Q again before the server answers.
    a.handle_event(Event::Key(KeyEvent::new(KeyCode::Char('q'), M::CONTROL)));
    a.handle_event(Event::Key(KeyEvent::new(KeyCode::Char('q'), M::CONTROL)));
    a.handle_event(Event::Key(KeyEvent::new(KeyCode::Char('q'), M::CONTROL)));
    pump(&mut a, |_| false);
    let l = doc_lines(&a);
    assert_eq!(l.iter().filter(|x| x.contains("Hover: Value = 42")).count(), 1, "{l:#?}");
}

#[test]
fn a_hover_after_the_inspector_was_closed_opens_nothing() {
    let d = tmp("lsp-closed");
    let hover = json!({"textDocument/hover": {"contents": {"kind": "plaintext", "value": "Hover: Value = 42"}}});
    let mut a = fake_lsp_app(&d, "int x = 42;\n", &hover);
    assert!(pump(&mut a, |a| a.lsp.is_ready()));
    caret_at(&mut a, "42", 1);
    ctrl_q(&mut a);
    a.overlay = Overlay::None;
    pump(&mut a, |_| false);
    assert!(matches!(a.overlay, Overlay::None));
}

// ---- man pages ----

/// A fake `man`: logs its arguments, knows `iptables(8)`, `sed(1)`, `read(2)`, `printf(3)` and
/// `man -k iptabl`. Returns the config line that selects it.
fn fake_man(d: &Path) -> String {
    let script = d.join("fakeman");
    fs::write(
        &script,
        r#"#!/bin/sh
echo "$* MANWIDTH=$MANWIDTH" >> "$(dirname "$0")/calls.txt"
case "$*" in
  "-P cat 8 iptables"|"-P cat iptables") printf 'IPTABLES(8)          iptables 1.8          IPTABLES(8)\n\nNAME\n       iptables - administration tool\n' ;;
  "-P cat 1 sed"|"-P cat sed") printf 'SED(1)    User Commands    SED(1)\n\nNAME\n       sed - stream editor\n' ;;
  "-P cat 1 ssh-keygen") printf 'SSH-KEYGEN(1)   General Commands Manual   SSH-KEYGEN(1)\n\nNAME\n     ssh-keygen\n' ;;
  "-P cat 2 read") printf 'read(2)   System Calls Manual   read(2)\n\nNAME\n       read - read from a file descriptor\n' ;;
  "-P cat 3 printf") printf 'printf(3)   Library Functions Manual   printf(3)\n\nNAME\n       printf\n' ;;
  "-k iptabl") printf 'iptables (8)         - administration tool for IPv4 packet filtering\niptables-save (8)    - dump iptables rules\n' ;;
  *) echo "No manual entry for $*" >&2; exit 16 ;;
esac
"#,
    )
    .unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    format!("[doc]\nman_command = [{:?}]\n", script.display().to_string())
}

fn calls(d: &Path) -> Vec<String> {
    fs::read_to_string(d.join("calls.txt")).unwrap_or_default().lines().map(str::to_string).collect()
}

fn args(d: &Path) -> Vec<String> {
    calls(d).iter().map(|c| c.split(" MANWIDTH=").next().unwrap().to_string()).collect()
}

#[test]
fn ctrl_q_in_a_shell_script_finds_section_8_and_names_it() {
    let d = tmp("man-sh");
    let cfg = fake_man(&d);
    let mut a = app_with(&d, Some(("fw.sh", "sudo iptables -I INPUT -j DROP\n")), &cfg);
    caret_at(&mut a, "iptables", 3);
    ctrl_q(&mut a);
    let l = doc_lines(&a);
    assert_eq!(l[0], "── man 8 iptables ──", "{l:#?}");
    assert!(has(&l, "administration tool"));
    assert_eq!(args(&d), ["-P cat 1 iptables", "-P cat 8 iptables"]);
}

#[test]
fn ctrl_q_in_markdown_takes_command_names_with_dashes() {
    let d = tmp("man-md");
    let cfg = fake_man(&d);
    let mut a = app_with(&d, Some(("notizen.md", "Schlüssel mit ssh-keygen erzeugen.\n")), &cfg);
    caret_at(&mut a, "ssh-keygen", 6);
    ctrl_q(&mut a);
    assert_eq!(doc_lines(&a)[0], "── man 1 ssh-keygen ──");
}

#[test]
fn ctrl_q_in_c_tries_section_3_then_2() {
    let d = tmp("man-c");
    let cfg = fake_man(&d);
    let mut a = app_with(&d, Some(("a.c", "n = read(fd, buf, 4);\nprintf(\"x\");\n")), &cfg);
    caret_at(&mut a, "read", 1);
    ctrl_q(&mut a);
    assert_eq!(doc_lines(&a)[0], "── man 2 read ──");
    assert_eq!(args(&d), ["-P cat 3 read", "-P cat 2 read"]);
    key(&mut a, KeyCode::Esc, M::NONE);
    caret_at(&mut a, "printf", 2);
    ctrl_q(&mut a);
    assert_eq!(doc_lines(&a)[0], "── man 3 printf ──");
}

#[test]
fn man_width_follows_the_popup() {
    let d = tmp("man-width");
    let cfg = fake_man(&d);
    let mut a = app_with(&d, Some(("fw.sh", "sed -n 1p\n")), &cfg);
    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(120, 30)).unwrap();
    term.draw(|f| a.render(f)).unwrap();
    caret_at(&mut a, "sed", 1);
    ctrl_q(&mut a);
    assert_eq!(doc_lines(&a)[0], "── man 1 sed ──");
    // 80 % of 120 columns minus border and margin.
    assert!(calls(&d)[0].ends_with("MANWIDTH=93"), "{:?}", calls(&d));
}

#[test]
fn man_sections_per_language_and_an_empty_list_switch_man_off() {
    // c and plaintext exist in every build (klausur has no shell or Markdown language).
    let d = tmp("man-cfg");
    let cfg = fake_man(&d) + "\n[doc.man_sections]\nc = [\"2\"]\nplaintext = []\n";
    let mut a = app_with(&d, Some(("a.c", "n = read(0, b, 1);\n")), &cfg);
    assert_eq!(a.status(), None, "valid settings: {:?}", a.status());
    caret_at(&mut a, "read", 0);
    ctrl_q(&mut a);
    assert_eq!(doc_lines(&a)[0], "── man 2 read ──");
    assert_eq!(args(&d), ["-P cat 2 read"]);

    let d = tmp("man-cfg-txt");
    let cfg = fake_man(&d) + "\n[doc.man_sections]\nplaintext = []\n";
    let mut a = app_with(&d, Some(("n.txt", "sed\n")), &cfg);
    caret_at(&mut a, "sed", 0);
    ctrl_q(&mut a);
    assert!(matches!(a.overlay, Overlay::None));
    assert!(calls(&d).is_empty());
}

#[test]
fn broken_man_settings_are_reported_and_fall_back() {
    let d = tmp("man-bad");
    let cfg = fake_man(&d) + "\n[doc.man_sections]\ndefault = [\"8; rm\"]\n";
    let mut a = app_with(&d, Some(("fw.sh", "iptables -L\n")), &cfg);
    let status = a.status().unwrap_or_default().to_string();
    assert!(status.contains("[doc.man_sections] default"), "{status}");
    caret_at(&mut a, "iptables", 0);
    ctrl_q(&mut a);
    // The built-in order 1, 8 applies.
    assert_eq!(args(&d), ["-P cat 1 iptables", "-P cat 8 iptables"]);

    let d = tmp("man-bad-cmd");
    let a = app_with(&d, None, "[doc]\nman_command = [\"\"]\n");
    assert!(a.status().unwrap_or_default().contains("[doc] man_command"), "{:?}", a.status());
}

#[test]
fn ctrl_q_never_hands_an_option_or_a_path_to_man() {
    let d = tmp("man-opt");
    let cfg = fake_man(&d);
    let mut a = app_with(&d, Some(("x.sh", "ls -la ./.hidden /etc/passwd\n")), &cfg);
    for (needle, off) in [("-la", 1), ("./.hidden", 3), ("/etc", 0)] {
        caret_at(&mut a, needle, off);
        ctrl_q(&mut a);
        a.overlay = Overlay::None;
    }
    assert!(
        args(&d).iter().all(|c| !c.contains(" -la") && !c.contains(".hidden") && !c.contains('/')),
        "{:?}",
        args(&d)
    );
}

fn open_man_prompt(a: &mut App) {
    key(a, KeyCode::Char('a'), M::CONTROL | M::SHIFT);
    typ(a, "handbuch");
    key(a, KeyCode::Enter, M::NONE);
    assert!(matches!(a.overlay, Overlay::ManPage(_)), "prompt expected");
}

#[test]
fn man_page_action_opens_a_page_without_any_file() {
    let d = tmp("man-action");
    let cfg = fake_man(&d);
    for query in ["iptables", "8 iptables", "iptables(8)", "man 8 iptables"] {
        let mut a = app_with(&d, None, &cfg);
        open_man_prompt(&mut a);
        typ(&mut a, query);
        key(&mut a, KeyCode::Enter, M::NONE);
        let l = doc_lines(&a);
        assert_eq!(l[0], "── man 8 iptables ──", "{query}: {l:#?}");
    }
}

#[test]
fn man_page_action_lists_similar_pages_when_none_matches() {
    let d = tmp("man-apropos");
    let cfg = fake_man(&d);
    let mut a = app_with(&d, None, &cfg);
    open_man_prompt(&mut a);
    typ(&mut a, "iptabl");
    key(&mut a, KeyCode::Enter, M::NONE);
    let l = doc_lines(&a);
    assert_eq!(l[0], "Keine Seite „iptabl“ – ähnliche Seiten:", "{l:#?}");
    assert!(has(&l, "iptables-save (8)"));

    open_man_prompt(&mut a);
    typ(&mut a, "gibtsnicht");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(matches!(a.overlay, Overlay::None));
    assert!(a.status().unwrap_or_default().contains("gibtsnicht"), "{:?}", a.status());
}

#[test]
fn man_page_action_refuses_options_and_esc_closes() {
    let d = tmp("man-refuse");
    let cfg = fake_man(&d);
    let mut a = app_with(&d, None, &cfg);
    open_man_prompt(&mut a);
    typ(&mut a, "-rf /");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(calls(&d).is_empty());
    assert!(a.status().unwrap_or_default().contains("Seitenname"), "{:?}", a.status());
    open_man_prompt(&mut a);
    key(&mut a, KeyCode::Esc, M::NONE);
    assert!(matches!(a.overlay, Overlay::None));
}

#[test]
fn real_man_finds_section_1_pages_when_installed() {
    let ok = std::process::Command::new("man").args(["-w", "1", "ls"]).output().is_ok_and(|o| o.status.success());
    if !ok {
        eprintln!("man 1 ls fehlt – Test übersprungen");
        return;
    }
    let d = tmp("man-real");
    let mut a = app_with(&d, Some(("x.sh", "ls -l\n")), "");
    caret_at(&mut a, "ls", 1);
    ctrl_q(&mut a);
    assert_eq!(doc_lines(&a)[0], "── man 1 ls ──");
}

// ---- fix round (review doc K7, H2, hex K4) ----

/// Review doc K7: a marked expression in C (Ctrl+W on `ptr->read`) is no value: hover and man as
/// before, no byte dump. In Markdown the dump stays.
#[test]
fn ctrl_q_on_a_marked_expression_in_c_gives_the_page_not_a_dump() {
    let d = tmp("k7");
    let man = fake_man(&d);
    let mut a = app_with(&d, Some(("a.c", "n = ptr->read(fd, buf, 3);\n")), &man);
    select(&mut a, "ptr->read");
    ctrl_q(&mut a);
    let l = doc_lines(&a);
    assert!(!has(&l, "Bytes (UTF-8)") && has(&l, "read - read from a file descriptor"), "{l:#?}");
    key(&mut a, KeyCode::Esc, M::NONE);
    // A value marked in C is still inspected.
    select(&mut a, "3");
    ctrl_q(&mut a);
    assert!(has(&doc_lines(&a), "binär     0000 0011"));
    let mut a = app_with(&d, Some(("n.md", "ptr->read\n")), &man);
    select(&mut a, "ptr->read");
    ctrl_q(&mut a);
    assert!(has(&doc_lines(&a), "9 Zeichen, 9 Bytes"), "{:#?}", doc_lines(&a));
}

/// Ctrl+Shift+A „Hex-Ansicht“ Enter, as the user does it.
fn toggle_hex(a: &mut App) {
    key(a, KeyCode::Char('a'), M::CONTROL | M::SHIFT);
    typ(a, "Hex-Ansicht");
    key(a, KeyCode::Enter, M::NONE);
    assert!(a.docs[a.active].hex.is_some(), "hex view on");
}

fn select_range(a: &mut App, from: usize, to: usize) {
    a.docs[a.active].doc.set_sels(Selections::single(Selection::new(from, to)));
}

/// Hex view K4: Ctrl+Q reads the bytes under the caret or the mark, not the dump's text.
#[test]
fn ctrl_q_in_the_hex_view_reads_the_bytes() {
    let d = tmp("hexk4");
    let man = fake_man(&d);
    // 17 bytes: one full line and one byte.
    let mut a = app_with(&d, Some(("a.c", "Hallo Welt 12345\n")), &man);
    toggle_hex(&mut a);
    let dump = a.docs[a.active].doc.rope().to_string();
    assert!(dump.starts_with("00000000  48 61 6c 6c"), "{dump}");
    // One pair: that byte (0x48 = 72), not the decimal number 48.
    select_range(&mut a, 10, 12);
    ctrl_q(&mut a);
    let l = doc_lines(&a);
    assert!(has(&l, "dezimal   72") && has(&l, "„H“"), "{l:#?}");
    key(&mut a, KeyCode::Esc, M::NONE);
    // The caret on a pair, and on the offset column (hex: 0x10 = 16).
    a.docs[a.active].doc.set_sels(Selections::caret(13));
    ctrl_q(&mut a);
    assert!(has(&doc_lines(&a), "dezimal   97"), "{:#?}", doc_lines(&a));
    key(&mut a, KeyCode::Esc, M::NONE);
    a.docs[a.active].doc.set_sels(Selections::caret(79 + 3));
    ctrl_q(&mut a);
    assert!(has(&doc_lines(&a), "dezimal   16"), "{:#?}", doc_lines(&a));
    key(&mut a, KeyCode::Esc, M::NONE);
    // A whole line with offset and ASCII column: its 16 bytes.
    select_range(&mut a, 0, 78);
    ctrl_q(&mut a);
    let l = doc_lines(&a);
    assert!(has(&l, "Bytes     16 (hex gelesen)") && has(&l, "„Hallo Welt 12345“"), "{l:#?}");
    key(&mut a, KeyCode::Esc, M::NONE);
    // From `W` in the ASCII column to the first byte of the next line.
    select_range(&mut a, 61 + 6, 79 + 12);
    ctrl_q(&mut a);
    let l = doc_lines(&a);
    assert!(has(&l, "„Welt 12345\\n“"), "{l:#?}");
    assert!(calls(&d).is_empty(), "no man in the hex view: {:?}", calls(&d));
}

/// Review hex H2: in the hex view of a C file Ctrl+Q asks the server nothing (it forgot the file;
/// positions in the dump mean nothing to it).
#[cfg(feature = "lsp")]
#[test]
fn ctrl_q_in_the_hex_view_sends_no_hover() {
    let d = tmp("hexh2");
    let hover = json!({"textDocument/hover": {"contents": {"kind": "plaintext", "value": "Hover: Value = 42"}}});
    let mut a = fake_lsp_app(&d, "int x = 42;\n", &hover);
    assert!(pump(&mut a, |a| a.lsp.is_ready()));
    toggle_hex(&mut a);
    a.docs[a.active].doc.set_sels(Selections::caret(10));
    ctrl_q(&mut a);
    assert!(has(&doc_lines(&a), "dezimal   105"), "{:#?}", doc_lines(&a));
    pump(&mut a, |_| false);
    let log = fs::read_to_string(d.join("record.txt")).unwrap_or_default();
    assert!(!log.contains("textDocument/hover"), "{log}");
    assert!(!has(&doc_lines(&a), "Hover:"));
}
