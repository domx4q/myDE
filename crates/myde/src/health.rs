//! Soft fails: a component that panics is reset, and after repeated failures switched off, while
//! the editor, saving, the journal and quitting go on.
//!
//! Design:
//! - Every subsystem call of `App::tick`, the language server polling and the keys, pastes and
//!   clicks that go to a focused tool window run through [`App::isolate`] with the [`Part`] they
//!   belong to. A panic there is caught (the panic hook has already written crash.log), the part
//!   is reset conservatively ([`App::reset_part`]: the shell or program is stopped, the servers
//!   restart, trees are read anew, a background job is dropped) and the status bar names it.
//! - `[robust] max_failures` failures of one part within `window_secs` switch the part off: its
//!   calls are skipped, its window closes, its actions only show a message, and the status bar
//!   keeps a short marker ("⚠ Terminal aus"). `myDE.RestartComponents` switches all parts on again.
//! - A reset that panics never escapes; it switches the part off at once.
//! - Rendering: [`App::render_safe`] counts frames whose render panicked. The second one in a row
//!   closes the dialog and then one window after the other, retrying after each; the window whose
//!   closing helps counts as a failure of its part. If nothing helps, an emergency screen is drawn
//!   straight into the buffer (no `App::render`): keys keep working, so saving and quitting stay
//!   reachable. A successful frame ends it.
//! - Panics in global handlers that belong to no part keep the old behaviour (`runtime::guarded`).
//!   Autosave and the journal are never part of an isolated call.
//! - `[robust] isolate = false` turns all of this off: panics then reach `runtime::guarded` as before.
//! - Tests inject failures with [`Health::inject`] and [`Health::inject_render`]; both do nothing
//!   unless set.

use crate::app::App;
use crate::features::Feature;
use crate::overlay::Overlay;
use ratatui::Frame;
use std::panic::{self, AssertUnwindSafe};
use std::time::Instant;

/// A component that can fail on its own. One whose feature is not built simply never fails.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// Language servers, offline checks, usages, inlay hints, semantic colors, rename wait, Problems.
    Lsp,
    Terminal,
    /// Run window, builds and programs.
    Run,
    Debugger,
    Git,
    /// Project tree.
    Tree,
    /// Notes tree and pictures.
    Notes,
    /// Own actions (`[tools.<name>]`).
    Tools,
    FindInPath,
}

const PARTS: usize = 9;

impl Part {
    pub const ALL: [Part; PARTS] = [
        Part::Lsp,
        Part::Terminal,
        Part::Run,
        Part::Debugger,
        Part::Git,
        Part::Tree,
        Part::Notes,
        Part::Tools,
        Part::FindInPath,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Part::Lsp => "Sprachserver",
            Part::Terminal => "Terminal",
            Part::Run => "Run-Fenster",
            Part::Debugger => "Debugger",
            Part::Git => "Git",
            Part::Tree => "Projektbaum",
            Part::Notes => "Notizen",
            Part::Tools => "Eigene Aktionen",
            Part::FindInPath => "Suchen in Dateien",
        }
    }

    fn is(self) -> &'static str {
        if matches!(self, Part::Notes | Part::Tools) { "sind" } else { "ist" }
    }

    /// The part whose actions belong to feature `f`.
    fn of_feature(f: Feature) -> Option<Part> {
        Some(match f {
            Feature::Lsp => Part::Lsp,
            Feature::Run => Part::Run,
            Feature::Terminal => Part::Terminal,
            Feature::FindInPath => Part::FindInPath,
            Feature::Notes => Part::Notes,
            Feature::Debugger => Part::Debugger,
            Feature::Git => Part::Git,
            _ => return None,
        })
    }

    /// The parts action `id` needs (its own and the one its feature needs).
    fn of_action(id: &str) -> [Option<Part>; 2] {
        if id.starts_with(crate::tools::PREFIX) {
            return [Some(Part::Tools), None];
        }
        if matches!(id, "ActivateProjectToolWindow" | "SelectIn") {
            return [Some(Part::Tree), None];
        }
        // The notes panel holds ordinary tabs: it stays usable without the notes tree.
        if matches!(id, "ActivateFindToolWindow" | "ResizeToolWindowLeft" | "ResizeToolWindowRight") {
            return [None, None];
        }
        let f = crate::features::feature_of(id);
        [f.and_then(Part::of_feature), f.and_then(Feature::needs).and_then(Part::of_feature)]
    }
}

