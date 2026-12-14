//! Keyboard and mouse handling.

use crate::actions;
use crate::app::App;
use crate::goto::GotoTab;
use crate::health::Part;
use crate::overlay::Overlay;
use myde_core::text::{last_line, line_start, word_at};
use myde_core::textsel::TextSel;
use myde_core::{Rope, Selection, Selections, edit};
use myde_keymap::Lookup;
use myde_tui::input;
use ratatui::crossterm::event::{
    Event, KeyCode, KeyEvent, KeyEventKind, KeyEventState, KeyModifiers, ModifierKeyCode, MouseButton, MouseEvent,
    MouseEventKind,
};
use ratatui::layout::{Position, Rect};
use std::time::{Duration, Instant};

const DOUBLE_SHIFT: Duration = Duration::from_millis(300);

/// Lock, print and media keys (kitty reports them too): no action in an editor.
fn inert(code: KeyCode) -> bool {
    matches!(
        code,
        KeyCode::CapsLock
            | KeyCode::NumLock
            | KeyCode::ScrollLock
            | KeyCode::PrintScreen
            | KeyCode::Pause
            | KeyCode::Media(_)
    )
}

/// With all keys as escape codes kitty sends the unshifted letter plus the Caps Lock state:
/// typed letters get their case swapped; shortcuts (Ctrl/Alt) stay as they are.
fn with_caps_lock(mut k: KeyEvent) -> KeyEvent {
    let typing = (k.modifiers & !KeyModifiers::SHIFT).is_empty();
    if let KeyCode::Char(c) = k.code {
        if typing && k.state.contains(KeyEventState::CAPS_LOCK) && c.is_alphabetic() {
            let swapped: Vec<char> =
                if c.is_lowercase() { c.to_uppercase().collect() } else { c.to_lowercase().collect() };
            if let [s] = swapped[..] {
                k.code = KeyCode::Char(s);
            }
        }
    }
    k
}

/// The line at `pos` with its line break.
fn line_at(rope: &Rope, pos: usize) -> (usize, usize) {
    let l = rope.char_to_line(pos);
    let end = if l < last_line(rope) { line_start(rope, l + 1) } else { rope.len_chars() };
    (line_start(rope, l), end)
}

/// The list entry drawn at `x`, `y`; `rows` is the area of the rows and the first one's index.
fn row_at(rows: Option<(Rect, usize)>, x: u16, y: u16) -> Option<usize> {
    let (area, first) = rows?;
    area.contains(Position::new(x, y)).then(|| first + (y - area.y) as usize)
}

impl App {
    pub fn handle_event(&mut self, ev: Event) {
        // The emergency screen tries a real frame again after each event (crate::health).
        self.health.poked = true;
        match ev {
            // kitty reports lone modifier keys: they never type, close dialogs or clear the status.
            Event::Key(k) if matches!(k.code, KeyCode::Modifier(_)) => self.modifier_key(k),
            Event::Key(k) if inert(k.code) => {}
            Event::Key(k) if k.kind != KeyEventKind::Release => {
                self.last_shift = None;
                self.handle_key(self.legacy_key(with_caps_lock(k)))
            }
            Event::Mouse(m) => self.handle_mouse(m),
            // GNOME Terminal and xterm send pasted line breaks as CR.
            Event::Paste(text) if text.contains('\r') => {
                self.handle_event(Event::Paste(text.replace("\r\n", "\n").replace('\r', "\n")))
            }
            Event::Paste(text) if self.vim_cmdline().is_some() && !self.tool_focused() => {
                self.vim_paste(&text);
            }
            // Like keys: a focused tool window takes it, also below the find bar.
            Event::Paste(text) => match self.overlay {
                #[cfg(feature = "terminal")]
                Overlay::None | Overlay::Find(_) if self.terminal_focused() => {
                    self.isolate(Part::Terminal, |a| {
                        if let Some(c) = &mut a.term.console {
                            c.paste(&text)
                        }
                    });
                }
                #[cfg(feature = "run")]
                Overlay::None | Overlay::Find(_) if self.run_focused() => {
                    self.isolate(Part::Run, |a| {
                        if a.run.phase == crate::run::Phase::Running {
                            a.run.console.paste(&text)
                        }
                    });
                }
                #[cfg(feature = "debugger")]
                Overlay::None | Overlay::Find(_) if self.debug_focused() => {
                    self.isolate(Part::Debugger, |a| a.debug_paste(&text));
                }
                Overlay::None | Overlay::Find(_) if self.tool_focused() => {}
                // Every caret gets the text: capped like Ctrl+V (`actions::too_much`).
                Overlay::None if self.paste_too_big(&text) => self.set_error(actions::TOO_MUCH),
                Overlay::None if self.completion.is_some() || self.signature.is_some() => {
                    self.completion = None;
                    self.signature = None;
                    self.vim_record_paste(&text);
                    actions::edit_op(self, |d, _| Some(edit::insert_text(d, &text)));
                }
                Overlay::None => {
                    self.vim_record_paste(&text);
                    actions::edit_op(self, |d, _| Some(edit::insert_text(d, &text)));
                }
                Overlay::Find(_) => self.paste_into_find(&text),
                #[cfg(feature = "find-in-path")]
                Overlay::FindPath(_) => self.paste_into_find_path(&text),
                // Other dialogs ignore pasted text so it never lands in a hidden buffer.
                _ => {
                    self.paste_into_dialog(&text);
                }
            },
            Event::FocusLost => {
                self.save_all();
            }
            _ => {}
        }
    }

