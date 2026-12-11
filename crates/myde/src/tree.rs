//! Project tree tool window (impl App): Alt+1, keys, speed search, mouse, refresh.

use crate::app::App;
use crate::overlay::FileOpKind;
use myde_core::fuzzy;
use myde_keymap::Lookup;
use myde_tui::input;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::Rect;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const REFRESH: Duration = Duration::from_secs(2);
const DOUBLE_CLICK: Duration = Duration::from_millis(400);

/// Actions that still work while the tree has the focus; everything else is the tree's or swallowed.
pub const TREE_GLOBAL: &[&str] = &[
    "ActivateProjectToolWindow",
    "ActivateBookmarksToolWindow",
    "ActivateFindToolWindow",
    "ActivateProblemsViewToolWindow",
    "HideActiveWindow",
    "SearchEverywhere",
    "GotoFile",
    "GotoClass",
    "GotoSymbol",
    "GotoAction",
    "RecentFiles",
    "NextTab",
    "PreviousTab",
    "NextEditorTab",
    "PreviousEditorTab",
    "Switcher",
    "SaveAll",
    "Exit",
    "CloseContent",
    "CloseActiveTab",
    "Back",
    "Forward",
    "FindInPath",
    "ReplaceInPath",
    "NewFile",
    "SelectIn",
    "CopyPaths",
    "ActivateTerminalToolWindow",
    "ActivateRunToolWindow",
    "CompileDirty",
    "Run",
    "Rerun",
    "Stop",
    "NextOccurence",
    "PreviousOccurence",
];

impl App {
    pub fn tree_focused(&self) -> bool {
        self.tree.open && self.tree.focused
    }

    pub fn layout_editor(&self) -> Rect {
        self.layout.editor
    }

    pub fn layout_tree(&self) -> Rect {
        self.layout.tree
    }

    /// `ActivateProjectToolWindow` (Alt+1): open + focus, focus, or close when focused.
    pub fn toggle_tree(&mut self) {
        if self.tree_focused() {
            self.tree.open = false;
            self.tree.focused = false;
            return;
        }
        self.focus_tree();
    }

    fn focus_tree(&mut self) {
        self.save_all();
        self.tree.open = true;
        self.tree.focused = true;
        self.notes.focused = false;
        if let Some(p) = &mut self.problems {
            p.focused = false;
        }
        self.term.focused = false;
        self.run.focused = false;
        self.debug.focused = false;
        self.refresh_tree();
    }

    /// Re-reads the tree; the selection stays on the same path when it still exists.
    pub fn refresh_tree(&mut self) {
        let keep = self.tree.tree.rows.get(self.tree.selected).map(|e| e.rel.clone());
        let before: Vec<PathBuf> = self.tree.tree.rows.iter().map(|e| e.rel.clone()).collect();
        self.tree.tree.refresh();
        // Files came or went (also outside myDE): their Git colors follow.
        if !self.tree.tree.rows.iter().map(|e| &e.rel).eq(&before) {
            self.git_saved();
        }
        self.tree.refreshed = Instant::now();
        self.tree.selected = keep
            .and_then(|r| self.tree.tree.index_of(&r))
            .unwrap_or_else(|| self.tree.selected.min(self.tree.tree.rows.len().saturating_sub(1)));
    }

    pub(crate) fn tick_tree(&mut self, now: Instant) {
        if self.tree.open && now.saturating_duration_since(self.tree.refreshed) >= REFRESH {
            self.refresh_tree();
            self.tree.refreshed = now;
        }
    }

    /// Absolute path of the selected row.
    pub fn tree_selected_path(&self) -> Option<PathBuf> {
        self.tree.tree.rows.get(self.tree.selected).map(|e| self.root.join(&e.rel))
    }

    /// `SelectIn` (Alt+F1): shows the active file in the tree.
    pub fn select_in_tree(&mut self) {
        let Some(path) = self.active_doc().map(|d| d.doc.path.clone()) else { return };
        let Ok(rel) = path.strip_prefix(&self.root).map(Path::to_path_buf) else {
            return self.set_status("Die Datei liegt außerhalb des Projekts");
        };
        self.focus_tree();
        self.tree.tree.reveal(&rel);
        if let Some(i) = self.tree.tree.index_of(&rel) {
            self.tree.selected = i;
        }
    }

    /// Enter/F4/double click: a folder toggles, a file opens and takes the focus.
    fn tree_activate(&mut self, i: usize) {
        let Some(e) = self.tree.tree.rows.get(i).cloned() else { return };
        if e.dir {
            self.tree.tree.set_expanded(&e.rel, !e.expanded);
            return;
        }
        let path = self.root.join(&e.rel);
        if !path.is_file() {
            self.refresh_tree();
            let why = match std::fs::metadata(&path) {
                Ok(m) if m.is_dir() => "ist ein Link auf einen Ordner – der Baum folgt ihm nicht",
                Ok(_) => "ist keine normale Datei",
                Err(_) if path.is_symlink() => "ist ein Link ins Leere",
                Err(_) => "gibt es nicht mehr",
            };
            return self.set_error(format!("{} {why}", e.rel.display()));
        }
        self.open(&path);
        self.tree.focused = false;
    }

    fn tree_move(&mut self, to: usize) {
        self.tree.selected = to.min(self.tree.tree.rows.len().saturating_sub(1));
    }

    /// Next visible entry (from the selection on) whose name matches the speed search.
    fn speed_search(&mut self) {
        let rows = &self.tree.tree.rows;
        let n = rows.len();
        let hit = (0..n)
            .map(|k| (self.tree.selected + k) % n)
            .find(|&i| fuzzy::score(&self.tree.speed, &rows[i].name).is_some());
        if let Some(i) = hit {
            self.tree.selected = i;
        }
    }

