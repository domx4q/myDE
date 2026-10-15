//! Feature switches (Spec 11.1): table, settings, `myde --features`. Runs in every build,
//! also without features (`scripts/check.sh`).

use myde::actions::IMPLEMENTED;
use myde::config::Config;
use myde::features::{Feature, State, feature_of, state};
use std::fs;
use std::process::Command;

const EXE: &str = env!("CARGO_BIN_EXE_myde");
const PRESETS: &[&str] = &["default", "klausur", "alltag"];

fn tmp(name: &str) -> std::path::PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-feat-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(&d).unwrap();
    d
}

fn cargo_features() -> toml::Table {
    let manifest = fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml")).unwrap();
    let t: toml::Table = toml::from_str(&manifest).unwrap();
    t["features"].as_table().unwrap().clone()
}

fn names(v: &toml::Value) -> Vec<String> {
    v.as_array().unwrap().iter().map(|x| x.as_str().unwrap().to_string()).collect()
}

#[test]
fn table_matches_cargo_features() {
    let cargo = cargo_features();
    let mut declared: Vec<&str> =
        cargo.keys().map(String::as_str).filter(|k| !PRESETS.contains(k) && !k.starts_with("lang-")).collect();
    declared.sort_unstable();
    let mut table: Vec<&str> = Feature::ALL.iter().map(|f| f.name()).collect();
    table.sort_unstable();
    assert_eq!(declared, table);
    for f in Feature::ALL {
        // A prerequisite in the table is a prerequisite for Cargo too.
        if let Some(n) = f.needs() {
            assert!(names(&cargo[f.name()]).contains(&n.name().to_string()), "{} needs {}", f.name(), n.name());
        }
    }
}

#[test]
fn language_features_match_the_catalog_and_stay_out_of_the_exam_build() {
    let cargo = cargo_features();
    let mut declared: Vec<&str> = cargo.keys().map(String::as_str).filter(|k| k.starts_with("lang-")).collect();
    declared.sort_unstable();
    let mut catalog: Vec<&str> = myde_core::lang::CATALOG.iter().map(|(f, _)| *f).collect();
    catalog.sort_unstable();
    assert_eq!(declared, catalog);
    let alltag = names(&cargo["alltag"]);
    for f in &catalog {
        assert!(alltag.contains(&f.to_string()), "{f} in alltag");
        assert!(!names(&cargo["klausur"]).contains(&f.to_string()), "{f} not in klausur");
        assert_eq!(names(&cargo[*f]), [format!("myde-core/{f}")]);
    }
}

#[test]
fn features_command_lists_the_languages() {
    let d = tmp("langs");
    let out = Command::new(EXE).arg("--features").env("MYDE_CONFIG_DIR", &d).output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("Sprachen"), "{text}");
    for (f, name) in myde_core::lang::CATALOG {
        let row = text.lines().find(|l| l.split_whitespace().next() == Some(*f)).unwrap_or_else(|| panic!("{f}"));
        let built = if myde_core::lang::built(f) { "ja" } else { "nein" };
        assert_eq!(row.split_whitespace().nth(1), Some(built), "{row}");
        assert!(row.contains(name), "{row}");
    }
}

#[test]
fn presets_cover_the_exam_build() {
    let cargo = cargo_features();
    let mut klausur = names(&cargo["klausur"]);
    klausur.sort_unstable();
    // Git and Vim are for everyday use only (Spec 11.5, 11.6): the exam stays as it was.
    let everyday = [Feature::EmbeddedNotes, Feature::Git, Feature::Vim];
    let mut want: Vec<String> =
        Feature::ALL.iter().filter(|f| !everyday.contains(f)).map(|f| f.name().to_string()).collect();
    want.sort_unstable();
    assert_eq!(klausur, want);
    assert!(names(&cargo["alltag"]).contains(&"klausur".to_string()));
    assert!(names(&cargo["alltag"]).contains(&"git".to_string()));
    assert!(names(&cargo["alltag"]).contains(&"vim".to_string()));
    assert_eq!(names(&cargo["default"]), ["alltag"]);
}

#[test]
fn every_feature_action_is_implemented_and_maps_back() {
    for f in Feature::ALL {
        for a in f.actions() {
            assert!(IMPLEMENTED.contains(a), "{a}");
            assert_eq!(feature_of(a), Some(*f), "{a}");
        }
    }
    assert_eq!(feature_of("EditorBackSpace"), None);
    assert_eq!(feature_of("NextTemplateVariable"), None, "the rename session needs it");
}

