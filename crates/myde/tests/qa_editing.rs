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
            | "myDE.RunPlain"
            // Swaps the tab to a read-only dump of the file on disk (a view, not an edit); its
            // round trip and data safety are tested in ex1_hex.rs.
            | "myDE.HexView"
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
    #[cfg_attr(not(feature = "templates"), allow(dead_code))]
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

/// `QA_ACTIONS=a,b` limits the run to some actions (debugging). `QA_SHARD=k/n` (1 <= k <= n)
/// keeps every n-th action starting with the k-th, so n machines share the work (CI).
fn chosen(all: &[&'static str]) -> Vec<&'static str> {
    let only = std::env::var("QA_ACTIONS").unwrap_or_default();
    let shard = std::env::var("QA_SHARD").unwrap_or_default();
    let (k, n) = match shard.split_once('/').map(|(k, n)| (k.parse::<usize>(), n.parse::<usize>())) {
        None => (1, 1),
        Some((Ok(k), Ok(n))) if (1..=n).contains(&k) => (k, n),
        Some(_) => panic!("QA_SHARD={shard:?}: expected k/n with 1 <= k <= n"),
    };
    all.iter()
        .copied()
        .filter(|id| only.is_empty() || only.split(',').any(|o| o == *id))
        .enumerate()
        .filter(|(i, _)| i % n == k - 1)
        .map(|(_, id)| id)
        .collect()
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

#[cfg(feature = "templates")]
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
        if r.below(12) == 0 {
            // A live template: its fields are linked carets until Esc or the caret leaves.
            let abbr = ["fori", "if", "sw", "pf"][r.below(4)];
            keys.push(format!("{abbr}+Tab"));
            for c in abbr.chars() {
                press(&mut a, KeyCode::Char(c), M::NONE);
            }
            press(&mut a, KeyCode::Tab, M::NONE);
            continue;
        }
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
        if let Some(t) = &a.docs[a.active].template {
            let len = a.docs[a.active].doc.rope().len_chars();
            if t.places().iter().any(|&(x, y)| x > y || y > len) {
                return Err(format!("seed {seed}: template places {:?} outside {len} after {keys:?}", t.places()));
            }
        }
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

// ---- Vim mode: random normal/visual/insert key sequences ----

#[cfg(feature = "vim")]
fn vim_sequence(seed: u64, content: &str, dir: &Path) -> Result<(), String> {
    const KEYS: &[&str] = &[
        "h",
        "j",
        "k",
        "l",
        "w",
        "b",
        "e",
        "W",
        "B",
        "E",
        "0",
        "^",
        "$",
        "gg",
        "G",
        "x",
        "X",
        "dd",
        "dw",
        "de",
        "db",
        "cw",
        "cc",
        "C",
        "D",
        "S",
        "s",
        "J",
        "p",
        "P",
        "yy",
        "yw",
        "u",
        "<C-r>",
        ".",
        "o",
        "O",
        "a",
        "A",
        "i",
        "I",
        "<Esc>",
        "<Esc>",
        "<Esc>",
        "v",
        "V",
        "<C-v>",
        "d",
        "y",
        ">",
        "<",
        ">>",
        "<<",
        "~",
        "r",
        "f",
        "t",
        "F",
        "T",
        ";",
        ",",
        "%",
        "ci(",
        "di\"",
        "da{",
        "yi{",
        "viw",
        "2",
        "3",
        "dj",
        "dk",
        "d$",
        "d0",
        "*",
        "#",
        "n",
        "N",
        "/",
        "?",
        "<CR>",
        "<BS>",
        "zz",
        "za",
        "gJ",
        "xp",
        "ddp",
        "qa",
        "q",
        "@a",
        "ma",
        "'a",
        "`a",
        "gU",
        "gu",
        "ab",
        "ä",
        "😀",
        "\t",
        " ",
        "(",
        "}",
        "\"",
        "R",
        ":s/a/b/<CR>",
        ":%s/x/yy/g<CR>",
        ":d<CR>",
        ":3<CR>",
        "<C-a>",
        "<C-x>",
        "gv",
        "o",
        "I",
        "A",
        "c",
        "<Down>",
        "<Up>",
        "<Left>",
        "<Right>",
    ];
    let mut r = Rng(seed);
    let mut a = app_with(dir, "a.c", content);
    let len = a.docs[0].doc.rope().len_chars();
    a.docs[0].doc.set_sels(Selections::caret(len * r.below(5) / 4));
    a.after_event();
    let original = text(&a);
    let mut keys = String::new();
    for _ in 0..40 {
        let k = KEYS[r.below(KEYS.len())];
        keys.push_str(k);
        vim_keys(&mut a, k);
        a.overlay = myde::overlay::Overlay::None;
        if a.docs.is_empty() || a.docs[a.active].doc.path != dir.join("a.c") {
            return Ok(());
        }
        check_sels_in_range(&a, &format!("vim seed {seed} on {content:?} after {keys:?}"))?;
        // Normal mode: carets only, on a char of their line (not after its end).
        if a.vim.mode == myde::vim::Mode::Normal && a.vim.cmdline.is_none() && a.docs[a.active].template.is_none() {
            let rope = a.docs[a.active].doc.rope();
            for s in a.docs[a.active].doc.sels().ranges() {
                if !s.is_empty() || myde_core::vim::clamp_normal(rope, s.head) != s.head {
                    return Err(format!("vim seed {seed} on {content:?}: Normal mode caret {s:?} after {keys:?}"));
                }
            }
        }
    }
    vim_keys(&mut a, "<Esc><Esc>");
    let last = text(&a);
    let n = undo_all(&mut a);
    if text(&a) != original {
        return Err(format!("vim seed {seed}: undo of all gave {:?}, expected {original:?}; keys {keys:?}", text(&a)));
    }
    // Only as many steps as were undone: a final `u` left more on the redo stack.
    let m = (0..n).take_while(|_| a.docs[a.active].doc.redo()).count();
    a.after_event();
    if text(&a) != last || m != n {
        return Err(format!(
            "vim seed {seed}: redo of all gave {:?} ({m}/{n}), expected {last:?}; keys {keys:?}",
            text(&a)
        ));
    }
    Ok(())
}

/// Keys in Vim notation: plain chars, `<Esc>`, `<CR>`, `<BS>`, `<C-x>`, arrows.
#[cfg(feature = "vim")]
fn vim_keys(a: &mut App, s: &str) {
    let mut rest = s;
    while let Some(c) = rest.chars().next() {
        if c == '<' {
            if let Some(end) = rest.find('>') {
                let (code, mods) = match &rest[1..end] {
                    "Esc" => (KeyCode::Esc, M::NONE),
                    "CR" => (KeyCode::Enter, M::NONE),
                    "BS" => (KeyCode::Backspace, M::NONE),
                    "Down" => (KeyCode::Down, M::NONE),
                    "Up" => (KeyCode::Up, M::NONE),
                    "Left" => (KeyCode::Left, M::NONE),
                    "Right" => (KeyCode::Right, M::NONE),
                    n if n.starts_with("C-") => (KeyCode::Char(n[2..].chars().next().unwrap()), M::CONTROL),
                    _ => (KeyCode::Char('<'), M::NONE),
                };
                if code != KeyCode::Char('<') || end == 1 {
                    press(a, code, mods);
                    rest = &rest[end + 1..];
                    continue;
                }
            }
        }
        let code = if c == '\t' { KeyCode::Tab } else { KeyCode::Char(c) };
        press(a, code, M::NONE);
        rest = &rest[c.len_utf8()..];
    }
}

#[cfg(feature = "vim")]
#[test]
fn random_vim_keys_undo_and_redo_completely() {
    let seeds: u64 = std::env::var("QA_SEEDS").ok().and_then(|s| s.parse().ok()).unwrap_or(300);
    let failures: Vec<String> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..6u64)
            .map(|t| {
                scope.spawn(move || {
                    let dir = tmp(&format!("vim-{t}"));
                    fs::write(dir.join("config/config.toml"), "[lsp]\ncommand = []\n[editor]\nvim = true\n").unwrap();
                    let mut failures = Vec::new();
                    for k in (t..seeds).step_by(6) {
                        let seed = 0xD1B5_4A32_D192_ED03 ^ (k * 104_729 + 7);
                        let content = DOCS[k as usize % DOCS.len()];
                        match catch_unwind(AssertUnwindSafe(|| vim_sequence(seed, content, &dir))) {
                            Ok(Ok(())) => {}
                            Ok(Err(e)) => failures.push(e),
                            Err(_) => failures.push(format!("PANIC: vim seed {seed} on {content:?}")),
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

// ---- single findings ----

fn later(a: &mut App) {
    a.tick(std::time::Instant::now() + std::time::Duration::from_secs(30));
    a.after_event();
}

#[test]
fn hippie_completion_is_autosaved() {
    let dir = tmp("hippie-save");
    let mut a = app_with(&dir, "a.c", "counter = 1;\nco");
    a.docs[0].doc.set_sels(Selections::caret(15));
    press(&mut a, KeyCode::Char('/'), M::ALT);
    assert_eq!(text(&a), "counter = 1;\ncounter");
    later(&mut a);
    assert_eq!(fs::read_to_string(dir.join("a.c")).unwrap(), "counter = 1;\ncounter");
}

/// Runs Vim keys on `marked` (`|` caret) and shows the result the same way.
#[cfg(feature = "vim")]
fn vim_run(marked: &str, k: &str) -> String {
    let dir = tmp("vim-run");
    fs::write(dir.join("config/config.toml"), "[lsp]\ncommand = []\n[editor]\nvim = true\n").unwrap();
    let (t, s) = myde_core::testutil::parse(marked);
    let mut a = app_with(&dir, "a.c", &t);
    a.docs[0].doc.set_sels(s);
    a.after_event();
    vim_keys(&mut a, k);
    myde_core::testutil::render(a.docs[0].doc.rope(), a.docs[0].doc.sels())
}

#[cfg(feature = "vim")]
#[test]
fn vim_probes() {
    let cases: &[(&str, &str, &str)] = &[
        ("|foo bar", "dw", "|bar"),
        ("foo |bar", "dw", "foo| "),
        ("a|b\nc", "dd", "|c"),
        ("a\n|b", "dd", "|a"),
        ("|abc", "xxxx", "|"),
        ("a|bc", "D", "|a"),
        ("|ab\ncd", "J", "ab| cd"),
        ("|a b", "cwX<Esc>", "|X b"),
        ("|foo  bar", "cwX<Esc>", "|X  bar"),
        ("a|(b c)d", "ci(X<Esc>", "a(|X)d"),
        ("|x", "yyp", "x\n|x"),
        ("|1", "<C-a>", "|2"),
        ("foo |-1", "<C-a>", "foo |0"),
        ("|abc", "~~~", "AB|C"),
        ("|a\nb\nc", "Vjd", "|c"),
        ("|word", "3x", "|d"),
        ("|a", ">>", "    |a"),
        ("|    a", "<<", "|a"),
        ("a|bc", "rX", "a|Xc"),
        ("|abc def", "de", "| def"),
        ("abc |def", "db", "|def"),
        ("|", "dd", "|"),
        ("|", "x", "|"),
        ("|", "J", "|"),
        ("|", "D", "|"),
        ("|", "cca<Esc>", "|a"),
        ("|a\n", "ob<Esc>", "a\n|b\n"),
        ("|ä😀b", "x", "|😀b"),
        ("|ä😀b", "lx", "ä|b"),
        ("|a b c", "2dw", "|c"),
        ("|a b c", "d2w", "|c"),
        ("|abc", "$x", "a|b"),
        ("|aaa", ":s/a/b/<CR>", "|baa"),
        ("|aaa", ":%s/a/b/g<CR>", "|bbb"),
        ("|one two", "yiwP", "on|eone two"),
        ("|a\nb", "yyjp", "a\nb\n|a"),
        ("|abc", "vlld", "|"),
        ("ab|c", "aX<Esc>", "abc|X"),
        ("|abc", "AX<Esc>", "abc|X"),
        ("|abc", "i<Esc>", "|abc"),
        ("a|bc", "i<Esc>", "|abc"),
        ("|foo(bar)", "%", "foo(bar|)"),
        ("|a\nb\nc", "dj", "|c"),
        ("a\n|b\nc", "dk", "|c"),
        ("|a b", "dw.", "|"),
        ("|abc", "xp", "b|ac"),
        ("|ab\ncd", "ddp", "cd\n|ab"),
        ("\t|a", "0", "|\ta"),
        ("|\ta", "^", "\t|a"),
        ("|a\n\nb", "}", "a\n|\nb"),
        ("|abc", "2~", "AB|c"),
        ("ab|c", "X", "a|c"),
        ("|abc", "X", "|abc"),
        ("|x\ny", "ddu", "|x\ny"),
        ("a|b\nc", "ccX<Esc>", "|X\nc"),
        ("|  x", "SY<Esc>", "  |Y"),
        ("|a\nb", "Jx", "a|b"),
        ("|a.b", "w", "a|.b"),
        ("|a.b", "W", "a.|b"),
        ("|ab cd", "e", "a|b cd"),
        ("|abc", "ylp", "a|abc"),
        ("|a\nb\nc\nd", "2jdgg", "|d"),
        ("|a\nb\nc", "dG", "|"),
        ("a\n|b\nc", "dG", "|a"),
    ];
    let mut bad = Vec::new();
    for (start, k, want) in cases {
        let got = vim_run(start, k);
        if got != *want {
            bad.push(format!("{start:?} {k:?}: got {got:?}, Vim gives {want:?}"));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// Runs action ids on `marked` and shows the result.
fn act(marked: &str, ids: &[&str]) -> String {
    let dir = tmp("act");
    let (t, s) = myde_core::testutil::parse(marked);
    let mut a = app_with(&dir, "a.c", &t);
    a.docs[0].doc.set_sels(s);
    for id in ids {
        dispatch(&mut a, id);
        a.after_event();
    }
    myde_core::testutil::render(a.docs[0].doc.rope(), a.docs[0].doc.sels())
}

#[test]
fn line_action_probes() {
    let cases: &[(&str, &[&str], &str)] = &[
        // One line goes once; the caret keeps its column where it can.
        ("a|b|c\nd\ne", &["EditorDeleteLine"], "d|\ne"),
        ("a|b|c\nd", &["MoveLineDown"], "d\na|b|c"),
        ("a|b|c\nd", &["CommentByLineComment"], "//a|b|c\nd"),
        ("a\n|b", &["EditorDeleteLine"], "|a"),
        ("|a\nb", &["MoveLineUp"], "|a\nb"),
        ("a\n|b", &["MoveLineDown"], "a\n|b"),
        ("|", &["EditorDeleteLine"], "|"),
        ("|", &["EditorDuplicate"], "\n|"),
        ("|", &["EditorJoinLines"], "|"),
        ("|", &["$Cut"], "|"),
        // Like Ctrl+Y: the last line takes the line break before it along.
        ("a\nb|", &["$Cut"], "a|"),
        ("|a\n\tb", &["EditorJoinLines"], "a| b"),
        ("«ab»\ncd", &["EditorDuplicate"], "ab«ab»\ncd"),
        ("x|y", &["EditorToggleCase"], "X|Y"),
        ("|ab\ncd", &["$Copy", "EditorDown", "$Paste"], "ab\nab\n|cd"),
    ];
    let mut bad = Vec::new();
    for (start, ids, want) in cases {
        let got = act(start, ids);
        if got != *want {
            bad.push(format!("{start:?} {ids:?}: got {got:?}, want {want:?}"));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

#[test]
fn paste_probes() {
    let dir = tmp("paste");
    let mut a = app_with(&dir, "a.c", "x\ny\n");
    // Two carets, two clipboard lines: one line each (JetBrains).
    a.clipboard.set("1\n2".into(), false);
    a.docs[0].doc.set_sels(myde_core::testutil::parse("x|\ny|\n").1);
    dispatch(&mut a, "$Paste");
    assert_eq!(text(&a), "x1\ny2\n");
    // A whole line pasted with a selection replaces the selection (no line paste above).
    a.clipboard.set("L\n".into(), true);
    a.docs[0].doc.set_sels(Selections::single(Selection::new(0, 2)));
    dispatch(&mut a, "$Paste");
    assert_eq!(text(&a), "L\n\ny2\n");
}

#[test]
fn refactorings_do_not_edit_behind_the_find_bar() {
    let dir = tmp("find-edit");
    let mut a = app_with(&dir, "a.c", "int x = 42;\n");
    press(&mut a, KeyCode::Char('f'), M::CONTROL);
    for c in "42".chars() {
        press(&mut a, KeyCode::Char(c), M::NONE);
    }
    assert_eq!(sel_range(&a), (8, 10));
    // Introduce Constant (Ctrl+Alt+C) on the found literal would rewrite the file unseen.
    press(&mut a, KeyCode::Char('c'), M::CONTROL | M::ALT);
    assert_eq!(text(&a), "int x = 42;\n");
    assert!(matches!(a.overlay, myde::overlay::Overlay::Find(_)));
}

fn sel_range(a: &App) -> (usize, usize) {
    let p = a.docs[a.active].doc.sels().primary();
    (p.from(), p.to())
}

#[cfg(feature = "git")]
#[test]
fn rollback_in_a_read_only_file_reports_no_success() {
    use std::process::Command;
    let git = |d: &Path, args: &[&str]| {
        Command::new("git").args(args).current_dir(d).output().is_ok_and(|o| o.status.success())
    };
    let dir = tmp("rollback-ro");
    let r = dir.join("repo");
    fs::create_dir_all(&r).unwrap();
    if !git(&r, &["init", "-q", "-b", "main"]) {
        return; // no git
    }
    for (k, v) in [("user.name", "T"), ("user.email", "t@example.org"), ("commit.gpgsign", "false")] {
        assert!(git(&r, &["config", k, v]));
    }
    fs::write(r.join("a.c"), "int a;\n").unwrap();
    assert!(git(&r, &["add", "."]) && git(&r, &["commit", "-q", "-m", "x"]));
    let mut a = App::new(Options {
        files: vec![r.join("a.c")],
        state_dir: dir.join("state"),
        config_dir: dir.join("config"),
        system_clipboard: false,
    });
    press(&mut a, KeyCode::End, M::NONE);
    press(&mut a, KeyCode::Char('x'), M::NONE);
    let start = std::time::Instant::now();
    while myde::git::base_of(&a.docs[0]).is_none() {
        assert!(start.elapsed().as_secs() < 10, "git base");
        a.tick(std::time::Instant::now());
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    a.docs[0].doc.read_only = Some("Test".into());
    press(&mut a, KeyCode::Char('z'), M::CONTROL | M::ALT);
    assert_eq!(text(&a), "int a;x\n");
    assert!(a.status().unwrap_or("").contains("Schreibgeschützt"), "{:?}", a.status());
}