/// A render failure for tests.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenderFault {
    /// The next n renders panic.
    Frames(u32),
    /// Every render panics while the part's window is open.
    WhileOpen(Part),
}

/// Failures and switched-off parts (one per `App`).
#[derive(Default)]
pub struct Health {
    /// Times of the recent failures of each part.
    fails: [Vec<Instant>; PARTS],
    disabled: [bool; PARTS],
    /// Isolated calls and resets still to fail (tests).
    inject: [u32; PARTS],
    inject_reset: [u32; PARTS],
    render_fault: Option<RenderFault>,
    /// Frames in a row whose render panicked.
    render_fails: u32,
    /// The emergency screen is shown.
    emergency: bool,
    /// An event came since the last frame (the emergency screen tries a real frame again).
    pub(crate) poked: bool,
    /// A `poll_*` of the Run window or the debugger runs (see [`App::isolate_poll`]).
    polling: bool,
}

impl Health {
    /// The next `n` isolated calls of `part` panic (tests; inert unless set).
    #[doc(hidden)]
    pub fn inject(&mut self, part: Part, n: u32) {
        self.inject[part as usize] = n;
    }

    /// The next `n` resets of `part` panic (tests; inert unless set).
    #[doc(hidden)]
    pub fn inject_reset(&mut self, part: Part, n: u32) {
        self.inject_reset[part as usize] = n;
    }

    /// Makes renders panic (tests; inert unless set). `None` ends it.
    #[doc(hidden)]
    pub fn inject_render(&mut self, fault: Option<RenderFault>) {
        self.render_fault = fault;
    }

    pub fn is_disabled(&self, part: Part) -> bool {
        self.disabled[part as usize]
    }

    /// Failures of `part` still counted.
    pub fn failures(&self, part: Part) -> usize {
        self.fails[part as usize].len()
    }

    /// The emergency screen was drawn instead of the last frame.
    pub fn emergency(&self) -> bool {
        self.emergency
    }

    /// Short status bar marker of the switched-off parts: "⚠ Terminal aus".
    pub fn marker(&self) -> Option<String> {
        let off: Vec<&str> = Part::ALL.iter().filter(|p| self.is_disabled(**p)).map(|p| p.label()).collect();
        (!off.is_empty()).then(|| format!("⚠ {} aus", off.join(", ")))
    }
}

impl App {
    /// Runs `f` as a call of `part`: skipped (`None`) while the part is switched off; a panic
    /// resets the part, counts as its failure and also gives `None`.
    pub fn isolate<R>(&mut self, part: Part, f: impl FnOnce(&mut App) -> R) -> Option<R> {
        let i = part as usize;
        if self.health.disabled[i] {
            return None;
        }
        let injected = self.health.inject[i] > 0;
        if injected {
            self.health.inject[i] -= 1;
        }
        let call = |a: &mut App| {
            if injected {
                panic!("myDE: eingeschleuster Fehler ({part:?})");
            }
            f(a)
        };
        if !self.config.robust.isolate {
            return Some(call(self));
        }
        match panic::catch_unwind(AssertUnwindSafe(|| call(self))) {
            Ok(r) => Some(r),
            Err(_) => {
                self.part_failed(part);
                None
            }
        }
    }

    /// Keys, pastes and clicks for `part`'s window: true when they were used (a panic uses them up).
    pub(crate) fn isolate_input(&mut self, part: Part, f: impl FnOnce(&mut App) -> bool) -> bool {
        !self.health.is_disabled(part) && self.isolate(part, f).unwrap_or(true)
    }

    /// The background work (`poll_*`) of `part`. Only a panic there resets the Run window or the
    /// debugger fully; one in their keys, pastes and clicks, which often reach shared code (a
    /// place jump opens a file), resets just their view: the user's program keeps running.
    #[cfg(any(feature = "run", feature = "debugger"))]
    pub(crate) fn isolate_poll<R>(&mut self, part: Part, f: impl FnOnce(&mut App) -> R) -> Option<R> {
        let was = std::mem::replace(&mut self.health.polling, true);
        let r = self.isolate(part, f);
        self.health.polling = was;
        r
    }