    /// Two Shift presses within 300 ms with no other key between: Search Everywhere.
    fn modifier_key(&mut self, k: KeyEvent) {
        if k.kind != KeyEventKind::Press {
            return;
        }
        // `<action id="SearchEverywhere"/>` in keymap.xml takes double Shift away too.
        if !matches!(k.code, KeyCode::Modifier(ModifierKeyCode::LeftShift | ModifierKeyCode::RightShift))
            || self.keymap.cleared_by_user("SearchEverywhere")
        {
            self.last_shift = None;
            return;
        }
        let now = Instant::now();
        match self.last_shift.take() {
            Some(t) if now.duration_since(t) <= DOUBLE_SHIFT && matches!(self.overlay, Overlay::None) => {
                self.open_goto(GotoTab::All)
            }
            _ => self.last_shift = Some(now),
        }
    }

    pub fn handle_key(&mut self, k: KeyEvent) {
        self.status = None;
        self.hint_read = true;
        // The emergency screen promises saving and quitting; it draws no dialog that could take
        // these keys first (crate::health).
        if self.health.emergency() {
            if let Some(id) = self.key_actions(&k).into_iter().find(|id| id == "SaveAll" || id == "Exit") {
                actions::dispatch(self, &id);
                return;
            }
        }
        #[cfg(feature = "lsp")]
        if self.rename_wait_key(k) {
            return;
        }
        if self.overlay_key(&k) {
            return;
        }
        // Keys of a focused tool window: a panic there belongs to its component (crate::health).
        #[cfg(feature = "terminal")]
        if self.isolate_input(Part::Terminal, |a| a.term_key(&k)) {
            return;
        }
        #[cfg(feature = "run")]
        if self.isolate_input(Part::Run, |a| a.run_key(&k)) {
            return;
        }
        #[cfg(feature = "debugger")]
        if self.isolate_input(Part::Debugger, |a| a.debug_key(&k)) {
            return;
        }
        if self.isolate_input(Part::Tree, |a| a.tree_key(&k)) {
            return;
        }
        #[cfg(feature = "notes")]
        if self.isolate_input(Part::Notes, |a| a.notes_key(&k)) {
            return;
        }
        if self.problems_key(&k) {
            return;
        }
        if self.vim_key(&k) {
            return;
        }
        let pending = self.pending.take();
        for ks in input::candidates(&k) {
            match self.keymap.lookup(pending, ks) {
                Lookup::Actions(ids) => {
                    if ids.iter().any(|id| actions::dispatch_popup(self, id)) {
                        return;
                    }
                    for id in &ids {
                        if actions::dispatch(self, id) {
                            match id.as_str() {
                                "EditorBackSpace" => self.refilter_completion(),
                                "CodeCompletion" | "SmartTypeCompletion" | "ParameterInfo" | "InsertLiveTemplate" => {}
                                _ => self.completion = None,
                            }
                            return;
                        }
                    }
                    if let Some(msg) = ids.iter().find_map(|id| self.action_off_message(id)) {
                        self.set_status(msg);
                        return;
                    }
                }
                Lookup::Prefix => {
                    self.pending = Some(ks);
                    self.set_status(format!("{}, …", ks.label()));
                    return;
                }
                Lookup::None => {}
            }
        }
        if pending.is_some() {
            return;
        }
        if let Some(c) = input::typed_char(&k) {
            actions::type_char(self, c);
        }
    }

