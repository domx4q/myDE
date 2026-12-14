//! JetBrains action IDs → editor operations.

use crate::app::App;
use myde_core::history::EditKind;
use myde_core::{Document, Edit, ReadOnly, Settings};
use std::time::Instant;

/// Text one command may insert (`1000p` of a large clipboard, a paste at 10 000 carets must not
/// fill the memory).
pub(crate) const MAX_TEXT: usize = 10 << 20;
pub(crate) const TOO_MUCH: &str = "Zu viel Text zum Einfügen (über 10 MB)";

/// Refuses (with the message) an insertion of `chars` in all above `MAX_TEXT`.
pub(crate) fn too_much(app: &mut App, chars: usize) -> bool {
    let over = chars > MAX_TEXT;
    if over {
        app.set_error(TOO_MUCH);
    }
    over
}

/// Applies an edit to the active document. Returns false when no document is open.
///
/// During a template session an edit that reaches outside the current field ends the session
/// first and is then recomputed for the primary caret alone, so linked carets never eat code.
pub fn edit_op(app: &mut App, mut f: impl FnMut(&Document, &Settings) -> Option<Edit>) -> bool {
    let st = app.doc_settings();
    let i = app.active;
    let Some(dv) = app.docs.get_mut(i) else { return false };
    let Some(mut e) = f(&dv.doc, &st) else { return true };
    if let Some(s) = &dv.template {
        if !e.tx.changes().iter().all(|c| s.covers(c.from, c.to)) {
            dv.template = None;
            let p = dv.doc.sels().primary();
            dv.doc.set_sels(Selections::single(p));
            match f(&dv.doc, &st) {
                Some(again) => e = again,
                None => return true,
            }
        }
    }
    let changes = dv.template.as_ref().map(|_| e.tx.changes().to_vec());
    match dv.doc.apply(e) {
        Ok(()) => {
            if let (Some(s), Some(c)) = (dv.template.as_mut(), changes) {
                s.map(&[c]);
            }
            dv.view.follow = true;
            dv.last_edit = Some(Instant::now());
            dv.expand_stack.clear();
            app.quit_armed = false;
        }
        Err(ReadOnly(r)) => app.set_error(format!("Schreibgeschützt: {r}")),
    }
    true
}
use myde_core::text::last_line;
use myde_core::{Selections, brackets, carets, edit, expand, lines, movement as mv};

