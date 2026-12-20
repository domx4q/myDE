//! Vim mode (Spec 11.6): key sequences → commands, motions and text objects on a rope.
//! Pure functions; `crates/myde/src/vim.rs` runs the commands in the editor.

use crate::brackets;
use crate::text::{first_non_ws, is_word_char, last_line, line_end, line_start};
use ropey::Rope;

/// Highest count a command takes (`99999999p` must not run for ever).
pub const MAX_COUNT: usize = 10_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    Char(char),
    /// Ctrl + a letter or `[`.
    Ctrl(char),
    Esc,
    Enter,
    Backspace,
    Tab,
    Delete,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
}

impl Key {
    /// One char per key, so the tables below are plain strings: Ctrl+R is `\x12`, Esc `\x1b`.
    fn code(self) -> char {
        match self {
            Key::Char(c) => c,
            Key::Ctrl(c) => char::from((c.to_ascii_uppercase() as u8) & 0x1f),
            Key::Esc => '\x1b',
            Key::Enter => '\r',
            Key::Backspace => '\x08',
            Key::Tab => '\t',
            Key::Delete => '\u{e000}',
            Key::Left => '\u{e001}',
            Key::Right => '\u{e002}',
            Key::Up => '\u{e003}',
            Key::Down => '\u{e004}',
            Key::Home => '\u{e005}',
            Key::End => '\u{e006}',
            Key::PageUp => '\u{e007}',
            Key::PageDown => '\u{e008}',
        }
    }

