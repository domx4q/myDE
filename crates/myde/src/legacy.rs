//! Terminals without the kitty keyboard protocol (Spec 7.11): Ctrl+Shift+letter arrives as
//! Ctrl+letter and lone Shift presses are not reported, so actions reachable only that way get
//! Alt+Shift with the same letter, and Search Everywhere (double Shift) gets Alt+Shift+S.

use crate::app::App;
use myde_keymap::{Key, KeyStroke, Mods};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

/// The replacements the start hint names, in this order.
const HINTED: &[(&str, &str)] = &[
    ("GotoFile", "Datei"),
    ("FindInPath", "Suchen"),
    ("GotoAction", "Aktion"),
    ("SearchEverywhere", "Überall"),
    ("Exit", "Ende"),
];

impl App {
    /// Switches to the keys a legacy terminal can send; called once at start when the terminal
    /// has no kitty keyboard protocol.
    pub fn use_legacy_keys(&mut self) {
        let added = self.add_legacy_fallbacks();
        self.legacy_keys = true;
        // Short for the status bar: "F Suchen" after "Alt+Shift+N Datei" means Alt+Shift+F.
        let named: Vec<String> = HINTED
            .iter()
            .filter_map(|(id, what)| {
                let (_, k) = added.iter().find(|(a, _)| a == id)?;
                let Key::Char(c) = k.key else { return None };
                Some(format!("{} {what}", c.to_ascii_uppercase()))
            })
            .collect();
        self.hint = Some(format!("Ohne kitty: Alt+Shift+{}", named.join(", ")));
    }

    /// Adds the Alt+Shift keys missing for a legacy terminal; again after the own tools' keys
    /// changed. Returns what was added.
    pub(crate) fn add_legacy_fallbacks(&mut self) -> Vec<(String, KeyStroke)> {
        let alt_shift_s = KeyStroke::new(Mods::ALT.with(Mods::SHIFT), Key::Char('s'));
        let on: Vec<&str> = crate::actions::IMPLEMENTED.iter().copied().filter(|id| self.action_on(id)).collect();
        // Own tools count as used: a fallback never takes their key, and they get one too.
        let used = |id: &str| on.contains(&id) || id.starts_with(crate::tools::PREFIX);
        self.keymap.add_legacy_fallbacks(&used, &[("SearchEverywhere", alt_shift_s)])
    }

    /// The key of `id` for a hint: the user's keymap, and without kitty the replacement key.
    pub(crate) fn key_hint(&self, id: &str, default: &str) -> String {
        self.keymap.label(id).unwrap_or_else(|| default.to_string())
    }

    /// The key that copies from a running program or the terminal.
    #[cfg(any(feature = "run", feature = "terminal"))]
    pub(crate) fn console_copy_key(&self) -> &'static str {
        if self.legacy_keys { "Alt+Shift+C" } else { "Ctrl+Shift+C" }
    }

    /// What a legacy terminal sends, read as meant: ^H is Backspace, ^_ (Ctrl+/ and Ctrl+7) is Ctrl+/.
    pub(crate) fn legacy_key(&self, mut k: KeyEvent) -> KeyEvent {
        if self.legacy_keys && k.modifiers == KeyModifiers::CONTROL {
            match k.code {
                KeyCode::Char('h') => k = KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE),
                KeyCode::Char('7') => k.code = KeyCode::Char('/'),
                _ => {}
            }
        }
        k
    }
}
