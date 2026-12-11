//! QA round 7 (fix2): regression tests for the owner's decisions on the open findings of the
//! review and mutation areas.

use myde::app::{App, Options};
use myde::overlay::Overlay;
#[cfg(feature = "lsp")]
use myde_core::Selections;
#[cfg(feature = "lsp")]
use myde_lsp::protocol::path_to_uri;
#[cfg(feature = "lsp")]
use myde_lsp::serde_json::{Value, json};
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers as M};
use std::fs;
use std::path::{Path, PathBuf};

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-qa7-fix2-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(d.join("config")).unwrap();
    fs::write(d.join("config/config.toml"), "[lsp]\ncommand = []\n").unwrap();
    d
}

fn app_with(d: &Path, files: &[(&str, &str)]) -> App {
    for (name, text) in files {
        fs::write(d.join(name), text).unwrap();
    }
    App::new(Options {
        files: files.iter().map(|(n, _)| d.join(n)).collect(),
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    })
}

fn key(a: &mut App, code: KeyCode, mods: M) {
    a.handle_event(Event::Key(KeyEvent::new(code, mods)));
    a.after_event();
}

fn typ(a: &mut App, s: &str) {
    s.chars().for_each(|c| key(a, KeyCode::Char(c), M::NONE));
}

fn status_line(a: &mut App, w: u16, h: u16) -> String {
    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(w, h)).unwrap();
    term.draw(|f| a.render(f)).unwrap();
    myde_tui::buffer_lines(term.backend().buffer()).pop().unwrap()
}

/// Puts tab `i` into conflict: typed text, the file changed on disk, saving, Esc.
fn defer_conflict(a: &mut App, d: &Path, i: usize, name: &str) {
    a.active = i;
    typ(a, "x");
    fs::write(d.join(name), "geändert von außen, länger als vorher\n").unwrap();
    // Ctrl+S would show the first open conflict again; saving this tab asks about this one.
    assert!(!a.save_doc(i));
    assert!(matches!(a.overlay, Overlay::ExternalChange(n) if n == i), "{:?}", a.status());
    key(a, KeyCode::Esc, M::NONE);
    assert!(matches!(a.overlay, Overlay::None));
}

/// O1: after Esc in the conflict dialog autosave skips the file until the user decides; the
/// status bar names the conflict for as long as it lasts, not only until the next key.
#[test]
fn a_deferred_conflict_stays_visible_in_the_status_bar() {
    let d = tmp("conflict");
    let mut a = app_with(&d, &[("a.c", "int a;\n"), ("b.c", "int b;\n"), ("c.c", "int c;\n")]);
    assert!(!status_line(&mut a, 100, 24).contains("Konflikt"));
    defer_conflict(&mut a, &d, 0, "a.c");
    // Keys afterwards clear the message of the Esc; the marker stays.
    key(&mut a, KeyCode::Right, M::NONE);
    key(&mut a, KeyCode::Left, M::NONE);
    let s = status_line(&mut a, 100, 24);
    assert!(s.contains("⚠ a.c: Konflikt"), "{s:?}");
    // Several: the first one and how many more.
    defer_conflict(&mut a, &d, 1, "b.c");
    key(&mut a, KeyCode::Right, M::NONE);
    let s = status_line(&mut a, 100, 24);
    assert!(s.contains("⚠ a.c +1: Konflikt"), "{s:?}");
    // Also on another tab and at 80 columns (cut, but there).
    a.active = 2;
    key(&mut a, KeyCode::Right, M::NONE);
    assert!(status_line(&mut a, 80, 24).contains("⚠ a.c"));
    // Resolved by reloading a.c (Ctrl+S asks again) and closing b.c: gone.
    a.active = 0;
    key(&mut a, KeyCode::Char('s'), M::CONTROL);
    assert!(matches!(a.overlay, Overlay::ExternalChange(0)));
    key(&mut a, KeyCode::Char('r'), M::NONE);
    let s = status_line(&mut a, 100, 24);
    assert!(s.contains("⚠ b.c: Konflikt"), "{s:?}");
    a.active = 1;
    a.close_active();
    a.close_active(); // the second request closes the unsaved tab
    assert_eq!(a.docs.len(), 2);
    key(&mut a, KeyCode::Right, M::NONE);
    let s = status_line(&mut a, 100, 24);
    assert!(!s.contains("Konflikt"), "{s:?}");
    let _ = fs::remove_dir_all(&d);
}