    /// How the key is shown among the pending keys in the status bar.
    pub fn label(self) -> String {
        match self {
            Key::Char(c) => c.to_string(),
            Key::Ctrl(c) => format!("^{}", c.to_ascii_uppercase()),
            Key::Esc => "^[".into(),
            Key::Enter => "^M".into(),
            Key::Tab => "^I".into(),
            _ => String::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Motion {
    Left,
    Right,
    Up,
    Down,
    /// `+`, Enter: lines down, first non-blank.
    LineDown,
    /// `-`
    LineUp,
    /// `_`: count - 1 lines down, first non-blank.
    Line,
    WordFwd(bool),
    WordBack(bool),
    WordEnd(bool),
    WordEndBack(bool),
    LineStart,
    FirstNonBlank,
    LineEnd,
    FirstLine,
    LastLine,
    /// `f` `F` `t` `T`: char, forward, till.
    Find(char, bool, bool),
    /// `;` (false) and `,` (true, reverse).
    RepeatFind(bool),
    MatchPair,
    ParaFwd,
    ParaBack,
    ScreenTop,
    ScreenMid,
    ScreenBottom,
    /// Ctrl+D / Ctrl+U (half) and Page Down / Up: down?, half?
    Scroll(bool, bool),
    /// `n` (false) and `N` (true, reverse).
    Search(bool),
    /// `*` (true) and `#` (false).
    Star(bool),
    /// `` `a `` (true, exact) and `'a` (false, first non-blank of the line).
    Mark(char, bool),
}

impl Motion {
    pub fn linewise(self) -> bool {
        use Motion::*;
        matches!(
            self,
            Up | Down
                | LineDown
                | LineUp
                | Line
                | FirstLine
                | LastLine
                | ScreenTop
                | ScreenMid
                | ScreenBottom
                | Scroll(..)
                | Mark(_, false)
        )
    }

    /// The char at the end belongs to the range (`e`, `$`, `f`, `t`, `%`).
    pub fn inclusive(self) -> bool {
        use Motion::*;
        matches!(self, WordEnd(_) | WordEndBack(_) | LineEnd | MatchPair | Find(_, true, _))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Object {
    Word(bool),
    /// The opening bracket of the pair.
    Pair(char),
    Quote(char),
    Para,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Delete,
    Change,
    Yank,
    Indent,
    Outdent,
    Lower,
    Upper,
    Toggle,
    Comment,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Motion(Motion),
    /// Text object; true = "around" (`a`), false = "inner" (`i`).
    Object(Object, bool),
    /// Doubled operator (`dd`, `>>`): count lines.
    Lines,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ins {
    Before,
    After,
    LineStart,
    LineEnd,
    Below,
    Above,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum VKind {
    #[default]
    Char,
    Line,
    Block,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Insert(Ins),
    /// `p` (false) and `P` (true, before).
    Put(bool),
    Join,
    ReplaceChar(char),
    ToggleChar,
    Undo,
    Redo,
    Repeat,
    Visual(VKind),
    /// `:` `/` `?`
    CmdLine(char),
    ReplaceMode,
    /// `zz` `zt` `zb`
    ScrollTo(char),
    Back,
    Forward,
    /// Ctrl+A (true) and Ctrl+X.
    Increment(bool),
    SetMark(char),
    JumpBack,
    Record(char),
    StopRecord,
    Play(char),
    /// A myDE action by its JetBrains ID.
    Ide(&'static str),
    WriteQuit,
    Quit,
    Escape,
    /// Visual `o`: the caret goes to the other end.
    SwapEnds,
    /// Visual block `I` (false) and `A` (true).
    BlockInsert(bool),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Move(Motion),
    Op(Op, Target),
    Act(Act),
    /// Visual: select a text object.
    Select(Object, bool),
    /// Visual: operator on the selection; true = whole lines (`X`, `S`).
    VisualOp(Op, bool),
    /// Visual `D` `C` `Y`: whole lines; in a block `D` and `C` work up to the line ends.
    VisualToEnd(Op),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cmd {
    pub reg: Option<char>,
    pub count: Option<usize>,
    pub kind: Kind,
}

impl Cmd {
    pub fn n(&self) -> usize {
        self.count.unwrap_or(1)
    }

    /// Changes the text (for `.` and for one undo step).
    pub fn changes(&self) -> bool {
        match self.kind {
            Kind::Op(op, _) | Kind::VisualOp(op, _) | Kind::VisualToEnd(op) => op != Op::Yank,
            Kind::Act(a) => matches!(
                a,
                Act::Insert(_)
                    | Act::Put(_)
                    | Act::Join
                    | Act::ReplaceChar(_)
                    | Act::ToggleChar
                    | Act::ReplaceMode
                    | Act::Increment(_)
                    | Act::BlockInsert(_)
            ),
            _ => false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Parse {
    /// A command has started; more keys are needed.
    More,
    /// No command starts like this.
    Bad,
    Done(Cmd),
}

use Act as A;
use Kind as K;
use Motion as M;

const MOTIONS: &[(&str, Motion)] = &[
    ("h", M::Left),
    ("\u{e001}", M::Left),
    ("\x08", M::Left),
    ("l", M::Right),
    ("\u{e002}", M::Right),
    (" ", M::Right),
    ("j", M::Down),
    ("\u{e004}", M::Down),
    ("k", M::Up),
    ("\u{e003}", M::Up),
    ("+", M::LineDown),
    ("\r", M::LineDown),
    ("-", M::LineUp),
    ("_", M::Line),
    ("w", M::WordFwd(false)),
    ("W", M::WordFwd(true)),
    ("b", M::WordBack(false)),
    ("B", M::WordBack(true)),
    ("e", M::WordEnd(false)),
    ("E", M::WordEnd(true)),
    ("ge", M::WordEndBack(false)),
    ("gE", M::WordEndBack(true)),
    ("0", M::LineStart),
    ("\u{e005}", M::LineStart),
    ("^", M::FirstNonBlank),
    ("$", M::LineEnd),
    ("\u{e006}", M::LineEnd),
    ("gg", M::FirstLine),
    ("G", M::LastLine),
    (";", M::RepeatFind(false)),
    (",", M::RepeatFind(true)),
    ("%", M::MatchPair),
    ("}", M::ParaFwd),
    ("{", M::ParaBack),
    ("H", M::ScreenTop),
    ("M", M::ScreenMid),
    ("L", M::ScreenBottom),
    ("\x04", M::Scroll(true, true)),
    ("\x15", M::Scroll(false, true)),
    ("\u{e008}", M::Scroll(true, false)),
    ("\u{e007}", M::Scroll(false, false)),
    ("n", M::Search(false)),
    ("N", M::Search(true)),
    ("*", M::Star(true)),
    ("#", M::Star(false)),
];

const OPS: &[(&str, Op)] = &[
    ("d", Op::Delete),
    ("c", Op::Change),
    ("y", Op::Yank),
    (">", Op::Indent),
    ("<", Op::Outdent),
    ("gu", Op::Lower),
    ("gU", Op::Upper),
    ("g~", Op::Toggle),
    ("gc", Op::Comment),
];

const NORMAL: &[(&str, Kind)] = &[
    ("x", K::Op(Op::Delete, Target::Motion(M::Right))),
    ("\u{e000}", K::Op(Op::Delete, Target::Motion(M::Right))),
    ("X", K::Op(Op::Delete, Target::Motion(M::Left))),
    ("D", K::Op(Op::Delete, Target::Motion(M::LineEnd))),
    ("C", K::Op(Op::Change, Target::Motion(M::LineEnd))),
    ("s", K::Op(Op::Change, Target::Motion(M::Right))),
    ("S", K::Op(Op::Change, Target::Lines)),
    // Neovim: Y is y$.
    ("Y", K::Op(Op::Yank, Target::Motion(M::LineEnd))),
    ("i", K::Act(A::Insert(Ins::Before))),
    ("a", K::Act(A::Insert(Ins::After))),
    ("I", K::Act(A::Insert(Ins::LineStart))),
    ("A", K::Act(A::Insert(Ins::LineEnd))),
    ("o", K::Act(A::Insert(Ins::Below))),
    ("O", K::Act(A::Insert(Ins::Above))),
    ("p", K::Act(A::Put(false))),
    ("P", K::Act(A::Put(true))),
    ("J", K::Act(A::Join)),
    ("~", K::Act(A::ToggleChar)),
    ("u", K::Act(A::Undo)),
    ("\x12", K::Act(A::Redo)),
    (".", K::Act(A::Repeat)),
    ("v", K::Act(A::Visual(VKind::Char))),
    ("V", K::Act(A::Visual(VKind::Line))),
    ("\x16", K::Act(A::Visual(VKind::Block))),
    (":", K::Act(A::CmdLine(':'))),
    ("/", K::Act(A::CmdLine('/'))),
    ("?", K::Act(A::CmdLine('?'))),
    ("R", K::Act(A::ReplaceMode)),
    ("zz", K::Act(A::ScrollTo('z'))),
    ("zt", K::Act(A::ScrollTo('t'))),
    ("zb", K::Act(A::ScrollTo('b'))),
    ("zc", K::Act(A::Ide("CollapseRegion"))),
    ("zo", K::Act(A::Ide("ExpandRegion"))),
    ("za", K::Act(A::Ide("ToggleFold"))),
    ("zM", K::Act(A::Ide("CollapseAllRegions"))),
    ("zR", K::Act(A::Ide("ExpandAllRegions"))),
    ("\x0f", K::Act(A::Back)),
    ("\t", K::Act(A::Forward)),
    ("\x01", K::Act(A::Increment(true))),
    ("\x18", K::Act(A::Increment(false))),
    ("``", K::Act(A::JumpBack)),
    ("''", K::Act(A::JumpBack)),
    ("@@", K::Act(A::Play('@'))),
    ("ZZ", K::Act(A::WriteQuit)),
    ("ZQ", K::Act(A::Quit)),
    ("\x1b", K::Act(A::Escape)),
    ("gd", K::Act(A::Ide("GotoDeclaration"))),
    ("gD", K::Act(A::Ide("GotoDeclaration"))),
    ("K", K::Act(A::Ide("QuickJavaDoc"))),
    ("grn", K::Act(A::Ide("RenameElement"))),
    ("grr", K::Act(A::Ide("FindUsages"))),
    ("gri", K::Act(A::Ide("GotoImplementation"))),
    ("gra", K::Act(A::Ide("ShowIntentionActions"))),
    ("gO", K::Act(A::Ide("FileStructurePopup"))),
    ("[d", K::Act(A::Ide("GotoPreviousError"))),
    ("]d", K::Act(A::Ide("GotoNextError"))),
    ("gt", K::Act(A::Ide("NextTab"))),
    ("gT", K::Act(A::Ide("PreviousTab"))),
];

const VISUAL: &[(&str, Kind)] = &[
    ("d", K::VisualOp(Op::Delete, false)),
    ("x", K::VisualOp(Op::Delete, false)),
    ("\u{e000}", K::VisualOp(Op::Delete, false)),
    ("X", K::VisualOp(Op::Delete, true)),
    ("D", K::VisualToEnd(Op::Delete)),
    ("c", K::VisualOp(Op::Change, false)),
    ("s", K::VisualOp(Op::Change, false)),
    ("C", K::VisualToEnd(Op::Change)),
    ("S", K::VisualOp(Op::Change, true)),
    ("R", K::VisualOp(Op::Change, true)),
    ("y", K::VisualOp(Op::Yank, false)),
    ("Y", K::VisualToEnd(Op::Yank)),
    (">", K::VisualOp(Op::Indent, true)),
    ("<", K::VisualOp(Op::Outdent, true)),
    ("~", K::VisualOp(Op::Toggle, false)),
    ("u", K::VisualOp(Op::Lower, false)),
    ("U", K::VisualOp(Op::Upper, false)),
    ("g~", K::VisualOp(Op::Toggle, false)),
    ("gu", K::VisualOp(Op::Lower, false)),
    ("gU", K::VisualOp(Op::Upper, false)),
    ("gc", K::VisualOp(Op::Comment, true)),
    ("J", K::Act(A::Join)),
    ("p", K::Act(A::Put(false))),
    ("P", K::Act(A::Put(true))),
    ("o", K::Act(A::SwapEnds)),
    ("O", K::Act(A::SwapEnds)),
    ("I", K::Act(A::BlockInsert(false))),
    ("A", K::Act(A::BlockInsert(true))),
    (":", K::Act(A::CmdLine(':'))),
    ("/", K::Act(A::CmdLine('/'))),
    ("?", K::Act(A::CmdLine('?'))),
    ("\x1b", K::Act(A::Escape)),
    ("v", K::Act(A::Visual(VKind::Char))),
    ("V", K::Act(A::Visual(VKind::Line))),
    ("\x16", K::Act(A::Visual(VKind::Block))),
];

/// Registers `"x` may name: a–z (A–Z append), 0 (last yank), _ (discard), + * " (clipboard).
pub fn is_register(c: char) -> bool {
    c.is_ascii_alphabetic() || matches!(c, '0' | '_' | '+' | '*' | '"')
}

fn count(s: &[char], mut i: usize) -> (Option<usize>, usize) {
    if !s.get(i).is_some_and(|c| ('1'..='9').contains(c)) {
        return (None, i);
    }
    let mut n: usize = 0;
    while let Some(d) = s.get(i).and_then(|c| c.to_digit(10)) {
        n = n.saturating_mul(10).saturating_add(d as usize);
        i += 1;
    }
    (Some(n.min(MAX_COUNT)), i)
}

fn is(s: &[char], t: &str) -> bool {
    s.iter().copied().eq(t.chars())
}

fn starts(t: &str, s: &[char]) -> bool {
    let mut c = t.chars();
    s.iter().all(|k| c.next() == Some(*k))
}

enum Res<T> {
    More,
    Bad,
    Done(T),
}

fn motion(s: &[char]) -> Res<Motion> {
    match s {
        [] => return Res::More,
        ['f' | 'F' | 't' | 'T' | '`' | '\''] => return Res::More,
        [k @ ('f' | 'F' | 't' | 'T'), c] if !c.is_control() => {
            return Res::Done(M::Find(*c, matches!(k, 'f' | 't'), matches!(k, 't' | 'T')));
        }
        [k @ ('`' | '\''), c] if c.is_ascii_lowercase() => return Res::Done(M::Mark(*c, *k == '`')),
        _ => {}
    }
    if let Some((_, m)) = MOTIONS.iter().find(|(t, _)| is(s, t)) {
        return Res::Done(*m);
    }
    if MOTIONS.iter().any(|(t, _)| starts(t, s)) { Res::More } else { Res::Bad }
}

fn object(s: &[char]) -> Res<(Object, bool)> {
    let [k @ ('i' | 'a'), rest @ ..] = s else { return Res::Bad };
    let obj = match rest {
        [] => return Res::More,
        ['w'] => Object::Word(false),
        ['W'] => Object::Word(true),
        ['(' | ')' | 'b'] => Object::Pair('('),
        ['{' | '}' | 'B'] => Object::Pair('{'),
        ['[' | ']'] => Object::Pair('['),
        ['<' | '>'] => Object::Pair('<'),
        [q @ ('"' | '\'' | '`')] => Object::Quote(*q),
        ['p'] => Object::Para,
        _ => return Res::Bad,
    };
    Res::Done((obj, *k == 'a'))
}

/// Parses the keys typed so far in Normal (or Visual) mode.
pub fn parse(keys: &[Key], visual: bool, recording: bool) -> Parse {
    let s: Vec<char> = keys.iter().map(|k| k.code()).collect();
    let mut i = 0;
    let mut reg = None;
    if s.first() == Some(&'"') {
        match s.get(1) {
            None => return Parse::More,
            Some(&c) if is_register(c) => {
                reg = Some(c);
                i = 2;
            }
            _ => return Parse::Bad,
        }
    }
    let (n1, i) = count(&s, i);
    let done = |n2: Option<usize>, kind| {
        let count = match (n1, n2) {
            (None, None) => None,
            (a, b) => Some(a.unwrap_or(1).saturating_mul(b.unwrap_or(1)).min(MAX_COUNT)),
        };
        Parse::Done(Cmd { reg, count, kind })
    };
    let r = &s[i..];
    if r.is_empty() {
        return Parse::More;
    }
    if recording && is(r, "q") && !visual {
        return done(None, K::Act(A::StopRecord));
    }
    let table = if visual { VISUAL } else { NORMAL };
    if let Some((_, k)) = table.iter().find(|(t, _)| is(r, t)) {
        return done(None, *k);
    }
    match r {
        ['r'] | ['m' | 'q' | '@'] if !visual || r == ['r'] => return Parse::More,
        ['r', c] if !c.is_control() || *c == '\r' => return done(None, K::Act(A::ReplaceChar(*c))),
        ['m', c] if !visual && c.is_ascii_lowercase() => return done(None, K::Act(A::SetMark(*c))),
        ['q', c] if !visual && !recording && c.is_ascii_lowercase() => {
            return done(None, K::Act(A::Record(*c)));
        }
        ['@', c] if !visual && c.is_ascii_lowercase() => return done(None, K::Act(A::Play(*c))),
        _ => {}
    }
    if !visual {
        for (name, op) in OPS {
            let Some(tail) = r.strip_prefix(name.chars().collect::<Vec<_>>().as_slice()) else { continue };
            let (n2, j) = count(tail, 0);
            let t = &tail[j..];
            let last = &name[name.len() - 1..];
            if t.is_empty() {
                return Parse::More;
            }
            if is(t, name) || is(t, last) {
                return done(n2, K::Op(*op, Target::Lines));
            }
            if matches!(t[0], 'i' | 'a') {
                return match object(t) {
                    Res::More => Parse::More,
                    Res::Bad => Parse::Bad,
                    Res::Done((o, around)) => done(n2, K::Op(*op, Target::Object(o, around))),
                };
            }
            return match motion(t) {
                Res::Done(m) => done(n2, K::Op(*op, Target::Motion(m))),
                Res::More => Parse::More,
                Res::Bad if starts(name, t) || starts(last, t) => Parse::More,
                Res::Bad => Parse::Bad,
            };
        }
    }
    if visual && matches!(r[0], 'i' | 'a') {
        return match object(r) {
            Res::More => Parse::More,
            Res::Bad => Parse::Bad,
            Res::Done((o, around)) => done(None, K::Select(o, around)),
        };
    }
    match motion(r) {
        Res::Done(m) => done(None, K::Move(m)),
        Res::More => Parse::More,
        Res::Bad => {
            let prefix = table.iter().any(|(t, _)| starts(t, r)) || (!visual && OPS.iter().any(|(t, _)| starts(t, r)));
            if prefix { Parse::More } else { Parse::Bad }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Positions

/// Last line with text: a final line break does not start another line for Vim.
pub fn last_text_line(rope: &Rope) -> usize {
    let l = last_line(rope);
    if l > 0 && line_start(rope, l) == rope.len_chars() { l - 1 } else { l }
}

/// Where a Normal-mode caret may stay: on a char, never after the end of a line.
pub fn clamp_normal(rope: &Rope, pos: usize) -> usize {
    let line = rope.char_to_line(pos.min(rope.len_chars())).min(last_text_line(rope));
    let (s, e) = (line_start(rope, line), line_end(rope, line));
    if e > s { pos.clamp(s, e - 1) } else { s }
}

fn ch(rope: &Rope, p: usize) -> char {
    rope.get_char(p).unwrap_or('\n')
}

fn blank(c: char) -> bool {
    c == ' ' || c == '\t'
}

/// 0 = white space, 1 = word chars (or any non-blank for WORDs), 2 = other chars.
fn class(c: char, big: bool) -> u8 {
    if c.is_whitespace() {
        0
    } else if big || is_word_char(c) {
        1
    } else {
        2
    }
}

fn empty_line_at(rope: &Rope, p: usize) -> bool {
    ch(rope, p) == '\n' && (p == 0 || ch(rope, p - 1) == '\n')
}

fn word_fwd(rope: &Rope, pos: usize, big: bool) -> usize {
    let len = rope.len_chars();
    let mut p = pos;
    if p >= len {
        return len;
    }
    let c0 = class(ch(rope, p), big);
    if c0 != 0 {
        while p < len && class(ch(rope, p), big) == c0 {
            p += 1;
        }
    }
    while p < len {
        let c = ch(rope, p);
        if c == '\n' {
            p += 1;
            if p < len && ch(rope, p) == '\n' {
                return p;
            }
            continue;
        }
        if !c.is_whitespace() {
            break;
        }
        p += 1;
    }
    p
}

/// `w` after an operator (`dw`, `yw`), as Vim's `fwd_word` with `eol`: the last step stops at
/// the end of its line instead of going on to the next word; an empty line counts as a word.
/// The operator then turns an end at a line start into whole lines or the line end before.
pub fn word_fwd_op(rope: &Rope, pos: usize, big: bool, count: usize) -> usize {
    let len = rope.len_chars();
    let last_text = last_text_line(rope);
    // One char on: `None` at the end of the text (the last line's end goes nowhere); `true`
    // when it lands on or leaves a line end (Vim's `inc_cursor() >= 1`).
    let step = |p: usize| -> Option<(usize, bool)> {
        if p >= len || (ch(rope, p) == '\n' && rope.char_to_line(p) >= last_text) {
            return None;
        }
        Some((p + 1, ch(rope, p) == '\n' || ch(rope, p + 1) == '\n'))
    };
    let mut p = pos.min(len);
    for k in 0..count.max(1) {
        let last = k + 1 == count.max(1);
        let sclass = class(ch(rope, p), big);
        let Some((q, edge)) = step(p) else { return p };
        p = q;
        if edge && last {
            return p;
        }
        if sclass != 0 {
            while class(ch(rope, p), big) == sclass {
                let Some((q, edge)) = step(p) else { return p };
                p = q;
                if edge && last {
                    return p;
                }
            }
        }
        while class(ch(rope, p), big) == 0 && !empty_line_at(rope, p) {
            let Some((q, edge)) = step(p) else { return p };
            p = q;
            if edge && last {
                return p;
            }
        }
    }
    p
}

fn word_end(rope: &Rope, pos: usize, big: bool) -> usize {
    let len = rope.len_chars();
    let mut p = pos + 1;
    while p < len && ch(rope, p).is_whitespace() {
        p += 1;
    }
    if p >= len {
        return len.saturating_sub(1);
    }
    let c = class(ch(rope, p), big);
    while p + 1 < len && class(ch(rope, p + 1), big) == c {
        p += 1;
    }
    p
}

fn word_back(rope: &Rope, pos: usize, big: bool) -> usize {
    if pos == 0 {
        return 0;
    }
    let mut p = pos - 1;
    while p > 0 && ch(rope, p).is_whitespace() {
        if empty_line_at(rope, p) {
            return p;
        }
        p -= 1;
    }
    let c = class(ch(rope, p), big);
    while p > 0 && class(ch(rope, p - 1), big) == c {
        p -= 1;
    }
    p
}

fn word_end_back(rope: &Rope, pos: usize, big: bool) -> usize {
    let mut p = pos;
    let c0 = class(ch(rope, p), big);
    if c0 != 0 {
        while p > 0 && class(ch(rope, p), big) == c0 {
            p -= 1;
        }
        if class(ch(rope, p), big) == c0 {
            return 0;
        }
    }
    while p > 0 && ch(rope, p).is_whitespace() {
        if p != pos && empty_line_at(rope, p) {
            return p;
        }
        p -= 1;
    }
    p
}

/// `f`/`t` (`F`/`T` backwards) on the caret's line; `again` for `;` after `t`, which must not stay put.
pub fn find_char(
    rope: &Rope,
    pos: usize,
    c: char,
    forward: bool,
    till: bool,
    count: usize,
    again: bool,
) -> Option<usize> {
    let line = rope.char_to_line(pos);
    let (s, e) = (line_start(rope, line), line_end(rope, line));
    let mut p = pos;
    let skip = usize::from(till && again);
    let mut left = count;
    if forward {
        p += skip;
        loop {
            p += 1;
            if p >= e {
                return None;
            }
            if ch(rope, p) == c {
                left -= 1;
                if left == 0 {
                    return Some(if till { p - 1 } else { p });
                }
            }
        }
    } else {
        p = p.saturating_sub(skip);
        loop {
            if p <= s {
                return None;
            }
            p -= 1;
            if ch(rope, p) == c {
                left -= 1;
                if left == 0 {
                    return Some(if till { p + 1 } else { p });
                }
            }
        }
    }
}

/// Target of a motion that needs nothing but the text (the editor resolves screen, search,
/// marks, `;` and `%`); `None` when it cannot move. `op`: after an operator `l` may reach the
/// line end.
pub fn target(rope: &Rope, pos: usize, m: Motion, count: Option<usize>, op: bool) -> Option<usize> {
    let n = count.unwrap_or(1);
    let line = rope.char_to_line(pos);
    let last = last_text_line(rope);
    let (s, e) = (line_start(rope, line), line_end(rope, line));
    let repeat = |f: &dyn Fn(usize) -> usize| (0..n).fold(pos, |p, _| f(p));
    Some(match m {
        M::Left => pos.saturating_sub(n).max(s),
        M::Right => (pos + n).min(if op { e } else { e.saturating_sub(1).max(s) }),
        M::LineDown if line < last => first_non_ws(rope, (line + n).min(last)),
        M::LineUp if line > 0 => first_non_ws(rope, line.saturating_sub(n)),
        M::Line => first_non_ws(rope, (line + n - 1).min(last)),
        M::WordFwd(big) => repeat(&|p| word_fwd(rope, p, big)),
        M::WordBack(_) | M::WordEndBack(_) if pos == 0 => return None,
        M::WordBack(big) => repeat(&|p| word_back(rope, p, big)),
        M::WordEnd(big) => repeat(&|p| word_end(rope, p, big)),
        M::WordEndBack(big) => repeat(&|p| word_end_back(rope, p, big)),
        M::LineStart => s,
        M::FirstNonBlank => first_non_ws(rope, line),
        M::LineEnd => line_end(rope, (line + n - 1).min(last)),
        M::FirstLine => first_non_ws(rope, count.map_or(0, |c| c - 1).min(last)),
        M::LastLine => first_non_ws(rope, count.map_or(last, |c| c - 1).min(last)),
        M::Find(c, fwd, till) => find_char(rope, pos, c, fwd, till, n, false)?,
        M::ParaFwd => para(rope, line, n, true)?,
        M::ParaBack => para(rope, line, n, false)?,
        _ => return None,
    })
}

fn is_empty_line(rope: &Rope, l: usize) -> bool {
    line_start(rope, l) == line_end(rope, l)
}

/// `}` and `{`: the next empty line, or the end of the text; `None` when the count goes further.
fn para(rope: &Rope, line: usize, n: usize, fwd: bool) -> Option<usize> {
    let last = last_text_line(rope);
    let edge = if fwd { last } else { 0 };
    let mut l = line;
    for k in 1..=n {
        let mut text = !is_empty_line(rope, l);
        loop {
            // `>`: the caret may be on the empty line after the final line break.
            if l == edge || (fwd && l > edge) {
                return (k == n).then(|| if fwd { line_end(rope, l) } else { 0 });
            }
            l = if fwd { l + 1 } else { l - 1 };
            let empty = is_empty_line(rope, l);
            if text && empty {
                break;
            }
            text |= !empty;
        }
    }
    Some(line_start(rope, l))
}

/// `%`: the partner of the first bracket at or after the caret on its line.
pub fn match_pair(rope: &Rope, list: &[(usize, char)], pos: usize) -> Option<usize> {
    let e = line_end(rope, rope.char_to_line(pos));
    let i = list.partition_point(|b| b.0 < pos);
    let b = list.get(i).filter(|b| b.0 < e)?;
    brackets::matching(list, b.0).map(|(_, p)| p)
}

/// A text object at `pos`: from, to (exclusive) and whether it covers whole lines.
pub fn object_range(
    rope: &Rope,
    pos: usize,
    obj: Object,
    around: bool,
    list: &[(usize, char)],
) -> Option<(usize, usize, bool)> {
    match obj {
        Object::Word(big) => word_object(rope, pos, big, around).map(|(a, b)| (a, b, false)),
        Object::Pair(open) => pair_object(rope, pos, open, around, list),
        Object::Quote(q) => quote_object(rope, pos, q, around).map(|(a, b)| (a, b, false)),
        Object::Para => para_object(rope, pos, around),
    }
}

fn word_object(rope: &Rope, pos: usize, big: bool, around: bool) -> Option<(usize, usize)> {
    let c = rope.get_char(pos)?;
    if c == '\n' {
        return None;
    }
    let line = rope.char_to_line(pos);
    let (s, e) = (line_start(rope, line), line_end(rope, line));
    let cl = |p: usize| class(ch(rope, p), big);
    let c0 = cl(pos);
    let (mut a, mut b) = (pos, pos + 1);
    while a > s && cl(a - 1) == c0 {
        a -= 1;
    }
    while b < e && cl(b) == c0 {
        b += 1;
    }
    if !around {
        return Some((a, b));
    }
    if c0 == 0 {
        if b < e {
            let c1 = cl(b);
            while b < e && cl(b) == c1 {
                b += 1;
            }
        }
        return Some((a, b));
    }
    let mut t = b;
    while t < e && blank(ch(rope, t)) {
        t += 1;
    }
    if t > b {
        return Some((a, t));
    }
    let mut l = a;
    while l > s && blank(ch(rope, l - 1)) {
        l -= 1;
    }
    Some((if l > s { l } else { a }, b))
}

/// The word `*` and `#` search: the one under the caret, else the next one on the line; without
/// any the run of other chars there. From, to, and whether it is a word.
pub fn star_word(rope: &Rope, pos: usize) -> Option<(usize, usize, bool)> {
    let line = rope.char_to_line(pos);
    let (s, e) = (line_start(rope, line), line_end(rope, line));
    let run = |ok: &dyn Fn(char) -> bool| {
        let p = (pos..e).find(|&p| ok(ch(rope, p)))?;
        let a = (s..p).rev().take_while(|&q| ok(ch(rope, q))).last().unwrap_or(p);
        Some((a, (p..e).find(|&q| !ok(ch(rope, q))).unwrap_or(e)))
    };
    let word = run(&is_word_char).map(|(a, b)| (a, b, true));
    word.or_else(|| run(&|c| class(c, false) == 2).map(|(a, b)| (a, b, false)))
}

fn closing(open: char) -> char {
    match open {
        '(' => ')',
        '[' => ']',
        '{' => '}',
        _ => '>',
    }
}

/// Enclosing `open`…`close` by counting chars (for `<>`, which the lexer does not list).
fn raw_pair(rope: &Rope, pos: usize, open: char) -> Option<(usize, usize)> {
    const LIMIT: usize = 100_000;
    let close = closing(open);
    let len = rope.len_chars();
    let o = if ch(rope, pos) == open {
        pos
    } else {
        let mut depth = 0;
        let mut p = if ch(rope, pos) == close { pos } else { pos + 1 };
        let stop = pos.saturating_sub(LIMIT);
        loop {
            if p == stop {
                return None;
            }
            p -= 1;
            match ch(rope, p) {
                c if c == close => depth += 1,
                c if c == open && depth == 0 => break p,
                c if c == open => depth -= 1,
                _ => {}
            }
        }
    };
    let mut depth = 0;
    for p in o + 1..len.min(o + LIMIT) {
        match ch(rope, p) {
            c if c == open => depth += 1,
            c if c == close && depth == 0 => return Some((o, p)),
            c if c == close => depth -= 1,
            _ => {}
        }
    }
    None
}

fn pair_object(
    rope: &Rope,
    pos: usize,
    open: char,
    around: bool,
    list: &[(usize, char)],
) -> Option<(usize, usize, bool)> {
    let close = closing(open);
    let (o, c) = if open == '<' {
        raw_pair(rope, pos, open)?
    } else {
        match rope.get_char(pos) {
            Some(x) if x == open || x == close => brackets::matching(list, pos).map(|(a, b)| (a.min(b), a.max(b)))?,
            _ => brackets::enclosing(list, pos, pos, Some(open))?,
        }
    };
    if around {
        return Some((o, c + 1, false));
    }
    let mut start = o + 1;
    if ch(rope, start) == '\n' && start < c {
        start += 1;
    }
    let lc = rope.char_to_line(c);
    let lead = line_start(rope, lc);
    if lc > rope.char_to_line(o) && lead >= start && rope.slice(lead..c).chars().all(blank) {
        if lead > start {
            // Whole lines only when the opening bracket ends its line, else its line goes too.
            let whole = start == line_start(rope, rope.char_to_line(start));
            return Some((start, lead - 1, whole));
        }
        return Some((o + 1, o + 1, false));
    }
    Some((start, c.max(start), false))
}

fn quote_object(rope: &Rope, pos: usize, q: char, around: bool) -> Option<(usize, usize)> {
    let line = rope.char_to_line(pos);
    let (s, e) = (line_start(rope, line), line_end(rope, line));
    let mut quotes = Vec::new();
    let mut escaped = false;
    for p in s..e {
        let c = ch(rope, p);
        if c == q && !escaped {
            quotes.push(p);
        }
        escaped = c == '\\' && !escaped;
    }
    let pair = if let Some(k) = quotes.iter().position(|&p| p == pos) {
        if k % 2 == 0 { (quotes.get(k)?, quotes.get(k + 1)?) } else { (quotes.get(k - 1)?, quotes.get(k)?) }
    } else {
        let pairs: Vec<(&usize, &usize)> = quotes.chunks_exact(2).map(|w| (&w[0], &w[1])).collect();
        *pairs.iter().find(|(a, b)| **a < pos && pos < **b).or_else(|| pairs.iter().find(|(a, _)| **a > pos))?
    };
    let (a, b) = (*pair.0, *pair.1);
    if !around {
        return Some((a + 1, b));
    }
    let mut t = b + 1;
    while t < e && blank(ch(rope, t)) {
        t += 1;
    }
    if t > b + 1 {
        return Some((a, t));
    }
    let mut l = a;
    while l > s && blank(ch(rope, l - 1)) {
        l -= 1;
    }
    Some((if l > s { l } else { a }, b + 1))
}

fn para_object(rope: &Rope, pos: usize, around: bool) -> Option<(usize, usize, bool)> {
    let last = last_text_line(rope);
    let white = |l: usize| crate::text::line_string(rope, l).trim().is_empty();
    let line = rope.char_to_line(pos).min(last);
    let w = white(line);
    let (mut a, mut b) = (line, line);
    while a > 0 && white(a - 1) == w {
        a -= 1;
    }
    while b < last && white(b + 1) == w {
        b += 1;
    }
    if around {
        if b < last {
            b += 1;
            while b < last && white(b + 1) != w {
                b += 1;
            }
        } else if w {
            // `dap` on the empty lines at the end: there is no paragraph after them.
            return None;
        } else if a > 0 {
            a -= 1;
            while a > 0 && white(a - 1) != w {
                a -= 1;
            }
        }
    }
    Some((line_start(rope, a), line_end(rope, b), true))
}

/// Ctrl+A / Ctrl+X: the number at or after the caret on its line → (from, to, new text).
/// As in Vim (`nrformats=bin,hex`): `0x1f` counts in hex, keeping its digit count and letter case;
/// leading zeros of a decimal keep its width (`007` → `008`, no octal).
pub fn increment(rope: &Rope, pos: usize, delta: i64) -> Option<(usize, usize, String)> {
    let line = rope.char_to_line(pos);
    let s = line_start(rope, line);
    let chars: Vec<char> = rope.slice(s..line_end(rope, line)).chars().collect();
    let col = pos - s;
    let run = |from: usize, f: fn(&char) -> bool| from + chars[from..].iter().take_while(|c| f(c)).count();
    let mut i = 0;
    while i < chars.len() {
        if !chars[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        let hex = chars[i] == '0'
            && matches!(chars.get(i + 1), Some('x' | 'X'))
            && chars.get(i + 2).is_some_and(char::is_ascii_hexdigit);
        let end = run(if hex { i + 2 } else { i }, if hex { char::is_ascii_hexdigit } else { char::is_ascii_digit });
        if end <= col {
            i = end;
            continue;
        }
        if hex {
            let digits: String = chars[i + 2..end].iter().collect();
            let n = u64::from_str_radix(&digits, 16).ok()?.wrapping_add(delta as u64);
            let w = digits.len();
            let upper =
                chars[i + 1..end].iter().rev().find(|c| c.is_ascii_alphabetic()).is_some_and(char::is_ascii_uppercase);
            let num = if upper { format!("{n:0w$X}") } else { format!("{n:0w$x}") };
            return Some((s + i, s + end, format!("{}{}{num}", chars[i], chars[i + 1])));
        }
        let neg = i > 0 && chars[i - 1] == '-';
        let digits: String = chars[i..end].iter().collect();
        let n: i64 = digits.parse().ok()?;
        let n = if neg { -n } else { n }.checked_add(delta)?;
        // Only a written leading zero asks for the width to be kept.
        let w = if digits.len() > 1 && digits.starts_with('0') { digits.len() } else { 0 };
        let sign = if n < 0 { "-" } else { "" };
        return Some((s + i - usize::from(neg), s + end, format!("{sign}{:0w$}", n.unsigned_abs())));
    }
    None
}

// ---------------------------------------------------------------------------------------------
// Command line

/// Vim's word boundaries `\<` `\>` in a search pattern (otherwise the `Ctrl+F` regex syntax).
pub fn pattern(p: &str) -> String {
    p.replace("\\<", "\\b").replace("\\>", "\\b")
}

/// Vim replacement text → regex crate: `\1` → `${1}`, `&` → `${0}`, `\&` → `&`, `$` → `$$`;
/// `\r` (Vim) and `\n` are a line break.
pub fn replacement(r: &str) -> String {
    let mut out = String::new();
    let mut it = r.chars();
    while let Some(c) = it.next() {
        match c {
            '\\' => match it.next() {
                Some(d @ '0'..='9') => out.push_str(&format!("${{{d}}}")),
                Some('n' | 'r') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('$') => out.push_str("$$"),
                Some(o) => out.push(o),
                None => out.push('\\'),
            },
            '&' => out.push_str("${0}"),
            '$' => out.push_str("$$"),
            c => out.push(c),
        }
    }
    out
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Substitute {
    /// Empty: the last search pattern.
    pub pattern: String,
    pub replacement: String,
    pub global: bool,
    pub ignore_case: bool,
}

/// `s/alt/neu/gi` (any non-letter delimiter, `\/` escapes it); `None` when it is no substitute.
pub fn parse_substitute(cmd: &str) -> Option<Result<Substitute, String>> {
    let rest = cmd.strip_prefix("substitute").or_else(|| cmd.strip_prefix('s'))?;
    let mut it = rest.chars();
    let d = it.next()?;
    if d.is_alphanumeric() || d == '\\' || d == '"' || d == '|' || d.is_whitespace() {
        return None;
    }
    let mut parts = vec![String::new()];
    let mut esc = false;
    for c in it {
        if esc {
            if c != d {
                parts.last_mut().expect("one part").push('\\');
            }
            parts.last_mut().expect("one part").push(c);
            esc = false;
        } else if c == '\\' {
            esc = true;
        } else if c == d && parts.len() < 3 {
            parts.push(String::new());
        } else {
            parts.last_mut().expect("one part").push(c);
        }
    }
    if esc {
        parts.last_mut().expect("one part").push('\\');
    }
    let flags = parts.get(2).cloned().unwrap_or_default();
    if let Some(bad) = flags.chars().find(|c| !matches!(c, 'g' | 'i' | 'I')) {
        return Some(Err(format!("Unbekannte Option für :s: {bad}")));
    }
    Some(Ok(Substitute {
        pattern: pattern(&parts[0]),
        replacement: replacement(parts.get(1).map_or("", |s| s)),
        global: flags.contains('g'),
        ignore_case: flags.contains('i'),
    }))
}

/// First and last line (0-based) of an Ex command's range.
pub type Lines = Option<(usize, usize)>;

/// Line range at the start of an Ex command: `%`, `.`, `$`, `N`, `'<,'>`, `a,b`.
/// Returns 0-based lines (if any, also such after the last one) and the rest of the command.
pub fn parse_range(
    cmd: &str,
    current: usize,
    last: usize,
    visual: Option<(usize, usize)>,
) -> Result<(Lines, &str), String> {
    if let Some(rest) = cmd.strip_prefix('%') {
        return Ok((Some((0, last)), rest));
    }
    fn addr(s: &str, cur: usize, last: usize, vis: Option<(usize, usize)>) -> Result<(Option<usize>, &str), String> {
        let (base, mut rest) = if let Some(r) = s.strip_prefix('.') {
            (Some(cur), r)
        } else if let Some(r) = s.strip_prefix('$') {
            (Some(last), r)
        } else if let Some(r) = s.strip_prefix("'<") {
            (Some(vis.ok_or("Keine Auswahl")?.0), r)
        } else if let Some(r) = s.strip_prefix("'>") {
            (Some(vis.ok_or("Keine Auswahl")?.1), r)
        } else {
            let n = s.chars().take_while(char::is_ascii_digit).count();
            if n == 0 {
                (None, s)
            } else {
                let v: usize = s[..n].parse().map_err(|_| "Zeilennummer zu groß".to_string())?;
                (Some(v.saturating_sub(1)), &s[n..])
            }
        };
        let mut line = base;
        while let Some(sign) = rest.chars().next().filter(|c| *c == '+' || *c == '-') {
            let digits = rest[1..].chars().take_while(char::is_ascii_digit).count();
            let k: usize =
                if digits == 0 { 1 } else { rest[1..=digits].parse().map_err(|_| "Zahl zu groß".to_string())? };
            let b = line.unwrap_or(cur);
            line = Some(if sign == '+' { b.saturating_add(k) } else { b.saturating_sub(k) });
            rest = &rest[1 + digits..];
        }
        Ok((line, rest))
    }
    let (a, rest) = addr(cmd, current, last, visual)?;
    let Some(a) = a else { return Ok((None, rest)) };
    if let Some(r) = rest.strip_prefix(',') {
        let (b, rest) = addr(r, current, last, visual)?;
        let b = b.unwrap_or(current);
        return Ok((Some((a.min(b), a.max(b))), rest));
    }
    Ok((Some((a, a)), rest))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(s: &str) -> Vec<Key> {
        s.chars().map(Key::Char).collect()
    }

    fn p(s: &str) -> Parse {
        parse(&keys(s), false, false)
    }

    fn cmd(reg: Option<char>, count: Option<usize>, kind: Kind) -> Parse {
        Parse::Done(Cmd { reg, count, kind })
    }

    #[test]
    fn parses_counts_registers_operators_and_motions() {
        assert_eq!(p("j"), cmd(None, None, K::Move(M::Down)));
        assert_eq!(p("10j"), cmd(None, Some(10), K::Move(M::Down)));
        assert_eq!(p("0"), cmd(None, None, K::Move(M::LineStart)));
        assert_eq!(p("2d3w"), cmd(None, Some(6), K::Op(Op::Delete, Target::Motion(M::WordFwd(false)))));
        assert_eq!(p("\"ayy"), cmd(Some('a'), None, K::Op(Op::Yank, Target::Lines)));
        assert_eq!(p("dd"), cmd(None, None, K::Op(Op::Delete, Target::Lines)));
        assert_eq!(p("gUU"), cmd(None, None, K::Op(Op::Upper, Target::Lines)));
        assert_eq!(p("gUgU"), cmd(None, None, K::Op(Op::Upper, Target::Lines)));
        assert_eq!(p("gcc"), cmd(None, None, K::Op(Op::Comment, Target::Lines)));
        assert_eq!(p("ci("), cmd(None, None, K::Op(Op::Change, Target::Object(Object::Pair('('), false))));
        assert_eq!(p("daw"), cmd(None, None, K::Op(Op::Delete, Target::Object(Object::Word(false), true))));
        assert_eq!(p("dtx"), cmd(None, None, K::Op(Op::Delete, Target::Motion(M::Find('x', true, true)))));
        assert_eq!(p("d'a"), cmd(None, None, K::Op(Op::Delete, Target::Motion(M::Mark('a', false)))));
        assert_eq!(p("dgg"), cmd(None, None, K::Op(Op::Delete, Target::Motion(M::FirstLine))));
        assert_eq!(p("x"), cmd(None, None, K::Op(Op::Delete, Target::Motion(M::Right))));
        assert_eq!(p("ra"), cmd(None, None, K::Act(A::ReplaceChar('a'))));
        assert_eq!(p("qa"), cmd(None, None, K::Act(A::Record('a'))));
        assert_eq!(p("@@"), cmd(None, None, K::Act(A::Play('@'))));
        assert_eq!(p("grn"), cmd(None, None, K::Act(A::Ide("RenameElement"))));
        assert_eq!(p("99999999p"), cmd(None, Some(MAX_COUNT), K::Act(A::Put(false))));
    }

    #[test]
    fn unfinished_and_invalid_sequences() {
        for s in [
            "d", "2", "\"", "\"a", "g", "gu", "gug", "di", "f", "dt", "z", "gr", "r", "m", "q", "@", "`", "Z", "[",
            "d2",
        ] {
            assert_eq!(p(s), Parse::More, "{s}");
        }
        for s in ["dx", "Q", "\"?", "diz", "dq", "zq", "gq", "m1"] {
            assert_eq!(p(s), Parse::Bad, "{s}");
        }
        assert_eq!(parse(&keys("q"), false, true), cmd(None, None, K::Act(A::StopRecord)));
    }

    #[test]
    fn visual_mode_has_its_own_keys() {
        let v = |s: &str| parse(&keys(s), true, false);
        assert_eq!(v("d"), cmd(None, None, K::VisualOp(Op::Delete, false)));
        assert_eq!(v("u"), cmd(None, None, K::VisualOp(Op::Lower, false)));
        assert_eq!(v("iw"), cmd(None, None, K::Select(Object::Word(false), false)));
        assert_eq!(v("3j"), cmd(None, Some(3), K::Move(M::Down)));
        assert_eq!(v("i"), Parse::More);
        assert_eq!(v("q"), Parse::Bad);
        assert_eq!(parse(&[Key::Ctrl('v')], true, false), cmd(None, None, K::Act(A::Visual(VKind::Block))));
        assert_eq!(parse(&[Key::Esc], true, false), cmd(None, None, K::Act(A::Escape)));
    }

    #[test]
    fn special_keys_are_motions_and_actions() {
        assert_eq!(parse(&[Key::Ctrl('r')], false, false), cmd(None, None, K::Act(A::Redo)));
        assert_eq!(parse(&[Key::Ctrl('d')], false, false), cmd(None, None, K::Move(M::Scroll(true, true))));
        assert_eq!(
            parse(&[Key::Char('d'), Key::Down], false, false),
            cmd(None, None, K::Op(Op::Delete, Target::Motion(M::Down)))
        );
        assert_eq!(parse(&[Key::Tab], false, false), cmd(None, None, K::Act(A::Forward)));
        assert_eq!(parse(&[Key::Char('r'), Key::Enter], false, false), cmd(None, None, K::Act(A::ReplaceChar('\r'))));
    }

    fn at(text: &str) -> (Rope, usize) {
        let pos = text.find('|').expect("caret");
        let pos = text[..pos].chars().count();
        (Rope::from_str(&text.replacen('|', "", 1)), pos)
    }

    fn mv(text: &str, m: Motion, count: Option<usize>) -> Option<usize> {
        let (r, pos) = at(text);
        target(&r, pos, m, count, false)
    }

    #[test]
    fn word_motions() {
        assert_eq!(mv("|foo.bar baz", M::WordFwd(false), None), Some(3));
        assert_eq!(mv("|foo.bar baz", M::WordFwd(true), None), Some(8));
        assert_eq!(mv("|a b c", M::WordFwd(false), Some(2)), Some(4));
        assert_eq!(mv("a|b\n\nc", M::WordFwd(false), None), Some(3), "an empty line is a word");
        assert_eq!(mv("ab\n|\n\nc", M::WordFwd(false), None), Some(4));
        assert_eq!(mv("ab  |cd", M::WordBack(false), None), Some(0));
        assert_eq!(mv("ab\n\n|cd", M::WordBack(false), None), Some(3));
        assert_eq!(mv("|ab cd", M::WordEnd(false), None), Some(1));
        assert_eq!(mv("a|b cd", M::WordEnd(false), None), Some(4));
        assert_eq!(mv("ab c|d", M::WordEndBack(false), None), Some(1));
        assert_eq!(mv("|x", M::WordEnd(false), None), Some(0));
    }

    #[test]
    fn line_motions() {
        assert_eq!(mv("  ab|c\nd", M::FirstNonBlank, None), Some(2));
        assert_eq!(mv("ab|c\nde\n", M::LineEnd, None), Some(3));
        assert_eq!(mv("ab|c\nde\n", M::LineEnd, Some(2)), Some(6));
        assert_eq!(mv("a|\n  b\nc\n", M::LastLine, None), Some(6), "G: last line with text");
        assert_eq!(mv("a\n  b\n|c\n", M::FirstLine, Some(2)), Some(4));
        assert_eq!(mv("a|bc", M::Right, Some(5)), Some(2));
        assert_eq!(mv("a\n|b", M::LineDown, None), None);
        assert_eq!(mv("|a\n  b", M::LineDown, None), Some(4));
    }

    #[test]
    fn find_and_paragraph_motions() {
        assert_eq!(mv("|a,b,c", M::Find(',', true, false), Some(2)), Some(3));
        assert_eq!(mv("|a,b,c", M::Find(',', true, true), None), Some(0));
        assert_eq!(mv("a,b,|c", M::Find(',', false, true), None), Some(4));
        assert_eq!(mv("|abc\nx,", M::Find(',', true, false), None), None, "only on the caret's line");
        let (r, pos) = at("|a,b,c");
        assert_eq!(find_char(&r, pos + 1, ',', true, true, 1, true), Some(2), "; after t moves on");
        assert_eq!(mv("|a\nb\n\nc\n\nd", M::ParaFwd, None), Some(4));
        assert_eq!(mv("|a\nb\n\nc\n\nd", M::ParaFwd, Some(2)), Some(7));
        assert_eq!(mv("|a\nb", M::ParaFwd, None), Some(3));
        assert_eq!(mv("a\n\nb\n|c", M::ParaBack, None), Some(2));
    }

    fn obj(text: &str, o: Object, around: bool) -> Option<String> {
        let (r, pos) = at(text);
        let list = brackets::scan(&r, crate::Lang::C);
        object_range(&r, pos, o, around, &list).map(|(a, b, _)| r.slice(a..b).to_string())
    }

    #[test]
    fn text_objects() {
        assert_eq!(obj("x fo|o  bar", Object::Word(false), false).as_deref(), Some("foo"));
        assert_eq!(obj("x fo|o  bar", Object::Word(false), true).as_deref(), Some("foo  "));
        assert_eq!(obj("x fo|o", Object::Word(false), true).as_deref(), Some(" foo"));
        assert_eq!(obj("f(a, |b)", Object::Pair('('), false).as_deref(), Some("a, b"));
        assert_eq!(obj("f(a, |b)", Object::Pair('('), true).as_deref(), Some("(a, b)"));
        assert_eq!(obj("f|(a)", Object::Pair('('), false).as_deref(), Some("a"));
        assert_eq!(
            obj("f(\"(\", |b)", Object::Pair('('), false).as_deref(),
            Some("\"(\", b"),
            "brackets in strings do not count"
        );
        assert_eq!(obj("if {\n    |a;\n}", Object::Pair('{'), false).as_deref(), Some("    a;"));
        assert_eq!(obj("a<b<|c>>", Object::Pair('<'), false).as_deref(), Some("c"));
        assert_eq!(obj("x = \"a|b\\\"c\" y", Object::Quote('"'), false).as_deref(), Some("ab\\\"c"));
        assert_eq!(obj("x = |\"ab\" y", Object::Quote('"'), true).as_deref(), Some("\"ab\" "));
        assert_eq!(
            obj("|x = \"ab\" y", Object::Quote('"'), false).as_deref(),
            Some("ab"),
            "first pair after the caret"
        );
        assert_eq!(obj("a\n|b\n\nc", Object::Para, false).as_deref(), Some("a\nb"));
        assert_eq!(obj("a\n|b\n\nc", Object::Para, true).as_deref(), Some("a\nb\n"));
        assert_eq!(obj("|\n", Object::Word(false), false), None);
    }

    #[test]
    fn inner_block_is_whole_lines_only_when_the_open_bracket_ends_its_line() {
        // Whole lines would take the line of `{` with it (`int main() {` gone after `di{`).
        let range = |text: &str| {
            let (r, pos) = at(text);
            object_range(&r, pos, Object::Pair('{'), false, &brackets::scan(&r, crate::Lang::C))
        };
        assert_eq!(range("int main() { f|oo();\n}"), Some((12, 19, false)));
        assert_eq!(range("if {\n    |a;\n}"), Some((5, 11, true)));
    }

    #[test]
    fn numbers_for_ctrl_a() {
        let (r, pos) = at("x = |41;");
        assert_eq!(increment(&r, pos, 1), Some((4, 6, "42".into())));
        let (r, pos) = at("|a -3");
        assert_eq!(increment(&r, pos, 5), Some((2, 4, "2".into())));
        let (r, pos) = at("|abc");
        assert_eq!(increment(&r, pos, 1), None);
    }

    #[test]
    fn ctrl_a_counts_hex_and_keeps_leading_zeros() {
        let inc = |m: &str, d: i64| {
            let (r, pos) = at(m);
            increment(&r, pos, d)
        };
        assert_eq!(inc("x = |0x0f;", 1), Some((4, 8, "0x10".into())));
        assert_eq!(inc("0|x0f", 1), Some((0, 4, "0x10".into())));
        assert_eq!(inc("0x0|f", 1), Some((0, 4, "0x10".into())));
        assert_eq!(inc("|0xff", 1), Some((0, 4, "0x100".into())));
        assert_eq!(inc("|0XFE", 1), Some((0, 4, "0XFF".into())));
        assert_eq!(inc("|0xAb", 1), Some((0, 4, "0xac".into())));
        assert_eq!(inc("|0x10", -1), Some((0, 4, "0x0f".into())));
        assert_eq!(inc("|0X10", -1), Some((0, 4, "0X0F".into())));
        assert_eq!(inc("|-0x2", 1), Some((1, 4, "0x3".into())));
        assert_eq!(inc("|0x0", -1), Some((0, 3, "0xffffffffffffffff".into())));
        assert_eq!(inc("a 0xg |12", 1), Some((6, 8, "13".into())));
        assert_eq!(inc("|0xg", 1), Some((0, 1, "1".into())));
        assert_eq!(inc("|007", 1), Some((0, 3, "008".into())));
        assert_eq!(inc("|010", -1), Some((0, 3, "009".into())));
        assert_eq!(inc("|099", 1), Some((0, 3, "100".into())));
        assert_eq!(inc("|-007", 1), Some((0, 4, "-006".into())));
        assert_eq!(inc("|-001", 2), Some((0, 4, "001".into())));
        assert_eq!(inc("|0", -1), Some((0, 1, "-1".into())));
        assert_eq!(inc("|-1", 1), Some((0, 2, "0".into())));
        assert_eq!(inc("|10", -1), Some((0, 2, "9".into())));
        assert_eq!(inc("12a3|4", 1), Some((3, 5, "35".into())));
        assert_eq!(inc("12|a34", 1), Some((3, 5, "35".into())));
        assert_eq!(inc("|99999999999999999999", 1), None);
        // Columns count from the caret's line, not from the start of the text.
        assert_eq!(inc("a 1\nx = 0x0f; y = |07", 1), Some((18, 20, "08".into())));
        assert_eq!(inc("a 1\nx = 0|x0f; y = 07", 1), Some((8, 12, "0x10".into())));
    }

    #[test]
    fn substitute_and_ranges() {
        let s = parse_substitute("s/a\\/b/\\1-&/g").unwrap().unwrap();
        assert_eq!(s.pattern, "a/b");
        assert_eq!(s.replacement, "${1}-${0}");
        assert!(s.global && !s.ignore_case);
        assert!(parse_substitute("set").is_none());
        assert!(parse_substitute("s/x/y/q").unwrap().is_err());
        assert_eq!(parse_range("%s/a/b/", 3, 9, None).unwrap(), (Some((0, 9)), "s/a/b/"));
        assert_eq!(parse_range("2,4s", 0, 9, None).unwrap(), (Some((1, 3)), "s"));
        assert_eq!(parse_range(".,$d", 2, 9, None).unwrap(), (Some((2, 9)), "d"));
        assert_eq!(parse_range("'<,'>s", 0, 9, Some((4, 6))).unwrap(), (Some((4, 6)), "s"));
        assert_eq!(parse_range("12", 0, 9, None).unwrap(), (Some((11, 11)), ""));
        assert_eq!(parse_range("w", 0, 9, None).unwrap(), (None, "w"));
        assert_eq!(parse_range(".+2", 1, 9, None).unwrap(), (Some((3, 3)), ""));
        assert_eq!(pattern("\\<ab\\>"), "\\bab\\b");
    }

    #[test]
    fn normal_caret_stays_on_a_char() {
        let r = Rope::from_str("ab\n\ncd\n");
        assert_eq!(clamp_normal(&r, 2), 1);
        assert_eq!(clamp_normal(&r, 3), 3);
        assert_eq!(clamp_normal(&r, 7), 5, "not on the line after the final line break");
        assert_eq!(last_text_line(&r), 2);
    }
}