pub const IMPLEMENTED: &[&str] = &[
    "EditorLeft",
    "EditorLeftWithSelection",
    "EditorRight",
    "EditorRightWithSelection",
    "EditorUp",
    "EditorUpWithSelection",
    "EditorDown",
    "EditorDownWithSelection",
    "EditorPreviousWord",
    "EditorPreviousWordWithSelection",
    "EditorNextWord",
    "EditorNextWordWithSelection",
    "EditorLineStart",
    "EditorLineStartWithSelection",
    "EditorLineEnd",
    "EditorLineEndWithSelection",
    "EditorTextStart",
    "EditorTextStartWithSelection",
    "EditorTextEnd",
    "EditorTextEndWithSelection",
    "EditorPageUp",
    "EditorPageUpWithSelection",
    "EditorPageDown",
    "EditorPageDownWithSelection",
    "EditorMoveToPageTop",
    "EditorMoveToPageTopWithSelection",
    "EditorMoveToPageBottom",
    "EditorMoveToPageBottomWithSelection",
    "EditorScrollUp",
    "EditorScrollDown",
    "EditorScrollToCenter",
    "EditorCodeBlockStart",
    "EditorCodeBlockStartWithSelection",
    "EditorCodeBlockEnd",
    "EditorCodeBlockEndWithSelection",
    "EditorMatchBrace",
    "$SelectAll",
    "EditorSelectWord",
    "EditorUnSelectWord",
    "EditorCloneCaretAbove",
    "EditorCloneCaretBelow",
    "SelectNextOccurrence",
    "UnselectPreviousOccurrence",
    "SelectAllOccurrences",
    "EditorAddCaretPerSelectedLine",
    "EditorEscape",
    "EditorBackSpace",
    "$Delete",
    "EditorDeleteToWordStart",
    "EditorDeleteToWordEnd",
    "EditorEnter",
    "EditorStartNewLine",
    "EditorStartNewLineBefore",
    "EditorSplitLine",
    "EditorTab",
    "EditorIndentSelection",
    "EditorUnindentSelection",
    "EditorDuplicate",
    "EditorDeleteLine",
    "MoveLineUp",
    "MoveLineDown",
    "MoveStatementUp",
    "MoveStatementDown",
    "EditorJoinLines",
    "EditorToggleCase",
    "CommentByLineComment",
    "CommentByBlockComment",
    "$Undo",
    "$Redo",
    "$Copy",
    "$Cut",
    "$Paste",
    "EditorPasteSimple",
    "SaveAll",
    "Exit",
    "Find",
    "Replace",
    "FindNext",
    "FindPrevious",
    "FindWordAtCaret",
    "FindPrevWordAtCaret",
    "GotoLine",
    "LocalHistory.ShowHistory",
    "ShowSettings",
    "NewScratchFile",
    "ShowScratchFiles",
    "CompareTwoFiles",
    "CompareClipboardWithSelection",
    "ActivateTODOToolWindow",
    "CloseContent",
    "CloseActiveTab",
    "NextTab",
    "PreviousTab",
    "NextEditorTab",
    "PreviousEditorTab",
    "Switcher",
    "GotoNextError",
    "GotoPreviousError",
    "ShowErrorDescription",
    "CodeCompletion",
    "SmartTypeCompletion",
    "ParameterInfo",
    "QuickJavaDoc",
    "GotoDeclaration",
    "GotoImplementation",
    "GotoTypeDeclaration",
    "Back",
    "Forward",
    "ReformatCode",
    "ExpandLiveTemplateByTab",
    "NextTemplateVariable",
    "PreviousTemplateVariable",
    "InsertLiveTemplate",
    "FindUsages",
    "ShowUsages",
    "RenameElement",
    "ShowIntentionActions",
    "IntroduceVariable",
    "CallHierarchy",
    "ExpressionTypeInfo",
    "OptimizeImports",
    "HighlightUsagesInFile",
    "SafeDelete",
    "Refactorings.QuickListPopupAction",
    "SurroundWith",
    "Unwrap",
    "IntroduceConstant",
    "Inline",
    "ExtractMethod",
    "ChangeSignature",
    "ToggleInlayHints",
    "ActivateProblemsViewToolWindow",
    "HideActiveWindow",
    "GotoFile",
    "GotoClass",
    "GotoSymbol",
    "GotoAction",
    "myDE.Glossary",
    "myDE.BuildOptions",
    "myDE.RunPlain",
    "myDE.RestartLanguageServer",
    "myDE.RestartComponents",
    "myDE.InspectValue",
    "myDE.ManPage",
    "myDE.ImagePreview",
    "myDE.HexView",
    "SearchEverywhere",
    "RecentFiles",
    "FileStructurePopup",
    "ActivateProjectToolWindow",
    "ActivateBookmarksToolWindow",
    "ActivateFindToolWindow",
    "EditorToggleUseSoftWraps",
    "ResizeToolWindowLeft",
    "ResizeToolWindowRight",
    "EditSource",
    "SelectIn",
    "NewFile",
    "NewElement",
    "CopyElement",
    "Move",
    "CopyPaths",
    "FindInPath",
    "ReplaceInPath",
    "ActivateTerminalToolWindow",
    "ActivateRunToolWindow",
    "CompileDirty",
    "Run",
    "Rerun",
    "ChooseRunConfiguration",
    "Stop",
    "ToggleLineBreakpoint",
    "Debug",
    "StepOver",
    "StepInto",
    "StepOut",
    "Resume",
    "RunToCursor",
    "EvaluateExpression",
    "ActivateDebugToolWindow",
    "NextOccurence",
    "PreviousOccurence",
    "CheckinProject",
    "ActivateCommitToolWindow",
    "Vcs.Push",
    "Vcs.ShowDiff",
    "Annotate",
    "Vcs.RollbackChangedLines",
    "VcsShowNextChangeMarker",
    "VcsShowPrevChangeMarker",
    "Vcs.QuickListPopupAction",
    "VimPluginToggle",
    "ToggleBookmark",
    "ToggleBookmarkWithMnemonic",
    "ShowBookmarks",
    "ToggleBookmark0",
    "ToggleBookmark1",
    "ToggleBookmark2",
    "ToggleBookmark3",
    "ToggleBookmark4",
    "ToggleBookmark5",
    "ToggleBookmark6",
    "ToggleBookmark7",
    "ToggleBookmark8",
    "ToggleBookmark9",
    "GotoBookmark0",
    "GotoBookmark1",
    "GotoBookmark2",
    "GotoBookmark3",
    "GotoBookmark4",
    "GotoBookmark5",
    "GotoBookmark6",
    "GotoBookmark7",
    "GotoBookmark8",
    "GotoBookmark9",
    "RecentLocations",
    "JumpToLastChange",
    "SwitchHeaderSource",
    "EditorCompleteStatement",
    "HippieCompletion",
    "HippieBackwardCompletion",
    "PasteMultiple",
    "CollapseRegion",
    "ExpandRegion",
    "CollapseRegionRecursively",
    "ExpandRegionRecursively",
    "CollapseAllRegions",
    "ExpandAllRegions",
    "CollapseSelection",
    "CollapseBlock",
    "ExpandToLevel1",
    "ExpandToLevel2",
    "ExpandToLevel3",
    "ExpandToLevel4",
    "ExpandToLevel5",
    "ExpandAllToLevel1",
    "ExpandAllToLevel2",
    "ExpandAllToLevel3",
    "ExpandAllToLevel4",
    "ExpandAllToLevel5",
];

pub fn type_char(app: &mut App, c: char) {
    if app.field_selected() {
        // The first key in a template field replaces its start value; brackets then pair as usual.
        edit_op(app, |d, st| {
            let mut e = edit::backspace(d, st);
            e.kind = EditKind::Typing;
            Some(e)
        });
    }
    edit_op(app, |d, st| Some(edit::type_char(d, st, c)));
    app.after_typed(c);
}

