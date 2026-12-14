//! Find/replace bar, goto line, recovery and local history dialogs.

use crate::actions;
use crate::app::App;
use crate::overlay::{FindState, Overlay};
use myde_core::diff::diff_lines;
use myde_core::search::{self, Query};
use myde_core::text::{last_line, pos_at_col, word_at};
use myde_core::{Selection, Selections};
use myde_keymap::Lookup;
use myde_tui::field::TextField;
use myde_tui::input;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::time::Instant;

impl App {
    pub fn open_find(&mut self, replace: bool) {
        let Some(dv) = self.active_doc() else { return };
        let p = dv.doc.sels().primary();
        let rope = dv.doc.rope();
        let mut opts = self.last_query.clone();
        if !p.is_empty() && rope.char_to_line(p.from()) == rope.char_to_line(p.to()) {
            opts.text = rope.slice(p.from()..p.to()).to_string();
        }
        let old_replace = match &self.overlay {
            Overlay::Find(fs) => fs.replace.clone(),
            _ => None,
        };
        self.overlay = Overlay::Find(FindState {
            query: TextField::selected(&opts.text),
            replace: replace.then(|| old_replace.unwrap_or_default()),
            focus_replace: false,
            opts,
            matches: Vec::new(),
            current: None,
            error: None,
            computed_for: None,
            reading_width: None,
        });
        // The bar belongs to the editor: opened from a tool window it takes the focus there.
        self.unfocus_tools();
        self.refresh_find(false);
    }

    /// Recomputes matches; with `jump`, selects the first match at/after the selection start.
    pub(crate) fn refresh_find(&mut self, jump: bool) {
        let active = self.active;
        let Overlay::Find(fs) = &mut self.overlay else { return };
        fs.opts.text = fs.query.text.clone();
        fs.matches.clear();
        fs.current = None;
        fs.error = None;
        self.last_query = fs.opts.clone();
        let Some(dv) = self.docs.get_mut(active) else { return };
        // A reading view is searched in what it shows, not in the Markdown source.
        let shown = dv.reading.as_ref().map(|r| r.search_text());
        match fs.opts.compile() {
            Ok(Some(re)) => {
                fs.matches = crate::hexview::byte_matches(dv, &fs.opts)
                    .unwrap_or_else(|| search::find_query(shown.as_ref().unwrap_or(dv.doc.rope()), &fs.opts, &re))
            }
            Ok(None) => {}
            Err(e) => fs.error = Some(e),
        }
        fs.computed_for = Some((active, dv.doc.version()));
        fs.reading_width = dv.reading.as_ref().map(|r| r.width());
        if let Some(r) = &mut dv.reading {
            if jump {
                fs.current = r.jump_to_match(&fs.matches);
            }
            return;
        }
        let p = dv.doc.sels().primary();
        let target = if jump {
            search::next_index(&fs.matches, p.from(), true)
        } else {
            fs.matches.iter().position(|m| m.0 == p.from() && m.1 == p.to())
        };
        if let Some(i) = target {
            fs.current = Some(i);
            if jump {
                let (a, b) = fs.matches[i];
                dv.doc.set_sels(Selections::single(Selection::new(a, b)));
                dv.view.follow = true;
            }
        }
    }

    /// The find overlay's matches belong to another document or version.
    pub(crate) fn find_is_stale(&self) -> bool {
        let Overlay::Find(fs) = &self.overlay else { return false };
        self.active_doc().is_some_and(|d| {
            fs.computed_for != Some((self.active, d.doc.version()))
                || fs.reading_width != d.reading.as_ref().map(|r| r.width())
        })
    }

    fn matches_now(&mut self) -> Vec<(usize, usize)> {
        if self.active_doc().is_none() {
            return Vec::new();
        }
        if self.find_is_stale() {
            self.refresh_find(false);
        }
        if let Overlay::Find(fs) = &self.overlay {
            return fs.matches.clone();
        }
        let dv = &self.docs[self.active];
        let shown = dv.reading.as_ref().map(|r| r.search_text());
        match self.last_query.compile() {
            Ok(Some(re)) => crate::hexview::byte_matches(dv, &self.last_query)
                .unwrap_or_else(|| search::find_query(shown.as_ref().unwrap_or(dv.doc.rope()), &self.last_query, &re)),
            _ => Vec::new(),
        }
    }

