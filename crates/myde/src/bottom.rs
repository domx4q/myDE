//! The bottom slot (Problems, Run, Terminal: one visible at a time): what all three share.

use crate::app::App;
#[cfg(any(feature = "run", feature = "terminal"))]
use myde_keymap::Lookup;
#[cfg(any(feature = "run", feature = "terminal"))]
use myde_tui::input;
#[cfg(any(feature = "run", feature = "terminal"))]
use ratatui::crossterm::event::KeyEvent;
use std::time::Instant;

/// Console size (rows, columns) before the first frame.
pub const DEFAULT_SIZE: (u16, u16) = (12, 200);

impl App {
    /// Actions bound to `k` (without prefix keys).
    #[cfg(any(feature = "run", feature = "terminal"))]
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
    #[cfg(any(feature = "run", feature = "terminal"))]
    pub(crate) fn clear_bottom(&mut self) {
        self.problems = None;
        self.term.open = false;
        self.term.focused = false;
        self.run.open = false;
        self.run.focused = false;
        self.debug.open = false;
        self.debug.focused = false;
        self.tree.focused = false;
        self.notes.focused = false;
    }

    /// Size of the bottom slot's screen (rows, columns).
    #[cfg(any(feature = "run", feature = "terminal"))]
    pub(crate) fn console_size(&self) -> (u16, u16) {
        self.layout.console_size.unwrap_or(DEFAULT_SIZE)
    }

    /// Feeds program and shell output to their screens.
    pub(crate) fn poll_consoles(&mut self, now: Instant) {
        #[cfg(feature = "terminal")]
        self.poll_terminal(now);
        #[cfg(feature = "run")]
        self.poll_run(now);
        #[cfg(feature = "debugger")]
        self.poll_debug(now);
        let _ = now;
    }

    /// A click into the bottom slot's console (`y`: screen row).
    pub(crate) fn console_click(&mut self, y: u16) {
        if self.term.open {
            self.tree.focused = false;
            self.notes.focused = false;
            self.term.focused = true;
            return;
        }
        if self.debug.open {
            self.tree.focused = false;
            self.notes.focused = false;
            self.debug.focused = true;
            return;
        }
        #[cfg(feature = "run")]
        if self.run.open {
            self.run_click(y);
        }
        let _ = y;
    }
}
