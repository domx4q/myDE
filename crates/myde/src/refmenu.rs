//! The Refactor menu (`Ctrl+Alt+Shift+T`, Spec 13.1): every refactoring with its key; with a
//! selection those that work on it come first.

use crate::app::App;
use crate::overlay::{Overlay, PickKind, PickState};

/// (action, name, key, works on a selection).
const ENTRIES: &[(&str, &str, &str, bool)] = &[
    ("RenameElement", "Umbenennen", "Shift+F6", false),
    ("IntroduceVariable", "Variable extrahieren", "Ctrl+Alt+V", true),
    ("ExtractMethod", "Funktion extrahieren", "Ctrl+Alt+M", true),
    ("SurroundWith", "Umgeben mit", "Ctrl+Alt+T", true),
    ("Unwrap", "Auspacken", "Ctrl+Shift+Entf", false),
    ("IntroduceConstant", "Konstante einführen", "Ctrl+Alt+C", true),
    ("ChangeSignature", "Signatur ändern", "Ctrl+F6", false),
    ("SafeDelete", "Sicher löschen", "Alt+Entf", false),
    ("Inline", "Variable einbetten", "Ctrl+Alt+N", false),
    ("CallHierarchy", "Aufrufhierarchie", "Ctrl+Alt+H", false),
    ("ExpressionTypeInfo", "Typ anzeigen", "Ctrl+Shift+P", false),
    ("HighlightUsagesInFile", "Verwendungen markieren", "Ctrl+Shift+F7", false),
    ("FindUsages", "Verwendungen suchen", "Alt+F7", false),
    ("OptimizeImports", "Includes aufräumen", "Ctrl+Alt+O", false),
    ("ShowIntentionActions", "Schnellkorrektur", "Alt+Enter", false),
];

impl App {
    /// `Refactorings.QuickListPopupAction`.
    pub fn refactor_menu(&mut self) -> bool {
        let Some(dv) = self.active_doc() else { return false };
        let selection = !dv.doc.sels().primary().is_empty();
        let mut list: Vec<&(&str, &str, &str, bool)> =
            ENTRIES.iter().filter(|e| crate::actions::IMPLEMENTED.contains(&e.0) && self.action_on(e.0)).collect();
        if list.is_empty() {
            self.set_status("Keine Refactorings verfügbar");
            return true;
        }
        if selection {
            list.sort_by_key(|e| !e.3);
        }
        let width = list.iter().map(|e| e.1.chars().count()).max().unwrap_or(0) + 3;
        let rows = list.iter().map(|e| format!("{:<width$}{}", e.1, e.2)).collect();
        let ids = list.iter().map(|e| e.0).collect();
        self.overlay =
            Overlay::Pick(PickState { title: "Refactoring".into(), rows, selected: 0, kind: PickKind::Menu(ids) });
        true
    }
}