/// ↑/↓ with soft wrap: one screen row, keeping the column within the row (Spec 7.9).
fn wrapped_vertical(
    d: &Document,
    view: &myde_tui::view::ViewState,
    tab: usize,
    extend: bool,
    delta: isize,
) -> Selections {
    let rope = d.rope();
    d.sels().map(|s| {
        let x = s.goal.unwrap_or_else(|| view.x_of(rope, s.head, tab));
        let head = view.row_step(rope, s.head, delta, x, tab);
        let mut n = if extend {
            myde_core::selection::Selection { anchor: s.anchor, head, goal: None }
        } else {
            myde_core::selection::Selection::caret(head)
        };
        n.goal = Some(x);
        n
    })
}

/// Esc with nothing else to do closes the picture window (`myDE.ImagePreview`).
fn close_preview(app: &mut App) -> bool {
    #[cfg(feature = "media")]
    return app.close_preview();
    #[cfg(not(feature = "media"))]
    {
        let _ = app;
        false
    }
}

fn sels(app: &mut App, f: impl FnOnce(&Document, &Settings) -> Option<Selections>) -> bool {
    let st = app.settings.clone();
    let i = app.active;
    let Some(dv) = app.docs.get_mut(i) else { return false };
    if let Some(s) = f(&dv.doc, &st) {
        dv.doc.set_sels(s);
        dv.view.follow = true;
    }
    dv.expand_stack.clear();
    true
}

fn with_brackets(app: &mut App, f: impl FnOnce(&Document, &[(usize, char)]) -> Selections) -> bool {
    let i = app.active;
    let Some(dv) = app.docs.get_mut(i) else { return false };
    let list = dv.bracket_list().to_vec();
    let s = f(&dv.doc, &list);
    dv.doc.set_sels(s);
    dv.view.follow = true;
    true
}

fn select_word(app: &mut App, grow: bool) -> bool {
    let i = app.active;
    let Some(dv) = app.docs.get_mut(i) else { return false };
    if grow {
        let first = dv.expand_stack.is_empty();
        let v = dv.doc.version();
        let head = dv.doc.sels().primary().head;
        // Ranges of another place in the same version still help: `expand` keeps only enclosing ones.
        let extra = dv.lsp_ranges.as_ref().filter(|r| r.0 == v).map(|r| r.2.clone()).unwrap_or_default();
        let ask = first && dv.lsp_ranges.as_ref().is_none_or(|r| (r.0, r.1) != (v, head));
        let list = dv.bracket_list().to_vec();
        let primary = dv.doc.sels().primary_index();
        let new = Selections::new(
            dv.doc
                .sels()
                .ranges()
                .iter()
                .enumerate()
                .map(|(k, s)| expand::expand(&dv.doc, &list, if k == primary { &extra } else { &[] }, *s))
                .collect(),
            primary,
        );
        dv.expand_stack.push(dv.doc.sels().clone());
        dv.doc.set_sels(new);
        if ask {
            app.request_selection_ranges(head);
        }
    } else if let Some(prev) = dv.expand_stack.pop() {
        dv.doc.set_sels(prev);
    }
    if let Some(dv) = app.docs.get_mut(i) {
        dv.view.follow = true;
    }
    true
}

fn page(app: &mut App, dir: isize, extend: bool) -> bool {
    let st = app.settings.clone();
    let i = app.active;
    let Some(dv) = app.docs.get_mut(i) else { return false };
    let h = dv.view.height.max(1) as isize;
    if dv.view.rows_differ() {
        // Screen rows: the view and the carets move by one screen (Spec 7.9).
        dv.view.scroll(dir * h, dv.doc.rope());
        let view = dv.view.clone();
        let rope = dv.doc.rope().clone();
        let s = dv.doc.sels().map(|s| {
            let x = s.goal.unwrap_or_else(|| view.x_of(&rope, s.head, st.tab_width));
            let head = view.rows_step(&rope, s.head, dir * h, x, st.tab_width);
            let mut n = if extend {
                myde_core::selection::Selection { anchor: s.anchor, head, goal: None }
            } else {
                myde_core::selection::Selection::caret(head)
            };
            n.goal = Some(x);
            n
        });
        dv.doc.set_sels(s);
        dv.view.follow = true;
        return true;
    }
    let last = last_line(dv.doc.rope()) as isize;
    dv.view.top = (dv.view.top as isize + dir * h).clamp(0, last) as usize;
    let s = mv::vertical(&dv.doc, &st, extend, dir * h);
    dv.doc.set_sels(s);
    dv.view.follow = true;
    true
}

fn page_edge(app: &mut App, top: bool, extend: bool) -> bool {
    let st = app.settings.clone();
    let i = app.active;
    let Some(dv) = app.docs.get_mut(i) else { return false };
    if dv.view.rows_differ() {
        let view = dv.view.clone();
        let rope = dv.doc.rope().clone();
        let y = if top { 0 } else { view.height.saturating_sub(1) };
        let s = dv.doc.sels().map(|s| {
            let x = s.goal.unwrap_or_else(|| view.x_of(&rope, s.head, st.tab_width));
            let head = view.pos_in_screen_row(&rope, x, y, st.tab_width);
            let mut n = if extend {
                myde_core::selection::Selection { anchor: s.anchor, head, goal: None }
            } else {
                myde_core::selection::Selection::caret(head)
            };
            n.goal = Some(x);
            n
        });
        dv.doc.set_sels(s);
        return true;
    }
    let line = if top { dv.view.top } else { dv.view.top + dv.view.height.saturating_sub(1) };
    let s = mv::to_line(&dv.doc, &st, line, extend);
    dv.doc.set_sels(s);
    true
}