    fn overlay_key(&mut self, k: &KeyEvent) -> bool {
        // Find bar and Find in Path paste themselves.
        if !matches!(self.overlay, Overlay::None | Overlay::Find(_))
            && self.key_actions(k).iter().any(|id| id == "$Paste" || id == "EditorPasteSimple")
        {
            let (text, _) = self.clipboard.get();
            if self.paste_into_dialog(&text) {
                return true;
            }
        }
        match self.overlay {
            Overlay::None => false,
            // The find bar is no dialog: a focused tool window keeps the keys while it is open.
            Overlay::Find(_) if self.tool_focused() => false,
            Overlay::Find(_) => self.find_key(k),
            Overlay::GotoLine(_) => self.goto_key(k),
            #[cfg(feature = "debugger")]
            Overlay::Evaluate(_) => self.evaluate_key(k),
            #[cfg(feature = "git")]
            Overlay::Commit(_) => self.commit_key(k),
            Overlay::Diff(_) => self.diff_key(k),
            Overlay::Recovery(_) => self.recovery_key(k),
            Overlay::History(_) => self.history_key(k),
            Overlay::Doc(_) => self.doc_key(k),
            Overlay::ManPage(_) => self.man_prompt_key(k),
            Overlay::Pick(_) => self.pick_key(k),
            #[cfg(feature = "lsp")]
            Overlay::Rename(_) => self.rename_key(k),
            #[cfg(feature = "lsp")]
            Overlay::Signature(_) => self.signature_key(k),
            #[cfg(feature = "run")]
            Overlay::RunConfig(_) => self.run_config_key(k),
            Overlay::Settings(_) => self.settings_key(k),
            Overlay::Goto(_) => self.goto_popup_key(k),
            Overlay::Mnemonic => self.mnemonic_key(k),
            Overlay::FileOp(_) => self.fileop_key(k),
            Overlay::Confirm(_) => self.confirm_key(k),
            #[cfg(feature = "find-in-path")]
            Overlay::FindPath(_) => self.find_path_key(k),
            Overlay::ExternalChange(i) => {
                // Only the plain letters answer: a shortcut must never reload and drop edits.
                let plain = (k.modifiers & !KeyModifiers::SHIFT).is_empty();
                match k.code {
                    KeyCode::Char('r' | 'R') if plain => {
                        self.overlay = Overlay::None;
                        self.reload(i);
                    }
                    KeyCode::Char('k' | 'K') if plain => {
                        self.overlay = Overlay::None;
                        self.keep_mine(i);
                    }
                    KeyCode::Esc => {
                        // Defer: no autosave for this file until the user decides (Ctrl+S asks again).
                        self.overlay = Overlay::None;
                        self.set_status("Konflikt offen: Datei wird nicht gespeichert, Ctrl+S entscheidet");
                    }
                    _ => {}
                }
                true
            }
            Overlay::Message(ref m) => {
                if self.key_actions(k).iter().any(|id| id == "$Copy") {
                    let text = m.clone();
                    self.copy_text(text, "Meldung");
                    return true;
                }
                // Only quitting again right away confirms a quit warning: any other key disarms it.
                // The Vim `:` line decides when its command runs (`:qa!` confirms).
                if !self.key_actions(k).iter().any(|id| id == "Exit") && !self.vim_opens_ex(k) {
                    self.quit_armed = false;
                }
                self.overlay = Overlay::None;
                matches!(k.code, KeyCode::Esc | KeyCode::Enter)
            }
        }
    }

