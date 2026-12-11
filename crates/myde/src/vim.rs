//! Vim mode in the editor (Spec 11.6): modes, commands, registers, `.`, macros, command line.
//! Parsing, motions and text objects are in `myde_core::vim`; this runs them on the documents.

use crate::actions;
use crate::app::App;
use myde_core::search::{Query, find_all};
use myde_core::text::{char_cols, first_non_ws, indent_of, last_line, line_end, line_start, pos_at_col, visual_col};
use myde_core::vim::{self as v, Act, Cmd, Ins, Key, Kind, Motion, Object, Op, Parse, Target, VKind};
use myde_core::{Assoc, Change, Edit, Rope, Selection, Selections, Transaction, edit, lines};
use myde_tui::field::{FieldKey, TextField};
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// Text one command may insert (`1000p` of a large clipboard must not fill the memory).
const MAX_TEXT: usize = 10 << 20;
/// Ex commands that confirm the quit warning ("nur im Speicher") right after it.
const FORCED_QUIT: [&str; 3] = ["qa!", "qall!", "quitall!"];
/// Keys one macro call (with its nested calls) may replay.
const MAX_MACRO_KEYS: usize = 100_000;
/// Nesting of `@` and `.` (a macro that calls itself stops here).
const MAX_DEPTH: u32 = 20;
/// Keys of one insert session kept for `.` and counts.
const MAX_SESSION: usize = 100_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Normal,
    Insert,
    Replace,
    Visual(VKind),
}

pub struct CmdLine {
    /// `:`, `/` or `?`
    pub kind: char,
    pub field: TextField,
}

/// Search matches of one document version: path, version, pattern, matches.
type HlCache = (PathBuf, u64, String, Rc<Vec<(usize, usize)>>);

/// Documents whose matches are kept: the code pane and the notes pane each draw one per frame.
const HL_DOCS: usize = 4;
/// Longest search pattern that is still highlighted everywhere (see `vim_highlights`).
const MAX_HL_PATTERN: usize = 1000;

/// What `.`, counts and macros replay: a key or text pasted by the terminal.
#[derive(Clone)]
enum Input {
    Key(KeyEvent),
    Paste(Rc<str>),
}

impl Input {
    /// Share of `MAX_MACRO_KEYS`: a long paste counts like its chars.
    fn cost(&self) -> usize {
        match self {
            Input::Key(_) => 1,
            Input::Paste(t) => t.len().max(1),
        }
    }
}

#[derive(Clone)]
struct LastChange {
    cmd: Cmd,
    typed: Vec<Input>,
    /// A command of Visual mode: the size of its selection.
    size: Option<VisualSize>,
}

/// Size of a Visual selection: `.` works on as much text from the caret on.
#[derive(Clone, Copy)]
struct VisualSize {
    kind: VKind,
    /// Lines below the first one.
    down: usize,
    /// Last column of a block or of chars on several lines (counted from the caret within one
    /// line); `usize::MAX` after `$`.
    col: usize,
}

#[derive(Default)]
pub struct VimState {
    pub on: bool,
    pub mode: Mode,
    keys: Vec<Key>,
    pub cmdline: Option<CmdLine>,
    /// Register texts; the kind is how they were taken (chars, whole lines, a block).
    regs: HashMap<char, (String, VKind)>,
    /// What Vim last put into the clipboard (the unnamed register), with its kind.
    clip: (String, VKind),
    macros: HashMap<char, Vec<Input>>,
    last_find: Option<(char, bool, bool)>,
    /// Last search: pattern (regex syntax) and direction.
    search: Option<(String, bool)>,
    /// Search matches are shown until `:noh`.
    highlight: bool,
    hl_cache: Vec<HlCache>,
    marks: HashMap<(PathBuf, char), usize>,
    last_change: Option<LastChange>,
    /// The change whose insert session is running (recorded for `.` on Esc).
    change: Option<(Cmd, Option<VisualSize>)>,
    /// Keys typed in the running insert session.
    session: Vec<Input>,
    /// The insert session started anew after a click or in another tab.
    moved: bool,
    /// Extra repetitions of the insert session on Esc (`3ix<Esc>`); `o`/`O` start each on a new line.
    insert_repeat: usize,
    insert_newline: bool,
    /// Replace mode: the chars each typed key replaced (`None`: it was appended), for Backspace,
    /// with the carets right after it (a key that moved them makes the chars belong elsewhere).
    replaced: Vec<(Vec<usize>, Vec<Option<char>>)>,
    /// Visual block `I` `A` `c`: Esc keeps only the top caret; `I` and `A` put it back here.
    block_insert: bool,
    block_start: Option<usize>,
    recording: Option<(char, Vec<Input>)>,
    last_macro: Option<char>,
    /// A command could not be done (no match, no line below): a running macro stops, as in Vim.
    failed: bool,
    depth: u32,
    budget: usize,
    /// Visual mode: anchor and caret; the caret's char is selected too.
    vis: (usize, usize),
    /// The selections Vim set for Visual mode; others mean the mouse or an IDE action changed them.
    vis_sels: Option<Selections>,
    /// Lines of the last Visual selection, for `:'<,'>`.
    last_visual: Option<(usize, usize)>,
    /// Visual column kept by `j`/`k` in Visual mode (`usize::MAX` after `$`).
    goal: Option<usize>,
    /// Document with an open undo group (one Vim command = one undo step).
    group: Option<PathBuf>,
}

impl VimState {
    /// Marks follow the edits of their file (called with each document's change log).
    pub(crate) fn map_marks(&mut self, path: &Path, log: &[Vec<Change>]) {
        if log.is_empty() {
            return;
        }
        for ((p, _), pos) in self.marks.iter_mut() {
            if p == path {
                *pos = myde_core::map_through(log, *pos, Assoc::Before);
            }
        }
    }
}

fn is_escape(k: &KeyEvent) -> bool {
    let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
    (k.code == KeyCode::Esc && !ctrl) || (ctrl && k.code == KeyCode::Char('['))
}

/// The keys Vim takes in Normal and Visual mode; `None` leaves the key to the IDE.
fn vim_key_of(k: &KeyEvent, visual: bool) -> Option<Key> {
    let m = k.modifiers;
    // AltGr symbols arrive as Ctrl+Alt in some terminals: `{` `@` `~` are Vim keys.
    if let KeyCode::Char(c) = k.code {
        if m.contains(KeyModifiers::CONTROL | KeyModifiers::ALT) && !c.is_ascii_alphanumeric() {
            return Some(Key::Char(c));
        }
    }
    if m.intersects(KeyModifiers::ALT | KeyModifiers::SUPER | KeyModifiers::HYPER | KeyModifiers::META) {
        return None;
    }
    let shift = m.contains(KeyModifiers::SHIFT);
    if m.contains(KeyModifiers::CONTROL) {
        let KeyCode::Char(c) = k.code else { return None };
        let c = c.to_ascii_lowercase();
        // Visual: Ctrl+A/Ctrl+X stay Select All / Cut.
        let ide = visual && matches!(c, 'a' | 'x');
        return (!shift && !ide && matches!(c, 'r' | 'd' | 'u' | 'o' | 'i' | 'v' | 'a' | 'x' | '['))
            .then_some(Key::Ctrl(c));
    }
    Some(match k.code {
        KeyCode::Char(c) => Key::Char(c),
        KeyCode::Esc => Key::Esc,
        _ if shift => return None,
        KeyCode::Enter => Key::Enter,
        KeyCode::Backspace => Key::Backspace,
        KeyCode::Tab => Key::Tab,
        KeyCode::Delete => Key::Delete,
        KeyCode::Left => Key::Left,
        KeyCode::Right => Key::Right,
        KeyCode::Up => Key::Up,
        KeyCode::Down => Key::Down,
        KeyCode::Home => Key::Home,
        KeyCode::End => Key::End,
        KeyCode::PageUp => Key::PageUp,
        KeyCode::PageDown => Key::PageDown,
        _ => return None,
    })
}

fn ch(rope: &Rope, p: usize) -> char {
    rope.get_char(p).unwrap_or('\n')
}

/// Whole lines `l1..=l2` as a range to delete: with their line break, or the one before them at
/// the end of the text.
fn line_span(rope: &Rope, l1: usize, l2: usize) -> (usize, usize) {
    if l2 < last_line(rope) {
        (line_start(rope, l1), line_start(rope, l2 + 1))
    } else if l1 > 0 {
        (line_end(rope, l1 - 1), rope.len_chars())
    } else {
        (0, rope.len_chars())
    }
}

fn lines_text(rope: &Rope, l1: usize, l2: usize) -> String {
    let mut out = String::new();
    for l in l1..=l2 {
        out.extend(rope.slice(line_start(rope, l)..line_end(rope, l)).chars());
        out.push('\n');
    }
    out
}

/// Selections of a Visual mode from its anchor and caret.
fn visual_sels(rope: &Rope, kind: VKind, (a, c): (usize, usize), goal: Option<usize>, tab: usize) -> Selections {
    let len = rope.len_chars();
    let (a, c) = (a.min(len), c.min(len));
    match kind {
        VKind::Char => Selections::single(if c >= a {
            Selection::new(a, (c + 1).min(len))
        } else {
            Selection::new((a + 1).min(len), c)
        }),
        VKind::Line => {
            let (la, lc) = (rope.char_to_line(a), rope.char_to_line(c));
            let (l1, l2) = (la.min(lc), la.max(lc));
            let (s, e) = (line_start(rope, l1), (line_end(rope, l2) + 1).min(len));
            Selections::single(if lc >= la { Selection::new(s, e) } else { Selection::new(e, s) })
        }
        VKind::Block => {
            let (la, lc) = (rope.char_to_line(a), rope.char_to_line(c));
            let (ca, cc) = (visual_col(rope, a, tab), visual_col(rope, c, tab));
            let (left, right) = (ca.min(cc), ca.max(cc));
            let mut ranges = Vec::new();
            let mut primary = 0;
            for l in la.min(lc)..=la.max(lc) {
                let s = pos_at_col(rope, l, left, tab);
                let le = line_end(rope, l);
                let e = if goal == Some(usize::MAX) {
                    le
                } else {
                    let p = pos_at_col(rope, l, right, tab);
                    if p < le { p + 1 } else { le }
                };
                if l == lc {
                    primary = ranges.len();
                }
                ranges.push(Selection::new(s, e.max(s)));
            }
            Selections::new(ranges, primary)
        }
    }
}

impl App {
    /// The editor takes keys: a document is open and not shown as a Markdown reading view.
    fn vim_editing(&self) -> bool {
        #[cfg(feature = "notes")]
        return self.active_doc().is_some_and(|d| d.reading.is_none());
        #[cfg(not(feature = "notes"))]
        return self.active_doc().is_some();
    }

    pub(crate) fn vim_start(&mut self) {
        self.vim.on = self.config.editor.vim && crate::features::on(crate::features::Feature::Vim, &self.config);
    }