    /// Counts a failure of `part`; resets it, or switches it off after too many.
    fn part_failed(&mut self, part: Part) {
        let i = part as usize;
        let (max, window) = self.config.robust.limits();
        let now = Instant::now();
        let fails = &mut self.health.fails[i];
        fails.retain(|t| now.saturating_duration_since(*t) < window);
        fails.push(now);
        if fails.len() >= max {
            return self.disable_part(part);
        }
        // A part that cannot even be reset is switched off: retrying would recurse for as long as
        // the failures stay spread over more than `window_secs` (slow panics overflowed the stack).
        let view_only = matches!(part, Part::Run | Part::Debugger) && !self.health.polling;
        self.status = None;
        if !self.reset_isolated(part, view_only) {
            return self.disable_part(part);
        }
        let log = self.crash_log.display().to_string();
        // A reset that could not bring the part back (the new shell does not start) says why.
        let done = match self.status.take() {
            Some((why, true)) => why,
            _ if view_only => "Ansicht zurückgesetzt".to_string(),
            _ => "neu gestartet".to_string(),
        };
        self.set_error(format!("{}: interner Fehler – {done}, Details in {log}", part.label()));
    }

    /// Resets `part` (only its window's view with `view_only`); false when that panicked too.
    fn reset_isolated(&mut self, part: Part, view_only: bool) -> bool {
        let injected = &mut self.health.inject_reset[part as usize];
        let fault = *injected > 0;
        *injected = injected.saturating_sub(1);
        let _ = view_only;
        panic::catch_unwind(AssertUnwindSafe(|| {
            if fault {
                panic!("myDE: eingeschleuster Fehler beim Zurücksetzen ({part:?})");
            }
            match part {
                #[cfg(feature = "run")]
                Part::Run if view_only => self.run.reset_view(),
                #[cfg(feature = "debugger")]
                Part::Debugger if view_only => self.debug.reset_view(),
                _ => self.reset_part(part),
            }
        }))
        .is_ok()
    }

    fn disable_part(&mut self, part: Part) {
        self.health.disabled[part as usize] = true;
        self.close_window(part);
        // Its processes end; a reset that fails here leaves only state nobody uses any more.
        let _ = self.reset_isolated(part, false);
        let msg = self.disabled_message(part);
        self.set_error(msg);
    }

    fn disabled_message(&self, part: Part) -> String {
        format!(
            "{} {} nach wiederholten internen Fehlern abgeschaltet – der Rest läuft weiter. Wieder einschalten: {} „Komponenten neu starten“",
            part.label(),
            part.is(),
            self.key_hint("GotoAction", "Ctrl+Shift+A")
        )
    }

    /// Why action `id` does nothing: a part it needs is switched off.
    pub(crate) fn health_blocks(&self, id: &str) -> Option<String> {
        if !self.health.disabled.contains(&true) {
            return None;
        }
        let part = Part::of_action(id).into_iter().flatten().find(|p| self.health.is_disabled(*p))?;
        Some(self.disabled_message(part))
    }

    /// `myDE.RestartComponents`: every part on again with fresh state and no failures counted.
    pub fn restart_components(&mut self) {
        let off: Vec<Part> = Part::ALL.into_iter().filter(|p| self.health.is_disabled(*p)).collect();
        self.health.disabled = [false; PARTS];
        self.health.fails = Default::default();
        for p in &off {
            let _ = self.reset_isolated(*p, false);
        }
        if off.is_empty() {
            return self.set_status("Alle Komponenten laufen");
        }
        let names: Vec<&str> = off.iter().map(|p| p.label()).collect();
        self.set_status(format!("Wieder eingeschaltet: {}", names.join(", ")));
    }

    /// `[robust] isolate = false` while running: without isolation nothing could switch a part on
    /// again or end the emergency screen, so all parts start fresh and the next frame is normal.
    pub(crate) fn isolation_ended(&mut self) {
        self.restart_components();
        (self.health.emergency, self.health.render_fails) = (false, 0);
    }

    /// The window of `part` is shown.
    fn window_open(&self, part: Part) -> bool {
        match part {
            Part::Lsp => self.problems.is_some(),
            Part::Terminal => self.term.open,
            Part::Run => self.run.open,
            Part::Debugger => self.debug.open,
            #[cfg(feature = "git")]
            Part::Git => matches!(self.overlay, Overlay::Commit(_)),
            Part::Tree => self.tree.open,
            // The picture window is drawn and polled as part of the notes.
            #[cfg(feature = "media")]
            Part::Notes if self.preview_shown() => true,
            Part::Notes => self.notes.open,
            #[cfg(feature = "find-in-path")]
            Part::FindInPath => matches!(self.overlay, Overlay::FindPath(_)),
            _ => false,
        }
    }