    fn doc_key(&mut self, k: &KeyEvent) -> bool {
        let ids = self.key_actions(k);
        // Ctrl+C copies the marked part (else everything) and leaves the popup open.
        if ids.iter().any(|id| id == "$Copy") {
            if let Overlay::Doc(d) = &self.overlay {
                let (text, what) = match d.sel.filter(|s| !s.is_empty(&d.lines)) {
                    Some(s) => (s.text(&d.lines), "Markierung".to_string()),
                    None => (d.lines.join("\n"), format!("„{}“", d.title)),
                };
                self.copy_text(text, &what);
                return true;
            }
        }
        let rows = self.layout.doc_text.map_or(15, |r| usize::from(r.height).max(1));
        let Overlay::Doc(d) = &mut self.overlay else { return false };
        let max = d.lines.len().saturating_sub(1);
        if ids.iter().any(|id| id == "$SelectAll") {
            d.sel = Some(TextSel::all(&d.lines));
            return true;
        }
        // Shift+arrows mark from the first visible line on (or extend the marked part).
        let marks = matches!(
            k.code,
            KeyCode::Left
                | KeyCode::Right
                | KeyCode::Up
                | KeyCode::Down
                | KeyCode::PageUp
                | KeyCode::PageDown
                | KeyCode::Home
                | KeyCode::End
        );
        if k.modifiers.contains(KeyModifiers::SHIFT) && marks {
            let start = (d.scroll.min(max), 0);
            let s = d.sel.get_or_insert(TextSel::caret(start));
            let line_len = |l: usize| d.lines.get(l).map_or(0, |t| t.chars().count());
            match k.code {
                KeyCode::Left => s.step_char(&d.lines, false),
                KeyCode::Right => s.step_char(&d.lines, true),
                KeyCode::Up => s.step_line(&d.lines, -1),
                KeyCode::Down => s.step_line(&d.lines, 1),
                KeyCode::PageUp => s.step_line(&d.lines, -15),
                KeyCode::PageDown => s.step_line(&d.lines, 15),
                KeyCode::Home => s.head.1 = 0,
                KeyCode::End => s.head.1 = line_len(s.head.0),
                _ => return true,
            }
            let head = s.head.0;
            if head < d.scroll {
                d.scroll = head;
            } else if head >= d.scroll + rows {
                d.scroll = head + 1 - rows;
            }
            return true;
        }
        match k.code {
            KeyCode::Esc if d.sel.is_some() => d.sel = None,
            KeyCode::Up => d.scroll = d.scroll.saturating_sub(1),
            KeyCode::Down => d.scroll = (d.scroll + 1).min(max),
            KeyCode::PageUp => d.scroll = d.scroll.saturating_sub(15),
            KeyCode::PageDown => d.scroll = (d.scroll + 15).min(max),
            KeyCode::Home => d.scroll = 0,
            KeyCode::End => d.scroll = max,
            KeyCode::Esc | KeyCode::Enter => self.overlay = Overlay::None,
            KeyCode::Char('q') if k.modifiers.contains(KeyModifiers::CONTROL) => self.overlay = Overlay::None,
            _ => {
                self.overlay = Overlay::None;
                return false;
            }
        }
        true
    }

    /// Number of clicks at (x, y) in a row: 1, 2 (word), 3.
    fn count_clicks(&mut self, x: u16, y: u16) -> u8 {
        let now = Instant::now();
        self.mouse.clicks = match self.mouse.last_click {
            Some((t, lx, ly)) if now.duration_since(t) < Duration::from_millis(400) && (lx, ly) == (x, y) => {
                self.mouse.clicks % 3 + 1
            }
            _ => 1,
        };
        self.mouse.last_click = Some((now, x, y));
        self.mouse.clicks
    }