fn scroll(app: &mut App, delta: isize) -> bool {
    let i = app.active;
    let Some(dv) = app.docs.get_mut(i) else { return false };
    dv.view.scroll(delta, dv.doc.rope());
    true
}

fn center(app: &mut App) -> bool {
    let tab = app.settings.tab_width;
    let i = app.active;
    let Some(dv) = app.docs.get_mut(i) else { return false };
    let head = dv.doc.sels().primary().head;
    if dv.view.rows_differ() {
        dv.view.center_on(dv.doc.rope(), head, tab);
        return true;
    }
    let line = dv.doc.rope().char_to_line(head);
    dv.view.top = line.saturating_sub(dv.view.height / 2);
    dv.view.follow = false;
    true
}

fn undo_redo(app: &mut App, undo: bool) -> bool {
    // Undo during an in-place rename cancels it as a whole.
    if app.cancel_inplace_rename() {
        return true;
    }
    let i = app.active;
    let Some(dv) = app.docs.get_mut(i) else { return false };
    dv.template = None;
    let ok = if undo { dv.doc.undo() } else { dv.doc.redo() };
    if ok {
        dv.view.follow = true;
        dv.last_edit = Some(Instant::now());
        dv.expand_stack.clear();
    } else {
        app.set_status(if undo { "Nichts rückgängig zu machen" } else { "Nichts wiederherzustellen" });
    }
    true
}

fn copy(app: &mut App) -> bool {
    let Some(dv) = app.active_doc() else { return false };
    let (text, whole) = edit::copy_text(&dv.doc);
    app.clipboard.set(text, whole);
    true
}

fn cut(app: &mut App) -> bool {
    // Computed in the closure: `edit_op` asks again when a template session ends first.
    let mut clip = None;
    let done = edit_op(app, |d, st| {
        let (e, text, whole) = lines::cut(d, st);
        clip = Some((text, whole));
        Some(e)
    });
    if let Some((text, whole)) = clip {
        app.clipboard.set(text, whole);
    }
    done
}

fn paste(app: &mut App) -> bool {
    let (text, whole) = app.clipboard.get();
    app.clipboard.remember(&text, whole);
    let all = app.active_doc().map_or(0, |dv| edit::paste_len(&dv.doc, &text, whole));
    if too_much(app, all) {
        return true;
    }
    edit_op(app, |d, _| Some(edit::paste(d, &text, whole)))
}

fn multi_line_selection(app: &App) -> bool {
    app.active_doc().is_some_and(|dv| dv.doc.sels().ranges().iter().any(|s| edit::spans_lines(dv.doc.rope(), *s)))
}

/// Actions that change the document; blocked while a text field (find bar) has focus.
pub fn is_mutating(id: &str) -> bool {
    matches!(
        id,
        "EditorBackSpace"
            | "$Delete"
            | "EditorDeleteToWordStart"
            | "EditorDeleteToWordEnd"
            | "EditorEnter"
            | "EditorStartNewLine"
            | "EditorCompleteStatement"
            | "HippieCompletion"
            | "HippieBackwardCompletion"
            | "PasteMultiple"
            | "EditorStartNewLineBefore"
            | "EditorSplitLine"
            | "EditorTab"
            | "EditorIndentSelection"
            | "EditorUnindentSelection"
            | "EditorDuplicate"
            | "EditorDeleteLine"
            | "MoveLineUp"
            | "MoveLineDown"
            | "MoveStatementUp"
            | "MoveStatementDown"
            | "EditorJoinLines"
            | "EditorToggleCase"
            | "CommentByLineComment"
            | "CommentByBlockComment"
            | "$Undo"
            | "$Redo"
            | "$Cut"
            | "$Paste"
            | "EditorPasteSimple"
            | "ReformatCode"
            // These edit at once too (no menu or dialog first).
            | "IntroduceConstant"
            | "OptimizeImports"
            | "Vcs.RollbackChangedLines"
    )
}

/// Actions at the editor's caret: edits, caret and selection moves, popups and refactorings there.
/// Tool windows swallow them, so nothing changes unseen behind them (JetBrains: editor only).
pub fn at_caret(id: &str) -> bool {
    is_mutating(id)
        || id.starts_with("Editor")
        || id.starts_with("ToggleBookmark")
        || matches!(
            id,
            "$SelectAll"
                | "$Copy"
                | "SelectNextOccurrence"
                | "UnselectPreviousOccurrence"
                | "SelectAllOccurrences"
                | "FindNext"
                | "FindPrevious"
                | "FindWordAtCaret"
                | "FindPrevWordAtCaret"
                | "CodeCompletion"
                | "SmartTypeCompletion"
                | "ParameterInfo"
                | "QuickJavaDoc"
                | "myDE.InspectValue"
                | "ShowErrorDescription"
                | "ExpressionTypeInfo"
                | "HighlightUsagesInFile"
                | "InsertLiveTemplate"
                | "ShowIntentionActions"
                | "RenameElement"
                | "IntroduceVariable"
                | "IntroduceConstant"
                | "ExtractMethod"
                | "Inline"
                | "ChangeSignature"
                | "SafeDelete"
                | "SurroundWith"
                | "Unwrap"
                | "OptimizeImports"
                | "CollapseRegion"
                | "CollapseRegionRecursively"
                | "ExpandRegion"
                | "ExpandRegionRecursively"
                | "CollapseSelection"
                | "CollapseBlock"
                | "ToggleFold"
        )
}