#[cfg_attr(not(feature = "lsp"), allow(dead_code))]
fn pump(a: &mut App, cond: impl Fn(&App) -> bool) -> bool {
    for _ in 0..500 {
        a.tick(std::time::Instant::now());
        a.poll_lsp();
        a.after_event();
        if cond(a) {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    false
}

/// `examples/fake_lsp` answering with `script`, the files written and the first one open.
#[cfg(feature = "lsp")]
fn lsp_app(d: &Path, files: &[(&str, &str)], script: &Value) -> App {
    let bin = Path::new(env!("CARGO_BIN_EXE_myde")).with_file_name("examples/fake_lsp");
    fs::write(d.join("script.json"), script.to_string()).unwrap();
    let cfg = format!(
        "[lsp]\ncommand = [{:?}, {:?}]\n",
        bin.display().to_string(),
        d.join("script.json").display().to_string()
    );
    fs::write(d.join("config/config.toml"), cfg).unwrap();
    for (name, text) in files {
        fs::write(d.join(name), text).unwrap();
    }
    let mut a = App::new(Options {
        files: vec![d.join(files[0].0)],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    assert!(pump(&mut a, |a| a.lsp.is_ready()));
    a
}

#[cfg(feature = "lsp")]
fn lsp_range(l: u32, a: u32, b: u32) -> Value {
    json!({"start": {"line": l, "character": a}, "end": {"line": l, "character": b}})
}

#[cfg(feature = "lsp")]
const A_C: &str = "int total = 1;\nint f(void) { return total; }\n";
#[cfg(feature = "lsp")]
const B_C: &str = "int g(void) { return total; }\n";

/// a.c open, b.c closed; the server renames `total` to `sum` in both. Shift+F6, "sum", Enter:
/// the request is out, its answer not yet read.
#[cfg(feature = "lsp")]
fn send_rename(d: &Path, edit: Value) -> App {
    let script = json!({"textDocument/prepareRename": {"range": lsp_range(0, 4, 9), "placeholder": "total"},
                        "textDocument/rename": edit});
    let mut a = lsp_app(d, &[("a.c", A_C), ("b.c", B_C)], &script);
    // Written long before the rename, as files are: one changed right before it counts as changed.
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(10);
    fs::File::options().append(true).open(d.join("b.c")).unwrap().set_modified(old).unwrap();
    a.docs[0].doc.set_sels(Selections::caret(5));
    key(&mut a, KeyCode::F(6), M::SHIFT);
    assert!(pump(&mut a, |a| matches!(a.overlay, Overlay::Rename(_))));
    typ(&mut a, "sum");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(!matches!(a.overlay, Overlay::Rename(_)));
    a
}

#[cfg(feature = "lsp")]
fn rename_edit(d: &Path) -> Value {
    let (ua, ub) = (path_to_uri(&d.join("a.c")), path_to_uri(&d.join("b.c")));
    json!({"changes": {
        ua: [{"range": lsp_range(0, 4, 9), "newText": "sum"}, {"range": lsp_range(1, 21, 26), "newText": "sum"}],
        ub: [{"range": lsp_range(0, 21, 26), "newText": "sum"}]}})
}

#[cfg(feature = "lsp")]
fn refused(a: &App) -> bool {
    a.status().is_some_and(|s| s.contains("Umbenennen abgebrochen"))
}

/// O2a: b.c was closed when the rename went out and is open and changed when the answer comes:
/// the server's positions for b.c are stale, so nothing of the rename is applied.
#[cfg(feature = "lsp")]
#[test]
fn a_rename_refuses_a_file_opened_and_changed_meanwhile() {
    let d = tmp("rename-open");
    let mut a = send_rename(&d, rename_edit(&d));
    a.open(&d.join("b.c"));
    let b = a.active;
    a.docs[b].doc.set_sels(Selections::caret(0));
    typ(&mut a, "/* x */ ");
    assert!(pump(&mut a, refused), "{:?}", a.status());
    assert!(a.status().unwrap().contains("b.c"), "{:?}", a.status());
    assert_eq!(a.docs[0].doc.rope().to_string(), A_C);
    let b = a.docs.iter().position(|x| x.doc.path.ends_with("b.c")).unwrap();
    assert_eq!(a.docs[b].doc.rope().to_string(), format!("/* x */ {B_C}"));
    let _ = fs::remove_dir_all(&d);
}

/// O2a: b.c (closed) was changed on disk after the rename went out: refused as a whole.
#[cfg(feature = "lsp")]
#[test]
fn a_rename_refuses_a_closed_file_changed_on_disk_meanwhile() {
    let d = tmp("rename-disk");
    let mut a = send_rename(&d, rename_edit(&d));
    let changed = format!("/* neu */\n{B_C}");
    fs::write(d.join("b.c"), &changed).unwrap();
    assert!(pump(&mut a, refused), "{:?}", a.status());
    assert_eq!(a.docs[0].doc.rope().to_string(), A_C);
    assert!(a.docs.iter().all(|x| !x.doc.path.ends_with("b.c")), "b.c not opened");
    assert_eq!(fs::read_to_string(d.join("b.c")).unwrap(), changed);
    let _ = fs::remove_dir_all(&d);
}

/// Unchanged files: the rename still goes through (the guard must not refuse everything).
#[cfg(feature = "lsp")]
#[test]
fn a_rename_of_unchanged_closed_files_still_applies() {
    let d = tmp("rename-ok");
    let mut a = send_rename(&d, rename_edit(&d));
    assert!(pump(&mut a, |a| a.status().is_some_and(|s| s.contains("umbenannt"))), "{:?}", a.status());
    assert_eq!(a.docs[0].doc.rope().to_string(), "int sum = 1;\nint f(void) { return sum; }\n");
    let b = a.docs.iter().position(|x| x.doc.path.ends_with("b.c")).unwrap();
    assert_eq!(a.docs[b].doc.rope().to_string(), "int g(void) { return sum; }\n");
    let _ = fs::remove_dir_all(&d);
}

/// O2b: one malformed edit (b.c: a backward range) or a file operation in the server's answer:
/// the rename is refused as a whole, not applied to a.c and reported as done.
#[cfg(feature = "lsp")]
#[test]
fn a_rename_answer_with_a_malformed_part_is_refused_as_a_whole() {
    let d = tmp("rename-bad");
    let ub = path_to_uri(&d.join("b.c"));
    let mut edit = rename_edit(&d);
    edit["changes"][&ub] = json!([{"range": lsp_range(0, 26, 21), "newText": "sum"}]);
    let mut a = send_rename(&d, edit);
    assert!(pump(&mut a, refused), "{:?}", a.status());
    assert_eq!(a.docs[0].doc.rope().to_string(), A_C);

    let d = tmp("rename-op");
    let ua = path_to_uri(&d.join("a.c"));
    let edit = json!({"documentChanges": [
        {"textDocument": {"uri": ua, "version": 1}, "edits": [{"range": lsp_range(0, 4, 9), "newText": "sum"}]},
        {"kind": "rename", "oldUri": ub, "newUri": path_to_uri(&d.join("c.c"))}]});
    let mut a = send_rename(&d, edit);
    assert!(pump(&mut a, refused), "{:?}", a.status());
    assert!(a.status().unwrap().contains("„rename“"), "{:?}", a.status());
    assert_eq!(a.docs[0].doc.rope().to_string(), A_C);
    let _ = fs::remove_dir_all(&d);
}

fn carets_at_line_starts(a: &mut App, lines: usize) {
    let rope = a.docs[a.active].doc.rope().clone();
    let sels = (0..lines).map(|l| myde_core::Selection::caret(rope.line_to_char(l))).collect();
    a.docs[a.active].doc.set_sels(myde_core::Selections::new(sels, 0));
}

/// C1: a paste puts the whole clipboard at every caret; past 10 MB in all it is refused with
/// Vim's message, as `1000p` is, instead of building gigabytes.
#[test]
fn a_paste_at_many_carets_is_capped_like_vim_put() {
    let d = tmp("paste-cap");
    let text = "x\n".repeat(11);
    let mut a = app_with(&d, &[("a.txt", &text)]);
    let big = "y".repeat(1 << 20);
    a.clipboard.set(big.clone(), false);
    carets_at_line_starts(&mut a, 11);
    myde::actions::dispatch(&mut a, "$Paste");
    a.after_event();
    assert_eq!(a.docs[0].doc.rope().to_string(), text, "nothing pasted");
    assert!(a.status().is_some_and(|s| s.contains("über 10 MB")), "{:?}", a.status());
    // From the history list (Ctrl+Shift+V) the same.
    key(&mut a, KeyCode::Right, M::NONE); // a key clears the message
    assert!(a.status().is_none(), "{:?}", a.status());
    myde::actions::dispatch(&mut a, "PasteMultiple");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(a.docs[0].doc.rope().to_string(), text, "nothing pasted");
    assert!(a.status().is_some_and(|s| s.contains("über 10 MB")), "{:?}", a.status());
    // Below the limit, and one line per caret: pasted as before.
    a.clipboard.set("1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n11".into(), false);
    carets_at_line_starts(&mut a, 11);
    myde::actions::dispatch(&mut a, "$Paste");
    a.after_event();
    assert!(a.docs[0].doc.rope().to_string().starts_with("1x\n2x\n"), "{:?}", a.status());
    let _ = fs::remove_dir_all(&d);
}

/// C1 follow-up: a paste from the terminal (bracketed paste, Ctrl+Shift+V in Konsole/GNOME)
/// lands at every caret too and is capped like Ctrl+V.
#[test]
fn a_terminal_paste_at_many_carets_is_capped_too() {
    let d = tmp("paste-cap-terminal");
    let text = "x\n".repeat(11);
    let mut a = app_with(&d, &[("a.txt", &text)]);
    carets_at_line_starts(&mut a, 11);
    a.handle_event(Event::Paste("y".repeat(1 << 20)));
    a.after_event();
    assert_eq!(a.docs[0].doc.rope().to_string(), text, "nothing pasted");
    assert!(a.status().is_some_and(|s| s.contains("über 10 MB")), "{:?}", a.status());
    // A normal terminal paste at those carets still works.
    a.handle_event(Event::Paste("z".into()));
    a.after_event();
    assert!(a.docs[0].doc.rope().to_string().starts_with("zx\nzx\n"));
    let _ = fs::remove_dir_all(&d);
}

/// C1: Alt+/ completes at every caret behind the same prefix: a huge word times many carets is
/// refused the same way.
#[test]
fn hippie_completion_at_many_carets_is_capped() {
    let d = tmp("hippie-cap");
    let text = format!("w{}\nw\nw\nw\nw\n", "a".repeat(2_700_000));
    let mut a = app_with(&d, &[("a.txt", &text)]);
    let rope = a.docs[0].doc.rope().clone();
    let sels = (1..5).map(|l| myde_core::Selection::caret(rope.line_to_char(l) + 1)).collect();
    a.docs[0].doc.set_sels(myde_core::Selections::new(sels, 0));
    myde::actions::dispatch(&mut a, "HippieCompletion");
    a.after_event();
    assert_eq!(a.docs[0].doc.rope().len_chars(), text.chars().count(), "nothing inserted");
    assert!(a.status().is_some_and(|s| s.contains("über 10 MB")), "{:?}", a.status());
    let _ = fs::remove_dir_all(&d);
}

/// C1: a completion entry goes to every caret behind the same word: a huge entry times many
/// carets is refused the same way.
#[cfg(feature = "lsp")]
#[test]
fn a_completion_at_many_carets_is_capped() {
    let d = tmp("compl-cap");
    let big = format!("pr{}", "a".repeat(1 << 20));
    let script = json!({"textDocument/completion": {"isIncomplete": false, "items": [
        {"label": "print_big", "filterText": "print_big", "insertText": big, "kind": 3}]}});
    let mut a = lsp_app(&d, &[("a.c", &"\n".repeat(10))], &script);
    carets_at_line_starts(&mut a, 11);
    typ(&mut a, "pr");
    // Wait for the server's entry itself: before its answer the list can hold only the `prog`
    // template (slow CI runners), and Enter would expand that instead.
    let shown =
        |a: &App| a.completion.as_ref().and_then(|c| c.shown.iter().position(|&i| c.items[i].label == "print_big"));
    assert!(pump(&mut a, |a| shown(a).is_some()));
    let at = shown(&a).unwrap();
    a.completion.as_mut().unwrap().selected = at;
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(a.docs[0].doc.rope().to_string(), "pr\n".repeat(10) + "pr", "nothing inserted");
    assert!(a.status().is_some_and(|s| s.contains("über 10 MB")), "{:?}", a.status());
    let _ = fs::remove_dir_all(&d);
}

/// F2: `[editor] autosave_idle_ms` outside 1 to 60000 (a huge value switched autosave off for
/// good, 0 saved at every key, a negative one made the whole file unreadable) gives the default
/// and is reported; the rest of the file still applies.
#[test]
fn autosave_idle_outside_its_range_falls_back_and_is_reported() {
    for bad in ["3600000", "0", "-5", "60001"] {
        let d = tmp("autosave");
        fs::write(
            d.join("config/config.toml"),
            format!("[lsp]\ncommand = []\n[editor]\ntab_width = 8\nautosave_idle_ms = {bad}\n"),
        )
        .unwrap();
        let (c, problem) = myde::config::Config::read(&d.join("config")).expect(bad);
        assert_eq!(c.editor.tab_width, 8, "{bad}: the rest applies");
        let p = problem.unwrap_or_default();
        assert!(p.contains("autosave_idle_ms") && p.contains(bad), "{bad}: {p}");
        // And the app saves after the default 2 s.
        let mut a = app_with(&d, &[("a.c", "int a;\n")]);
        typ(&mut a, "x");
        let edited = a.docs[0].last_edit.unwrap();
        a.tick(edited + std::time::Duration::from_millis(2100));
        assert_eq!(fs::read_to_string(d.join("a.c")).unwrap(), "xint a;\n", "{bad}");
        let _ = fs::remove_dir_all(&d);
    }
    for good in ["1", "60000"] {
        let d = tmp("autosave-ok");
        let cfg = format!("[lsp]\ncommand = []\n[editor]\nautosave_idle_ms = {good}\n");
        fs::write(d.join("config/config.toml"), cfg).unwrap();
        let (_, problem) = myde::config::Config::read(&d.join("config")).unwrap();
        assert_eq!(problem, None);
        // 60000 is kept: nothing saved after 2 s.
        let mut a = app_with(&d, &[("a.c", "int a;\n")]);
        typ(&mut a, "x");
        let edited = a.docs[0].last_edit.unwrap();
        a.tick(edited + std::time::Duration::from_millis(2100));
        let saved = fs::read_to_string(d.join("a.c")).unwrap() == "xint a;\n";
        assert_eq!(saved, good == "1", "{good}");
        let _ = fs::remove_dir_all(&d);
    }
}

// ---- item 6: behaviour of App::after_event that surviving mutants showed untested ----

/// A selection that starts in the template field and ends outside it leaves the field: the
/// session ends (and its extra carets go), as when the caret moves out.
#[test]
fn a_selection_reaching_out_of_the_template_field_ends_the_session() {
    let d = tmp("tpl-leave");
    let mut a = app_with(&d, &[("a.c", "\n")]);
    typ(&mut a, "fori");
    key(&mut a, KeyCode::Tab, M::NONE);
    assert!(a.docs[0].template.is_some(), "{:?}", a.docs[0].doc.rope().to_string());
    let field = a.docs[0].doc.sels().primary();
    let from = field.from();
    a.docs[0].doc.set_sels(myde_core::Selections::single(myde_core::Selection::new(from, from + 12)));
    a.after_event();
    assert!(a.docs[0].template.is_none(), "the selection reaches out of the field");
    assert_eq!(a.docs[0].doc.sels().len(), 1);
    let _ = fs::remove_dir_all(&d);
}

/// An edit in the active tab is a place `Ctrl+Shift+Backspace` goes back to.
#[test]
fn an_edit_in_the_active_tab_is_remembered_as_a_change() {
    let d = tmp("last-change");
    let mut a = app_with(&d, &[("a.c", "int a;\nint b;\nint c;\nint d;\n"), ("b.c", "int x;\n")]);
    a.active = 0;
    key(&mut a, KeyCode::Down, M::NONE);
    key(&mut a, KeyCode::Down, M::NONE);
    key(&mut a, KeyCode::Down, M::NONE);
    typ(&mut a, "x");
    key(&mut a, KeyCode::Home, M::CONTROL);
    assert_eq!(a.docs[0].doc.sels().primary().head, 0);
    myde::actions::dispatch(&mut a, "JumpToLastChange");
    a.after_event();
    let dv = &a.docs[a.active];
    assert!(dv.doc.path.ends_with("a.c"));
    assert_eq!(dv.doc.rope().char_to_line(dv.doc.sels().primary().head), 3, "{:?}", a.status());
    let _ = fs::remove_dir_all(&d);
}

/// A semantic token whose text was deleted is dropped (an empty range would color nothing but
/// stay forever); the others follow the edit.
#[test]
fn semantic_tokens_of_deleted_text_are_dropped() {
    use myde_core::lexer::Sem;
    let d = tmp("sem-empty");
    let mut a = app_with(&d, &[("a.c", "int abc; int d;\n")]);
    a.docs[0].sem = vec![(4, 7, Sem::GlobalVar), (13, 14, Sem::GlobalVar)];
    a.docs[0].doc.set_sels(myde_core::Selections::single(myde_core::Selection::new(4, 7)));
    key(&mut a, KeyCode::Backspace, M::NONE);
    assert_eq!(a.docs[0].doc.rope().to_string(), "int ; int d;\n");
    assert_eq!(a.docs[0].sem, vec![(10, 11, Sem::GlobalVar)]);
    let _ = fs::remove_dir_all(&d);
}

/// Folds follow the edits of their own tab, not those of another one.
#[test]
fn folds_follow_only_the_edits_of_their_own_tab() {
    let d = tmp("folds-tab");
    let text = "int f(void) {\n  int x = 1;\n  return x;\n}\n";
    let mut a = app_with(&d, &[("a.c", text), ("b.c", text)]);
    for i in [1, 0] {
        a.active = i;
        a.docs[i].doc.set_sels(myde_core::Selections::caret(20));
        myde::actions::dispatch(&mut a, "CollapseRegion");
        a.after_event();
        assert_eq!(a.docs[i].folds.len(), 1, "tab {i}");
    }
    let (fa, fb) = (a.docs[0].folds[0], a.docs[1].folds[0]);
    // An edit in a.c before its fold (the caret stays outside it).
    a.docs[0].doc.set_sels(myde_core::Selections::caret(0));
    typ(&mut a, "// x\n");
    assert_eq!(a.docs[0].folds.len(), 1);
    let now = a.docs[0].doc.rope().to_string();
    assert!(now.len() > text.len() && now.ends_with(text), "{now:?}");
    let moved = now.chars().count() - text.chars().count();
    assert_eq!(a.docs[0].folds[0].open, fa.open + moved, "a.c's fold moved with the text");
    assert_eq!(a.docs[1].folds, vec![fb], "b.c's fold stays where it is");
    let _ = fs::remove_dir_all(&d);
}

/// O3: a menu of Surround With, Introduce Constant or Unwrap holds positions in the file it was
/// opened for. An asynchronous jump (Ctrl+B answer, debugger stop) to another file with the same
/// document version while it is open must not apply them there.
#[test]
fn pick_menus_never_apply_to_another_file_with_the_same_version() {
    let text = "int f(void) {\n  if (1) {\n    return 7 + 7;\n  }\n}\n";
    for (action, choose) in [("SurroundWith", '1'), ("IntroduceConstant", '\n'), ("Unwrap", '\n')] {
        let d = tmp("pick-file");
        let mut a = app_with(&d, &[("a.c", text), ("b.c", text)]);
        a.active = 0;
        let at = text.find("7 +").unwrap();
        let sel = if action == "IntroduceConstant" { (at, at + 1) } else { (at, at) };
        a.docs[0].doc.set_sels(myde_core::Selections::single(myde_core::Selection::new(sel.0, sel.1)));
        myde::actions::dispatch(&mut a, action);
        a.after_event();
        assert!(matches!(a.overlay, Overlay::Pick(_)), "{action}: {:?}", a.status());
        assert_eq!(a.docs[0].doc.version(), a.docs[1].doc.version(), "the same version");
        a.active = 1; // the jump
        let code = if choose == '\n' { KeyCode::Enter } else { KeyCode::Char(choose) };
        key(&mut a, code, M::NONE);
        assert_eq!(a.docs[1].doc.rope().to_string(), text, "{action}: b.c untouched");
        assert_eq!(a.docs[0].doc.rope().to_string(), text, "{action}");
        assert!(a.status().is_some_and(|s| s.contains("bitte nochmals")), "{action}: {:?}", a.status());
        let _ = fs::remove_dir_all(&d);
    }
}

/// O4: the automatic `variables` requests behind a C++ reference row (`Target`) and behind an
/// evaluated struct (`Members`) are given up after 10 s like an opened row's; a slow pretty
/// printer no longer ends the whole session. `examples/fake_dap` stands in for gdb and never
/// answers those two; the app's clock is moved on instead of sleeping.
#[cfg(feature = "debugger")]
#[test]
fn slow_reference_and_member_answers_do_not_end_the_debug_session() {
    use std::time::{Duration, Instant};
    if std::process::Command::new("gcc").arg("--version").output().is_err() {
        eprintln!("gcc fehlt – übersprungen");
        return;
    }
    let d = tmp("fake-dap");
    let bin = Path::new(env!("CARGO_BIN_EXE_myde")).with_file_name("examples/fake_dap");
    let main = d.join("main.c");
    let script = json!({
        "initialize": {"supportsConfigurationDoneRequest": true},
        "then": {"initialize": [{"event": "initialized"}],
                 "configurationDone": [{"event": "stopped", "body": {"reason": "breakpoint", "threadId": 1}}]},
        "stackTrace": {"stackFrames": [{"id": 1, "name": "main", "source": {"path": main}, "line": 1}]},
        "scopes": {"scopes": [{"name": "Locals", "variablesReference": 1}]},
        "evaluate": {"result": "{x = 1}", "variablesReference": 6},
        "variables": {"1": {"variables": [{"name": "r", "value": "@0x7ffc1234: 5", "variablesReference": 5}]},
                      "5": null, "6": null},
        "record": d.join("dap.log"),
    });
    fs::write(d.join("dap.json"), script.to_string()).unwrap();
    let cfg = format!(
        "[lsp]\ncommand = []\n[debugger]\ncommand = [{:?}, {:?}]\n",
        bin.display().to_string(),
        d.join("dap.json").display().to_string()
    );
    fs::write(d.join("config/config.toml"), cfg).unwrap();
    let mut a = app_with(&d, &[("main.c", "int main(void) {\n    return 0;\n}\n")]);
    key(&mut a, KeyCode::F(9), M::SHIFT);
    let until = |a: &mut App, done: &dyn Fn(&App) -> bool| {
        let end = Instant::now() + Duration::from_secs(20);
        while !done(a) && Instant::now() < end {
            a.tick(Instant::now());
            std::thread::sleep(Duration::from_millis(10));
        }
        done(a)
    };
    assert!(until(&mut a, &|a| a.debug.vars.iter().any(|v| v.name == "r")), "{:?}", a.status());
    // `r` is a C++ reference: its target is asked for (and never answered). Then Alt+F8 on a
    // struct: its members are asked for (never answered either).
    key(&mut a, KeyCode::F(8), M::ALT);
    typ(&mut a, "s");
    key(&mut a, KeyCode::Enter, M::NONE);
    a.tick(Instant::now());
    let asked = |_: &App| {
        let log = fs::read_to_string(d.join("dap.log")).unwrap_or_default();
        log.contains("\"variablesReference\":5") && log.contains("\"variablesReference\":6")
    };
    assert!(until(&mut a, &asked), "{:?}", fs::read_to_string(d.join("dap.log")));
    // 11 s later: both given up, the session goes on.
    a.tick(Instant::now() + Duration::from_secs(11));
    assert!(a.debug_active(), "session ended: {:?}", a.status());
    assert!(a.status().is_some_and(|s| s.contains("zu langsam")), "{:?}", a.status());
    // The answers that never come keep nothing waiting: later ticks do not end it either.
    a.tick(Instant::now() + Duration::from_secs(30));
    assert!(a.debug_active(), "session ended: {:?}", a.status());
    a.stop_debug();
    assert!(until(&mut a, &|a| !a.debug_active()), "{:?}", a.status());
    let _ = fs::remove_dir_all(&d);
}