    /// Mouse in the doc popup: press and drag mark text, a double click a word, the wheel scrolls
    /// (handled before). Clicks outside are ignored like in every dialog.
    fn doc_mouse(&mut self, kind: MouseEventKind, x: u16, y: u16) {
        let Some(text) = self.layout.doc_text else { return };
        let pressed = matches!(kind, MouseEventKind::Down(MouseButton::Left));
        let dragged = matches!(kind, MouseEventKind::Drag(MouseButton::Left)) && self.mouse.doc_drag;
        if !(pressed && text.contains(Position::new(x, y))) && !dragged {
            return;
        }
        let clicks = if pressed { self.count_clicks(x, y) } else { 1 };
        let Overlay::Doc(d) = &mut self.overlay else { return };
        if d.lines.is_empty() {
            return;
        }
        // Dragging above or below the text scrolls.
        if dragged && y < text.y {
            d.scroll = d.scroll.saturating_sub(1);
        } else if dragged && y >= text.bottom() {
            d.scroll = (d.scroll + 1).min(d.lines.len() - 1);
        }
        let row = y.clamp(text.y, text.bottom().saturating_sub(1)) - text.y;
        let line = (d.scroll + usize::from(row)).min(d.lines.len() - 1);
        let col = myde_tui::popups::doc_col_at(&d.lines[line], usize::from(x.saturating_sub(text.x)));
        if pressed {
            self.mouse.doc_drag = true;
            d.sel = Some(match clicks {
                2 => {
                    let (a, b) = myde_core::textsel::word_at(&d.lines[line], col);
                    TextSel { anchor: (line, a), head: (line, b) }
                }
                3 => TextSel { anchor: (line, 0), head: (line, d.lines[line].chars().count()) },
                _ => TextSel::caret((line, col)),
            });
        } else if let Some(s) = &mut d.sel {
            s.head = (line, col);
        }
    }