/// Keys of the completion popup, parameter info and template fields; tried before the normal keymap.
pub fn dispatch_popup(app: &mut App, id: &str) -> bool {
    if !app.action_on(id) {
        return false;
    }
    if id == "ExpandLiveTemplateByTab" {
        return app.expand_template_at_caret();
    }
    let open = app.completion.as_ref().is_some_and(|c| !c.shown.is_empty());
    if open {
        let n = app.completion.as_ref().map_or(0, |c| c.shown.len());
        let step = |c: &mut crate::completion::CompletionState, d: isize| {
            c.selected = (c.selected as isize + d).rem_euclid(n as isize) as usize;
        };
        match id {
            "EditorChooseLookupItem" => return app.accept_completion(false),
            // An exact template abbreviation wins over the selected entry (`fori` + Tab).
            // An entry picked with the arrow keys wins, though.
            "EditorChooseLookupItemReplace" => {
                let first = app.completion.as_ref().is_some_and(|c| c.selected == 0);
                return (first && app.expand_template_at_caret()) || app.accept_completion(true);
            }
            "EditorUp" | "EditorLookupUp" => step(app.completion.as_mut().expect("open"), -1),
            "EditorDown" | "EditorLookupDown" => step(app.completion.as_mut().expect("open"), 1),
            "EditorPageUp" => step(app.completion.as_mut().expect("open"), -8),
            "EditorPageDown" => step(app.completion.as_mut().expect("open"), 8),
            "EditorEscape" => app.completion = None,
            _ => return false,
        }
        return true;
    }
    if id == "EditorEscape" && app.signature.is_some() {
        app.signature = None;
        return true;
    }
    match id {
        "EditorEnter" if app.in_inplace_rename() => {
            app.commit_inplace_rename(app.active);
            true
        }
        "NextTemplateVariable" => app.template_step(true),
        "PreviousTemplateVariable" => app.template_step(false),
        "EditorEscape" => app.cancel_inplace_rename() || app.end_template(),
        _ => false,
    }
}

/// Runs a JetBrains action. Returns false if it does not apply in the current context.
pub fn dispatch(app: &mut App, id: &str) -> bool {
    // A switched-off feature leaves the key to the next action bound to it (Spec 11.1).
    if !app.action_on(id) {
        return false;
    }
    // A component switched off after internal errors (crate::health): say so, the key is used.
    if let Some(msg) = app.health_blocks(id) {
        app.set_error(msg);
        return true;
    }
    if let Some(msg) = crate::hexview::refuses(app, id) {
        app.set_error(msg);
        return true;
    }
    if let Some(name) = id.strip_prefix(crate::tools::PREFIX) {
        return app.run_tool(name);
    }
    if let Some(done) = app.reading_dispatch(id) {
        return done;
    }
    if let Some(done) = crate::bookmarks::dispatch(app, id)
        .or_else(|| crate::places::dispatch(app, id))
        .or_else(|| crate::hippie::dispatch(app, id))
        .or_else(|| crate::folding::dispatch(app, id))
    {
        return done;
    }
    let (base, extend) = match id.strip_suffix("WithSelection") {
        Some(b) => (b, true),
        None => (id, false),
    };
    match base {
        "EditorLeft" => sels(app, |d, _| Some(mv::left(d, extend))),
        "EditorRight" => sels(app, |d, _| Some(mv::right(d, extend))),
        "EditorUp" | "EditorDown" if app.active_doc().is_some_and(|d| d.view.rows_differ()) => {
            let delta = if base == "EditorUp" { -1 } else { 1 };
            let view = app.active_doc().map(|d| d.view.clone()).unwrap_or_default();
            sels(app, |d, st| Some(wrapped_vertical(d, &view, st.tab_width, extend, delta)))
        }
        "EditorUp" => sels(app, |d, st| Some(mv::vertical(d, st, extend, -1))),
        "EditorDown" => sels(app, |d, st| Some(mv::vertical(d, st, extend, 1))),
        "EditorPreviousWord" => sels(app, |d, _| Some(mv::word_left(d, extend))),
        "EditorNextWord" => sels(app, |d, _| Some(mv::word_right(d, extend))),
        "EditorLineStart" => {
            let smart = app.config.editor.smart_home;
            sels(app, |d, _| Some(if smart { mv::line_start(d, extend) } else { mv::plain_line_start(d, extend) }))
        }
        "EditorLineEnd" => sels(app, |d, _| Some(mv::line_end(d, extend))),
        "EditorTextStart" => sels(app, |d, _| Some(mv::doc_start(d, extend))),
        "EditorTextEnd" => sels(app, |d, _| Some(mv::doc_end(d, extend))),
        "EditorPageUp" => page(app, -1, extend),
        "EditorPageDown" => page(app, 1, extend),
        "EditorMoveToPageTop" => page_edge(app, true, extend),
        "EditorMoveToPageBottom" => page_edge(app, false, extend),
        "EditorCodeBlockStart" => with_brackets(app, |d, l| brackets::code_block_start(d, l, extend)),
        "EditorCodeBlockEnd" => with_brackets(app, |d, l| brackets::code_block_end(d, l, extend)),
        _ => dispatch_other(app, id),
    }
}

