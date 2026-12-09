//! Documentation checks: the keys the manual (docs/anleitung.md) promises reach an action myDE implements.

use myde_keymap::{KeyStroke, Keymap, Lookup};

/// `Ctrl+Alt+V` → `control alt V`; `None` for what is no single keystroke.
fn java(label: &str) -> Option<String> {
    let mut out = Vec::new();
    for p in label.split('+') {
        out.push(match p {
            "Ctrl" => "control",
            "Alt" => "alt",
            "Shift" => "shift",
            "Space" => "SPACE",
            "Enter" => "ENTER",
            "Entf" => "DELETE",
            "Einfg" => "INSERT",
            "Backspace" => "BACK_SPACE",
            "←" => "LEFT",
            "→" => "RIGHT",
            "↑" => "UP",
            "↓" => "DOWN",
            "/" => "SLASH",
            "-" => "MINUS",
            "=" => "EQUALS",
            "." => "PERIOD",
            "*" => "MULTIPLY",
            s if s.len() <= 3 && s.chars().all(|c| c.is_ascii_alphanumeric()) => s,
            _ => return None,
        });
    }
    Some(out.join(" "))
}

/// Rows of the Anleitung table „Wichtige Tasten“: (keys, function).
fn key_rows() -> Vec<(String, String)> {
    let readme = include_str!("../../../docs/anleitung.md");
    let section = readme.split("## Wichtige Tasten").nth(1).expect("section").split("\n## ").next().unwrap_or("");
    section
        .lines()
        .filter_map(|l| l.strip_prefix("| "))
        .filter_map(|l| l.split_once(" | "))
        .filter(|(k, _)| *k != "Taste" && !k.starts_with("---"))
        .map(|(k, f)| (k.to_string(), f.trim_end_matches(" |").to_string()))
        .collect()
}

#[test]
fn readme_key_table_reaches_implemented_actions() {
    let km = Keymap::builtin();
    let rows = key_rows();
    assert!(rows.len() > 40, "table found: {}", rows.len());
    let mut checked = 0;
    let mut wrong = Vec::new();
    for (keys, what) in &rows {
        let mut mods = String::new();
        for alt in keys.split(" / ") {
            // `Alt+/ (Alt+Shift+/)`, `Ctrl+Shift+* dann 1…5`, `Ctrl+Shift+A → „…“`.
            let alt = alt.split([' ', '(']).next().unwrap_or("").trim();
            // `Ctrl+Alt+← / →`: the second key keeps the modifiers of the first.
            let alt = if alt.contains('+') || alt.starts_with('F') { alt.to_string() } else { format!("{mods}{alt}") };
            if let Some(i) = alt.rfind('+').filter(|&i| i + 1 < alt.len()) {
                mods = alt[..=i].to_string();
            }
            // Mouse, double Shift and digit ranges are no single keystroke.
            if alt.contains("Klick") || alt.contains('…') || alt == "Shift" {
                continue;
            }
            let ks = java(&alt).and_then(|j| KeyStroke::parse_java(&j));
            let Some(ks) = ks else {
                wrong.push(format!("{alt}: not understood ({what})"));
                continue;
            };
            checked += 1;
            let ok = match km.lookup(None, ks) {
                Lookup::Actions(ids) => ids.iter().any(|id| myde::actions::IMPLEMENTED.contains(&id.as_str())),
                Lookup::Prefix => true,
                Lookup::None => false,
            };
            if !ok {
                wrong.push(format!("{alt} reaches no implemented action ({what})"));
            }
        }
    }
    assert!(checked > 60, "keys checked: {checked}");
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn readme_lists_every_feature_switch() {
    let readme = include_str!("../../../docs/anleitung.md");
    let list = readme.split("Schalter: ").nth(1).expect("switch list").split("\n\n").next().unwrap_or("");
    let listed: Vec<&str> = list.split('`').skip(1).step_by(2).collect();
    let all: Vec<String> = myde::features::Feature::ALL.iter().map(|f| f.name().replace('-', "_")).collect();
    assert_eq!(listed, all, "Anleitung „Funktionen ein- und ausschalten“ = [features] switches");
}

#[test]
fn readme_and_manual_name_the_same_packages() {
    fn line(text: &'static str) -> Option<&'static str> {
        text.lines().find(|l| l.trim_start().starts_with("sudo apt install gcc ")).map(str::trim)
    }
    let readme = line(include_str!("../../../README.md"));
    assert!(readme.is_some(), "apt line in README");
    assert_eq!(readme, line(include_str!("../../../docs/anleitung.md")), "README apt line = docs/anleitung.md");
    assert_eq!(readme, line(include_str!("../../../docs/release-text.md")), "README apt line = docs/release-text.md");
}