#[test]
fn settings_switch_features_and_prerequisites_off() {
    let all = Config::default();
    for f in Feature::ALL {
        let want = if f.built() { State::On } else { State::NotBuilt };
        assert_eq!(state(*f, &all), want, "{}", f.name());
    }
    let c: Config = toml::from_str("[features]\nnotes = false\nfind_in_path = false\n").unwrap();
    if Feature::Notes.built() {
        assert_eq!(state(Feature::Notes, &c), State::Disabled);
    }
    if Feature::Media.built() {
        assert_eq!(state(Feature::Media, &c), State::Needs(Feature::Notes));
    }
    if Feature::FindInPath.built() {
        assert_eq!(state(Feature::FindInPath, &c), State::Disabled);
    }
    assert!(state(Feature::Lsp, &c) != State::Disabled);
}

#[test]
fn unknown_feature_key_is_reported_and_the_rest_still_counts() {
    let d = tmp("unknown");
    fs::write(d.join("config.toml"), "[editor]\ntab_width = 8\n\n[features]\nlsb = false\nterminal = false\n").unwrap();
    let (c, e) = Config::load(&d);
    assert!(e.unwrap().contains("lsb"));
    assert_eq!(c.editor.tab_width, 8, "a typo in [features] must not reset the other sections");
    assert!(!c.features.terminal);
}

#[test]
fn feature_names_as_printed_by_myde_features_work_too() {
    let d = tmp("hyphen");
    fs::write(d.join("config.toml"), "[features]\nfind-in-path = false\nembedded-notes = false\n").unwrap();
    let (c, e) = Config::load(&d);
    assert_eq!(e, None);
    assert!(!c.features.find_in_path && !c.features.embedded_notes);
}

#[test]
fn messages_name_the_feature_and_the_reason() {
    assert_eq!(State::Disabled.message(Feature::Terminal), "Terminal ist abgeschaltet (config.toml, [features])");
    assert_eq!(State::NotBuilt.message(Feature::Terminal), "Terminal ist in diesem Programm nicht enthalten");
    assert_eq!(
        State::Needs(Feature::Notes).message(Feature::Media),
        "PDFs und Bilder ist abgeschaltet, weil Notizen aus ist"
    );
}

#[test]
fn features_command_lists_every_feature_with_its_state() {
    let d = tmp("cmd");
    fs::write(d.join("config.toml"), "[features]\nterminal = false\n").unwrap();
    let out = Command::new(EXE).arg("--features").env("MYDE_CONFIG_DIR", &d).output().unwrap();
    assert!(out.status.success());
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains(&d.join("config.toml").display().to_string()), "{text}");
    for f in Feature::ALL {
        let row = text
            .lines()
            .find(|l| l.split_whitespace().next() == Some(f.name()))
            .unwrap_or_else(|| panic!("{}", f.name()));
        let cols: Vec<&str> = row.split_whitespace().collect();
        let built = if f.built() { "ja" } else { "nein" };
        let on = match state(*f, &toml::from_str("[features]\nterminal = false\n").unwrap()) {
            State::On => "ja",
            State::NotBuilt => "–",
            _ => "nein",
        };
        assert_eq!((cols[1], cols[2]), (built, on), "{row}");
        assert!(row.contains(f.label()), "{row}");
    }
    let help = Command::new(EXE).arg("--help").output().unwrap();
    assert!(String::from_utf8_lossy(&help.stdout).contains("--features"));
}

// ---- switched off at run time (Spec 11.1) ----

use myde::app::{App, Options};
use myde::goto::{GotoTab, Target};
use myde::overlay::Overlay;
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers as M};

