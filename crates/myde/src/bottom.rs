//! The bottom slot (Problems, Run, Terminal: one visible at a time): what all three share.

use crate::app::App;
#[cfg(any(feature = "terminal", feature = "debugger"))]
use myde_core::textsel::{self, TextSel};
use myde_keymap::Lookup;
#[cfg(any(feature = "terminal", feature = "debugger"))]
use myde_term::console::Console;
use myde_tui::input;
use ratatui::crossterm::event::KeyEvent;
#[cfg(any(feature = "terminal", feature = "debugger"))]
use ratatui::crossterm::event::{KeyCode, KeyModifiers};
use std::time::Instant;

/// Console size (rows, columns) before the first frame.
pub const DEFAULT_SIZE: (u16, u16) = (12, 200);

/// Shift+PgUp/PgDn scroll a console whose program gets the other keys, like in xterm. A
/// full-screen program has no scrollback and gets them itself.
#[cfg(any(feature = "terminal", feature = "debugger"))]
pub(crate) fn page_key(c: &mut Console, k: &KeyEvent) -> bool {
    let page = c.size().0 as isize;
    let delta = match k.code {
        KeyCode::PageUp => page,
        KeyCode::PageDown => -page,
        _ => return false,
    };
    let ours = k.modifiers == KeyModifiers::SHIFT && !c.screen().alternate_screen();
    if ours {
        c.scroll(delta);
    }
    ours
}

/// The text of `c` in the cells `sel` marks, or all of it. A long line the console wrapped is one
/// line again, so a copied path or command stays whole.
#[cfg(any(feature = "terminal", feature = "debugger"))]
pub(crate) fn console_text(c: &mut Console, sel: Option<&TextSel>) -> String {
    let rows = c.wrapped_lines();
    let (first, last) = match sel {
        Some(s) => (s.anchor.0.min(s.head.0), s.anchor.0.max(s.head.0)),
        None => (0, rows.len()),
    };
    let mut out = String::new();
    let mut joined = true;
    for (r, (line, wrapped)) in rows.iter().enumerate().take(last.saturating_add(1)).skip(first) {
        if !joined {
            out.push('\n');
        }
        let (from, to) = sel.map_or(Some((0, usize::MAX)), |s| s.cells_in(r)).unwrap_or_default();
        let part = textsel::cell_slice(line, from, to);
        // Screen rows are padded with blanks: at the line end they are no part of the text.
        out.push_str(if *wrapped { &part } else { part.trim_end() });
        joined = *wrapped;
    }
    if sel.is_none() {
        out.truncate(out.trim_end().len());
    }
    out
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
    pub(crate) fn console_click(&mut self, x: u16, y: u16, clicks: u8) {
        #[cfg(feature = "terminal")]
        if self.term.open {
            return self.term_press(x, y, clicks);
        }
        #[cfg(feature = "debugger")]
        if self.debug.open {
            return self.debug_press(x, y, clicks);
        }
        #[cfg(feature = "run")]
        if self.run.open {
            self.run_press(x, y, clicks);
        }
        let _ = (x, y, clicks);
    }
}