    /// Closes the window of `part`; the keys go back to the editor.
    fn close_window(&mut self, part: Part) {
        match part {
            Part::Lsp => self.problems = None,
            Part::Terminal => (self.term.open, self.term.focused) = (false, false),
            Part::Run => (self.run.open, self.run.focused) = (false, false),
            Part::Debugger => (self.debug.open, self.debug.focused) = (false, false),
            Part::Tree => (self.tree.open, self.tree.focused) = (false, false),
            Part::Notes => {
                (self.notes.open, self.notes.focused) = (false, false);
                #[cfg(feature = "media")]
                self.close_preview();
            }
            Part::Git | Part::FindInPath if self.window_open(part) => self.overlay = Overlay::None,
            Part::Git | Part::FindInPath | Part::Tools => {}
        }
    }

    /// Fresh state for `part`, conservatively: what runs is stopped, what was read is read again.
    pub(crate) fn reset_part(&mut self, part: Part) {
        match part {
            Part::Lsp => {
                // The servers start again on the next tick; one given up after crashes stays so.
                self.lsp.reset();
                self.completion = None;
                self.signature = None;
                #[cfg(feature = "lsp")]
                {
                    // A rename waiting for its answer would keep every key.
                    self.drop_rename_wait();
                    self.usage_rest = None;
                    self.syntax_job = None;
                    self.command_versions = None;
                    self.safe_delete_armed = None;
                    self.rename_after_edit = false;
                }
            }
            // Dropping the console ends the shell (SIGHUP, then SIGKILL, reaped). An open terminal
            // gets a new shell at once: closed, the keys typed on would land in the file. If it does
            // not start, the terminal stays closed and the error is the reset's message.
            Part::Terminal => {
                let (open, focused) = (self.term.open, self.term.focused);
                self.term = Default::default();
                #[cfg(feature = "terminal")]
                if open {
                    match self.start_shell() {
                        Ok(()) => (self.term.open, self.term.focused) = (true, focused),
                        Err(e) => self.set_error(format!("neue Shell startet nicht: {e}")),
                    }
                }
                let _ = (open, focused);
            }
            #[cfg(feature = "run")]
            Part::Run => {
                // The program is stopped and reaped with its console; the session's choices stay.
                let old = std::mem::take(&mut self.run);
                self.run.chosen = old.chosen.clone();
                self.run.flags_asked = old.flags_asked;
                self.run.config_choice = old.config_choice.clone();
                (self.run.open, self.run.focused) = (old.open, old.focused);
            }
            #[cfg(feature = "debugger")]
            Part::Debugger => self.debug.reset(),
            #[cfg(feature = "git")]
            Part::Git => self.git_reset(),
            Part::Tree => {
                self.tree.tree = myde_core::tree::FileTree::new(self.root.clone());
                (self.tree.selected, self.tree.first) = (0, 0);
            }
            Part::Notes => {
                let (open, focused) = (self.notes.open, self.notes.focused);
                self.notes = crate::notes::NotesState::new(&self.config_dir, Some(&self.root));
                #[cfg(feature = "embedded-notes")]
                if !self.feature_on(Feature::EmbeddedNotes) {
                    self.notes.notes.set_embedded(Vec::new());
                }
                (self.notes.open, self.notes.focused) = (open, focused);
                // The picture window and the shown picture note are decoded again when wanted.
                #[cfg(feature = "media")]
                {
                    self.pictures = Default::default();
                }
            }
            // The tool's thread ends at its timeout; its result is dropped. Ctrl+F5 no longer reruns it.
            Part::Tools => {
                self.tools = Default::default();
                #[cfg(feature = "run")]
                {
                    self.run.tool = None;
                }
            }
            // Dropping the search cancels it.
            Part::FindInPath => self.close_window(part),
            #[allow(unreachable_patterns)]
            _ => {}
        }
    }

    /// Draws the frame; a render that keeps panicking closes windows and finally leaves an
    /// emergency screen (see the module documentation). For myde and myde-gui.
    pub fn render_safe(&mut self, f: &mut Frame) {
        if self.health.emergency && !std::mem::take(&mut self.health.poked) {
            return self.draw_emergency(f);
        }
        self.health.poked = false;
        if self.try_render(f) {
            return self.render_ok();
        }
        self.health.render_fails += 1;
        // Windows were closed once already: a dialog opened since (the quit warning) stays and
        // is shown on the emergency screen.
        if self.health.emergency {
            return self.draw_emergency(f);
        }
        if !self.config.robust.isolate || self.health.render_fails < 2 {
            f.buffer_mut().reset();
            let log = self.crash_log.display().to_string();
            return self.set_error(format!("Darstellungsfehler – Details in {log}"));
        }
        // The dialog first, then one window after the other.
        if !matches!(self.overlay, Overlay::None) || self.completion.is_some() || self.signature.is_some() {
            let part =
                Part::ALL.into_iter().find(|p| matches!(p, Part::Git | Part::FindInPath) && self.window_open(*p));
            self.overlay = Overlay::None;
            self.completion = None;
            self.signature = None;
            if self.try_render(f) {
                return self.render_helped(part);
            }
        }
        for part in Part::ALL {
            if self.window_open(part) {
                self.close_window(part);
                if self.try_render(f) {
                    return self.render_helped(Some(part));
                }
            }
        }
        if self.side_visible() {
            self.side.hidden = true;
            if self.try_render(f) {
                return self.render_helped(None);
            }
        }
        self.health.emergency = true;
        self.draw_emergency(f);
    }

