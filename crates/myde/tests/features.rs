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
    let mut declared: Vec<&str> = cargo.keys().map(String::as_str).filter(|k| !PRESETS.contains(k)).collect();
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
fn presets_cover_the_exam_build() {
    let cargo = cargo_features();
    let mut klausur = names(&cargo["klausur"]);
    klausur.sort_unstable();
    let mut want: Vec<String> =
        Feature::ALL.iter().filter(|f| **f != Feature::EmbeddedNotes).map(|f| f.name().to_string()).collect();
    want.sort_unstable();
    assert_eq!(klausur, want);
    assert!(names(&cargo["alltag"]).contains(&"klausur".to_string()));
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
fn unknown_feature_key_is_reported() {
    let d = tmp("unknown");
    fs::write(d.join("config.toml"), "[features]\nlsb = false\n").unwrap();
    let (c, e) = Config::load(&d);
    assert_eq!(c, Config::default());
    assert!(e.unwrap().contains("lsb"));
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
