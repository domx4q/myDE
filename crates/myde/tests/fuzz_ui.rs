//! Random keys, mouse events, pastes, folds, soft wrap and window sizes on the whole app: no
//! panic, carets stay in the text, the caret stays on screen after a key.
//! More with MYDE_FUZZ_STEPS / MYDE_FUZZ_SEED.

use myde::app::{App, Options};
use myde::overlay::Overlay;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers as M, MouseButton, MouseEvent, MouseEventKind};
use std::fs;
use std::path::{Path, PathBuf};

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-fuzz-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(d.join("config")).unwrap();
    d
}

fn app(d: &Path, text: &str, vim: bool) -> (App, PathBuf) {
    let config = format!("[lsp]\ncommand = []\n[editor]\nvim = {vim}\n");
    fs::write(d.join("config/config.toml"), config).unwrap();
    let file = d.join("a.c");
    fs::write(&file, text).unwrap();
    let a = App::new(Options {
        files: vec![file.clone()],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    (a, file)
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn pick<T: Copy>(&mut self, v: &[T]) -> T {
        v[self.next() as usize % v.len()]
    }
}

const TEXTS: &[&str] = &[
    "",
    "\n\n\n",
    "int main() {\n    if (x) {\n        return 0;\n    }\n}\n",
    "a\tb\t\tc\n日本語のテキスト 日本語 日本語\n👍🏽 e\u{301} x\u{200d}y \u{feff}z\n\t\t\tdeep\n",
    "void f(void) {\n    /* long long long long long long long long long long long long long long comment */\n    int a[] = {1, 2, 3};\n}\n\nstruct s {\n    int x;\n};\n",
];

const SIZES: &[(u16, u16)] =
    &[(1, 1), (2, 2), (9, 2), (10, 3), (11, 4), (14, 5), (20, 5), (40, 10), (80, 24), (300, 60)];

fn random_key(r: &mut Rng) -> KeyEvent {
    let mods =
        r.pick(&[M::NONE, M::NONE, M::NONE, M::SHIFT, M::CONTROL, M::ALT, M::CONTROL | M::SHIFT, M::ALT | M::SHIFT]);
    let code = match r.next() % 6 {
        0 | 1 => KeyCode::Char(
            r.pick(&['a', 'x', ' ', '{', '}', '(', '"', ';', 'ä', '日', '👍', '\u{301}', '/', '-', '+', '.']),
        ),
        2 => KeyCode::Char(r.pick(&['z', 'y', 'd', 'w', 'x', 'c', 'v', 'a', 'j', 'f', 'g', 'r', 'u', 'e', 'b', 'k'])),
        _ => r.pick(&[
            KeyCode::Enter,
            KeyCode::Backspace,
            KeyCode::Delete,
            KeyCode::Tab,
            KeyCode::BackTab,
            KeyCode::Left,
            KeyCode::Right,
            KeyCode::Up,
            KeyCode::Down,
            KeyCode::Home,
            KeyCode::End,
            KeyCode::PageUp,
            KeyCode::PageDown,
            KeyCode::Esc,
            KeyCode::Insert,
        ]),
    };
    KeyEvent::new(code, mods)
}

fn random_mouse(r: &mut Rng, (w, h): (u16, u16)) -> MouseEvent {
    let kind = r.pick(&[
        MouseEventKind::Down(MouseButton::Left),
        MouseEventKind::Down(MouseButton::Left),
        MouseEventKind::Down(MouseButton::Right),
        MouseEventKind::Up(MouseButton::Left),
        MouseEventKind::Drag(MouseButton::Left),
        MouseEventKind::Drag(MouseButton::Left),
        MouseEventKind::Moved,
        MouseEventKind::ScrollDown,
        MouseEventKind::ScrollUp,
        MouseEventKind::ScrollLeft,
        MouseEventKind::ScrollRight,
        MouseEventKind::Down(MouseButton::Middle),
        MouseEventKind::Up(MouseButton::Right),
        MouseEventKind::Drag(MouseButton::Right),
    ]);
    let coord = |r: &mut Rng, n: u16| match r.next() % 8 {
        0 => u16::MAX,
        1 => n.saturating_add(r.next() as u16 % 5),
        _ => r.next() as u16 % n.max(1),
    };
    let (column, row) = (coord(r, w), coord(r, h));
    let modifiers = r.pick(&[M::NONE, M::NONE, M::SHIFT, M::ALT, M::CONTROL, M::CONTROL | M::SHIFT]);
    MouseEvent { kind, column, row, modifiers }
}

fn overlay_name(o: &Overlay) -> &'static str {
    match o {
        Overlay::None => "-",
        Overlay::Find(_) => "find",
        Overlay::GotoLine(_) => "gotoline",
        Overlay::Goto(_) => "goto",
        Overlay::Pick(_) => "pick",
        Overlay::Settings(_) => "settings",
        Overlay::FileOp(_) => "fileop",
        Overlay::Confirm(_) => "confirm",
        Overlay::History(_) => "history",
        Overlay::Doc(_) => "doc",
        Overlay::Message(_) => "message",
        Overlay::Diff(_) => "diff",
        _ => "other",
    }
}

/// The caret's screen row is among the drawn ones and, without wrap, its column too.
fn caret_shown(a: &App) -> Result<(), String> {
    let dv = &a.docs[a.active];
    let v = &dv.view;
    if v.height == 0 {
        return Ok(());
    }
    let rope = dv.doc.rope();
    let head = dv.doc.sels().primary().head;
    let line = v.visible_line(rope.char_to_line(head));
    let rows = v.visible_rows(rope, 4);
    let ok =
        rows.iter().any(|r| r.line == line && (rope.char_to_line(head) != line || (r.from <= head && head <= r.to)));
    if !ok {
        return Err(format!("caret {head} (line {line}) not in rows {rows:?}, view {v:?}"));
    }
    if !v.wrap && rope.char_to_line(head) == line {
        let col = v.display_col(rope, head, 4);
        if col < v.left || col >= v.left + v.width {
            return Err(format!("caret column {col} outside {}..{}", v.left, v.left + v.width));
        }
    }
    Ok(())
}

fn fuzz(vim: bool, seed: u64) {
    let env = |k: &str| std::env::var(k).ok().and_then(|v| v.parse::<u64>().ok());
    let steps = env("MYDE_FUZZ_STEPS").unwrap_or(300);
    let mut r = Rng(env("MYDE_FUZZ_SEED").unwrap_or(seed) | 1);
    for (n, text) in TEXTS.iter().enumerate() {
        let d = tmp(&format!("{}{n}", if vim { "vim" } else { "ide" }));
        let (mut a, file) = app(&d, text, vim);
        let mut size = (40, 10);
        let mut term = Terminal::new(TestBackend::new(size.0, size.1)).unwrap();
        for step in 0..steps {
            if std::env::var("MYDE_FUZZ_STOP").is_ok_and(|v| v == format!("{n}:{step}")) {
                return;
            }
            let what = r.next() % 100;
            let t0 = std::time::Instant::now();
            let mut ev = String::new();
            let mut check_caret = false;
            let before = a.active_doc().map(|d| (d.doc.path.clone(), d.doc.sels().primary().head, d.doc.version()));
            match what {
                0..=59 => {
                    let k = random_key(&mut r);
                    // Programs and tool windows (terminal, run, debugger) are not part of this test.
                    let tool = matches!(k.code, KeyCode::F(_))
                        || (k.modifiers.contains(M::ALT) && k.code == KeyCode::Char('f'));
                    if !tool {
                        ev = format!("{k:?}");
                        a.handle_event(Event::Key(k));
                        check_caret =
                            !matches!(k.code, KeyCode::Up | KeyCode::Down | KeyCode::PageUp | KeyCode::PageDown)
                                || !k.modifiers.contains(M::CONTROL);
                    }
                }
                60..=79 => {
                    let m = random_mouse(&mut r, size);
                    ev = format!("{m:?}");
                    a.handle_event(Event::Mouse(m));
                }
                80..=84 => {
                    let p = match r.next() % 6 {
                        0 => "x".repeat(if r.next() % 8 == 0 { 200_000 } else { 3000 }),
                        1 => "a\r\nb\rc\n".into(),
                        2 => "日本\t👍\u{301}\n".repeat(50),
                        3 => String::new(),
                        4 => "{\n}\n".into(),
                        _ => "\u{0}\u{1b}[31m\u{7f}".into(),
                    };
                    ev = format!("paste {}", p.len());
                    a.handle_event(Event::Paste(p));
                }
                85..=87 => {
                    // Any action but those that quit, close the file or start programs.
                    const SKIP: &[&str] = &[
                        "Exit", "Close", "Terminal", "Run", "Compile", "Stop", "Debug", "Step", "Resume", "Evaluate",
                        "Push", "Reformat", "Checkin", "Commit", "Rollback",
                    ];
                    let ids: Vec<&str> = myde::actions::IMPLEMENTED
                        .iter()
                        .copied()
                        .filter(|id| !SKIP.iter().any(|s| id.contains(s)))
                        .collect();
                    let id = r.pick(&ids);
                    ev = id.to_string();
                    myde::actions::dispatch(&mut a, id);
                }
                88..=89 => {
                    let id = r.pick(&[
                        "CollapseAllRegions",
                        "ExpandAllRegions",
                        "CollapseRegion",
                        "ExpandRegion",
                        "EditorToggleUseSoftWraps",
                        "ToggleInlayHints",
                        "$Undo",
                        "$Redo",
                        "EditorSelectWord",
                        "EditorCloneCaretBelow",
                    ]);
                    ev = id.to_string();
                    myde::actions::dispatch(&mut a, id);
                    check_caret = !id.contains("Region");
                }
                90..=94 => {
                    // Mostly the listed sizes, sometimes any size up to 320x100 (also 0 rows).
                    size =
                        if r.next() % 4 == 0 { (r.next() as u16 % 321, r.next() as u16 % 101) } else { r.pick(SIZES) };
                    term = Terminal::new(TestBackend::new(size.0, size.1)).unwrap();
                    a.handle_event(Event::Resize(size.0, size.1));
                }
                _ => {
                    // Back to the editor: dialogs and tool windows closed.
                    a.handle_event(Event::Key(KeyEvent::new(KeyCode::Esc, M::NONE)));
                    a.overlay = Overlay::None;
                }
            }
            a.after_event();
            if a.docs.is_empty() {
                a.open(&file);
            }
            for dv in &a.docs {
                let len = dv.doc.rope().len_chars();
                assert!(
                    dv.doc.sels().ranges().iter().all(|s| s.head <= len && s.anchor <= len),
                    "step {step}: caret out of text"
                );
            }
            term.draw(|f| a.render(f)).unwrap();
            if std::env::var_os("MYDE_FUZZ_TRACE").is_some() && t0.elapsed().as_millis() > 300 {
                let dv = &a.docs[a.active];
                eprintln!(
                    "slow: text {n} step {step} {ev} size {size:?}: {:?}; len {} sels {} wrap {} folds {} template {} completion {} overlay {} status {:?}",
                    t0.elapsed(),
                    dv.doc.rope().len_chars(),
                    dv.doc.sels().len(),
                    dv.view.wrap,
                    dv.view.hidden.len(),
                    dv.template.is_some(),
                    a.completion.is_some(),
                    overlay_name(&a.overlay),
                    a.status()
                );
            }
            // Only a caret that moved (or text that changed) must be scrolled into view.
            let after = a.active_doc().map(|d| (d.doc.path.clone(), d.doc.sels().primary().head, d.doc.version()));
            check_caret &= before != after;
            let editing = matches!(a.overlay, Overlay::None) && !a.tree.focused && size.0 >= 20 && size.1 >= 5;
            if check_caret && editing && a.docs[a.active].reading.is_none() {
                if let Err(e) = caret_shown(&a) {
                    panic!("text {n}, step {step}, size {size:?}: {e}");
                }
            }
        }
        let _ = fs::remove_dir_all(&d);
    }
}

#[test]
fn random_ui_events_never_crash() {
    fuzz(false, 0x2545_f491_4f6c_dd1d);
}

#[cfg(feature = "vim")]
#[test]
fn random_ui_events_never_crash_in_vim_mode() {
    fuzz(true, 0x1234_5678_9abc_def1);
}
