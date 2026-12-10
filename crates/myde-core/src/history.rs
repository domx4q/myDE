//! Undo/redo groups. Consecutive typing within 1 s merges until whitespace ends a word.

use crate::selection::Selections;
use crate::transaction::Transaction;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditKind {
    Typing,
    Other,
}

const MERGE_WINDOW: Duration = Duration::from_secs(1);
const MAX_GROUPS: usize = 1000;

struct Group {
    steps: Vec<(Transaction, Transaction)>,
    before: Selections,
    after: Selections,
    kind: EditKind,
    last: Instant,
    last_char: Option<char>,
    open: bool,
}

#[derive(Default)]
pub struct History {
    undo: Vec<Group>,
    redo: Vec<Group>,
    /// A joined group (one Vim command): `Some(false)` until its first step, then `Some(true)`.
    join: Option<bool>,
    /// The carets when the joined group began (`A` moves them before its first step).
    join_before: Option<Selections>,
}

impl History {
    #[allow(clippy::too_many_arguments)]
    pub fn record(
        &mut self,
        tx: Transaction,
        inverse: Transaction,
        before: Selections,
        after: Selections,
        kind: EditKind,
        typed: Option<char>,
        now: Instant,
    ) {
        self.redo.clear();
        if self.join == Some(true) {
            if let Some(g) = self.undo.last_mut() {
                g.steps.push((tx, inverse));
                g.after = after;
                g.last = now;
                return;
            }
        }
        if self.join.is_some() {
            self.join = Some(true);
        } else if let Some(g) = self.undo.last_mut() {
            let word_break =
                matches!((g.last_char, typed), (Some(a), Some(b)) if a.is_whitespace() && !b.is_whitespace());
            if g.open
                && kind == EditKind::Typing
                && g.kind == EditKind::Typing
                && now.duration_since(g.last) < MERGE_WINDOW
                && !word_break
            {
                g.steps.push((tx, inverse));
                g.after = after;
                g.last = now;
                g.last_char = typed;
                return;
            }
        }
        let before = self.join_before.take().unwrap_or(before);
        self.undo.push(Group {
            steps: vec![(tx, inverse)],
            before,
            after,
            kind,
            last: now,
            last_char: typed,
            open: true,
        });
        if self.undo.len() > MAX_GROUPS {
            self.undo.remove(0);
        }
    }

    /// Adds a step to the last group (a new one without), so undo never stops at it alone. Like
    /// every edit it clears redo: a group recorded before it would not fit the text any more.
    pub fn append(&mut self, tx: Transaction, inverse: Transaction, sels: Selections, now: Instant) {
        self.redo.clear();
        match self.undo.last_mut() {
            Some(g) => g.steps.push((tx, inverse)),
            None => self.undo.push(Group {
                steps: vec![(tx, inverse)],
                before: sels.clone(),
                after: sels,
                kind: EditKind::Other,
                last: now,
                last_char: None,
                open: false,
            }),
        }
    }

    /// Every step until `end_join` becomes one undo group; undoing it goes back to `before`.
    pub fn begin_join(&mut self, before: Selections) {
        self.break_group();
        self.join = Some(false);
        self.join_before = Some(before);
    }

    pub fn end_join(&mut self) {
        self.join = None;
        self.join_before = None;
        self.break_group();
    }

    pub fn break_group(&mut self) {
        if let Some(g) = self.undo.last_mut() {
            g.open = false;
        }
    }

    pub fn undo(&mut self) -> Option<(Vec<Transaction>, Selections)> {
        let mut g = self.undo.pop()?;
        g.open = false;
        self.join = self.join.map(|_| false);
        self.join_before = None;
        let txs = g.steps.iter().rev().map(|(_, inv)| inv.clone()).collect();
        let sels = g.before.clone();
        self.redo.push(g);
        Some((txs, sels))
    }

    pub fn redo(&mut self) -> Option<(Vec<Transaction>, Selections)> {
        let g = self.redo.pop()?;
        self.join = self.join.map(|_| false);
        self.join_before = None;
        let txs = g.steps.iter().map(|(tx, _)| tx.clone()).collect();
        let sels = g.after.clone();
        self.undo.push(g);
        Some((txs, sels))
    }
}
