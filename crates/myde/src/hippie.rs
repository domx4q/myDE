//! Word completion (`Alt+/`, `Alt+Shift+/`, Spec 12.1) and the clipboard history
//! (`Ctrl+Shift+V`). Both work without a language server.

use crate::app::App;
use crate::overlay::{Overlay, PickKind, PickState};
use myde_core::text::is_word_char;
use myde_core::transaction::{Change, Transaction};
use myde_core::{Edit, Selection, Selections};
use std::path::PathBuf;

/// A running `Alt+/` cycle; it ends by itself when anything else changes the text or the caret.
pub struct Cycle {
    path: PathBuf,
    /// Where the prefix starts.
    start: usize,
    words: Vec<String>,
    index: usize,
    /// Document version and caret right after the last replacement.
    version: u64,
    caret: usize,
}

/// The actions of this module; `None` for other ids.
pub fn dispatch(app: &mut App, id: &str) -> Option<bool> {
    let done = match id {
        "HippieCompletion" => app.hippie(true),
        "HippieBackwardCompletion" => app.hippie(false),
        "PasteMultiple" => app.paste_multiple(),
        _ => return None,
    };
    Some(done)
}

impl App {
    fn hippie(&mut self, forward: bool) -> bool {
        let Some(dv) = self.docs.get(self.active) else { return false };
        // Linked fields would get the word only at one place.
        if dv.template.is_some() || dv.rename.is_some() {
            self.set_status("Alt+/ geht nicht während einer Vorlage oder eines Umbenennens");
            return true;
        }
        let (path, head, version) = (dv.doc.path.clone(), dv.doc.sels().primary().head, dv.doc.version());
        let going = self.hippie.take().filter(|c| c.path == path && c.version == version && c.caret == head);
        let cycle = match going {
            Some(mut c) => {
                let n = c.words.len();
                c.index = if forward { (c.index + 1) % n } else { (c.index + n - 1) % n };
                c
            }
            None => {
                let rope = dv.doc.rope();
                let start = (0..head).rev().take_while(|&i| is_word_char(rope.char(i))).last().unwrap_or(head);
                let prefix: String = rope.slice(start..head).to_string();
                let others: Vec<String> = self
                    .mru
                    .iter()
                    .filter_map(|p| {
                        self.docs.iter().find(|d| d.doc.path == *p && d.doc.path != path && d.hex.is_none())
                    })
                    .map(|d| d.doc.rope().to_string())
                    .collect();
                let refs: Vec<&str> = others.iter().map(String::as_str).collect();
                let words = myde_core::hippie::candidates(&rope.to_string(), start, &prefix, &refs);
                if prefix.is_empty() || words.is_empty() {
                    self.set_status(format!("Keine Vervollständigung für „{prefix}“"));
                    return true;
                }
                let index = if forward { 0 } else { words.len() - 1 };
                Cycle { path, start, words, index, version, caret: head }
            }
        };
        let word = cycle.words[cycle.index].clone();
        let (back, n) = (head - cycle.start, word.chars().count());
        let rope = dv.doc.rope();
        let old = rope.slice(cycle.start..head);
        if old == word.as_str() {
            self.hippie = Some(cycle); // the only word: no empty undo step
            return true;
        }
        // At every caret when all stand behind the same word.
        let sels = dv.doc.sels();
        let same = |s: &Selection| s.is_empty() && s.head >= back && rope.slice(s.head - back..s.head) == old;
        // Carets closer than the prefix would replace overlapping text: then only the primary one.
        let apart = sels.ranges().windows(2).all(|w| w[1].head >= w[0].head + back);
        let all = apart && sels.ranges().iter().all(same);
        let heads: Vec<usize> = if all { sels.ranges().iter().map(|s| s.head).collect() } else { vec![head] };
        let primary = if all { sels.primary_index() } else { 0 };
        if crate::actions::too_much(self, n.saturating_mul(heads.len())) {
            return true;
        }
        let carets: Vec<usize> = heads.iter().enumerate().map(|(i, h)| h + (i + 1) * n - (i + 1) * back).collect();
        let end = carets[primary];
        // Through `edit_op`: autosave, the Ctrl+W stack and the quit guard see the change too.
        crate::actions::edit_op(self, |d, _| {
            let changes = heads.iter().map(|&h| Change { from: h - back, to: h, text: word.clone() }).collect();
            let sels = carets.iter().map(|&c| Selection::caret(c)).collect();
            Some(Edit::new(Transaction::new(d.rope(), changes), Selections::new(sels, primary)))
        });
        let doc = &self.docs[self.active].doc;
        if doc.read_only.is_none() {
            self.hippie = Some(Cycle { version: doc.version(), caret: end, start: end - n, ..cycle });
        }
        true
    }

    fn paste_multiple(&mut self) -> bool {
        if self.active_doc().is_none() {
            return false;
        }
        let items = self.clipboard.history().to_vec();
        if items.is_empty() {
            self.set_status("Zwischenablage-Verlauf ist leer");
            return true;
        }
        let rows = items.iter().map(|(t, _)| history_row(t)).collect();
        let title = "Aus dem Verlauf einfügen".to_string();
        self.overlay = Overlay::Pick(PickState { title, rows, selected: 0, kind: PickKind::Paste });
        true
    }

    /// Enter in the list: pastes entry `i` (it becomes the newest).
    pub(crate) fn paste_from_history(&mut self, i: usize) {
        let Some((text, whole)) = self.clipboard.history().get(i).cloned() else { return };
        self.clipboard.set(text.clone(), whole);
        let all = self.active_doc().map_or(0, |dv| myde_core::edit::paste_len(&dv.doc, &text, whole));
        if crate::actions::too_much(self, all) {
            return;
        }
        crate::actions::edit_op(self, |d, _| Some(myde_core::edit::paste(d, &text, whole)));
    }

    /// `Entf` in the list.
    pub(crate) fn forget_history_entry(&mut self) {
        let Overlay::Pick(p) = &mut self.overlay else { return };
        self.clipboard.forget(p.selected);
        p.rows.remove(p.selected);
        if p.rows.is_empty() {
            self.overlay = Overlay::None;
            return;
        }
        p.selected = p.selected.min(p.rows.len() - 1);
    }
}

/// `int x = 1;  (1 Zeile)`.
fn history_row(text: &str) -> String {
    let first: String = text.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim().chars().take(50).collect();
    let n = text.lines().count().max(1);
    let lines = if n == 1 { "1 Zeile".to_string() } else { format!("{n} Zeilen") };
    format!("{first}  ({lines})")
}