fn dispatch_other(app: &mut App, id: &str) -> bool {
    match id {
        "EditorScrollUp" => scroll(app, -1),
        "EditorScrollDown" => scroll(app, 1),
        "EditorScrollToCenter" => center(app),
        "EditorMatchBrace" => with_brackets(app, brackets::match_brace),
        "$SelectAll" => sels(app, |d, _| Some(mv::select_all(d))),
        "EditorSelectWord" => select_word(app, true),
        "EditorUnSelectWord" => select_word(app, false),
        "EditorCloneCaretAbove" => sels(app, |d, st| carets::clone_caret(d, st, true)),
        "EditorCloneCaretBelow" => sels(app, |d, st| carets::clone_caret(d, st, false)),
        "SelectNextOccurrence" => sels(app, |d, _| carets::select_next_occurrence(d)),
        "UnselectPreviousOccurrence" => sels(app, |d, _| carets::unselect_previous_occurrence(d)),
        "SelectAllOccurrences" => sels(app, |d, _| carets::select_all_occurrences(d)),
        "EditorAddCaretPerSelectedLine" => sels(app, |d, _| Some(carets::caret_per_line(d))),
        "EditorEscape" => {
            (app.active_doc().and_then(|dv| carets::escape(&dv.doc)).is_some() && sels(app, |d, _| carets::escape(d)))
                || app.docs.get_mut(app.active).is_some_and(|dv| dv.clear_pinned_usages())
                || app.leave_locked_note()
                || close_preview(app)
        }
        "EditorBackSpace" => edit_op(app, |d, st| Some(edit::backspace(d, st))),
        "$Delete" => edit_op(app, |d, _| Some(edit::delete(d))),
        "EditorDeleteToWordStart" => edit_op(app, |d, _| Some(edit::delete_word_left(d))),
        "EditorDeleteToWordEnd" => edit_op(app, |d, _| Some(edit::delete_word_right(d))),
        "EditorEnter" => edit_op(app, |d, st| Some(edit::enter(d, st))),
        "EditorStartNewLine" => edit_op(app, |d, st| Some(edit::start_new_line(d, st))),
        "EditorCompleteStatement" => edit_op(app, |d, st| Some(myde_core::statement::complete_statement(d, st))),
        "EditorStartNewLineBefore" => edit_op(app, |d, _| Some(edit::start_new_line_before(d))),
        "EditorSplitLine" => edit_op(app, |d, st| Some(edit::split_line(d, st))),
        "EditorTab" => edit_op(app, |d, st| Some(edit::tab(d, st))),
        "EditorIndentSelection" => multi_line_selection(app) && edit_op(app, |d, st| Some(edit::indent_lines(d, st))),
        "EditorUnindentSelection" => edit_op(app, |d, st| Some(edit::unindent_lines(d, st))),
        "EditorDuplicate" => edit_op(app, |d, _| Some(lines::duplicate(d))),
        "EditorDeleteLine" => edit_op(app, |d, st| Some(lines::delete_line(d, st))),
        "MoveLineUp" | "MoveStatementUp" => edit_op(app, |d, _| lines::move_lines(d, true)),
        "MoveLineDown" | "MoveStatementDown" => edit_op(app, |d, _| lines::move_lines(d, false)),
        "EditorJoinLines" => edit_op(app, |d, _| lines::join_lines(d)),
        "EditorToggleCase" => edit_op(app, |d, _| Some(lines::toggle_case(d))),
        "CommentByLineComment" | "CommentByBlockComment"
            if app.active_doc().is_some_and(|d| !d.doc.lang.comments_in(&d.doc.path)) =>
        {
            app.set_status("JSON kennt keine Kommentare");
            true
        }
        "CommentByLineComment" => edit_op(app, lines::comment_line),
        "CommentByBlockComment" => edit_op(app, |d, _| lines::comment_block(d)),
        "$Undo" => undo_redo(app, true),
        "$Redo" => undo_redo(app, false),
        "$Copy" => copy(app),
        "$Cut" => cut(app),
        "$Paste" | "EditorPasteSimple" => paste(app),
        "SaveAll" => {
            if let Some(i) = app.docs.iter().position(|d| d.conflict) {
                app.overlay = crate::overlay::Overlay::ExternalChange(i);
            } else {
                app.status = None;
                // A note from saving (e.g. switched to UTF-8) stays visible.
                if app.save_all() && app.create_missing() && app.status.is_none() {
                    app.set_status("Alle Dateien gespeichert");
                }
            }
            true
        }
        "Exit" => {
            app.request_quit();
            true
        }
        "Find" | "Replace" => {
            app.open_find(id == "Replace");
            true
        }
        "FindNext" | "FindPrevious" => {
            app.find_step(id == "FindNext");
            true
        }
        "FindWordAtCaret" | "FindPrevWordAtCaret" => {
            app.find_word_at_caret(id == "FindWordAtCaret");
            true
        }
        "GotoLine" => {
            app.open_goto_line();
            true
        }
        "LocalHistory.ShowHistory" => {
            app.open_history();
            true
        }
        "ShowSettings" => {
            app.open_settings();
            true
        }
        "NewScratchFile" => {
            app.new_scratch_menu();
            true
        }
        "ShowScratchFiles" => {
            app.show_scratches();
            true
        }
        "CompareTwoFiles" => {
            app.compare_two_files();
            true
        }
        "CompareClipboardWithSelection" => {
            app.compare_with_clipboard();
            true
        }
        "ActivateTODOToolWindow" => {
            app.open_goto(crate::goto::GotoTab::Todo);
            true
        }
        "CloseContent" | "CloseActiveTab" => {
            // Closing with no tab left quits: works in every terminal, unlike Ctrl+Shift+Q.
            if app.docs.is_empty() {
                app.request_quit();
            } else {
                app.close_active();
            }
            true
        }
        "NextTab" | "NextEditorTab" => {
            app.cycle_tab(1);
            true
        }
        "PreviousTab" | "PreviousEditorTab" => {
            app.cycle_tab(-1);
            true
        }
        #[cfg(feature = "lsp")]
        "GotoDeclaration" | "GotoImplementation" => {
            app.goto_declaration();
            true
        }
        #[cfg(feature = "lsp")]
        "GotoTypeDeclaration" => {
            app.goto_type_declaration();
            true
        }
        "GotoFile" => {
            app.open_goto(crate::goto::GotoTab::Files);
            true
        }
        "GotoClass" => {
            app.open_goto(crate::goto::GotoTab::Types);
            true
        }
        "GotoSymbol" => {
            app.open_goto(crate::goto::GotoTab::Symbols);
            true
        }
        "GotoAction" => {
            app.open_goto(crate::goto::GotoTab::Actions);
            true
        }
        "myDE.Glossary" => {
            app.open_glossary();
            true
        }
        #[cfg(feature = "run")]
        "myDE.BuildOptions" => {
            app.open_build_options();
            true
        }
        #[cfg(feature = "run")]
        "myDE.RunPlain" => {
            app.run_plain();
            true
        }
        #[cfg(feature = "lsp")]
        "myDE.RestartLanguageServer" => {
            app.restart_language_server();
            true
        }
        "myDE.RestartComponents" => {
            app.restart_components();
            true
        }
        "myDE.InspectValue" => {
            app.inspect_value();
            true
        }
        "myDE.ManPage" => {
            app.open_man_prompt();
            true
        }
        #[cfg(feature = "media")]
        "myDE.ImagePreview" => {
            app.toggle_image_preview();
            true
        }
        "myDE.HexView" => {
            app.toggle_hex();
            true
        }
        "SearchEverywhere" => {
            app.open_goto(crate::goto::GotoTab::All);
            true
        }
        "RecentFiles" => {
            app.open_goto(crate::goto::GotoTab::Recent);
            true
        }
        "FileStructurePopup" => {
            app.file_structure();
            true
        }
        "Back" => {
            app.nav_back();
            true
        }
        "Forward" => {
            app.nav_forward();
            true
        }
        #[cfg(feature = "format")]
        "ReformatCode" => {
            app.reformat();
            true
        }
        "ParameterInfo" => {
            app.request_signature();
            true
        }
        "QuickJavaDoc" => {
            app.quick_doc();
            true
        }
        "CodeCompletion" | "SmartTypeCompletion" => {
            app.request_completion(None, true);
            true
        }
        "GotoNextError" | "GotoPreviousError" => {
            app.goto_error(id == "GotoNextError");
            true
        }
        "ShowErrorDescription" => {
            app.show_error_description();
            true
        }
        "Switcher" => {
            app.switch_recent();
            true
        }
        "ExpandLiveTemplateByTab" => app.expand_template_at_caret(),
        "NextTemplateVariable" => app.template_step(true),
        "PreviousTemplateVariable" => app.template_step(false),
        #[cfg(feature = "templates")]
        "InsertLiveTemplate" => {
            app.show_templates();
            true
        }
        #[cfg(feature = "lsp")]
        "FindUsages" | "ShowUsages" => {
            app.find_usages();
            true
        }
        #[cfg(feature = "lsp")]
        "RenameElement" => {
            app.rename();
            true
        }
        #[cfg(feature = "lsp")]
        "ShowIntentionActions" => {
            app.show_intentions();
            true
        }
        #[cfg(feature = "lsp")]
        "IntroduceVariable" => {
            app.introduce_variable();
            true
        }
        #[cfg(feature = "lsp")]
        "CallHierarchy" => {
            app.call_hierarchy();
            true
        }
        #[cfg(feature = "lsp")]
        "ExpressionTypeInfo" => {
            app.expression_type();
            true
        }
        #[cfg(feature = "lsp")]
        "OptimizeImports" => {
            app.optimize_imports();
            true
        }
        #[cfg(feature = "lsp")]
        "HighlightUsagesInFile" => {
            app.highlight_usages_in_file();
            true
        }
        #[cfg(feature = "lsp")]
        "ToggleInlayHints" => {
            app.toggle_inlays();
            true
        }
        #[cfg(feature = "lsp")]
        "ChangeSignature" => {
            app.change_signature();
            true
        }
        #[cfg(feature = "lsp")]
        "ExtractMethod" => {
            app.extract_function();
            true
        }
        #[cfg(feature = "lsp")]
        "Inline" => {
            app.inline_variable();
            true
        }
        #[cfg(feature = "lsp")]
        "SafeDelete" => {
            app.safe_delete();
            true
        }
        "Refactorings.QuickListPopupAction" => app.refactor_menu(),
        "SurroundWith" => app.surround_with(),
        "Unwrap" => app.unwrap_menu(),
        "IntroduceConstant" => app.introduce_constant(),
        "ActivateProblemsViewToolWindow" => {
            app.toggle_problems();
            true
        }
        "HideActiveWindow" => app.hide_tool_window(),
        "EditSource" => app.edit_note(),
        #[cfg(feature = "notes")]
        "ActivateBookmarksToolWindow" => {
            app.toggle_notes();
            true
        }
        "ActivateFindToolWindow" => {
            app.toggle_side();
            true
        }
        "EditorToggleUseSoftWraps" => {
            app.toggle_soft_wrap();
            true
        }
        "ResizeToolWindowLeft" => app.resize_side(2),
        "ResizeToolWindowRight" => app.resize_side(-2),
        "ActivateProjectToolWindow" => {
            app.toggle_tree();
            true
        }
        #[cfg(feature = "find-in-path")]
        "FindInPath" | "ReplaceInPath" => {
            app.open_find_path(id == "ReplaceInPath");
            true
        }
        "CopyPaths" => {
            app.copy_path();
            true
        }
        "NewFile" => {
            app.open_new_file();
            true
        }
        "SelectIn" => {
            app.select_in_tree();
            true
        }
        #[cfg(feature = "terminal")]
        "ActivateTerminalToolWindow" => {
            app.toggle_terminal();
            true
        }
        #[cfg(feature = "run")]
        "ActivateRunToolWindow" => {
            app.toggle_run();
            true
        }
        #[cfg(feature = "run")]
        "CompileDirty" | "Run" | "Rerun" => {
            app.build_and_run(id != "CompileDirty", id == "Rerun");
            true
        }
        #[cfg(feature = "run")]
        "ChooseRunConfiguration" => {
            app.choose_run_configuration();
            true
        }
        #[cfg(feature = "debugger")]
        "Stop" if app.debug_active() => {
            app.stop_debug();
            true
        }
        #[cfg(feature = "run")]
        "Stop" => app.stop_run(),
        #[cfg(feature = "debugger")]
        "ToggleLineBreakpoint" => {
            app.toggle_breakpoint();
            true
        }
        #[cfg(feature = "debugger")]
        "Debug" => {
            app.start_debugging();
            true
        }
        #[cfg(feature = "debugger")]
        "StepOver" | "StepInto" | "StepOut" | "Resume" => {
            let command = match id {
                "StepOver" => "next",
                "StepInto" => "stepIn",
                "StepOut" => "stepOut",
                _ => "continue",
            };
            app.debug_step(command);
            true
        }
        #[cfg(feature = "debugger")]
        "RunToCursor" => {
            app.run_to_cursor();
            true
        }
        #[cfg(feature = "debugger")]
        "EvaluateExpression" => {
            app.evaluate_prompt();
            true
        }
        #[cfg(feature = "debugger")]
        "ActivateDebugToolWindow" => {
            app.toggle_debug_window();
            true
        }
        #[cfg(feature = "run")]
        "NextOccurence" | "PreviousOccurence" => {
            app.next_place(id == "NextOccurence");
            true
        }
        #[cfg(feature = "git")]
        "CheckinProject" | "ActivateCommitToolWindow" => {
            app.open_commit();
            true
        }
        #[cfg(feature = "git")]
        "Vcs.Push" => {
            app.push();
            true
        }
        #[cfg(feature = "git")]
        "Vcs.ShowDiff" => {
            app.show_diff();
            true
        }
        #[cfg(feature = "git")]
        "Annotate" => {
            app.toggle_annotate();
            true
        }
        #[cfg(feature = "git")]
        "Vcs.RollbackChangedLines" => {
            app.rollback_lines();
            true
        }
        #[cfg(feature = "git")]
        "VcsShowNextChangeMarker" | "VcsShowPrevChangeMarker" => {
            app.goto_change(id == "VcsShowNextChangeMarker");
            true
        }
        #[cfg(feature = "git")]
        "Vcs.QuickListPopupAction" => {
            app.vcs_menu();
            true
        }
        "VimPluginToggle" => app.feature_on(crate::features::Feature::Vim) && app.vim_toggle(),
        _ => false,
    }
}