    /// Keys while the tree has the focus. Returns true when the key was handled or swallowed.
    pub(crate) fn tree_key(&mut self, k: &KeyEvent) -> bool {
        if !self.tree_focused() {
            return false;
        }
        let plain = !k.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
        // CompareTwoFiles: in the tree Ctrl+D (or the user's key) compares instead of duplicating.
        if self.key_actions(k).iter().any(|id| id == "CompareTwoFiles") {
            self.compare_two_files();
            return true;
        }
        // Opening a folder reads the disk again: the list may have shrunk below the selection.
        let last = self.tree.tree.rows.len().saturating_sub(1);
        self.tree.selected = self.tree.selected.min(last);
        let sel = self.tree.selected;
        if plain {
            match k.code {
                KeyCode::Up => self.tree_move(sel.saturating_sub(1)),
                KeyCode::Down => self.tree_move(sel + 1),
                KeyCode::PageUp => self.tree_move(sel.saturating_sub(10)),
                KeyCode::PageDown => self.tree_move(sel + 10),
                KeyCode::Home => self.tree_move(0),
                KeyCode::End => self.tree_move(last),
                KeyCode::Right => {
                    let e = &self.tree.tree.rows[sel];
                    if e.dir && !e.expanded {
                        let rel = e.rel.clone();
                        self.tree.tree.set_expanded(&rel, true);
                    } else if e.dir && self.tree.tree.rows.get(sel + 1).is_some_and(|c| c.depth > e.depth) {
                        self.tree_move(sel + 1);
                    }
                }
                KeyCode::Left => {
                    let e = &self.tree.tree.rows[sel];
                    if e.dir && e.expanded && sel > 0 {
                        let rel = e.rel.clone();
                        self.tree.tree.set_expanded(&rel, false);
                    } else if let Some(p) = self.tree.tree.parent_index(sel) {
                        self.tree_move(p);
                    }
                }
                KeyCode::Enter | KeyCode::F(4) => self.tree_activate(sel),
                KeyCode::Esc if !self.tree.speed.is_empty() => self.tree.speed.clear(),
                KeyCode::Esc if !k.modifiers.contains(KeyModifiers::SHIFT) => self.tree.focused = false,
                KeyCode::Backspace if !self.tree.speed.is_empty() => {
                    self.tree.speed.pop();
                    self.speed_search();
                }
                _ => {
                    if let Some(c) = input::typed_char(k).filter(|c| !c.is_control()) {
                        self.tree.speed.push(c);
                        self.speed_search();
                        return true;
                    }
                    return self.tree_shortcut(k);
                }
            }
            if !matches!(k.code, KeyCode::Backspace | KeyCode::Esc) {
                self.tree.speed.clear();
            }
            return true;
        }
        self.tree_shortcut(k)
    }

    /// Shortcuts in the tree: its own actions run, global ones fall through, the rest is swallowed.
    fn tree_shortcut(&mut self, k: &KeyEvent) -> bool {
        let ids: Vec<String> = input::candidates(k)
            .into_iter()
            .flat_map(|ks| match self.keymap.lookup(None, ks) {
                Lookup::Actions(v) => v,
                _ => Vec::new(),
            })
            .collect();
        if ids.iter().any(|id| self.tree_action(id)) {
            return true;
        }
        !ids.iter().any(|id| TREE_GLOBAL.contains(&id.as_str()))
    }

    /// File actions of the tree.
    pub(crate) fn tree_action(&mut self, id: &str) -> bool {
        let Some(sel) = self.tree_selected_path() else { return false };
        match id {
            "NewElement" => self.open_new_file(),
            "RenameElement" => self.open_file_op(FileOpKind::Rename(sel)),
            "CopyElement" => self.open_file_op(FileOpKind::Copy(sel)),
            "Move" => self.open_file_op(FileOpKind::Move(sel)),
            "$Undo" => self.undo_file_op(),
            "$Delete" => self.ask_delete(sel),
            "$Copy" | "$Cut" => {
                let cut = id == "$Cut";
                self.set_status(format!(
                    "{} {}",
                    if cut { "Ausgeschnitten:" } else { "Kopiert:" },
                    self.rel_text(&sel)
                ));
                self.tree_clip = Some((sel, cut));
            }
            "$Paste" | "EditorPasteSimple" => self.tree_paste(),
            _ => return false,
        }
        true
    }

    /// Mouse down inside the tree panel.
    pub(crate) fn tree_click(&mut self, x: u16, y: u16) {
        let area = self.layout.tree;
        if !self.tree.focused {
            self.focus_tree();
        }
        let Some(i) = (y > area.y).then(|| self.tree.first + (y - area.y - 1) as usize) else { return };
        let Some(e) = self.tree.tree.rows.get(i).cloned() else { return };
        self.tree.selected = i;
        self.tree.speed.clear();
        let mx = myde_tui::tree::tree_marker_x(area, e.depth);
        let now = Instant::now();
        let double = self.tree.last_click.is_some_and(|(t, j)| j == i && now.duration_since(t) <= DOUBLE_CLICK);
        self.tree.last_click = Some((now, i));
        if e.dir && (x == mx || x == mx + 1) {
            self.tree.tree.set_expanded(&e.rel, !e.expanded);
        } else if double {
            self.tree.last_click = None;
            self.tree_activate(i);
        }
    }

    pub(crate) fn tree_wheel(&mut self, down: bool) {
        let sel = self.tree.selected;
        self.tree_move(if down { sel + 1 } else { sel.saturating_sub(1) });
    }
}
