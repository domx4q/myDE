//! The terminal tool window (Alt+F12): a shell on a pseudo terminal that gets every key except
//! tool-window keys.

use crate::app::App;
use crate::bottom::console_text;
use myde_core::textsel::{self, TextSel};
use myde_term::console::Console;
use myde_term::proc::{Proc, Spec};
use myde_tui::termkeys;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::time::Instant;

/// Tool-window keys that leave the terminal to myDE; every other key goes to the shell.
const TERM_GLOBAL: &[&str] = &[
    "ActivateTerminalToolWindow",
    "ActivateProjectToolWindow",
    "ActivateBookmarksToolWindow",
    "ActivateFindToolWindow",
    "ActivateRunToolWindow",
    "ActivateDebugToolWindow",
    "ActivateProblemsViewToolWindow",
    "HideActiveWindow",
];

#[derive(Default)]
pub struct TermState {
    pub console: Option<Console>,
    pub open: bool,
    pub focused: bool,
    /// Marked text (absolute rows, screen columns): mouse drag, double or triple click;
    /// Ctrl+Shift+C copies it, else the whole terminal.
    pub sel: Option<TextSel>,
    /// Where the mouse went down in the console (absolute row, column).
    pub press: Option<(usize, usize)>,
}

impl App {
    pub fn terminal_focused(&self) -> bool {
        self.term.open && self.term.focused
    }

    /// `ActivateTerminalToolWindow` (Alt+F12): open + focus, focus, or hide when focused. The
    /// shell starts on first use and keeps running while hidden.
    pub fn toggle_terminal(&mut self) {
        if self.terminal_focused() {
            self.term.open = false;
            self.term.focused = false;
            return;
        }
        self.save_all();
        if self.term.console.is_none() {
            let shell = if self.config.terminal.shell.is_empty() {
                vec![std::env::var("SHELL").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "/bin/sh".into())]
            } else {
                self.config.terminal.shell.clone()
            };
            let (rows, cols) = self.console_size();
            let spec = Spec { argv: &shell, cwd: &self.root, env: &[], env_remove: &[], stdin: None };
            match Proc::pty(&spec, rows, cols, self.waker.clone()) {
                Ok(p) => {
                    let mut c = Console::new(rows, cols);
                    c.attach(p, false);
                    self.term.console = Some(c);
                }
                Err(e) => return self.set_error(format!("Terminal: {} ({e})", shell[0])),
            }
        }
        self.clear_bottom();
        self.term.open = true;
        self.term.focused = true;
    }

    /// Keys while the terminal has the focus: all go to the shell except tool-window keys.
    pub(crate) fn term_key(&mut self, k: &KeyEvent) -> bool {
        if !self.terminal_focused() {
            return false;
        }
        if self.key_actions(k).iter().any(|id| TERM_GLOBAL.contains(&id.as_str())) {
            return false;
        }
        let ctrl_shift = k.modifiers.contains(KeyModifiers::CONTROL | KeyModifiers::SHIFT);
        // dist/kitty/myde.conf hands Ctrl+Shift+V/C to myDE: paste instead of ^V, never ^C.
        let paste = match k.code {
            KeyCode::Char('v' | 'V') if ctrl_shift => Some(self.clipboard.get().0),
            KeyCode::Insert if k.modifiers == KeyModifiers::SHIFT => Some(self.clipboard.get().0),
            _ => None,
        };
        // Alt+Shift+C in terminals that keep Ctrl+Shift+C for themselves (Anleitung „Terminal ohne kitty“).
        let alt_shift = k.modifiers == KeyModifiers::ALT | KeyModifiers::SHIFT;
        if paste.is_none() && (ctrl_shift || alt_shift) && matches!(k.code, KeyCode::Char('c' | 'C')) {
            self.copy_terminal();
            return true;
        }
        let Some(c) = &mut self.term.console else { return false };
        // Like in xterm; a full-screen program has no scrollback and gets the key itself.
        if k.modifiers == KeyModifiers::SHIFT && !c.screen().alternate_screen() {
            let page = c.size().0 as isize;
            match k.code {
                KeyCode::PageUp => {
                    c.scroll(page);
                    return true;
                }
                KeyCode::PageDown => {
                    c.scroll(-page);
                    return true;
                }
                _ => {}
            }
        }
        // Typing moves on: a mark from before would point at old text.
        self.term.sel = None;
        match paste {
            Some(text) => c.paste(&text),
            None => {
                let app_cursor = c.screen().application_cursor();
                c.write(&termkeys::encode(k, app_cursor));
            }
        }
        true
    }

    /// Ctrl+Shift+C in the terminal: the marked text, else everything (scrollback included).
    pub(crate) fn copy_terminal(&mut self) {
        let Some(c) = &mut self.term.console else { return };
        if let Some(s) = &self.term.sel {
            let text = console_text(c, Some(s));
            if !text.is_empty() {
                return self.copy_text(text, "Markierung");
            }
        }
        let text = console_text(c, None);
        let n = text.lines().count();
        self.copy_text(text, &format!("Terminal ({n} {})", if n == 1 { "Zeile" } else { "Zeilen" }));
    }

    /// Absolute row and column under screen cell (x, y) of the terminal window.
    fn term_cell(&mut self, x: u16, y: u16) -> Option<(usize, usize)> {
        let area = self.layout.console;
        let c = self.term.console.as_mut()?;
        let body = area.height.saturating_sub(1).max(1);
        let r = y.saturating_sub(area.y + 1).min(body - 1);
        Some((c.top_row() + usize::from(r), usize::from(x.saturating_sub(area.x))))
    }

    /// Mouse press in the terminal: focus, start of a mark; a double click marks the word, a
    /// triple click the row.
    pub(crate) fn term_press(&mut self, x: u16, y: u16, clicks: u8) {
        self.tree.focused = false;
        self.notes.focused = false;
        self.term.focused = true;
        self.term.sel = None;
        let header = y <= self.layout.console.y;
        let Some((row, col)) = self.term_cell(x, y).filter(|_| !header) else {
            self.term.press = None;
            return;
        };
        self.term.press = Some((row, col));
        if clicks >= 2 {
            let line = self.term.console.as_mut().and_then(|c| c.lines().get(row).cloned()).unwrap_or_default();
            let (a, b) = if clicks == 2 { textsel::word_cells(&line, col) } else { (0, usize::MAX) };
            self.term.sel = Some(TextSel { anchor: (row, a), head: (row, b) });
        }
    }

    /// Mouse drag after a press in the terminal: marks; beyond the top or bottom it scrolls.
    pub(crate) fn term_drag(&mut self, x: u16, y: u16) -> bool {
        let Some(start) = self.term.press else { return false };
        let area = self.layout.console;
        if let Some(c) = &mut self.term.console {
            if y <= area.y {
                c.scroll(1);
            } else if y >= area.bottom() {
                c.scroll(-1);
            }
        }
        let Some(head) = self.term_cell(x, y) else { return false };
        self.term.sel.get_or_insert(TextSel::caret(start)).head = head;
        true
    }

    pub(crate) fn term_release(&mut self) {
        self.term.press = None;
    }

    /// Feeds terminal output to its screen; `exit` in the shell closes the terminal.
    pub(crate) fn poll_terminal(&mut self, now: Instant) {
        if let Some(c) = &mut self.term.console {
            if c.poll(now).is_some() {
                self.term.console = None;
                self.term.open = false;
                self.term.focused = false;
                self.term.sel = None;
            }
        }
    }
}
