//! The Refactor menu (`Ctrl+Alt+Shift+T`, Spec 13.1): every refactoring with its key; with a
//! selection those that work on it come first.

use crate::app::App;
use crate::overlay::{Overlay, PickKind, PickState};

/// (action, name, works on a selection). The key comes from the keymap, as `vcs_menu` does it:
/// the user's own `keymap.xml` may have moved it.
const ENTRIES: &[(&str, &str, bool)] = &[
    ("RenameElement", "Umbenennen", false),
    ("IntroduceVariable", "Variable extrahieren", true),
    ("ExtractMethod", "Funktion extrahieren", true),
    ("SurroundWith", "Umgeben mit", true),
    ("Unwrap", "Auspacken", false),
    ("IntroduceConstant", "Konstante einführen", true),
    ("ChangeSignature", "Signatur ändern", false),
    ("SafeDelete", "Sicher löschen", false),
    ("Inline", "Variable einbetten", false),
    ("CallHierarchy", "Aufrufhierarchie", false),
    ("ExpressionTypeInfo", "Typ anzeigen", false),
    ("HighlightUsagesInFile", "Verwendungen markieren", false),
    ("FindUsages", "Verwendungen suchen", false),
    ("OptimizeImports", "Includes aufräumen", false),
    ("ShowIntentionActions", "Schnellkorrektur", false),
];

impl App {
    /// `Refactorings.QuickListPopupAction`.
    pub fn refactor_menu(&mut self) -> bool {
        let Some(dv) = self.active_doc() else { return false };
        let selection = !dv.doc.sels().primary().is_empty();
        let mut list: Vec<&(&str, &str, bool)> =
            ENTRIES.iter().filter(|e| crate::actions::IMPLEMENTED.contains(&e.0) && self.action_on(e.0)).collect();
        if list.is_empty() {
            self.set_status("Keine Refactorings verfügbar");
            return true;
        }
        if selection {
            list.sort_by_key(|e| !e.2);
        }
        let width = list.iter().map(|e| e.1.chars().count()).max().unwrap_or(0) + 3;
        let rows = list
            .iter()
            .map(|e| match self.keymap.label(e.0) {
                Some(k) => format!("{:<width$}{k}", e.1),
                None => e.1.to_string(),
            })
            .collect();
        let ids = list.iter().map(|e| e.0).collect();
        self.overlay =
            Overlay::Pick(PickState { title: "Refactoring".into(), rows, selected: 0, kind: PickKind::Menu(ids) });
        true
    }
}