/// App in a fresh folder with `main.c` = `text` and these `[features]` lines.
fn app_with(name: &str, features: &str, text: &str) -> (std::path::PathBuf, App) {
    let d = tmp(name);
    fs::create_dir_all(d.join("config")).unwrap();
    fs::write(d.join("config/config.toml"), format!("[lsp]\ncommand = []\n\n[features]\n{features}")).unwrap();
    fs::write(d.join("main.c"), text).unwrap();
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

fn text(a: &App) -> String {
    a.docs[a.active].doc.rope().to_string()
}

#[test]
fn a_switched_off_window_says_why_and_stays_closed() {
    let (_, mut a) = app_with("term-off", "terminal = false\n", "");
    key(&mut a, KeyCode::F(12), M::ALT);
    let want = state(Feature::Terminal, &a.config).message(Feature::Terminal);
    assert_eq!(a.status(), Some(want.as_str()));
    assert!(!a.term.open);
    assert!(!a.action_on("ActivateTerminalToolWindow"));
    assert!(a.action_on("EditorBackSpace"));
}

#[test]
fn tab_still_indents_without_templates() {
    let (_, mut a) = app_with("tpl-off", "templates = false\n", "");
    for c in "fori".chars() {
        key(&mut a, KeyCode::Char(c), M::NONE);
    }
    key(&mut a, KeyCode::Tab, M::NONE);
    assert_eq!(text(&a), "fori    ");
    assert_eq!(a.status(), None, "another action of the key did the work");
}

#[test]
fn find_action_hides_switched_off_actions() {
    let (_, mut a) = app_with("goto-off", "terminal = false\nfind_in_path = false\n", "");
    a.open_goto(GotoTab::Actions);
    let Overlay::Goto(st) = &a.overlay else { panic!("no popup") };
    let ids: Vec<&str> = st
        .items
        .iter()
        .filter_map(|i| match &i.target {
            Target::Action(id) => Some(id.as_str()),
            _ => None,
        })
        .collect();
    assert!(ids.contains(&"EditorBackSpace"));
    assert!(!ids.contains(&"ActivateTerminalToolWindow"));
    assert!(!ids.contains(&"FindInPath"));
}

#[test]
fn no_language_server_starts_when_lsp_is_off() {
    let d = tmp("lsp-off");
    fs::create_dir_all(d.join("config")).unwrap();
    let mark = d.join("STARTED");
    let cmd = format!("touch '{}'; sleep 2", mark.display());
    fs::write(
        d.join("config/config.toml"),
        format!("[lsp]\ncommand = [\"/bin/sh\", \"-c\", {cmd:?}]\n\n[features]\nlsp = false\n"),
    )
    .unwrap();
    fs::write(d.join("main.c"), "int x;\n").unwrap();
    let mut a = App::new(Options {
        files: vec![d.join("main.c")],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    a.tick(std::time::Instant::now());
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert!(!mark.exists(), "server was started");
}

#[test]
fn notes_off_opens_files_of_the_notes_folder_as_files() {
    let (d, mut a) = app_with("notes-off", "notes = false\n", "");
    fs::create_dir_all(d.join("config/notes")).unwrap();
    fs::write(d.join("config/notes/a.md"), "# A\n").unwrap();
    a.open(&d.join("config/notes/a.md"));
    let dv = &a.docs[a.active];
    assert_eq!(dv.doc.path, d.join("config/notes/a.md"));
    assert!(dv.doc.read_only.is_none(), "not locked like a note");
    assert!(!dv.side, "opens in the code area");
    key(&mut a, KeyCode::Char('2'), M::ALT);
    assert!(a.status().unwrap().contains("Notizen"));
}

#[test]
fn fallback_keys_skip_switched_off_actions() {
    let (_, mut a) = app_with("legacy-off", "find_in_path = false\n", "");
    a.use_legacy_keys();
    let alt_shift_f =
        myde_keymap::KeyStroke::new(myde_keymap::Mods::ALT.with(myde_keymap::Mods::SHIFT), myde_keymap::Key::Char('f'));
    assert!(!a.keymap.shortcuts("FindInPath").iter().any(|s| s.0 == alt_shift_f));
    assert!(!a.hint.clone().unwrap_or_default().contains("F Suchen"));
}

#[test]
fn the_core_edits_saves_and_navigates_in_every_build() {
    let (d, mut a) = app_with("core", "", "int main(void) {\n    return 0;\n}\n");
    key(&mut a, KeyCode::Char('x'), M::NONE);
    assert_eq!(text(&a), "xint main(void) {\n    return 0;\n}\n");
    key(&mut a, KeyCode::Char('s'), M::CONTROL);
    assert_eq!(fs::read_to_string(d.join("main.c")).unwrap(), "xint main(void) {\n    return 0;\n}\n");
    // Ctrl+F12 lists the file's functions (scanner without a language server).
    key(&mut a, KeyCode::F(12), M::CONTROL);
    let Overlay::Goto(st) = &a.overlay else { panic!("no structure popup: {:?}", a.status()) };
    assert!(st.items.iter().any(|i| i.name.contains("main")));
    key(&mut a, KeyCode::Esc, M::NONE);
    // Ctrl+W selects the word without server ranges.
    key(&mut a, KeyCode::Down, M::NONE);
    key(&mut a, KeyCode::End, M::NONE);
    key(&mut a, KeyCode::Left, M::NONE);
    key(&mut a, KeyCode::Char('w'), M::CONTROL);
    let s = a.docs[a.active].doc.sels().primary();
    assert!(!s.is_empty());
}