    pub fn find_step(&mut self, forward: bool) {
        let matches = self.matches_now();
        if self.reading_active() {
            return self.reading_find_step(&matches, forward);
        }
        let Some(sel) = self.active_doc().map(|d| d.doc.sels().primary()) else { return };
        // On from a selected hit; a hit right at a bare caret counts (Ctrl+Home, F3).
        let pos = if forward && !sel.is_empty() { sel.from() + 1 } else { sel.from() };
        let Some(i) = search::next_index(&matches, pos, forward) else {
            self.set_status("Keine Treffer");
            return;
        };
        let (a, b) = matches[i];
        let dv = &mut self.docs[self.active];
        dv.doc.set_sels(Selections::single(Selection::new(a, b)));
        dv.view.follow = true;
        if let Overlay::Find(fs) = &mut self.overlay {
            fs.current = Some(i);
        }
    }

    pub fn find_word_at_caret(&mut self, forward: bool) {
        let i = self.active;
        let Some(dv) = self.docs.get_mut(i) else { return };
        let p = dv.doc.sels().primary();
        let rope = dv.doc.rope();
        let (a, b) = if p.is_empty() { word_at(rope, p.head) } else { (p.from(), p.to()) };
        if a == b {
            return;
        }
        let text = rope.slice(a..b).to_string();
        dv.doc.set_sels(Selections::single(Selection::new(a, b)));
        self.last_query = Query { text, case_sensitive: true, whole_words: p.is_empty(), regex: false };
        if matches!(self.overlay, Overlay::Find(_)) {
            self.overlay = Overlay::None;
        }
        self.find_step(forward);
    }

    fn replace_current(&mut self) {
        let Overlay::Find(fs) = &self.overlay else { return };
        if fs.replace.is_none() {
            return;
        }
        let Ok(Some(re)) = fs.opts.compile() else { return };
        let repl = fs.replace.as_ref().map(|r| r.text.clone()).unwrap_or_default();
        let regex = fs.opts.regex;
        let Some(p) = self.active_doc().map(|d| d.doc.sels().primary()) else { return };
        if !fs.matches.iter().any(|m| m.0 == p.from() && m.1 == p.to()) {
            self.find_step(true);
            return;
        }
        let range = (p.from(), p.to());
        actions::edit_op(self, |d, _| search::replace_one(d, range, &re, &repl, regex));
        self.refresh_find(true);
    }

    fn replace_all(&mut self) {
        // Ctrl+F without a replace field: nothing to replace with (never "replace with nothing").
        let Overlay::Find(fs) = &self.overlay else { return };
        if fs.replace.is_none() {
            return;
        }
        let Ok(Some(re)) = fs.opts.compile() else { return };
        let repl = fs.replace.as_ref().map(|r| r.text.clone()).unwrap_or_default();
        let regex = fs.opts.regex;
        // Counted from the edit: the match list is capped, and a read-only file changes nothing.
        let before = self.active_doc().map(|d| d.doc.version());
        let mut n = 0;
        actions::edit_op(self, |d, _| {
            let e = search::replace_all(d, &re, &repl, regex)?;
            n = e.tx.changes().len();
            Some(e)
        });
        let changed = self.active_doc().map(|d| d.doc.version()) != before;
        self.refresh_find(false);
        if changed {
            self.set_status(format!("{n} Treffer ersetzt"));
        }
    }

