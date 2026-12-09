//! QA of the editing actions: every action on many documents and caret layouts must not panic,
//! keep the selections inside the text, and undo/redo must restore the exact text and carets.

use myde::actions::{IMPLEMENTED, dispatch};
use myde::app::{App, Options};
use myde_core::selection::{Selection, Selections};
use std::fs;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-qa-edit-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(d.join("config")).unwrap();
    fs::write(d.join("config/config.toml"), "[lsp]\ncommand = []\n").unwrap();
    d
}

fn app_with(dir: &Path, file: &str, content: &str) -> App {
    fs::write(dir.join(file), content).unwrap();
    App::new(Options {
        files: vec![dir.join(file)],
        state_dir: dir.join("state"),
        config_dir: dir.join("config"),
        system_clipboard: false,
    })
}

fn text(a: &App) -> String {
    a.docs[a.active].doc.rope().to_string()
}

fn sels_of(a: &App) -> Selections {
    a.docs[a.active].doc.sels().clone()
}

/// Documents with edge cases: empty, no final newline, tabs, wide and combining chars, CRLF.
const DOCS: &[&str] = &[
    "",
    "x",
    "\n",
    "int main() {\n    foo(1, \"x\");\n}\n",
    "a\n\tb\n\t\tc",
    "äö 😀 e\u{301}x\n// ü\nint ß = 1;",
    "a\r\nb\r\n",
    "{\n  if (x) {\n    y();\n  }\n}",
    "/* c */ int x; // d\n\n\n",
];

/// Caret layouts as (anchor, head) pairs, in fractions of the text length (0..=4 → 0, ¼, ½, ¾, end).
const LAYOUTS: &[&[(usize, usize)]] = &[
    &[(0, 0)],
    &[(4, 4)],
    &[(2, 2)],
    &[(1, 3)],
    &[(3, 1)],
    &[(0, 4)],
    &[(4, 0)],
    &[(0, 0), (2, 2), (4, 4)],
    &[(0, 1), (2, 3)],
    &[(3, 2), (1, 0)],
];

fn layout(len: usize, l: &[(usize, usize)]) -> Selections {
    let at = |q: usize| len * q / 4;
    Selections::new(l.iter().map(|&(a, h)| Selection::new(at(a), at(h))).collect(), l.len() - 1)
}

/// Actions that quit or start outside programs (compiler, debugger, shell, git, formatter): they
/// do not edit the text and would make this test slow.
fn skipped(id: &str) -> bool {
    matches!(
        id,
        "Exit"
            | "ReformatCode"
            | "CompileDirty"
            | "Run"
            | "Rerun"
            | "Debug"
            | "StepOver"
            | "StepInto"
            | "StepOut"
            | "Resume"
            | "RunToCursor"
            | "EvaluateExpression"
            | "ActivateTerminalToolWindow"
            | "ActivateRunToolWindow"
            | "ActivateDebugToolWindow"
            | "CheckinProject"
            | "ActivateCommitToolWindow"
            | "Annotate"
            | "FindInPath"
            | "ReplaceInPath"
    ) || id.starts_with("Vcs")
}