    /// Action „Vim Emulator“ (VimPluginToggle).
    pub(crate) fn vim_toggle(&mut self) -> bool {
        self.vim_end_group();
        let on = !self.vim.on;
        self.vim = VimState {
            on,
            regs: std::mem::take(&mut self.vim.regs),
            clip: std::mem::take(&mut self.vim.clip),
            macros: std::mem::take(&mut self.vim.macros),
            ..Default::default()
        };
        if on {
            self.vim_settle();
            self.set_status("Vim-Modus an (Esc → Normal, i → Insert)");
        } else {
            self.set_status("Vim-Modus aus");
        }
        true
    }

    /// Keys for the Vim mode; false: the key goes on to the IDE as usual.
    pub(crate) fn vim_key(&mut self, k: &KeyEvent) -> bool {
        if !self.vim.on || self.pending.is_some() || !self.vim_editing() {
            return false;
        }
        if self.vim.depth == 0 {
            if let Some((_, keys)) = &mut self.vim.recording {
                keys.push(Input::Key(*k));
            }
        }
        if self.vim.cmdline.is_some() {
            self.cmdline_key(k);
            return true;
        }
        self.vim_sync();
        let doc = self.active_doc().map(|d| &d.doc.path);
        if self.vim.group.is_some() && self.vim.group.as_ref() != doc && self.vim.depth == 0 {
            // An IDE key changed the tab while inserting.
            self.vim_end_group();
            self.vim_begin_group();
            self.restart_insert();
        }
        match self.vim.mode {
            Mode::Insert => self.insert_key(k),
            Mode::Replace => self.replace_key(k),
            Mode::Normal | Mode::Visual(_) => self.normal_key(k),
        }
    }

    /// A click ends a started command; text typed after it is an insert of its own.
    pub(crate) fn vim_click(&mut self) {
        self.vim.keys.clear();
        if matches!(self.vim.mode, Mode::Insert | Mode::Replace) && !self.vim.session.is_empty() {
            self.record_insert();
            self.restart_insert();
        }
    }

    /// The caret is at another place now: `.` and Esc must not repeat what was typed before.
    fn restart_insert(&mut self) {
        self.vim.session.clear();
        self.vim.replaced.clear();
        self.vim.insert_repeat = 0;
        self.vim.change = None;
        self.vim.moved = true;
    }

    fn record_insert(&mut self) {
        let typed = self.vim.session.clone();
        if self.vim.moved && !typed.is_empty() {
            let cmd = Cmd { reg: None, count: None, kind: Kind::Act(Act::Insert(Ins::Before)) };
            self.vim.last_change = Some(LastChange { cmd, typed, size: None });
        } else if let Some((cmd, size)) = self.vim.change.take() {
            self.vim.last_change = Some(LastChange { cmd, typed, size });
        }
    }

    fn insert_key(&mut self, k: &KeyEvent) -> bool {
        if is_escape(k) {
            self.leave_insert();
            return true;
        }
        if self.vim.session.len() < MAX_SESSION {
            self.vim.session.push(Input::Key(*k));
        } else {
            self.vim.change = None;
        }
        false
    }

    fn replace_key(&mut self, k: &KeyEvent) -> bool {
        if is_escape(k) {
            self.leave_insert();
            return true;
        }
        if self.vim.session.len() < MAX_SESSION {
            self.vim.session.push(Input::Key(*k));
        }
        let Some(dv) = self.active_doc() else { return false };
        let rope = dv.doc.rope().clone();
        let heads: Vec<usize> = dv.doc.sels().ranges().iter().map(|s| s.head).collect();
        if let Some(c) = myde_tui::input::typed_char(k) {
            let mut changes = Vec::new();
            let mut old = Vec::new();
            for &p in &heads {
                let o = (ch(&rope, p) != '\n').then(|| ch(&rope, p));
                changes.push(Change { from: p, to: if o.is_some() { p + 1 } else { p }, text: c.to_string() });
                old.push(o);
            }
            if self.vim_edit(changes, &heads, Assoc::After) {
                if let Some(dv) = self.active_doc() {
                    let after = dv.doc.sels().ranges().iter().map(|s| s.head).collect();
                    self.vim.replaced.push((after, old));
                }
            }
            return true;
        }
        if k.code == KeyCode::Backspace && k.modifiers.is_empty() {
            // Backspace brings back what the typed char replaced.
            match self.vim.replaced.pop() {
                Some((at, old)) if at == heads && heads.iter().all(|&p| p > 0) => {
                    let changes = heads
                        .iter()
                        .zip(&old)
                        .map(|(&p, o)| Change { from: p - 1, to: p, text: o.map(String::from).unwrap_or_default() })
                        .collect();
                    let carets: Vec<usize> = heads.iter().map(|&p| p - 1).collect();
                    self.vim_edit(changes, &carets, Assoc::Before);
                }
                _ => {
                    self.vim.replaced.clear();
                    actions::dispatch(self, "EditorLeft");
                }
            }
            return true;
        }
        false
    }

    fn normal_key(&mut self, k: &KeyEvent) -> bool {
        let Some(key) = vim_key_of(k, matches!(self.vim.mode, Mode::Visual(_))) else {
            // An IDE key ends a started command.
            self.vim.keys.clear();
            return false;
        };
        self.vim.keys.push(key);
        let visual = matches!(self.vim.mode, Mode::Visual(_));
        match v::parse(&self.vim.keys, visual, self.vim.recording.is_some()) {
            Parse::More => {}
            Parse::Bad => self.vim.keys.clear(),
            Parse::Done(cmd) => {
                self.vim.keys.clear();
                self.vim_run(cmd, false);
            }
        }
        true
    }

    // ---- undo groups ----

    fn vim_begin_group(&mut self) -> bool {
        if self.vim.group.is_some() {
            return false;
        }
        let i = self.active;
        let Some(dv) = self.docs.get_mut(i) else { return false };
        dv.doc.begin_group();
        self.vim.group = Some(dv.doc.path.clone());
        true
    }

    fn vim_end_group(&mut self) {
        if let Some(p) = self.vim.group.take() {
            if let Some(dv) = self.docs.iter_mut().find(|d| d.doc.path == p) {
                dv.doc.end_group();
            }
        }
    }

    // ---- running commands ----

    fn vim_run(&mut self, cmd: Cmd, repeat: bool) {
        // The text may have changed under an open command line (a reload): Visual ends stay in it.
        if let (Mode::Visual(_), Some(len)) = (self.vim.mode, self.active_doc().map(|d| d.doc.rope().len_chars())) {
            self.vim.vis = (self.vim.vis.0.min(len), self.vim.vis.1.min(len));
        }
        let changes = cmd.changes();
        let owner = changes && self.vim_begin_group();
        let version = self.active_doc().map(|d| d.doc.version());
        let size = self.visual_size();
        let record = match cmd.kind {
            Kind::Move(m) => {
                self.vim_move(m, cmd.count);
                None
            }
            Kind::Op(op, t) => self.vim_op(op, t, &cmd).then_some(cmd),
            Kind::Act(a) => {
                let done = self.vim_act(a, &cmd);
                let may_fail =
                    matches!(a, Act::Put(_) | Act::Join | Act::ReplaceChar(_) | Act::ToggleChar | Act::Increment(_));
                self.vim.failed |= !done && may_fail;
                done.then_some(cmd)
            }
            Kind::Select(o, around) => {
                self.vim_select(o, around);
                None
            }
            Kind::VisualOp(op, whole) => {
                // `X` deletes whole lines, but of a block only the block.
                let block = op == Op::Delete && self.vim.mode == Mode::Visual(VKind::Block);
                self.vim_visual_op(op, whole && !block, &cmd)
            }
            Kind::VisualToEnd(op) => {
                let block = self.vim.mode == Mode::Visual(VKind::Block);
                if block && op != Op::Yank {
                    self.vim.goal = Some(usize::MAX);
                    self.vim_settle();
                }
                self.vim_visual_op(op, !block, &cmd)
            }
        };
        let inserting = matches!(self.vim.mode, Mode::Insert | Mode::Replace);
        if changes && !repeat {
            if let Some(r) = record {
                if inserting {
                    self.vim.change = Some((r, size));
                } else if self.active_doc().map(|d| d.doc.version()) != version {
                    self.vim.last_change = Some(LastChange { cmd: r, typed: Vec::new(), size });
                }
            }
        }
        if owner && !inserting {
            self.vim_end_group();
        }
        if !inserting {
            self.vim_settle();
        }
    }

    /// After a command: Normal carets sit on a char, Visual selections follow anchor and caret.
    fn vim_settle(&mut self) {
        let i = self.active;
        let tab = self.settings.tab_width;
        let Some(dv) = self.docs.get_mut(i) else { return };
        match self.vim.mode {
            Mode::Normal => {
                let rope = dv.doc.rope();
                let sels = dv.doc.sels().map(|s| {
                    let p = v::clamp_normal(rope, s.head);
                    Selection { anchor: p, head: p, goal: s.goal }
                });
                if sels != *dv.doc.sels() {
                    dv.doc.set_sels(sels);
                }
            }
            Mode::Visual(kind) => {
                let len = dv.doc.rope().len_chars();
                self.vim.vis = (self.vim.vis.0.min(len), self.vim.vis.1.min(len));
                dv.doc.set_sels(visual_sels(dv.doc.rope(), kind, self.vim.vis, self.vim.goal, tab));
                self.vim.vis_sels = Some(dv.doc.sels().clone());
                let r = dv.doc.rope();
                let (a, b) = (r.char_to_line(self.vim.vis.0), r.char_to_line(self.vim.vis.1));
                self.vim.last_visual = Some((a.min(b), a.max(b)));
            }
            Mode::Insert | Mode::Replace => {}
        }
        dv.view.follow = true;
    }

    /// A selection made outside Vim (mouse, `Ctrl+W`) starts Visual mode; one that disappeared
    /// ends it; a click after a line end moves onto its last char.
    pub(crate) fn vim_sync(&mut self) {
        if !self.vim.on || self.vim.cmdline.is_some() {
            return;
        }
        let Some(dv) = self.docs.get(self.active) else { return };
        let sels = dv.doc.sels();
        let p = sels.primary();
        match self.vim.mode {
            Mode::Visual(_) if self.vim.vis_sels.as_ref() == Some(sels) => {}
            // Several selections (Alt+J), a live template or an in-place rename: typing replaces
            // them, as IdeaVim does.
            Mode::Normal | Mode::Visual(_)
                if (sels.len() > 1 && sels.ranges().iter().any(|s| !s.is_empty()))
                    || dv.template.is_some()
                    || dv.rename.is_some() =>
            {
                self.vim.keys.clear();
                self.begin_insert(1, false);
            }
            Mode::Normal | Mode::Visual(_) if !p.is_empty() => {
                self.vim.mode = Mode::Visual(VKind::Char);
                self.vim.vis = if p.head > p.anchor { (p.anchor, p.head - 1) } else { (p.anchor - 1, p.head) };
                self.vim.goal = None;
                self.vim_settle();
            }
            Mode::Visual(_) => {
                self.vim.mode = Mode::Normal;
                self.vim_settle();
            }
            Mode::Normal => {
                let rope = dv.doc.rope();
                if sels.ranges().iter().any(|s| v::clamp_normal(rope, s.head) != s.head) {
                    self.vim_settle();
                }
            }
            Mode::Insert | Mode::Replace => {}
        }
    }