    fn handle_mouse(&mut self, m: MouseEvent) {
        // The completion popup lies over the text: a click takes the entry instead of moving the caret.
        if let (MouseEventKind::Down(MouseButton::Left), Some(i)) =
            (m.kind, row_at(self.layout.lookup_rows, m.column, m.row))
        {
            if let Some(c) = self.completion.as_mut().filter(|c| i < c.shown.len()) {
                c.selected = i;
                self.accept_completion(false);
                return;
            }
        }
        // The picture window lies over code and notes: a click or drag on it stops there.
        if matches!(m.kind, MouseEventKind::Down(_) | MouseEventKind::Drag(_))
            && matches!(self.overlay, Overlay::None | Overlay::Find(_))
            && self.layout.preview.contains(Position::new(m.column, m.row))
        {
            return;
        }
        if matches!(m.kind, MouseEventKind::Down(_)) {
            // A click moves the caret without an action: popups and template fields would refer to the old place.
            self.completion = None;
            self.signature = None;
            self.vim_click();
            if let Some(dv) = self.docs.get_mut(self.active) {
                dv.template = None;
            }
        }
        let (x, y) = (m.column, m.row);
        if matches!(m.kind, MouseEventKind::ScrollDown | MouseEventKind::ScrollUp) {
            return self.wheel(m.kind == MouseEventKind::ScrollDown, x, y);
        }
        if self.side_border_mouse(m.kind, x, y) {
            return;
        }
        // Wherever the button is released (tree, console, popup): a drag ends.
        if let MouseEventKind::Up(_) = m.kind {
            self.mouse.drag_anchor = None;
            self.reading_release();
            self.mouse.doc_drag = false;
            #[cfg(feature = "run")]
            self.isolate(Part::Run, App::run_release);
            #[cfg(feature = "terminal")]
            self.isolate(Part::Terminal, App::term_release);
            return;
        }
        if matches!(self.overlay, Overlay::Doc(_)) {
            return self.doc_mouse(m.kind, x, y);
        }
        #[cfg(feature = "run")]
        if let MouseEventKind::Drag(MouseButton::Left) = m.kind {
            if self.isolate_input(Part::Run, |a| a.run_drag(x, y)) {
                return;
            }
        }
        #[cfg(feature = "terminal")]
        if let MouseEventKind::Drag(MouseButton::Left) = m.kind {
            if self.isolate_input(Part::Terminal, |a| a.term_drag(x, y)) {
                return;
            }
        }
        if let MouseEventKind::Down(MouseButton::Left) = m.kind {
            if matches!(self.overlay, Overlay::None | Overlay::Find(_)) {
                self.focus_pane_at(x, y);
            }
        }
        let ed = self.layout.editor;
        let text_x = ed.x + self.layout.gutter;
        if matches!(self.overlay, Overlay::Goto(_)) {
            // The popup is modal: a click on a hit opens it, everything else is ignored.
            if let (MouseEventKind::Down(MouseButton::Left), Some((rows, first))) = (m.kind, self.layout.goto_rows) {
                if rows.contains(Position::new(m.column, m.row)) {
                    self.goto_click(first + (m.row - rows.y) as usize);
                }
            }
            return;
        }
        if matches!(self.overlay, Overlay::Pick(_)) {
            if let (MouseEventKind::Down(MouseButton::Left), Some(i)) = (m.kind, row_at(self.layout.pick_rows, x, y)) {
                if let Overlay::Pick(p) = &mut self.overlay {
                    if i < p.rows.len() {
                        p.selected = i;
                        self.overlay_key(&KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
                    }
                }
            }
            return;
        }
        #[cfg(feature = "find-in-path")]
        if matches!(self.overlay, Overlay::FindPath(_)) {
            if let (MouseEventKind::Down(MouseButton::Left), Some((rows, first))) = (m.kind, self.layout.find_rows) {
                if rows.contains(Position::new(x, y)) {
                    let i = first + (y - rows.y) as usize;
                    let now = Instant::now();
                    let double = self
                        .mouse
                        .last_find_click
                        .is_some_and(|(t, j)| j == i && now.duration_since(t) <= Duration::from_millis(400));
                    self.mouse.last_find_click = Some((now, i));
                    self.isolate(Part::FindInPath, |a| a.find_path_click(i, double));
                }
            }
            return;
        }
        let modal = !matches!(self.overlay, Overlay::None | Overlay::Find(_));
        if !modal && self.tree.open && self.layout.tree.contains(Position::new(x, y)) {
            if let MouseEventKind::Down(MouseButton::Left) = m.kind {
                self.isolate(Part::Tree, |a| a.tree_click(x, y));
            }
            return;
        }
        #[cfg(feature = "notes")]
        if !modal && self.notes.open && self.layout.notes.contains(Position::new(x, y)) {
            if let MouseEventKind::Down(MouseButton::Left) = m.kind {
                self.isolate(Part::Notes, |a| a.notes_click(x, y));
            }
            return;
        }
        if !modal && self.layout.console.contains(Position::new(x, y)) {
            if let MouseEventKind::Down(MouseButton::Left) = m.kind {
                let clicks = self.count_clicks(x, y);
                self.console_click(x, y, clicks);
            }
            return;
        }
        match m.kind {
            MouseEventKind::Down(MouseButton::Left) if !modal => {
                if self.layout.tabs.height > 0 && y == self.layout.tabs.y {
                    if let Some(&(_, _, i)) = self.layout.tab_hits.iter().find(|h| x >= h.0 && x < h.1) {
                        self.activate(i);
                    }
                    return;
                }
                if !ed.contains(Position::new(x, y)) {
                    return;
                }
                // Annotations left of the line numbers show their commit (Spec 11.5).
                if x < ed.x + self.annotation_width() && !self.reading_active() {
                    if let Some(line) = self.gutter_line((y - ed.y) as usize) {
                        self.annotation_click(line);
                    }
                    return;
                }
                // The gutter: a click sets or clears a breakpoint (Spec 11.4).
                if x < text_x {
                    if self.action_on("ToggleLineBreakpoint") && !self.reading_active() {
                        self.gutter_click((y - ed.y) as usize);
                    }
                    return;
                }
                if let Some(p) = &mut self.problems {
                    p.focused = false;
                }
                self.tree.focused = false;
                self.notes.focused = false;
                self.term.focused = false;
                self.run.focused = false;
                self.debug.focused = false;
                let now = Instant::now();
                self.mouse.clicks = match self.mouse.last_click {
                    Some((t, lx, ly)) if now.duration_since(t) < Duration::from_millis(400) && (lx, ly) == (x, y) => {
                        self.mouse.clicks % 3 + 1
                    }
                    _ => 1,
                };
                self.mouse.last_click = Some((now, x, y));
                if self.reading_active() {
                    return self.reading_press((y - ed.y) as usize);
                }
                let clicks = self.mouse.clicks;
                if clicks == 1 && m.modifiers.is_empty() && self.fold_click((x - text_x) as usize, (y - ed.y) as usize)
                {
                    return;
                }
                let tab = self.settings.tab_width;
                let i = self.active;
                let Some(dv) = self.docs.get_mut(i) else { return };
                let rope = dv.doc.rope();
                let pos = dv.view.pos_at(rope, (x - text_x) as usize, (y - ed.y) as usize, tab);
                if m.modifiers.contains(KeyModifiers::CONTROL) {
                    dv.doc.set_sels(Selections::caret(pos));
                    self.mouse.drag_anchor = None;
                    #[cfg(feature = "lsp")]
                    if self.action_on("GotoDeclaration") && crate::hexview::refuses(self, "GotoDeclaration").is_none() {
                        self.goto_declaration();
                    }
                    return;
                }
                let cur = dv.doc.sels().clone();
                let new = if m.modifiers.contains(KeyModifiers::ALT) {
                    match cur.ranges().iter().position(|s| s.is_empty() && s.head == pos) {
                        Some(idx) => cur.without(idx).unwrap_or(cur),
                        None => cur.with_added(Selection::caret(pos)),
                    }
                } else if m.modifiers.contains(KeyModifiers::SHIFT) {
                    Selections::single(Selection::new(cur.primary().anchor, pos))
                } else {
                    match clicks {
                        2 => {
                            let (a, b) = word_at(rope, pos);
                            Selections::single(Selection::new(a, b))
                        }
                        3 => {
                            let (a, b) = line_at(rope, pos);
                            Selections::single(Selection::new(a, b))
                        }
                        _ => Selections::caret(pos),
                    }
                };
                self.mouse.drag_anchor = (!m.modifiers.contains(KeyModifiers::ALT)).then(|| new.primary().anchor);
                self.mouse.drag_unit =
                    (clicks > 1 && m.modifiers.is_empty()).then(|| (new.primary().from(), new.primary().to()));
                dv.doc.set_sels(new);
                dv.expand_stack.clear();
            }
            MouseEventKind::Drag(MouseButton::Left) if self.reading_active() => {
                let row = y.min(ed.bottom().saturating_sub(1)).max(ed.y).saturating_sub(ed.y);
                self.reading_drag(row as usize);
            }
            MouseEventKind::Drag(MouseButton::Left) => {
                let Some(anchor) = self.mouse.drag_anchor else { return };
                let tab = self.settings.tab_width;
                let i = self.active;
                let Some(dv) = self.docs.get_mut(i) else { return };
                let cx = x.saturating_sub(text_x) as usize;
                let cy = y.min(ed.bottom().saturating_sub(1)).max(ed.y).saturating_sub(ed.y) as usize;
                let pos = dv.view.pos_at(dv.doc.rope(), cx, cy, tab);
                let sel = match self.mouse.drag_unit {
                    Some((from, to)) => {
                        let rope = dv.doc.rope();
                        let (a, b) = if self.mouse.clicks == 2 { word_at(rope, pos) } else { line_at(rope, pos) };
                        if pos < from { Selection::new(to, a.min(from)) } else { Selection::new(from, b.max(to)) }
                    }
                    None => Selection::new(anchor, pos),
                };
                dv.doc.set_sels(Selections::single(sel));
                dv.view.follow = true;
            }
            _ => {}
        }
    }
}

impl App {
    /// A terminal paste of `text` at every caret would exceed the paste limit of Ctrl+V.
    fn paste_too_big(&self, text: &str) -> bool {
        let carets = self.active_doc().map_or(1, |d| d.doc.sels().len());
        text.chars().count().saturating_mul(carets) > actions::MAX_TEXT
    }

