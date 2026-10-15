//! The bottom slot (Problems, Run, Terminal: one visible at a time) and the terminal tool
//! window (Alt+F12): a shell on a pseudo terminal that gets every key except tool-window keys.

use crate::app::App;
use myde_keymap::Lookup;
use myde_term::console::Console;
use myde_term::proc::{Proc, Spec};
use myde_tui::{input, termkeys};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::time::Instant;

/// Tool-window keys that leave the terminal to myDE; every other key goes to the shell.
const TERM_GLOBAL: &[&str] = &[
    "ActivateTerminalToolWindow",
    "ActivateProjectToolWindow",
    "ActivateBookmarksToolWindow",
    "ActivateFindToolWindow",
    "ActivateRunToolWindow",
    "ActivateProblemsViewToolWindow",
];

/// Console size (rows, columns) before the first frame.
pub const DEFAULT_SIZE: (u16, u16) = (12, 200);

#[derive(Default)]
pub struct TermState {
    pub console: Option<Console>,
    pub open: bool,
    pub focused: bool,
}

impl App {
    /// Actions bound to `k` (without prefix keys).
    pub(crate) fn key_actions(&self, k: &KeyEvent) -> Vec<String> {
        input::candidates(k)
            .into_iter()
            .flat_map(|ks| match self.keymap.lookup(None, ks) {
                Lookup::Actions(v) => v,
                _ => Vec::new(),
            })
            .collect()
    }

    /// Hides Problems, Run and Terminal and takes the focus from every tool window.
    pub(crate) fn clear_bottom(&mut self) {
        self.problems = None;
        self.term.open = false;
        self.term.focused = false;
        self.run.open = false;
        self.run.focused = false;
        self.tree.focused = false;
        self.notes.focused = false;
    }

    /// Size of the bottom slot's screen (rows, columns).
    pub(crate) fn console_size(&self) -> (u16, u16) {
        self.layout.console_size.unwrap_or(DEFAULT_SIZE)
    }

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
            let spec = Spec { argv: &shell, cwd: &self.root, env: &[], env_remove: &[] };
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
        let Some(c) = &mut self.term.console else { return false };
        match (paste, k.code) {
            (Some(text), _) => c.paste(&text),
            (None, KeyCode::Char('c' | 'C')) if ctrl_shift => {}
            _ => {
                let app_cursor = c.screen().application_cursor();
                c.write(&termkeys::encode(k, app_cursor));
            }
        }
        true
    }

    /// Feeds terminal output to its screen; `exit` in the shell closes the terminal.
    pub(crate) fn poll_consoles(&mut self, now: Instant) {
        if let Some(c) = &mut self.term.console
            && c.poll(now).is_some()
        {
            self.term.console = None;
            self.term.open = false;
            self.term.focused = false;
        }
        self.poll_run(now);
    }

    /// A click into the bottom slot's console (`y`: screen row).
    pub(crate) fn console_click(&mut self, y: u16) {
        if self.term.open {
            self.tree.focused = false;
            self.notes.focused = false;
            self.term.focused = true;
        } else if self.run.open {
            self.run_click(y);
        }
    }
}