fn check_sels_in_range(a: &App, ctx: &str) -> Result<(), String> {
    let len = a.docs[a.active].doc.rope().len_chars();
    for s in a.docs[a.active].doc.sels().ranges() {
        if s.anchor > len || s.head > len {
            return Err(format!("{ctx}: selection {s:?} outside text of {len} chars"));
        }
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum Mode {
    Plain,
    ReadOnly,
    /// In a live-template session (`fori` expanded at the start of the text).
    Template,
}

fn one(id: &str, content: &str, l: &[(usize, usize)], dir: &Path, mode: Mode) -> Result<(), String> {
    let mut a = app_with(dir, "a.c", content);
    match mode {
        Mode::Plain => {}
        Mode::ReadOnly => a.docs[0].doc.read_only = Some("Test".into()),
        Mode::Template => {
            a.docs[0].doc.set_sels(Selections::caret(0));
            myde::actions::type_char(&mut a, ' ');
            a.docs[0].doc.set_sels(Selections::caret(0));
            for c in "fori".chars() {
                myde::actions::type_char(&mut a, c);
            }
            assert!(a.expand_template_at_caret() && a.in_template(), "template on {content:?}");
            a.after_event();
        }
    }
    let len = a.docs[0].doc.rope().len_chars();
    let start = layout(len, l);
    if !matches!(mode, Mode::Template) {
        a.docs[0].doc.set_sels(start.clone());
    }
    let before_text = text(&a);
    let before_sels = sels_of(&a);
    let ctx = format!("{id} on {content:?} with {l:?}");
    if matches!(mode, Mode::Template) && matches!(id, "$Undo" | "$Redo") {
        return Ok(()); // undoing the expansion itself: no single step to compare against
    }
    dispatch(&mut a, id);
    a.after_event();
    if a.active >= a.docs.len() || a.docs[a.active].doc.path != dir.join("a.c") {
        return Ok(()); // the action switched to another tab or closed this one
    }
    check_sels_in_range(&a, &ctx)?;
    let after_text = text(&a);
    let after_sels = sels_of(&a);
    if after_text == before_text {
        return Ok(());
    }
    if matches!(mode, Mode::ReadOnly) {
        return Err(format!("{ctx}: read-only text changed to {after_text:?}"));
    }
    a.overlay = myde::overlay::Overlay::None;
    if !dispatch(&mut a, "$Undo") {
        return Err(format!("{ctx}: undo not dispatched"));
    }
    a.after_event();
    if text(&a) != before_text {
        return Err(format!("{ctx}: undo gave text {:?}, expected {before_text:?}", text(&a)));
    }
    // An edit outside the current template field ends the session first and keeps only the
    // primary caret (`edit_op`); undo brings that state back.
    let primary_only = Selections::single(before_sels.primary());
    let ended = matches!(mode, Mode::Template) && sels_of(&a) == primary_only;
    if sels_of(&a) != before_sels && !ended {
        return Err(format!("{ctx}: undo gave carets {:?}, expected {before_sels:?}", sels_of(&a)));
    }
    dispatch(&mut a, "$Redo");
    a.after_event();
    if text(&a) != after_text {
        return Err(format!("{ctx}: redo gave text {:?}, expected {after_text:?}", text(&a)));
    }
    if sels_of(&a) != after_sels {
        return Err(format!("{ctx}: redo gave carets {:?}, expected {after_sels:?}", sels_of(&a)));
    }
    Ok(())
}

fn run_all(ids: &[&str], name: &str, mode: Mode) -> Vec<String> {
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).min(8);
    let chunk = ids.len().div_ceil(threads).max(1);
    std::thread::scope(|scope| {
        let handles: Vec<_> = ids
            .chunks(chunk)
            .enumerate()
            .map(|(t, part)| {
                scope.spawn(move || {
                    let dir = tmp(&format!("{name}-{t}"));
                    let mut failures = Vec::new();
                    for id in part {
                        for content in DOCS {
                            let layouts = if matches!(mode, Mode::Template) { &LAYOUTS[..1] } else { LAYOUTS };
                            for l in layouts {
                                match catch_unwind(AssertUnwindSafe(|| one(id, content, l, &dir, mode))) {
                                    Ok(Ok(())) => {}
                                    Ok(Err(e)) => failures.push(e),
                                    Err(_) => failures.push(format!("PANIC: {id} on {content:?} with {l:?}")),
                                }
                            }
                        }
                    }
                    failures
                })
            })
            .collect();
        handles.into_iter().flat_map(|h| h.join().unwrap()).collect()
    })
}

/// `QA_ACTIONS=a,b` limits the run to some actions (debugging).
fn chosen(all: &[&'static str]) -> Vec<&'static str> {
    let only = std::env::var("QA_ACTIONS").unwrap_or_default();
    all.iter().copied().filter(|id| only.is_empty() || only.split(',').any(|o| o == *id)).collect()
}

#[test]
fn every_action_undoes_exactly_on_edge_case_documents() {
    let ids: Vec<&str> = chosen(IMPLEMENTED).into_iter().filter(|id| !skipped(id)).collect();
    let failures = run_all(&ids, "undo-all", Mode::Plain);
    assert!(failures.is_empty(), "{} failures:\n{}", failures.len(), failures.join("\n"));
}

#[test]
fn no_action_changes_a_read_only_buffer() {
    let ids: Vec<&str> = chosen(IMPLEMENTED).into_iter().filter(|id| !skipped(id)).collect();
    let failures = run_all(&ids, "read-only", Mode::ReadOnly);
    assert!(failures.is_empty(), "{} failures:\n{}", failures.len(), failures.join("\n"));
}

#[test]
fn every_action_undoes_exactly_during_a_template_session() {
    let ids: Vec<&str> = chosen(IMPLEMENTED).into_iter().filter(|id| !skipped(id)).collect();
    let failures = run_all(&ids, "template", Mode::Template);
    assert!(failures.is_empty(), "{} failures:\n{}", failures.len(), failures.join("\n"));
}

// ---- random key sequences: undoing everything gives the original text, redoing it all back ----

use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers as M};

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

fn press(a: &mut App, code: KeyCode, mods: M) {
    a.handle_event(Event::Key(KeyEvent::new(code, mods)));
    a.after_event();
}

/// Editing keys (JetBrains defaults): typing incl. brackets, quotes, tabs and wide chars, line
/// actions, multi-caret, clipboard, completion of statements, folding.
fn random_key(r: &mut Rng) -> (KeyCode, M) {
    const CHARS: &[char] = &['a', 'x', ' ', '(', ')', '{', '}', '"', '\'', ';', 'ä', '😀', '\u{301}', '[', '/', '*'];
    let c = M::CONTROL;
    let s = M::SHIFT;
    let keys: &[(KeyCode, M)] = &[
        (KeyCode::Enter, M::NONE),
        (KeyCode::Backspace, M::NONE),
        (KeyCode::Delete, M::NONE),
        (KeyCode::Tab, M::NONE),
        (KeyCode::BackTab, s),
        (KeyCode::Left, M::NONE),
        (KeyCode::Right, M::NONE),
        (KeyCode::Up, M::NONE),
        (KeyCode::Down, M::NONE),
        (KeyCode::Left, s),
        (KeyCode::Right, s),
        (KeyCode::Up, s),
        (KeyCode::Down, s),
        (KeyCode::Home, M::NONE),
        (KeyCode::End, s),
        (KeyCode::Char('d'), c),
        (KeyCode::Char('y'), c),
        (KeyCode::Char('J'), c | s),
        (KeyCode::Char('U'), c | s),
        (KeyCode::Char('/'), c),
        (KeyCode::Char('/'), c | s),
        (KeyCode::Up, M::ALT | s),
        (KeyCode::Down, M::ALT | s),
        (KeyCode::Up, c | s),
        (KeyCode::Down, c | s),
        (KeyCode::Char('j'), M::ALT),
        (KeyCode::Char('w'), c),
        (KeyCode::PageDown, M::ALT),
        (KeyCode::Char('c'), c),
        (KeyCode::Char('x'), c),
        (KeyCode::Char('v'), c),
        (KeyCode::Esc, M::NONE),
        (KeyCode::Enter, c | s),
        (KeyCode::Enter, c),
        (KeyCode::Enter, s),
        (KeyCode::Enter, c | M::ALT),
        (KeyCode::Char('/'), M::ALT),
        (KeyCode::Backspace, c),
        (KeyCode::Delete, c),
        (KeyCode::Char('-'), c),
        (KeyCode::Char('='), c),
        (KeyCode::Char('t'), c | M::ALT),
        (KeyCode::Delete, c | s),
        (KeyCode::Char('c'), c | M::ALT),
        (KeyCode::Char('a'), c),
    ];
    if r.below(3) == 0 { (KeyCode::Char(CHARS[r.below(CHARS.len())]), M::NONE) } else { keys[r.below(keys.len())] }
}

/// Undo until nothing is left; the number of steps.
fn undo_all(a: &mut App) -> usize {
    let mut n = 0;
    while a.docs[a.active].doc.undo() {
        n += 1;
        assert!(n < 10_000, "undo never ends");
    }
    a.after_event();
    n
}

fn sequence(seed: u64, content: &str, dir: &Path) -> Result<(), String> {
    let mut r = Rng(seed);
    let mut a = app_with(dir, "a.c", content);
    let len = a.docs[0].doc.rope().len_chars();
    a.docs[0].doc.set_sels(layout(len, LAYOUTS[r.below(LAYOUTS.len())]));
    let original = text(&a);
    let mut keys = Vec::new();
    for _ in 0..40 {
        let (code, mods) = random_key(&mut r);
        keys.push(format!("{mods:?}+{code:?}"));
        press(&mut a, code, mods);
        if r.below(4) == 0 {
            // A menu (Surround, Unwrap, constant) gets its first entry.
            if matches!(a.overlay, myde::overlay::Overlay::Pick(_)) {
                press(&mut a, KeyCode::Enter, M::NONE);
            }
        }
        a.overlay = myde::overlay::Overlay::None;
        if a.docs.is_empty() || a.docs[a.active].doc.path != dir.join("a.c") {
            return Ok(());
        }
        check_sels_in_range(&a, &format!("seed {seed} after {keys:?}"))?;
    }
    press(&mut a, KeyCode::Esc, M::NONE);
    a.overlay = myde::overlay::Overlay::None;
    let last = text(&a);
    let n = undo_all(&mut a);
    if text(&a) != original {
        return Err(format!("seed {seed}: undo of all gave {:?}, expected {original:?}; keys {keys:?}", text(&a)));
    }
    let mut m = 0;
    while a.docs[a.active].doc.redo() {
        m += 1;
    }
    a.after_event();
    if text(&a) != last || m != n {
        return Err(format!(
            "seed {seed}: redo of all gave {:?} ({m}/{n} steps), expected {last:?}; keys {keys:?}",
            text(&a)
        ));
    }
    Ok(())
}

#[test]
fn random_editing_undoes_and_redoes_completely() {
    let seeds: u64 = std::env::var("QA_SEEDS").ok().and_then(|s| s.parse().ok()).unwrap_or(300);
    let failures: Vec<String> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..6u64)
            .map(|t| {
                scope.spawn(move || {
                    let dir = tmp(&format!("seq-{t}"));
                    let mut failures = Vec::new();
                    for k in (t..seeds).step_by(6) {
                        let seed = 0x9E37_79B9_7F4A_7C15 ^ (k * 7919 + 1);
                        let content = DOCS[k as usize % DOCS.len()];
                        match catch_unwind(AssertUnwindSafe(|| sequence(seed, content, &dir))) {
                            Ok(Ok(())) => {}
                            Ok(Err(e)) => failures.push(e),
                            Err(_) => failures.push(format!("PANIC: seed {seed} on {content:?}")),
                        }
                    }
                    failures
                })
            })
            .collect();
        handles.into_iter().flat_map(|h| h.join().unwrap()).collect()
    });
    assert!(failures.is_empty(), "{} failures:\n{}", failures.len(), failures.join("\n"));
}