    /// An error that also stops a running macro.
    fn vim_fail(&mut self, msg: impl Into<String>) {
        self.vim.failed = true;
        self.set_error(msg);
    }

    fn rope(&self) -> Option<Rope> {
        self.active_doc().map(|d| d.doc.rope().clone())
    }

    fn head(&self) -> usize {
        match self.vim.mode {
            Mode::Visual(_) => self.vim.vis.1,
            _ => self.active_doc().map_or(0, |d| d.doc.sels().primary().head),
        }
    }

    fn set_carets(&mut self, carets: Vec<Selection>, primary: usize) {
        let i = self.active;
        if let Some(dv) = self.docs.get_mut(i) {
            if !carets.is_empty() {
                dv.doc.set_sels(Selections::new(carets, primary));
                dv.view.follow = true;
            }
        }
    }

    fn set_caret(&mut self, pos: usize) {
        self.set_carets(vec![Selection::caret(pos)], 0);
    }

    /// Applies `changes`; the carets are positions before the change. False when nothing changed.
    fn vim_edit(&mut self, changes: Vec<Change>, carets: &[usize], assoc: Assoc) -> bool {
        let before = self.active_doc().map(|d| d.doc.version());
        if changes.is_empty() {
            return false;
        }
        actions::edit_op(self, |d, _| {
            let tx = Transaction::new(d.rope(), changes.clone());
            let sels: Vec<Selection> = carets.iter().map(|&p| Selection::caret(tx.map_pos(p, assoc))).collect();
            let sels = if sels.is_empty() { d.sels().clone() } else { Selections::new(sels, 0) };
            Some(Edit::new(tx, sels))
        });
        self.active_doc().map(|d| d.doc.version()) != before
    }

    // ---- motions ----

    /// Target of `m` from `pos`; `None` when it cannot move.
    fn resolve(&mut self, m: Motion, pos: usize, count: Option<usize>, op: bool) -> Option<usize> {
        let i = self.active;
        let rope = self.rope()?;
        let n = count.unwrap_or(1);
        let last = v::last_text_line(&rope);
        let line = rope.char_to_line(pos.min(rope.len_chars()));
        let tab = self.settings.tab_width;
        match m {
            Motion::Up | Motion::Down => {
                // Closed folds count as one line (as in Vim).
                let view = self.docs.get(i).map(|d| d.view.clone()).unwrap_or_default();
                let mut target = line;
                for _ in 0..n.min(rope.len_lines()) {
                    match view.step_line(target, m == Motion::Down, last) {
                        Some(t) => target = t,
                        None => break,
                    }
                }
                if target == line {
                    return None;
                }
                let col = self.vim.goal.unwrap_or_else(|| visual_col(&rope, pos, tab));
                self.vim.goal = Some(col);
                Some(pos_at_col(&rope, target, col, tab))
            }
            Motion::RepeatFind(rev) => {
                let (c, fwd, till) = self.vim.last_find?;
                v::find_char(&rope, pos, c, fwd != rev, till, n, true)
            }
            Motion::Find(c, fwd, till) => {
                self.vim.last_find = Some((c, fwd, till));
                v::target(&rope, pos, m, count, op)
            }
            Motion::MatchPair => match count {
                Some(c) => {
                    let l = ((c.min(100) * (last + 1)).div_ceil(100)).saturating_sub(1);
                    Some(first_non_ws(&rope, l.min(last)))
                }
                None => {
                    let list = self.docs.get_mut(i)?.bracket_list().to_vec();
                    v::match_pair(&rope, &list, pos)
                }
            },
            Motion::ScreenTop | Motion::ScreenMid | Motion::ScreenBottom => {
                // Lines on screen (folds and wrapped rows count as they are shown).
                let mut shown: Vec<usize> = self
                    .docs
                    .get(i)?
                    .view
                    .visible_rows(&rope, self.settings.tab_width)
                    .iter()
                    .map(|r| r.line)
                    .collect();
                shown.dedup();
                // The empty row after a final line break is no line for Vim.
                shown.retain(|&l| l <= last);
                let k = (n - 1).min(shown.len().saturating_sub(1));
                let l = match m {
                    Motion::ScreenTop => shown.get(k),
                    Motion::ScreenBottom => shown.len().checked_sub(k + 1).and_then(|j| shown.get(j)),
                    _ => shown.get(shown.len().saturating_sub(1) / 2),
                };
                Some(first_non_ws(&rope, (*l?).min(last)))
            }
            Motion::Scroll(down, half) => {
                let tab = self.settings.tab_width;
                let dv = self.docs.get_mut(i)?;
                let h = dv.view.height.max(2);
                let step = (if half { h / 2 } else { h.saturating_sub(2).max(1) }) as isize;
                let step = if down { step } else { -step };
                let to = dv.view.rows_step(&rope, rope.line_to_char(line), step, 0, tab);
                let target = rope.char_to_line(to);
                if target == line {
                    return None;
                }
                dv.view.scroll(step, &rope);
                Some(first_non_ws(&rope, target))
            }
            Motion::Search(rev) => {
                let (pat, fwd) = self.vim.search.clone()?;
                self.vim.highlight = true;
                self.search_from(pos, &pat, fwd != rev, n)
            }
            Motion::Star(fwd) => {
                let (a, b, word) = v::star_word(&rope, pos)?;
                let text = regex_escape(&rope.slice(a..b).to_string());
                let pat = if word { format!(r"\b{text}\b") } else { text };
                self.vim.search = Some((pat.clone(), fwd));
                self.vim.highlight = true;
                self.search_from(a, &pat, fwd, n)
            }
            Motion::Mark(c, exact) => {
                let path = self.active_doc()?.doc.path.clone();
                let Some(&p) = self.vim.marks.get(&(path, c)) else {
                    self.set_error(format!("Marke nicht gesetzt: {c}"));
                    return None;
                };
                let p = p.min(rope.len_chars());
                Some(if exact { p } else { first_non_ws(&rope, rope.char_to_line(p)) })
            }
            _ => v::target(&rope, pos, m, count, op),
        }
    }

    fn search_from(&mut self, pos: usize, pat: &str, forward: bool, n: usize) -> Option<usize> {
        let rope = self.rope()?;
        let q = Query { text: pat.to_string(), case_sensitive: true, whole_words: false, regex: true };
        let re = match q.compile() {
            Ok(Some(re)) => re,
            Ok(None) => return None,
            Err(e) => {
                self.set_error(format!("Ungültiges Suchmuster: {e}"));
                return None;
            }
        };
        // Every match start, not `find_all`'s list for highlighting: that one stops at 10 000, and
        // `n` past its end would wrap to the first match.
        let text = rope.to_string();
        let matches: Vec<usize> =
            re.find_iter(&text).filter(|m| !m.is_empty()).map(|m| rope.byte_to_char(m.start())).collect();
        if matches.is_empty() {
            self.set_error(format!("Muster nicht gefunden: {pat}"));
            return None;
        }
        let mut p = pos;
        let mut wrapped = false;
        for _ in 0..n {
            let next = if forward {
                matches.get(matches.partition_point(|&m| m <= p)).or_else(|| {
                    wrapped = true;
                    matches.first()
                })
            } else {
                matches.partition_point(|&m| m < p).checked_sub(1).map(|i| &matches[i]).or_else(|| {
                    wrapped = true;
                    matches.last()
                })
            };
            p = *next?;
        }
        if wrapped {
            self.set_status(if forward {
                "Suche am Ende, weiter am Anfang"
            } else {
                "Suche am Anfang, weiter am Ende"
            });
        }
        Some(p)
    }

    fn jump_motion(m: Motion) -> bool {
        matches!(
            m,
            Motion::FirstLine
                | Motion::LastLine
                | Motion::Search(_)
                | Motion::Star(_)
                | Motion::MatchPair
                | Motion::Mark(..)
                | Motion::ParaFwd
                | Motion::ParaBack
                | Motion::ScreenTop
                | Motion::ScreenMid
                | Motion::ScreenBottom
        )
    }

    fn vim_move(&mut self, m: Motion, count: Option<usize>) {
        if !matches!(m, Motion::Up | Motion::Down) {
            self.vim.goal = if m == Motion::LineEnd { Some(usize::MAX) } else { None };
        }
        let Some(dv) = self.active_doc() else { return };
        let path = dv.doc.path.clone();
        let old = self.head();
        let old_line = dv.doc.rope().char_to_line(old.min(dv.doc.rope().len_chars()));
        let end = line_end(dv.doc.rope(), v::last_text_line(dv.doc.rope()));
        let moved = if let Mode::Visual(_) = self.vim.mode {
            let t = self.resolve(m, self.vim.vis.1, count, false);
            if let Some(t) = t {
                // At the end of the text the selection ends on the last char: the final line break
                // is not part of it.
                let end_of_text = self.rope().filter(|_| t >= end);
                self.vim.vis.1 = end_of_text.map_or(t, |r| v::clamp_normal(&r, t));
            }
            t
        } else {
            let sels: Vec<Selection> = dv.doc.sels().ranges().to_vec();
            let primary = dv.doc.sels().primary_index();
            let goal = self.vim.goal;
            let mut out = Vec::new();
            let mut moved = None;
            for (k, s) in sels.iter().enumerate() {
                if k != primary && !matches!(m, Motion::Up | Motion::Down) && Self::app_motion(m) {
                    continue;
                }
                self.vim.goal = if matches!(m, Motion::Up | Motion::Down) { s.goal } else { goal };
                let t = self.resolve(m, s.head, count, false);
                if k == primary {
                    moved = t;
                }
                let p = t.unwrap_or(s.head);
                out.push(Selection { anchor: p, head: p, goal: self.vim.goal });
            }
            let primary = out.iter().position(|s| Some(s.head) == moved).unwrap_or(0);
            self.set_carets(out, primary);
            moved
        };
        let stuck = |t: usize| match m {
            Motion::Left | Motion::Right | Motion::WordBack(_) | Motion::WordEndBack(_) => t == old,
            Motion::WordFwd(_) | Motion::WordEnd(_) => t == old || t >= end,
            _ => false,
        };
        self.vim.failed |= moved.is_none_or(stuck);
        if let Some(t) = moved {
            if Self::jump_motion(m) {
                if let Some(dv) = self.active_doc() {
                    if dv.doc.rope().char_to_line(t.min(dv.doc.rope().len_chars())) != old_line {
                        self.push_back((path, old));
                        self.forward.clear();
                    }
                }
            }
        }
    }

    /// Motions that need the screen, search or marks: only the primary caret moves.
    fn app_motion(m: Motion) -> bool {
        matches!(
            m,
            Motion::Search(_)
                | Motion::Star(_)
                | Motion::Mark(..)
                | Motion::ScreenTop
                | Motion::ScreenMid
                | Motion::ScreenBottom
                | Motion::Scroll(..)
                | Motion::MatchPair
        )
    }