    /// One render into a clean buffer; false when it panicked.
    fn try_render(&mut self, f: &mut Frame) -> bool {
        f.buffer_mut().reset();
        let fault = match self.health.render_fault {
            Some(RenderFault::Frames(n)) if n > 0 => {
                self.health.render_fault = Some(RenderFault::Frames(n - 1));
                true
            }
            Some(RenderFault::WhileOpen(p)) => self.window_open(p),
            _ => false,
        };
        panic::catch_unwind(AssertUnwindSafe(|| {
            if fault {
                panic!("myDE: eingeschleuster Darstellungsfehler");
            }
            self.render(f)
        }))
        .is_ok()
    }

    fn render_ok(&mut self) {
        self.health.render_fails = 0;
        self.health.emergency = false;
    }

    /// Closing a window made the frame work: it counts as its part's failure.
    fn render_helped(&mut self, part: Option<Part>) {
        self.render_ok();
        let log = self.crash_log.display().to_string();
        self.set_error(format!("Darstellungsfehler – Fenster geschlossen, Details in {log}"));
        if let Some(p) = part.filter(|_| self.config.robust.isolate) {
            self.part_failed(p);
        }
    }

    /// The emergency screen: plain text, no `App::render`.
    fn draw_emergency(&self, f: &mut Frame) {
        let area = f.area();
        let buf = f.buffer_mut();
        buf.reset();
        let lines = [
            "myDE: Darstellungsfehler.".to_string(),
            format!(
                "{} speichert alles, {} beendet.",
                self.key_hint("SaveAll", "Ctrl+S"),
                self.key_hint("Exit", "Ctrl+Shift+Q")
            ),
            format!("Details in {}", self.crash_log.display()),
            String::new(),
            self.status().unwrap_or_default().to_string(),
        ];
        // Only a message is drawn; any other dialog is named, it takes the keys but SaveAll and Exit.
        let message: Vec<String> = match &self.overlay {
            Overlay::Message(m) => m.lines().map(str::to_string).collect(),
            Overlay::None => Vec::new(),
            o => vec![format!("Dialog offen: {} – Esc schließt", dialog_name(o))],
        };
        let lines = lines.into_iter().chain([String::new()]).chain(message);
        // Long lines (the crash.log path) wrap: a narrow terminal still shows all of it.
        let width = usize::from(area.width).max(1);
        let rows = lines.flat_map(|l| {
            let chars: Vec<char> = l.chars().collect();
            let parts: Vec<String> = chars.chunks(width).map(|c| c.iter().collect()).collect();
            if parts.is_empty() { vec![String::new()] } else { parts }
        });
        for (y, row) in (area.y..area.bottom()).zip(rows) {
            buf.set_stringn(area.x, y, row, width, ratatui::style::Style::default());
        }
    }
}

/// The emergency screen's name of a dialog it does not draw.
fn dialog_name(o: &Overlay) -> &'static str {
    match o {
        Overlay::Find(_) => "Suchleiste",
        Overlay::GotoLine(_) => "Gehe zu Zeile",
        Overlay::Goto(_) => "Suchen/Gehe zu",
        Overlay::Settings(_) => "Einstellungen",
        Overlay::Recovery(_) => "Wiederherstellung",
        Overlay::History(_) => "Lokale Historie",
        Overlay::ExternalChange(_) => "Datei außerhalb geändert",
        Overlay::Confirm(_) => "Rückfrage",
        Overlay::FileOp(_) => "Dateioperation",
        Overlay::Diff(_) => "Vergleich",
        Overlay::Doc(_) => "Dokumentation",
        Overlay::ManPage(_) => "Handbuch öffnen",
        _ => "Dialog",
    }
}