    /// The line shown in screen row `row` of the active tab; `None` below the text.
    pub(crate) fn gutter_line(&self, row: usize) -> Option<usize> {
        let dv = self.active_doc()?;
        dv.view.line_at_row(dv.doc.rope(), row)
    }

    /// Selection and length of the open popup list (the wheel moves it like ↑/↓).
    pub(crate) fn popup_list(&self) -> Option<(usize, usize)> {
        match &self.overlay {
            Overlay::Goto(st) => Some((st.selected, st.shown.len())),
            Overlay::Pick(p) => Some((p.selected, p.rows.len())),
            Overlay::Recovery(r) => Some((r.selected, r.items.len())),
            Overlay::History(h) => Some((h.selected, h.entries.len())),
            Overlay::Settings(st) if st.editing.is_none() => Some((st.selected, st.rows())),
            #[cfg(feature = "git")]
            Overlay::Commit(c) => Some((c.selected, c.files.len())),
            #[cfg(feature = "find-in-path")]
            Overlay::FindPath(st) => Some((st.selected, st.hits.len())),
            _ => None,
        }
    }

    /// Mouse wheel: an open popup takes it like ↑/↓ and stops at the ends; Quick-Doc scrolls
    /// 3 lines; other dialogs swallow it. Without popup it acts on the area under the pointer.
    fn wheel(&mut self, down: bool, x: u16, y: u16) {
        let step = |sel: usize, n: usize| if down { sel + 1 < n } else { sel > 0 };
        let arrow = KeyEvent::new(if down { KeyCode::Down } else { KeyCode::Up }, KeyModifiers::NONE);
        match &self.overlay {
            Overlay::None | Overlay::Find(_) => {}
            Overlay::Doc(_) => {
                for _ in 0..3 {
                    self.doc_key(&arrow);
                }
                return;
            }
            _ => {
                if let Some((sel, n)) = self.popup_list() {
                    if step(sel, n) {
                        self.overlay_key(&arrow);
                    }
                }
                return;
            }
        }
        if let Some(c) = &self.completion {
            if !c.shown.is_empty() {
                if step(c.selected, c.shown.len()) {
                    actions::dispatch_popup(self, if down { "EditorDown" } else { "EditorUp" });
                }
                return;
            }
        }
        let pos = Position::new(x, y);
        if self.tree.open && self.layout.tree.contains(pos) {
            return self.tree_wheel(down);
        }
        #[cfg(feature = "notes")]
        if self.notes.open && self.layout.notes.contains(pos) {
            return self.notes_wheel(down);
        }
        if self.layout.console.contains(pos) {
            #[cfg(feature = "terminal")]
            if let Some(c) = self.term.console.as_mut().filter(|_| self.term.open) {
                return c.wheel(down);
            }
            #[cfg(feature = "debugger")]
            if self.debug.open {
                return self.debug_wheel(down, x);
            }
            #[cfg(feature = "run")]
            if self.run.open {
                self.run.console.wheel(down);
            }
            return;
        }
        if self.layout.problems.contains(pos) {
            let n = self.problem_list().len();
            if let Some(p) = &mut self.problems {
                if step(p.selected, n) {
                    p.selected = if down { p.selected + 1 } else { p.selected - 1 };
                }
            }
            return;
        }
        // The pane under the pointer scrolls; the focus stays.
        let over = |p: &crate::app::Pane| p.body.contains(pos) || p.tabs.contains(pos);
        let i = if over(&self.layout.side) {
            self.shown_in(true)
        } else if over(&self.layout.code) {
            self.shown_in(false)
        } else {
            Some(self.active)
        };
        if let Some(dv) = i.and_then(|i| self.docs.get_mut(i)) {
            match &mut dv.reading {
                Some(r) => r.scroll(if down { 3 } else { -3 }),
                None => dv.view.scroll(if down { 3 } else { -3 }, dv.doc.rope()),
            }
        }
    }
}