    // ---- operators ----

    /// Range of an operator at `pos`: from, to (exclusive), whole lines.
    fn op_range(&mut self, op: Op, t: Target, pos: usize, count: Option<usize>) -> Option<(usize, usize, bool)> {
        let rope = self.rope()?;
        let n = count.unwrap_or(1);
        match t {
            Target::Lines => {
                let line = rope.char_to_line(pos);
                let l2 = (line + n - 1).min(v::last_text_line(&rope));
                Some((line_start(&rope, line), line_start(&rope, l2), true))
            }
            Target::Object(o, around) => {
                if op == Op::Change && matches!(o, Object::Word(_)) && ch(&rope, pos) == '\n' {
                    // `ciw` on an empty line starts Insert there (as in Vim): the typed text must
                    // never run as Normal-mode commands.
                    return Some((pos, pos, false));
                }
                let list = self.docs.get_mut(self.active)?.bracket_list().to_vec();
                let r = v::object_range(&rope, pos, o, around, &list)?;
                // `ci(` between empty brackets still starts Insert there.
                (r.0 < r.1 || r.2 || op == Op::Change).then_some(r)
            }
            Target::Motion(m) => {
                if op == Op::Change {
                    if let Motion::WordFwd(big) = m {
                        if !ch(&rope, pos).is_whitespace() {
                            // `cw` changes to the end of the word, like `ce`.
                            let word_end = v::object_range(&rope, pos, Object::Word(big), false, &[]).map(|r| r.1);
                            let end = if word_end == Some(pos + 1) {
                                if n == 1 {
                                    pos
                                } else {
                                    v::target(&rope, pos, Motion::WordEnd(big), Some(n - 1), true)?
                                }
                            } else {
                                v::target(&rope, pos, Motion::WordEnd(big), count, true)?
                            };
                            // Past the last word of the text `e` stops on the final line break: it stays.
                            return Some((pos, end + usize::from(ch(&rope, end) != '\n'), false));
                        }
                    }
                }
                let target = match m {
                    // After an operator `w` ends at the end of its line (`dw` on a line's last word).
                    Motion::WordFwd(big) => v::word_fwd_op(&rope, pos, big, n),
                    _ => self.resolve(m, pos, count, true)?,
                };
                let (from, mut to) = (pos.min(target), pos.max(target));
                if m.linewise() {
                    return Some((from, to, true));
                }
                // As in Vim: a delete over several lines from the indent up to a line end takes
                // whole lines (`d2e`, `2d$`, `d%` on a lone `{`), no empty line stays.
                let whole = |from: usize, to: usize| {
                    let (lf, lt) = (rope.char_to_line(from), rope.char_to_line(to));
                    let le = line_end(&rope, lt);
                    op == Op::Delete
                        && lt > lf
                        && from <= first_non_ws(&rope, lf)
                        && rope.slice(to.min(le)..le).chars().all(|c| c == ' ' || c == '\t')
                };
                if m.inclusive() {
                    if ch(&rope, to) != '\n' && to < rope.len_chars() {
                        to += 1;
                    }
                    return Some((from, to, whole(from, to)));
                }
                let (lf, lt) = (rope.char_to_line(from), rope.char_to_line(to));
                if lt > lf && to == line_start(&rope, lt) && to > from {
                    // An exclusive motion that ends at a line start stops at the line end before;
                    // starting at or before the first non-blank it takes whole lines (`d}`).
                    if from <= first_non_ws(&rope, lf) {
                        return Some((from, line_end(&rope, lt - 1), true));
                    }
                    to = line_end(&rope, lt - 1);
                }
                Some((from, to, whole(from, to)))
            }
        }
    }

    fn vim_op(&mut self, op: Op, t: Target, cmd: &Cmd) -> bool {
        let Some(dv) = self.active_doc() else { return false };
        let heads: Vec<usize> = dv.doc.sels().ranges().iter().map(|s| s.head).collect();
        let primary = dv.doc.sels().primary_index();
        let mut ranges = Vec::new();
        for (k, h) in heads.iter().enumerate() {
            match self.op_range(op, t, *h, cmd.count) {
                Some(r) => ranges.push(r),
                None if k == primary => {
                    self.vim.failed = true;
                    return false;
                }
                None => {}
            }
        }
        if ranges.is_empty() {
            return false;
        }
        let head = heads[primary];
        let line = self.rope().map_or(0, |r| r.char_to_line(head.min(r.len_chars())));
        let done = self.apply_op(op, ranges, cmd.reg, VKind::Char);
        if done && t == Target::Lines && op == Op::Yank {
            self.set_caret(head);
        }
        if done && t == Target::Lines && matches!(op, Op::Lower | Op::Upper | Op::Toggle) {
            if let Some(r) = self.rope() {
                // `guu` `gUU` `g~~`: the caret goes back to the first non-blank, as in Vim (case
                // changes add no lines, and the indent before it keeps its length).
                self.set_caret(head.min(first_non_ws(&r, line.min(last_line(&r)))));
            }
        }
        done
    }

    /// Runs an operator on ranges `(from, to, whole lines)`; `kind` is what they were selected as.
    fn apply_op(&mut self, op: Op, ranges: Vec<(usize, usize, bool)>, reg: Option<char>, kind: VKind) -> bool {
        let Some(rope) = self.rope() else { return false };
        let linewise = ranges.iter().any(|r| r.2);
        let kind = if linewise { VKind::Line } else { kind };
        // Whole lines become line numbers; char ranges stay; both sorted and merged.
        let mut spans: Vec<(usize, usize)> = Vec::new();
        let mut line_ranges: Vec<(usize, usize)> = Vec::new();
        for (a, b, lw) in &ranges {
            if *lw || linewise {
                let (l1, l2) = (rope.char_to_line(*a), rope.char_to_line((*b).min(rope.len_chars())));
                line_ranges.push((l1.min(l2), l1.max(l2)));
            } else {
                spans.push((*a, *b));
            }
        }
        line_ranges.sort_unstable();
        line_ranges.dedup_by(|b, a| {
            if b.0 <= a.1 + 1 {
                a.1 = a.1.max(b.1);
                true
            } else {
                false
            }
        });
        if linewise {
            spans = line_ranges.iter().map(|&(l1, l2)| line_span(&rope, l1, l2)).collect();
        }
        spans.sort_unstable();
        spans.dedup_by(|b, a| {
            if b.0 < a.1 {
                a.1 = a.1.max(b.1);
                true
            } else {
                false
            }
        });
        let text = if linewise {
            line_ranges.iter().map(|&(l1, l2)| lines_text(&rope, l1, l2)).collect::<String>()
        } else {
            spans.iter().map(|&(a, b)| rope.slice(a..b).to_string()).collect::<Vec<_>>().join("\n")
        };
        // Where the caret goes after `y` and case changes: the start of the motion or selection.
        let start = ranges.iter().map(|r| r.0).min().unwrap_or(0);
        if op != Op::Change && spans.iter().all(|s| s.0 >= s.1) {
            // Nothing to work on (`x` on an empty line): registers stay as they are.
            return false;
        }
        match op {
            Op::Yank => {
                let n = line_ranges.iter().map(|r| r.1 - r.0 + 1).sum::<usize>();
                self.set_reg(reg, text, kind, true);
                if linewise && n > 2 {
                    self.set_status(format!("{n} Zeilen kopiert"));
                }
                self.set_caret(start);
                true
            }
            Op::Delete => {
                let changes: Vec<Change> =
                    spans.iter().map(|&(a, b)| Change { from: a, to: b, text: String::new() }).collect();
                let carets: Vec<usize> = spans.iter().map(|s| s.0).collect();
                let done = self.vim_edit(changes, &carets, Assoc::Before);
                // A refused edit (read-only file) deleted nothing: the register keeps its text.
                if done {
                    self.set_reg(reg, text, kind, false);
                }
                if done && linewise {
                    let n = line_ranges.iter().map(|r| r.1 - r.0 + 1).sum::<usize>();
                    if n > 2 {
                        self.set_status(format!("{n} Zeilen gelöscht"));
                    }
                    self.carets_to_first_non_blank();
                }
                done
            }
            Op::Change => {
                let done = if linewise {
                    let mut changes = Vec::new();
                    let mut carets = Vec::new();
                    for &(l1, l2) in &line_ranges {
                        let ind = indent_of(&rope, l1);
                        let s = line_start(&rope, l1);
                        changes.push(Change { from: s, to: line_end(&rope, l2), text: ind.clone() });
                        carets.push(s);
                    }
                    let done = self.vim_edit(changes, &carets, Assoc::Before);
                    if let Some(dv) = self.active_doc() {
                        let r = dv.doc.rope();
                        let sels: Vec<Selection> = dv
                            .doc
                            .sels()
                            .ranges()
                            .iter()
                            .map(|s| Selection::caret(line_end(r, r.char_to_line(s.head))))
                            .collect();
                        self.set_carets(sels, 0);
                    }
                    done
                } else {
                    let changes: Vec<Change> =
                        spans.iter().map(|&(a, b)| Change { from: a, to: b, text: String::new() }).collect();
                    let carets: Vec<usize> = spans.iter().map(|s| s.0).collect();
                    if changes.iter().all(|c| c.from == c.to) {
                        self.set_carets(carets.iter().map(|&p| Selection::caret(p)).collect(), 0);
                        true
                    } else {
                        self.vim_edit(changes, &carets, Assoc::Before)
                    }
                };
                // `ci(` in empty brackets and `s` on an empty line take no text: what was copied stays.
                if done && !text.is_empty() {
                    self.set_reg(reg, text, kind, false);
                }
                self.begin_insert(1, false);
                true
            }
            Op::Indent | Op::Outdent | Op::Comment => {
                let head = self.head();
                let lr = if line_ranges.is_empty() {
                    spans
                        .iter()
                        .map(|&(a, b)| (rope.char_to_line(a), rope.char_to_line(b.saturating_sub(1).max(a))))
                        .collect()
                } else {
                    line_ranges.clone()
                };
                // Vim never indents an empty line (`>>` there would leave trailing blanks).
                if op == Op::Indent
                    && lr.iter().all(|&(l1, l2)| l1 == l2 && line_start(&rope, l1) == line_end(&rope, l1))
                {
                    return false;
                }
                let sels: Vec<Selection> =
                    lr.iter().map(|&(l1, l2)| Selection::new(line_start(&rope, l1), line_end(&rope, l2))).collect();
                self.set_carets(sels, 0);
                let before = self.active_doc().map(|d| d.doc.version());
                match op {
                    Op::Indent => actions::edit_op(self, |d, st| Some(edit::indent_lines(d, st))),
                    Op::Outdent => actions::edit_op(self, |d, st| Some(edit::unindent_lines(d, st))),
                    _ => actions::edit_op(self, lines::comment_line),
                };
                let done = self.active_doc().map(|d| d.doc.version()) != before;
                if op == Op::Comment {
                    let p = self.active_doc().map_or(head, |d| d.doc.rope().len_chars().min(head));
                    self.set_caret(p);
                } else {
                    let p = self.rope().map_or(0, |r| first_non_ws(&r, lr[0].0.min(v::last_text_line(&r))));
                    self.set_caret(p);
                }
                done
            }
            Op::Lower | Op::Upper | Op::Toggle => {
                let conv = |s: &str| -> String {
                    match op {
                        Op::Lower => s.to_lowercase(),
                        Op::Upper => s.to_uppercase(),
                        _ => s
                            .chars()
                            .flat_map(|c| -> Vec<char> {
                                if c.is_lowercase() { c.to_uppercase().collect() } else { c.to_lowercase().collect() }
                            })
                            .collect(),
                    }
                };
                let changes: Vec<Change> = spans
                    .iter()
                    .map(|&(a, b)| Change { from: a, to: b, text: conv(&rope.slice(a..b).to_string()) })
                    .collect();
                let done = self.vim_edit(changes, &[start], Assoc::Before);
                self.set_caret(start);
                done
            }
        }
    }