    pub(crate) fn find_key(&mut self, k: &KeyEvent) -> bool {
        let shift = k.modifiers.contains(KeyModifiers::SHIFT);
        let Overlay::Find(fs) = &mut self.overlay else { return false };
        match k.code {
            KeyCode::Esc => {
                self.overlay = Overlay::None;
                return true;
            }
            KeyCode::Enter if fs.focus_replace => {
                self.replace_current();
                return true;
            }
            KeyCode::Enter => {
                self.find_step(!shift);
                return true;
            }
            KeyCode::Tab | KeyCode::BackTab => {
                if fs.replace.is_some() {
                    fs.focus_replace = !fs.focus_replace;
                }
                return true;
            }
            // Exactly Alt: Alt+Shift+letter is a fallback shortcut in legacy terminals (Spec 7.11).
            KeyCode::Char(c) if k.modifiers == KeyModifiers::ALT => {
                match c.to_ascii_lowercase() {
                    'c' => fs.opts.case_sensitive = !fs.opts.case_sensitive,
                    'o' | 'w' => fs.opts.whole_words = !fs.opts.whole_words,
                    'x' => fs.opts.regex = !fs.opts.regex,
                    'p' => {
                        self.replace_current();
                        return true;
                    }
                    'a' => {
                        self.replace_all();
                        return true;
                    }
                    _ => return false,
                }
                self.refresh_find(true);
                return true;
            }
            _ => {}
        }
        let Some(fk) = input::field_key(k) else {
            // Ctrl/Alt shortcuts: paste goes into the field, other document edits are blocked.
            let ids: Vec<String> = input::candidates(k)
                .into_iter()
                .flat_map(|ks| match self.keymap.lookup(None, ks) {
                    Lookup::Actions(v) => v,
                    _ => Vec::new(),
                })
                .collect();
            if ids.iter().any(|id| id == "$Paste" || id == "EditorPasteSimple") {
                let (text, _) = self.clipboard.get();
                self.paste_into_find(&text);
                return true;
            }
            return ids.iter().any(|id| actions::is_mutating(id));
        };
        let in_replace = fs.focus_replace;
        let field = if in_replace { fs.replace.get_or_insert_with(TextField::default) } else { &mut fs.query };
        if field.apply(fk) && !in_replace {
            self.refresh_find(true);
        }
        true
    }

    /// Inserts (the first line of) `text` into the focused find/replace field.
    pub(crate) fn paste_into_find(&mut self, text: &str) {
        let Overlay::Find(fs) = &mut self.overlay else { return };
        let in_replace = fs.focus_replace;
        let field = if in_replace { fs.replace.get_or_insert_with(TextField::default) } else { &mut fs.query };
        field.paste(text);
        if !in_replace {
            self.refresh_find(true);
        }
    }

    /// Inserts (the first line of) `text` into the text field of the open dialog; false without one.
    pub(crate) fn paste_into_dialog(&mut self, text: &str) -> bool {
        // An empty clipboard must not delete the field's selection.
        if text.is_empty() {
            return false;
        }
        match &mut self.overlay {
            Overlay::Goto(st) => {
                if st.field.paste(text) {
                    st.refilter();
                }
            }
            Overlay::Settings(st) => match &mut st.editing {
                Some((_, f)) => {
                    f.paste(text);
                }
                None => {
                    if st.filter.paste(text) {
                        st.selected = 0;
                    }
                }
            },
            Overlay::GotoLine(f) | Overlay::ManPage(f) => {
                f.paste(text);
            }
            Overlay::FileOp(st) => {
                st.field.paste(text);
            }
            #[cfg(feature = "debugger")]
            Overlay::Evaluate(f) => {
                f.paste(text);
            }
            #[cfg(feature = "git")]
            Overlay::Commit(c) => {
                c.message.paste(text);
            }
            #[cfg(feature = "run")]
            Overlay::RunConfig(f) => {
                f.fields[f.selected].paste(text);
            }
            #[cfg(feature = "lsp")]
            Overlay::Rename(st) => {
                st.field.paste(text);
            }
            #[cfg(feature = "lsp")]
            Overlay::Signature(st) => {
                if let Some(r) = st.rows.get_mut(st.selected) {
                    r.field.paste(text);
                }
            }
            _ => return false,
        }
        true
    }

    pub fn open_goto_line(&mut self) {
        if !self.docs.is_empty() {
            self.overlay = Overlay::GotoLine(TextField::default());
        }
    }