    /// The primary caret is on the last line with text (no line below to join with).
    fn on_last_text_line(&self) -> bool {
        let Some(dv) = self.active_doc() else { return true };
        let r = dv.doc.rope();
        r.char_to_line(dv.doc.sels().primary().head.min(r.len_chars())) >= v::last_text_line(r)
    }

    fn carets_to_first_non_blank(&mut self) {
        let Some(dv) = self.active_doc() else { return };
        let r = dv.doc.rope();
        let last = v::last_text_line(r);
        let sels: Vec<Selection> = dv
            .doc
            .sels()
            .ranges()
            .iter()
            .map(|s| Selection::caret(first_non_ws(r, r.char_to_line(s.head).min(last))))
            .collect();
        self.set_carets(sels, 0);
    }

    // ---- registers ----

    fn set_reg(&mut self, reg: Option<char>, text: String, kind: VKind, yank: bool) {
        let linewise = kind == VKind::Line;
        match reg {
            Some('_') => return,
            Some(c) if c.is_ascii_uppercase() => {
                let e = self.vim.regs.entry(c.to_ascii_lowercase()).or_default();
                if e.1 == VKind::Line && !e.0.ends_with('\n') {
                    e.0.push('\n');
                }
                e.0.push_str(&text);
                if linewise {
                    e.1 = kind;
                }
            }
            Some(c) if c.is_ascii_lowercase() || c == '0' => {
                self.vim.regs.insert(c, (text.clone(), kind));
            }
            _ => {
                self.vim.clip = (text.clone(), kind);
                // Deletes (`x`, `dd`) would push every copied text out of the history.
                if yank {
                    self.clipboard.set(text.clone(), linewise);
                } else {
                    self.clipboard.set_quiet(text.clone(), linewise);
                }
            }
        }
        if yank && matches!(reg, None | Some('"' | '+' | '*')) {
            self.vim.regs.insert('0', (text, kind));
        }
    }

    fn get_reg(&mut self, reg: Option<char>) -> Option<(String, VKind)> {
        match reg {
            Some('_') => None,
            Some(c) if c.is_ascii_alphabetic() || c == '0' => self.vim.regs.get(&c.to_ascii_lowercase()).cloned(),
            _ => {
                let (t, lw) = self.clipboard.get();
                if t == self.vim.clip.0 && lw == (self.vim.clip.1 == VKind::Line) {
                    return Some(self.vim.clip.clone());
                }
                // Text from other programs may have CRLF breaks; the IDE paste drops the CR too.
                let t = t.replace("\r\n", "\n");
                let kind = if lw || t.ends_with('\n') { VKind::Line } else { VKind::Char };
                Some((t, kind))
            }
        }
    }

    // ---- actions ----

    fn vim_act(&mut self, a: Act, cmd: &Cmd) -> bool {
        let n = cmd.n();
        match a {
            Act::Insert(at) => {
                self.enter_insert(at, n);
                true
            }
            Act::Put(before) => self.put(before, cmd),
            Act::Join => {
                let mut done = false;
                if let Mode::Visual(_) = self.vim.mode {
                    self.vim.mode = Mode::Normal;
                    let Some(rope) = self.rope() else { return false };
                    let (a, c) = self.vim.vis;
                    let (l1, l2) = (rope.char_to_line(a.min(c)), rope.char_to_line(a.max(c)));
                    let l2 = l2.max(l1 + 1).min(last_line(&rope));
                    let tail = line_end(&rope, l2) - first_non_ws(&rope, l2);
                    if rope.char_to_line(a) == rope.char_to_line(c) {
                        let p = self.vim.vis.1;
                        self.set_caret(p);
                        if self.on_last_text_line() {
                            return false;
                        }
                    }
                    let before = self.active_doc().map(|d| d.doc.version());
                    actions::edit_op(self, |d, _| lines::join_lines(d));
                    if let Some(r) = self.rope() {
                        // The caret goes where the last line was joined.
                        let p = line_end(&r, l1).saturating_sub(tail).max(line_start(&r, l1));
                        self.set_caret(if p > line_start(&r, l1) && ch(&r, p - 1) == ' ' { p - 1 } else { p });
                    }
                    return self.active_doc().map(|d| d.doc.version()) != before;
                }
                for _ in 0..n.saturating_sub(1).max(1) {
                    // The last line joins nothing: the final line break is no line for Vim.
                    if self.on_last_text_line() {
                        break;
                    }
                    let before = self.active_doc().map(|d| d.doc.version());
                    actions::edit_op(self, |d, _| lines::join_lines(d));
                    done |= self.active_doc().map(|d| d.doc.version()) != before;
                }
                done
            }
            Act::ReplaceChar(c) => self.replace_chars(c, n),
            Act::ToggleChar => {
                let Some(rope) = self.rope() else { return false };
                let p = self.head();
                let e = line_end(&rope, rope.char_to_line(p));
                let to = (p + n).min(e);
                if to <= p {
                    return false;
                }
                let t: String = rope
                    .slice(p..to)
                    .chars()
                    .flat_map(|c| -> Vec<char> {
                        if c.is_lowercase() { c.to_uppercase().collect() } else { c.to_lowercase().collect() }
                    })
                    .collect();
                self.vim_edit(vec![Change { from: p, to, text: t }], &[to], Assoc::After)
            }
            Act::Undo | Act::Redo => {
                let id = if a == Act::Undo { "$Undo" } else { "$Redo" };
                for _ in 0..n {
                    actions::dispatch(self, id);
                }
                self.collapse_to_from();
                false
            }
            Act::Repeat => {
                self.repeat_change(cmd.count);
                false
            }
            Act::Visual(kind) => {
                self.visual(kind);
                false
            }
            Act::CmdLine(k) => {
                let text = if k == ':' && matches!(self.vim.mode, Mode::Visual(_)) {
                    self.vim.mode = Mode::Normal;
                    let p = self.vim.vis.1;
                    self.set_caret(p);
                    "'<,'>".to_string()
                } else if k == ':' && cmd.count.is_some() {
                    format!(".,.+{}", n - 1)
                } else {
                    String::new()
                };
                self.vim.cmdline = Some(CmdLine { kind: k, field: TextField::new(&text) });
                false
            }
            Act::ReplaceMode => {
                self.vim.mode = Mode::Replace;
                self.vim.replaced.clear();
                self.vim.session.clear();
                self.vim.insert_repeat = n - 1;
                self.vim.insert_newline = false;
                true
            }
            Act::ScrollTo(c) => {
                if c == 'z' {
                    actions::dispatch(self, "EditorScrollToCenter");
                } else {
                    let i = self.active;
                    if let Some(dv) = self.docs.get_mut(i) {
                        let rope = dv.doc.rope().clone();
                        let line = rope.char_to_line(dv.doc.sels().primary().head);
                        dv.view.top = line;
                        dv.view.top_sub = 0;
                        if c != 't' {
                            dv.view.scroll(1 - dv.view.height.max(1) as isize, &rope);
                        }
                        dv.view.follow = false;
                    }
                }
                false
            }
            Act::Back => {
                for _ in 0..n {
                    self.nav_back();
                }
                false
            }
            Act::Forward => {
                for _ in 0..n {
                    self.nav_forward();
                }
                false
            }
            Act::Increment(up) => {
                let Some(rope) = self.rope() else { return false };
                let d = n as i64 * if up { 1 } else { -1 };
                let Some((a, b, t)) = v::increment(&rope, self.head(), d) else { return false };
                let end = a + t.chars().count() - 1;
                let done = self.vim_edit(vec![Change { from: a, to: b, text: t }], &[a], Assoc::Before);
                self.set_caret(end);
                done
            }
            Act::SetMark(c) => {
                if let Some(path) = self.active_doc().map(|d| d.doc.path.clone()) {
                    let p = self.head();
                    self.vim.marks.insert((path, c), p);
                }
                false
            }
            Act::JumpBack => {
                self.nav_back();
                false
            }
            Act::Record(c) => {
                self.vim.recording = Some((c, Vec::new()));
                false
            }
            Act::StopRecord => {
                if let Some((c, mut keys)) = self.vim.recording.take() {
                    keys.pop();
                    self.vim.macros.insert(c, keys);
                }
                false
            }
            Act::Play(c) => {
                self.play(c, n);
                false
            }
            Act::Ide(id) => {
                if !actions::dispatch(self, id) {
                    if let Some(msg) = self.action_off_message(id) {
                        self.set_status(msg);
                    }
                }
                false
            }
            Act::WriteQuit | Act::Quit => {
                actions::dispatch(self, "CloseContent");
                false
            }
            Act::Escape => {
                if let Mode::Visual(_) = self.vim.mode {
                    self.vim.mode = Mode::Normal;
                    let p = self.vim.vis.1;
                    self.set_caret(p);
                } else if !actions::dispatch_popup(self, "EditorEscape") {
                    actions::dispatch(self, "EditorEscape");
                }
                false
            }
            Act::SwapEnds => {
                self.vim.vis = (self.vim.vis.1, self.vim.vis.0);
                self.vim.goal = None;
                false
            }
            Act::BlockInsert(append) => {
                let Some(dv) = self.active_doc() else { return false };
                let block = self.vim.mode == Mode::Visual(VKind::Block);
                let ranges = dv.doc.sels().ranges().to_vec();
                let primary = dv.doc.sels().primary();
                let rope = dv.doc.rope().clone();
                let tab = self.settings.tab_width;
                self.vim.mode = Mode::Normal;
                let mut start = None;
                if block {
                    // As in Vim: `I` leaves lines that end before the block alone, `A` pads them
                    // with blanks up to the block's right side (after `$` it appends at each end).
                    let (a, c) = self.vim.vis;
                    let (ca, cc) = (visual_col(&rope, a, tab), visual_col(&rope, c, tab));
                    let (left, right) = (ca.min(cc), ca.max(cc));
                    let dollar = self.vim.goal == Some(usize::MAX);
                    let mut carets = Vec::new();
                    let mut pads = Vec::new();
                    for s in &ranges {
                        let le = line_end(&rope, rope.char_to_line(s.from()));
                        let end_col = visual_col(&rope, le, tab);
                        if append && !dollar && end_col <= right {
                            pads.push(Change { from: le, to: le, text: " ".repeat(right + 1 - end_col) });
                            carets.push(le);
                        } else if append {
                            carets.push(s.to());
                        } else if end_col >= left {
                            carets.push(s.from());
                        }
                    }
                    if carets.is_empty() {
                        carets.push(primary.from());
                    }
                    start = Some(if append { ranges[0].from() } else { carets[0] });
                    if pads.is_empty() {
                        self.set_carets(carets.into_iter().map(Selection::caret).collect(), 0);
                    } else {
                        self.vim_edit(pads, &carets, Assoc::After);
                    }
                } else {
                    self.set_caret(if append { primary.to() } else { primary.from() });
                }
                self.begin_insert(1, false);
                self.vim.block_insert = block;
                self.vim.block_start = start;
                true
            }
        }
    }

    /// Selections that remain after a command in Normal mode become carets at their start.
    fn collapse_to_from(&mut self) {
        let Some(dv) = self.active_doc() else { return };
        if dv.doc.sels().ranges().iter().any(|s| !s.is_empty()) {
            let sels: Vec<Selection> = dv.doc.sels().ranges().iter().map(|s| Selection::caret(s.from())).collect();
            let p = dv.doc.sels().primary_index();
            self.set_carets(sels, p);
        }
    }

    fn begin_insert(&mut self, n: usize, newline: bool) {
        self.vim.mode = Mode::Insert;
        self.vim.session.clear();
        self.vim.moved = false;
        self.vim.insert_repeat = n.saturating_sub(1);
        self.vim.insert_newline = newline;
        self.vim.block_insert = false;
        self.vim.block_start = None;
    }

    fn enter_insert(&mut self, at: Ins, n: usize) {
        let Some(dv) = self.active_doc() else { return };
        let rope = dv.doc.rope().clone();
        match at {
            Ins::Below => {
                actions::dispatch(self, "EditorStartNewLine");
            }
            Ins::Above => {
                actions::dispatch(self, "EditorStartNewLineBefore");
            }
            _ => {
                let sels: Vec<Selection> = dv
                    .doc
                    .sels()
                    .ranges()
                    .iter()
                    .map(|s| {
                        let p = s.head;
                        let line = rope.char_to_line(p);
                        Selection::caret(match at {
                            Ins::After if ch(&rope, p) != '\n' => p + 1,
                            Ins::LineStart => first_non_ws(&rope, line),
                            Ins::LineEnd => line_end(&rope, line),
                            _ => p,
                        })
                    })
                    .collect();
                let p = dv.doc.sels().primary_index();
                self.set_carets(sels, p);
            }
        }
        self.begin_insert(n, matches!(at, Ins::Below | Ins::Above));
    }