    pub(crate) fn goto_key(&mut self, k: &KeyEvent) -> bool {
        let Overlay::GotoLine(f) = &mut self.overlay else { return false };
        match k.code {
            KeyCode::Esc => self.overlay = Overlay::None,
            KeyCode::Enter => {
                let t = f.text.clone();
                self.overlay = Overlay::None;
                self.goto_line(&t);
            }
            _ => {
                if let Some(fk) = input::field_key(k) {
                    f.apply(fk);
                }
            }
        }
        true
    }

    /// `line[:column]`, both 1-based.
    pub fn goto_line(&mut self, text: &str) {
        let mut parts = text.trim().splitn(2, ':');
        let line = parts.next().and_then(|s| s.trim().parse::<usize>().ok()).filter(|l| *l >= 1);
        let col = parts.next().and_then(|s| s.trim().parse::<usize>().ok()).unwrap_or(1);
        // A hex view also takes a byte offset (`0x1f0`).
        let offset = self.active_doc().and_then(|d| crate::hexview::offset_pos(d, text));
        let Some(line) = line.or(offset.map(|_| 1)) else {
            self.set_error(format!("Ungültige Zeile: {text}"));
            return;
        };
        let tab = self.settings.tab_width;
        let here = self.current_place();
        let i = self.active;
        let Some(dv) = self.docs.get_mut(i) else { return };
        // The reading view: its own lines, as the status bar counts them.
        if let Some(r) = dv.reading.as_mut() {
            return r.move_to(line - 1, false);
        }
        let rope = dv.doc.rope();
        let pos =
            offset.unwrap_or_else(|| pos_at_col(rope, (line - 1).min(last_line(rope)), col.saturating_sub(1), tab));
        dv.doc.set_sels(Selections::caret(pos));
        dv.view.follow = true;
        if let Some(here) = here.filter(|h| h.1 != pos) {
            self.push_back(here);
            self.forward.clear();
        }
    }

    pub(crate) fn recovery_key(&mut self, k: &KeyEvent) -> bool {
        let Overlay::Recovery(st) = &mut self.overlay else { return false };
        // A shortcut (Ctrl+D: duplicate line) must never throw the text away.
        let plain = (k.modifiers & !KeyModifiers::SHIFT).is_empty();
        match k.code {
            KeyCode::Up | KeyCode::Down => {
                let last = st.items.len().saturating_sub(1);
                st.selected =
                    if k.code == KeyCode::Up { st.selected.saturating_sub(1) } else { (st.selected + 1).min(last) };
                st.diff = diff_lines(&st.disk[st.selected], &st.items[st.selected].text);
            }
            KeyCode::Enter => self.resolve_recovery(true),
            KeyCode::Char('a' | 'A') if plain => {
                while matches!(self.overlay, Overlay::Recovery(_)) {
                    self.resolve_recovery(true);
                }
            }
            KeyCode::Delete | KeyCode::Char('d' | 'D') if plain => self.resolve_recovery(false),
            KeyCode::Esc => self.overlay = Overlay::None,
            _ => {}
        }
        true
    }

    pub(crate) fn history_key(&mut self, k: &KeyEvent) -> bool {
        let Overlay::History(mut st) = std::mem::replace(&mut self.overlay, Overlay::None) else { return false };
        match k.code {
            KeyCode::Up | KeyCode::Down => {
                let last = st.entries.len() - 1;
                st.selected =
                    if k.code == KeyCode::Up { st.selected.saturating_sub(1) } else { (st.selected + 1).min(last) };
                self.load_history_entry(&mut st);
                self.overlay = Overlay::History(st);
            }
            KeyCode::Enter => {
                let Some(snapshot) = st.snapshot else {
                    self.set_error("Diese Version ist beschädigt und lässt sich nicht lesen");
                    return true;
                };
                let Some(dv) = self.docs.get_mut(st.doc) else { return true };
                dv.end_sessions();
                match dv.doc.replace_all(&snapshot) {
                    Ok(()) => {
                        dv.last_edit = Some(Instant::now());
                        dv.view.follow = true;
                        self.set_status("Version aus der Local History wiederhergestellt");
                    }
                    Err(r) => self.set_error(format!("Schreibgeschützt: {}", r.0)),
                }
            }
            KeyCode::Esc => {}
            _ => self.overlay = Overlay::History(st),
        }
        true
    }
}