    /// Esc in Insert or Replace mode.
    fn leave_insert(&mut self) {
        // Esc ends a rename by keeping the new name (in the IDE Esc would undo it).
        let key = if self.in_inplace_rename() { "EditorEnter" } else { "EditorEscape" };
        actions::dispatch_popup(self, key);
        self.completion = None;
        self.signature = None;
        let keys = self.vim.session.clone();
        let reps = std::mem::take(&mut self.vim.insert_repeat);
        if reps > 0 && !keys.is_empty() && self.start_replay() {
            let total = keys.iter().map(Input::cost).sum::<usize>().saturating_mul(reps);
            if total > self.vim.budget {
                self.set_error("Zu viel zu wiederholen (Zähler zu groß)");
            } else {
                let mode = self.vim.mode;
                for _ in 0..reps {
                    if self.vim.insert_newline {
                        self.vim_feed(&Input::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)));
                    }
                    for k in &keys {
                        self.vim_feed(k);
                    }
                    self.vim.mode = mode;
                }
            }
        }
        self.vim.session = keys;
        if self.vim.block_insert {
            if let Some(dv) = self.active_doc() {
                let first = dv.doc.sels().ranges()[0];
                self.set_carets(vec![first], 0);
            }
            self.vim.block_insert = false;
        }
        let block_start = self.vim.block_start.take();
        self.record_insert();
        self.vim.moved = false;
        self.vim.mode = Mode::Normal;
        self.vim_end_group();
        // The caret steps back onto the last typed char.
        if let Some(p) = block_start {
            self.set_caret(p.min(self.rope().map_or(0, |r| r.len_chars())));
        } else if let Some(dv) = self.active_doc() {
            let r = dv.doc.rope();
            let sels: Vec<Selection> = dv
                .doc
                .sels()
                .ranges()
                .iter()
                .map(|s| {
                    let ls = line_start(r, r.char_to_line(s.head));
                    Selection::caret(if s.head > ls { s.head - 1 } else { s.head })
                })
                .collect();
            let p = dv.doc.sels().primary_index();
            self.set_carets(sels, p);
        }
        self.vim_settle();
    }

    /// A replayed key (`.`, counts, macros) goes the normal way, but is not recorded again.
    fn vim_feed(&mut self, k: &Input) {
        if self.vim.budget < k.cost() {
            self.vim.budget = 0;
            return self.set_error("Zu viel zu wiederholen");
        }
        self.vim.budget -= k.cost();
        self.vim.depth += 1;
        match k {
            Input::Key(k) => self.handle_key(*k),
            Input::Paste(t) => self.handle_event(Event::Paste(t.to_string())),
        }
        self.vim.depth -= 1;
    }

    fn start_replay(&mut self) -> bool {
        if self.vim.depth >= MAX_DEPTH {
            self.set_error("Makro/Wiederholung zu tief verschachtelt");
            return false;
        }
        if self.vim.depth == 0 {
            self.vim.budget = MAX_MACRO_KEYS;
        }
        true
    }

    fn repeat_change(&mut self, count: Option<usize>) {
        let Some(mut lc) = self.vim.last_change.clone() else { return };
        if !self.start_replay() {
            return;
        }
        let mut cmd = lc.cmd;
        match (&mut lc.size, count) {
            // `Vd`, then `3.`: three lines.
            (Some(s), Some(n)) if s.kind == VKind::Line => s.down = n - 1,
            (None, Some(_)) => {
                // The new count also holds for the next `.`.
                cmd.count = count;
                if let Some(l) = &mut self.vim.last_change {
                    l.cmd.count = count;
                }
            }
            _ => {}
        }
        let owner = self.vim_begin_group();
        self.vim.depth += 1;
        if let Some(size) = lc.size {
            self.select_size(size);
        }
        self.vim_run(cmd, true);
        if matches!(self.vim.mode, Mode::Insert | Mode::Replace) {
            for k in &lc.typed {
                self.vim_feed(k);
            }
            self.leave_insert();
        }
        self.vim.depth -= 1;
        if owner {
            self.vim_end_group();
        }
        self.vim_settle();
    }

    fn play(&mut self, c: char, n: usize) {
        let c = if c == '@' {
            match self.vim.last_macro {
                Some(m) => m,
                None => return self.set_error("Noch kein Makro abgespielt"),
            }
        } else {
            c
        };
        let Some(keys) = self.vim.macros.get(&c).cloned() else {
            return self.vim_fail(format!("Makro @{c} ist leer"));
        };
        if !self.start_replay() {
            return;
        }
        self.vim.last_macro = Some(c);
        if self.vim.depth == 0 {
            self.vim.failed = false;
        }
        'outer: for _ in 0..n {
            for k in &keys {
                if self.vim.failed {
                    break 'outer;
                }
                if self.vim.budget == 0 {
                    self.set_error("Makro abgebrochen (zu viele Tasten)");
                    break 'outer;
                }
                self.vim_feed(k);
            }
        }
    }

    fn put(&mut self, before: bool, cmd: &Cmd) -> bool {
        let Some((mut text, kind)) = self.get_reg(cmd.reg) else { return false };
        if text.is_empty() {
            return false;
        }
        if kind == VKind::Line && !text.ends_with('\n') {
            text.push('\n');
        }
        let n = cmd.n();
        if text.chars().count().saturating_mul(n) > MAX_TEXT {
            self.set_error("Zu viel Text zum Einfügen (über 10 MB)");
            return false;
        }
        let Some(rope) = self.rope() else { return false };
        if let Mode::Visual(sel) = self.vim.mode {
            self.vim.mode = Mode::Normal;
            return self.put_over(&rope, sel, &text.repeat(n), kind, before);
        }
        let pos = self.head();
        let line = rope.char_to_line(pos);
        let at = if before || ch(&rope, pos) == '\n' { pos } else { pos + 1 };
        match kind {
            VKind::Line => {
                let body = text.repeat(n);
                let (at, body, target) = if before {
                    (line_start(&rope, line), body, line)
                } else if line < last_line(&rope) {
                    (line_start(&rope, line + 1), body, line + 1)
                } else {
                    (rope.len_chars(), format!("\n{}", body.strip_suffix('\n').unwrap_or(&body)), line + 1)
                };
                let done = self.vim_edit(vec![Change { from: at, to: at, text: body }], &[at], Assoc::Before);
                if let Some(r) = self.rope() {
                    self.set_caret(first_non_ws(&r, target.min(last_line(&r))));
                }
                done
            }
            VKind::Char => {
                let body = text.repeat(n);
                let caret = if body.contains('\n') { at } else { at + body.chars().count() - 1 };
                let done = self.vim_edit(vec![Change { from: at, to: at, text: body }], &[at], Assoc::Before);
                self.set_caret(caret);
                done
            }
            VKind::Block => self.put_block(&rope, at, &text, n),
        }
    }

    /// `p` of a block: its rows go into the lines from `at` on, all at the same column.
    fn put_block(&mut self, rope: &Rope, at: usize, text: &str, n: usize) -> bool {
        let tab = self.settings.tab_width;
        let (line, col) = (rope.char_to_line(at), visual_col(rope, at, tab));
        let last = v::last_text_line(rope);
        let cells = |s: &str| s.chars().fold(0, |c, x| c + char_cols(x, c, tab));
        let width = text.split('\n').map(cells).max().unwrap_or(0);
        // Every row is padded to `width` and repeated: the register check in `put` saw less.
        if text.split('\n').count().saturating_mul(width.saturating_mul(n).saturating_add(col)) > MAX_TEXT {
            self.set_error("Zu viel Text zum Einfügen (über 10 MB)");
            return false;
        }
        let mut changes: Vec<Change> = Vec::new();
        // Rows below the last line become new lines there.
        let mut below = String::new();
        for (i, row) in text.split('\n').enumerate() {
            let l = line + i;
            let full = format!("{row}{}", " ".repeat(width - cells(row)));
            if l > last {
                below.push_str(&format!("\n{}{}{row}", " ".repeat(col), full.repeat(n - 1)));
                continue;
            }
            let (p, end) = (pos_at_col(rope, l, col, tab), line_end(rope, l));
            let body = if p < end {
                full.repeat(n)
            } else {
                format!("{}{}{row}", " ".repeat(col - visual_col(rope, end, tab)), full.repeat(n - 1))
            };
            changes.push(Change { from: p, to: p, text: body });
        }
        if !below.is_empty() {
            let end = line_end(rope, last);
            match changes.last_mut().filter(|c| c.from == end) {
                Some(c) => c.text.push_str(&below),
                None => changes.push(Change { from: end, to: end, text: below }),
            }
        }
        self.vim_edit(changes, &[at], Assoc::Before)
    }

    /// `p` in Visual mode: `body` replaces the selection, whose text goes to the unnamed register
    /// (never to the one put from: `viw"0p` works again and again); `P` keeps the register.
    fn put_over(&mut self, rope: &Rope, sel: VKind, body: &str, kind: VKind, before: bool) -> bool {
        let Some(dv) = self.active_doc() else { return false };
        let ranges: Vec<(usize, usize)> = dv.doc.sels().ranges().iter().map(|s| (s.from(), s.to())).collect();
        let (a, c) = self.vim.vis;
        let (l1, l2) = (rope.char_to_line(a.min(c)), rope.char_to_line(a.max(c)));
        let start = ranges[0].0;
        let mut changes: Vec<Change> =
            ranges.iter().map(|&(from, to)| Change { from, to, text: String::new() }).collect();
        // The line the caret goes to (first non-blank); else the char position.
        let mut line = None;
        let mut caret = start;
        if sel == VKind::Line {
            let text = if kind == VKind::Line { &body[..body.len() - 1] } else { body };
            changes = vec![Change { from: line_start(rope, l1), to: line_end(rope, l2), text: text.into() }];
            line = Some(l1);
        } else if kind == VKind::Line {
            if sel == VKind::Block {
                let end = line_end(rope, l2);
                let text = format!("\n{}", &body[..body.len() - 1]);
                match changes.last_mut().filter(|c| c.to == end) {
                    Some(c) => c.text = text,
                    None => changes.push(Change { from: end, to: end, text }),
                }
                line = Some(l2 + 1);
            } else {
                changes[0].text = format!("\n{body}");
                line = Some(l1 + 1);
            }
        } else if sel == VKind::Block && !body.contains('\n') {
            // Into every row: the register check in `put` counted one.
            if body.chars().count().saturating_mul(changes.len()) > MAX_TEXT {
                self.set_error("Zu viel Text zum Einfügen (über 10 MB)");
                return false;
            }
            changes.iter_mut().for_each(|c| c.text = body.into());
        } else if sel == VKind::Block && kind == VKind::Block && body.split('\n').count() <= changes.len() {
            changes.iter_mut().zip(body.split('\n')).for_each(|(c, row)| c.text = row.into());
        } else {
            changes[0].text = body.into();
            if !body.contains('\n') {
                caret = start + body.chars().count() - 1;
            }
        }
        let old = if sel == VKind::Line {
            lines_text(rope, l1, l2)
        } else {
            ranges.iter().map(|&(from, to)| rope.slice(from..to).to_string()).collect::<Vec<_>>().join("\n")
        };
        let done = self.vim_edit(changes, &[start], Assoc::Before);
        if done {
            let target = self.rope().zip(line).map(|(r, l)| first_non_ws(&r, l.min(last_line(&r))));
            self.set_caret(target.unwrap_or(caret));
        }
        if done && !before {
            self.set_reg(None, old, sel, false);
        }
        done
    }

    fn replace_chars(&mut self, c: char, n: usize) -> bool {
        let Some(rope) = self.rope() else { return false };
        let c = if c == '\r' { '\n' } else { c };
        if let Mode::Visual(_) = self.vim.mode {
            let Some(dv) = self.active_doc() else { return false };
            let changes: Vec<Change> = dv
                .doc
                .sels()
                .ranges()
                .iter()
                .map(|s| Change {
                    from: s.from(),
                    to: s.to(),
                    text: rope.slice(s.from()..s.to()).chars().map(|x| if x == '\n' { x } else { c }).collect(),
                })
                .collect();
            let first = changes.first().map_or(0, |c| c.from);
            self.vim.mode = Mode::Normal;
            return self.vim_edit(changes, &[first], Assoc::Before);
        }
        let p = self.head();
        let e = line_end(&rope, rope.char_to_line(p));
        if p + n > e {
            return false;
        }
        let text = if c == '\n' { "\n".to_string() } else { c.to_string().repeat(n) };
        let caret = if c == '\n' { p + 1 } else { p + n - 1 };
        let done = self.vim_edit(vec![Change { from: p, to: p + n, text }], &[p], Assoc::Before);
        self.set_caret(caret);
        done
    }

    // ---- Visual mode ----

    fn visual(&mut self, kind: VKind) {
        match self.vim.mode {
            Mode::Visual(k) if k == kind => {
                self.vim.mode = Mode::Normal;
                let p = self.vim.vis.1;
                self.set_caret(p);
            }
            Mode::Visual(_) => self.vim.mode = Mode::Visual(kind),
            _ => {
                let p = self.head();
                self.vim.vis = (p, p);
                self.vim.goal = None;
                self.vim.mode = Mode::Visual(kind);
            }
        }
    }

    fn vim_select(&mut self, o: Object, around: bool) {
        let Some(rope) = self.rope() else { return };
        let list = match self.docs.get_mut(self.active) {
            Some(dv) => dv.bracket_list().to_vec(),
            None => return,
        };
        let Some((a, b, lw)) = v::object_range(&rope, self.vim.vis.1, o, around, &list) else { return };
        if b <= a && !lw {
            return;
        }
        if lw {
            self.vim.mode = Mode::Visual(VKind::Line);
        }
        self.vim.vis = (a, b.saturating_sub(1).max(a));
    }

    /// Operator on the selection; returns the command `.` repeats (on a selection of the same size).
    fn vim_visual_op(&mut self, op: Op, whole: bool, cmd: &Cmd) -> Option<Cmd> {
        let Mode::Visual(kind) = self.vim.mode else { return None };
        let rope = self.rope()?;
        let linewise = whole || kind == VKind::Line;
        let (a, c) = self.vim.vis;
        let (from, to) = (a.min(c), a.max(c));
        let ranges: Vec<(usize, usize, bool)> = if linewise {
            // As in Vim the caret then stays where it went up to, else it goes to the line start.
            let l1 = rope.char_to_line(from);
            let from = if rope.char_to_line(a) > l1 { from } else { line_start(&rope, l1) };
            vec![(from, to, true)]
        } else if kind == VKind::Block {
            self.active_doc()?.doc.sels().ranges().iter().map(|s| (s.from(), s.to(), false)).collect()
        } else {
            vec![(from, (to + 1).min(rope.len_chars()), false)]
        };
        self.vim.mode = Mode::Normal;
        self.apply_op(op, ranges, cmd.reg, kind);
        if matches!(op, Op::Indent | Op::Outdent) {
            // `3>`: three steps (more than this is a typo).
            let (l1, l2) = (rope.char_to_line(from), rope.char_to_line(to));
            for _ in 1..cmd.n().min(100) {
                let Some(r) = self.rope() else { break };
                self.apply_op(op, vec![(line_start(&r, l1), line_start(&r, l2), true)], cmd.reg, kind);
            }
        }
        if op == Op::Change && kind == VKind::Block && !linewise {
            self.vim.block_insert = true;
            // Typing leaves lines alone that end before the block.
            let tab = self.settings.tab_width;
            let left = visual_col(&rope, a, tab).min(visual_col(&rope, c, tab));
            let l1 = rope.char_to_line(from);
            let carets = self.active_doc()?.doc.sels().ranges().to_vec();
            let inside = |k: usize| visual_col(&rope, line_end(&rope, l1 + k), tab) >= left;
            self.set_carets(carets.into_iter().enumerate().filter(|(k, _)| inside(*k)).map(|(_, s)| s).collect(), 0);
        }
        if kind == VKind::Block && self.vim.mode == Mode::Normal {
            if let Some(first) = self.active_doc().map(|d| d.doc.sels().ranges()[0]) {
                // Only Change keeps a caret per line (typing goes to every line).
                self.set_carets(vec![first], 0);
            }
        }
        (op != Op::Yank).then_some(*cmd)
    }

    fn visual_size(&self) -> Option<VisualSize> {
        let Mode::Visual(kind) = self.vim.mode else { return None };
        let rope = self.rope()?;
        let tab = self.settings.tab_width;
        let (from, to) = (self.vim.vis.0.min(self.vim.vis.1), self.vim.vis.0.max(self.vim.vis.1));
        let down = rope.char_to_line(to) - rope.char_to_line(from);
        let (a, b) = (visual_col(&rope, from, tab), visual_col(&rope, to, tab));
        let col = match kind {
            _ if self.vim.goal == Some(usize::MAX) => usize::MAX,
            VKind::Block => a.abs_diff(b),
            _ if down > 0 => b,
            _ => to - from,
        };
        Some(VisualSize { kind, down, col })
    }

    /// Selects as much text from the caret on as a repeated Visual command had.
    fn select_size(&mut self, s: VisualSize) {
        let Some(rope) = self.rope() else { return };
        let tab = self.settings.tab_width;
        let p = self.head();
        let line = rope.char_to_line(p);
        let l = (line + s.down).min(v::last_text_line(&rope));
        let end = match s.kind {
            _ if s.col == usize::MAX => line_end(&rope, l),
            VKind::Block => pos_at_col(&rope, l, visual_col(&rope, p, tab) + s.col, tab),
            _ if s.down > 0 => pos_at_col(&rope, l, s.col, tab),
            _ => v::clamp_normal(&rope, (p + s.col).min(line_end(&rope, l))),
        };
        self.vim.goal = (s.col == usize::MAX).then_some(s.col);
        self.vim.vis = (p, end);
        self.vim.mode = Mode::Visual(s.kind);
        self.vim_settle();
    }

    // ---- command line ----

    /// The terminal pastes into the editor or the command line: `.`, counts and macros repeat it.
    pub(crate) fn vim_record_paste(&mut self, text: &str) {
        if !self.vim.on || !self.vim_editing() {
            return;
        }
        let paste = Input::Paste(text.into());
        if let Some((_, keys)) = self.vim.recording.as_mut().filter(|_| self.vim.depth == 0) {
            keys.push(paste.clone());
        }
        if matches!(self.vim.mode, Mode::Insert | Mode::Replace) {
            self.vim.session.push(paste);
        }
    }

    pub(crate) fn vim_paste(&mut self, text: &str) -> bool {
        self.vim_record_paste(text);
        let Some(c) = &mut self.vim.cmdline else { return false };
        c.field.paste(text);
        true
    }

    fn cmdline_key(&mut self, k: &KeyEvent) {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        let Some(c) = &mut self.vim.cmdline else { return };
        match k.code {
            _ if is_escape(k) => {
                self.vim.cmdline = None;
                self.quit_armed = false;
            }
            KeyCode::Enter => {
                let c = self.vim.cmdline.take().expect("open");
                // A quit warning the `:` line came from is confirmed only by a forcing quit.
                self.quit_armed &= c.kind == ':' && FORCED_QUIT.contains(&c.field.text.trim());
                if c.kind == ':' {
                    self.ex(&c.field.text);
                } else {
                    self.search_cmd(c.kind, &c.field.text);
                }
            }
            KeyCode::Backspace if c.field.text.is_empty() => {
                self.vim.cmdline = None;
                self.quit_armed = false;
            }
            KeyCode::Char('u') if ctrl => c.field = TextField::new(""),
            KeyCode::Char('w') if ctrl => {
                c.field.apply(FieldKey::WordBackspace);
            }
            _ => {
                if let Some(fk) = myde_tui::input::field_key(k) {
                    c.field.apply(fk);
                }
            }
        }
    }

    fn search_cmd(&mut self, kind: char, text: &str) {
        let pat = if text.is_empty() {
            match &self.vim.search {
                Some((p, _)) => p.clone(),
                None => return self.set_error("Kein vorheriges Suchmuster"),
            }
        } else {
            v::pattern(text)
        };
        self.vim.search = Some((pat, kind == '/'));
        self.vim_run(Cmd { reg: None, count: None, kind: Kind::Move(Motion::Search(false)) }, false);
    }

    /// An Ex command (`:` line).
    fn ex(&mut self, line: &str) {
        let line = line.trim().trim_start_matches(':').trim_start();
        if line.is_empty() {
            return;
        }
        let Some(rope) = self.rope() else { return };
        let cur = rope.char_to_line(self.head().min(rope.len_chars()));
        let last = v::last_text_line(&rope);
        let (range, rest) = match v::parse_range(line, cur, last, self.vim.last_visual) {
            Ok(r) => r,
            Err(e) => return self.vim_fail(e),
        };
        let rest = rest.trim();
        // `:99` goes to the last line; a command never runs on other lines than the ones named.
        let range = match range {
            Some((_, b)) if b > last && !rest.is_empty() => return self.vim_fail("Ungültiger Bereich"),
            r => r.map(|(a, b)| (a.min(last), b.min(last))),
        };
        if let Some(sub) = v::parse_substitute(rest) {
            return match sub {
                Ok(s) => self.substitute(range.unwrap_or((cur, cur)), s),
                Err(e) => self.vim_fail(e),
            };
        }
        let (name, arg) = rest.split_once(char::is_whitespace).map_or((rest, ""), |(a, b)| (a, b.trim()));
        match name {
            "" => {
                if let Some((_, b)) = range {
                    if let Some(path) = self.active_doc().map(|d| d.doc.path.clone()) {
                        let here = self.head();
                        self.push_back((path, here));
                        self.forward.clear();
                    }
                    self.vim.mode = Mode::Normal;
                    self.set_caret(first_non_ws(&rope, b));
                    self.vim_settle();
                }
            }
            // Writing lines or into another file is not supported: never save the whole buffer
            // to its own file instead of what was asked.
            "w" | "write" | "w!" | "wq" | "wq!" | "x" | "x!" | "xit" | "exit" if !arg.is_empty() || range.is_some() => {
                self.vim_fail(format!(":{name} nur ohne Bereich und Dateiname – nichts gespeichert"));
            }
            "w" | "write" | "w!" => {
                let i = self.active;
                if self.save_doc(i) {
                    let name = self.active_doc().map(|d| d.title()).unwrap_or_default();
                    self.set_status(format!("„{name}“ gespeichert"));
                }
            }
            "wa" | "wall" => {
                if self.save_all() {
                    self.set_status("Alle Dateien gespeichert");
                }
            }
            // myDE never throws edits away: `:q!` saves like `:q` (Spec 11.6).
            "q" | "quit" | "q!" | "quit!" | "clo" | "close" | "wq" | "wq!" | "x" | "x!" | "xit" | "exit" => {
                actions::dispatch(self, "CloseContent");
            }
            "qa" | "qall" | "qa!" | "qall!" | "quitall" | "quitall!" | "wqa" | "wqall" | "xa" | "xall" => {
                self.request_quit()
            }
            "noh" | "nohlsearch" => self.vim.highlight = false,
            "bn" | "bnext" => self.cycle_tab(1),
            "bp" | "bprevious" | "bN" | "bNext" => self.cycle_tab(-1),
            "e" | "edit" if !arg.is_empty() => {
                let p = Path::new(arg);
                let path = if p.is_absolute() { p.to_path_buf() } else { self.root.join(p) };
                if path.is_file() {
                    self.open(&path);
                } else {
                    self.vim_fail(format!("Datei nicht gefunden: {arg}"));
                }
            }
            _ => self.vim_fail(format!("Unbekannter Befehl: :{rest}")),
        }
    }

    fn substitute(&mut self, (l1, l2): (usize, usize), mut s: v::Substitute) {
        let Some(rope) = self.rope() else { return };
        if s.pattern.is_empty() {
            // `:%s//neu/g` after `*` or `/`: the last search.
            match &self.vim.search {
                Some((p, _)) => s.pattern.clone_from(p),
                None => return self.vim_fail("Kein vorheriges Suchmuster"),
            }
        }
        let q = Query { text: s.pattern.clone(), case_sensitive: !s.ignore_case, whole_words: false, regex: true };
        let re = match q.compile() {
            Ok(Some(re)) => re,
            Ok(None) => return,
            Err(e) => return self.vim_fail(format!("Ungültiges Suchmuster: {e}")),
        };
        self.vim.search = Some((s.pattern.clone(), true));
        let mut changes = Vec::new();
        let mut size = 0usize;
        let mut count = 0;
        let mut last_line_hit = None;
        // Line breaks in the new text (`\r`): the caret goes to the last line they made.
        let mut added = 0;
        for l in l1..=l2.min(v::last_text_line(&rope)) {
            let ls = line_start(&rope, l);
            let text = rope.slice(ls..line_end(&rope, l)).to_string();
            let mut out = String::new();
            let mut at = 0;
            let mut hit = false;
            for caps in re.captures_iter(&text) {
                let m = caps.get(0).expect("whole match");
                out.push_str(&text[at..m.start()]);
                caps.expand(&s.replacement, &mut out);
                at = m.end();
                hit = true;
                count += 1;
                if !s.global {
                    break;
                }
            }
            if hit {
                out.push_str(&text[at..]);
                size += out.len();
                added += out.matches('\n').count();
                if size > MAX_TEXT {
                    return self.vim_fail("Ersetzen abgebrochen: Ergebnis zu groß");
                }
                changes.push(Change { from: ls, to: ls + text.chars().count(), text: out });
                last_line_hit = Some(l);
            }
        }
        let Some(hit_line) = last_line_hit else {
            return self.vim_fail(format!("Muster nicht gefunden: {}", s.pattern));
        };
        let lines = changes.len();
        let caret = line_start(&rope, hit_line);
        self.vim_begin_group();
        let done = self.vim_edit(changes, &[caret], Assoc::Before);
        self.vim_end_group();
        if done {
            if let Some(r) = self.rope() {
                self.set_caret(first_non_ws(&r, (hit_line + added).min(v::last_text_line(&r))));
            }
        }
        self.vim.mode = Mode::Normal;
        self.vim_settle();
        // A refused edit (read-only file) keeps its error in the status bar.
        if done {
            let (e, z) =
                (if count == 1 { "Ersetzung" } else { "Ersetzungen" }, if lines == 1 { "Zeile" } else { "Zeilen" });
            self.set_status(format!("{count} {e} in {lines} {z}"));
        }
    }

    // ---- display ----

    /// Status bar: mode, started command, macro recording.
    pub fn vim_status(&self) -> Option<String> {
        if !self.vim.on {
            return None;
        }
        let mode = match self.vim.mode {
            Mode::Normal => "NORMAL",
            Mode::Insert => "INSERT",
            Mode::Replace => "REPLACE",
            Mode::Visual(VKind::Char) => "VISUAL",
            Mode::Visual(VKind::Line) => "V-LINE",
            Mode::Visual(VKind::Block) => "V-BLOCK",
        };
        let mut s = String::new();
        let keys: String = self.vim.keys.iter().map(|k| k.label()).collect();
        if !keys.is_empty() {
            s.push_str(&keys);
            s.push_str("  ");
        }
        if let Some((c, _)) = &self.vim.recording {
            s.push_str(&format!("recording @{c}  "));
        }
        s.push_str(mode);
        Some(s)
    }

    /// Key `k` opens the `:` line (Normal or Visual mode).
    pub(crate) fn vim_opens_ex(&self, k: &KeyEvent) -> bool {
        self.vim.on
            && !matches!(self.vim.mode, Mode::Insert | Mode::Replace)
            && k.code == KeyCode::Char(':')
            && (k.modifiers - KeyModifiers::SHIFT).is_empty()
    }

    /// Command line in the status bar: text with its prefix and the cursor column.
    pub(crate) fn vim_cmdline(&self) -> Option<(String, usize)> {
        let c = self.vim.cmdline.as_ref()?;
        Some((format!("{}{}", c.kind, c.field.text), c.field.cursor + 1))
    }

    /// Block caret of Normal and Visual mode in tab `i`.
    pub(crate) fn vim_block(&self, i: usize) -> Option<usize> {
        if !self.vim.on || i != self.active || matches!(self.vim.mode, Mode::Insert | Mode::Replace) {
            return None;
        }
        let dv = self.docs.get(i)?;
        Some(match self.vim.mode {
            Mode::Visual(_) => self.vim.vis.1,
            _ => dv.doc.sels().primary().head,
        })
    }

    /// Search matches shown until `:noh` (cached per document version).
    /// Matches of the last search in document `i`, scanned once per version (drawn every frame).
    pub(crate) fn vim_highlights(&mut self, i: usize) -> Rc<Vec<(usize, usize)>> {
        if !self.vim.on || !self.vim.highlight {
            return Rc::default();
        }
        let (Some(dv), Some((pat, _))) = (self.docs.get(i), &self.vim.search) else { return Rc::default() };
        // `*` on a word of 200 000 characters: the regex engine takes seconds for such a
        // pattern, on every edit (found by the UI fuzz). No highlighting then; `n` still works.
        if pat.len() > MAX_HL_PATTERN {
            return Rc::default();
        }
        let (path, version) = (&dv.doc.path, dv.doc.version());
        if let Some(c) = self.vim.hl_cache.iter().find(|c| (&c.0, c.1, &c.2) == (path, version, pat)) {
            return c.3.clone();
        }
        let q = Query { text: pat.clone(), case_sensitive: true, whole_words: false, regex: true };
        let found = Rc::new(match q.compile() {
            Ok(Some(re)) => find_all(dv.doc.rope(), &re),
            _ => Vec::new(),
        });
        let entry = (path.clone(), version, pat.clone(), found.clone());
        let cache = &mut self.vim.hl_cache;
        cache.retain(|c| c.0 != entry.0);
        if cache.len() >= HL_DOCS {
            cache.remove(0);
        }
        cache.push(entry);
        found
    }
}

fn regex_escape(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if "\\.+*?()|[]{}^$#&-~".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}
