//! Draws the full frame: tabs, find bar, editor, status bar and dialogs.

use crate::app::{App, age, now_ms};
use crate::goto::GotoTab;
use crate::overlay::{FileOpKind, Overlay};
use myde_core::text::visual_col;
use myde_tui::chrome::{self, StatusInfo, TabInfo};
use myde_tui::editor;
#[cfg(feature = "find-in-path")]
use myde_tui::findpath::{FindPathView, PathRow, PreviewKind, PreviewLine, render_find_path};
use myde_tui::goto::{GotoView, render_goto};
use myde_tui::overlays::{self, FindBar, ListDialog};
use myde_tui::popups::{self, LookupRow, kind_char};
use myde_tui::toolwin::{self, ProblemRow};
use myde_tui::tree::{TreeRow, TreeView, render_tree};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Style;
use std::path::Path;

const TEMPLATE_HINT: &str = "Vorlage: Tab nächstes Feld · Shift+Tab zurück · Esc fertig";
const RENAME_HINT: &str = "Umbenennen: Enter übernehmen · Esc abbrechen · Shift+F6 Dialog";

/// Chars of a Find in Path preview line that are coloured and drawn: the popup is at most 140
/// cells wide, and lexing a line of megabytes on every frame would make every key slow.
#[cfg(feature = "find-in-path")]
const PREVIEW_CHARS: usize = 1000;

/// Caret position for the status bar: line, column, line ending, read-only.
type StatusPos = (usize, usize, &'static str, &'static str, bool);

impl App {
    /// One tab's text (reading view or editor) in `body`: terminal cursor, status position, gutter width.
    fn draw_doc(
        &mut self,
        buf: &mut ratatui::buffer::Buffer,
        i: usize,
        body: Rect,
        focused: bool,
    ) -> (Option<(u16, u16)>, Option<StatusPos>, u16) {
        let active = i == self.active;
        let exec = self.docs.get(i).and_then(|d| self.exec_line_in(&d.doc.path));
        let (changes, blame) = self.git_deco(i);
        let vim_hits = self.vim_highlights(i);
        let block = self.vim_block(i);
        let Some(dv) = self.docs.get_mut(i) else { return (None, None, 0) };
        #[cfg(not(feature = "notes"))]
        let _ = focused;
        #[cfg(feature = "notes")]
        if let Some(r) = &mut dv.reading {
            r.sync(&dv.doc, body.width as usize);
            r.height = body.height as usize;
            let (hits, current) = match &self.overlay {
                Overlay::Find(fs) if active && fs.reading_width == Some(r.width) => (r.hits(&fs.matches), fs.current),
                _ => (Vec::new(), None),
            };
            let v = myde_tui::reading::ReadingView {
                lines: &r.out.lines,
                cursor: r.cursor,
                sel: r.sel(),
                top: r.top,
                hits: &hits,
                current,
                focused,
            };
            r.top = myde_tui::reading::render_reading(buf, body, &v, &self.theme);
            return (None, Some((r.cursor + 1, 1, dv.doc.line_ending.label(), dv.doc.encoding.label(), true)), 0);
        }
        let brace = dv.brace_match();
        let (matches, current) = match &self.overlay {
            Overlay::Find(fs) if active => (fs.matches.as_slice(), fs.current),
            _ => (vim_hits.as_slice(), None),
        };
        let diags: Vec<(usize, usize, u8)> = dv.diags.iter().map(|d| (d.from, d.to, d.severity)).collect();
        let sem = std::mem::take(&mut dv.sem);
        let marks = dv.doc.mark_lines();
        let bookmarks = dv.doc.bookmarks();
        let fold_at = |line: usize| crate::folding::placeholder_at(dv.doc.rope(), &dv.folds, line);
        dv.view.inlays = if self.inlay_hints { crate::docview::inlay_widths(&dv.inlays) } else { Vec::new() };
        let inlays: &[(usize, String)] = if self.inlay_hints { &dv.inlays } else { &[] };
        let deco = editor::Deco {
            inlays,
            matches,
            current,
            brace,
            usages: dv.usages.as_ref().map_or(&[][..], |u| u.ranges.as_slice()),
            diags: &diags,
            sem: &sem,
            marks: &marks,
            bookmarks: &bookmarks,
            fold_at: Some(&fold_at),
            exec,
            changes: &changes,
            blame: &blame,
            block,
        };
        let gutter = editor::gutter_width(dv.doc.rope()) + editor::blame_width(&blame);
        let cursor =
            editor::render_editor(buf, body, &dv.doc, &mut dv.view, &mut dv.hl, &deco, &self.theme, &self.settings);
        dv.sem = sem;
        let rope = dv.doc.rope();
        let head = dv.doc.sels().primary().head;
        // A hex view names itself where line ending and encoding stand.
        let hex = dv.hex.is_some();
        let pos = (
            rope.char_to_line(head) + 1,
            visual_col(rope, head, self.settings.tab_width) + 1,
            if hex { crate::hexview::RO } else { dv.doc.line_ending.label() },
            if hex { "" } else { dv.doc.encoding.label() },
            dv.doc.read_only.is_some() && !hex,
        );
        (cursor, Some(pos), gutter)
    }

    pub fn render(&mut self, f: &mut Frame) {
        let caret_line = self.active_doc().map(|d| d.doc.rope().char_to_line(d.doc.sels().primary().head));
        if self.signature.as_ref().is_some_and(|s| Some(s.line) != caret_line) {
            self.signature = None;
        }
        if self.find_is_stale() {
            self.refresh_find(false);
        }
        let diag = self.diag_at_caret().map(|d| (d.message.clone(), d.severity == 1));
        let hint = self.active_doc().and_then(|d| match (&d.rename, &d.template) {
            (Some(_), _) => Some(RENAME_HINT),
            (None, Some(_)) => Some(TEMPLATE_HINT),
            _ => None,
        });
        let area = f.area();
        self.layout.screen = area;
        // Set again when the picture window is drawn.
        self.layout.preview = Rect::default();
        if area.height < 3 || area.width < 10 {
            // Nothing is drawn, so no picture either.
            self.image_want = None;
            return;
        }
        #[cfg(feature = "find-in-path")]
        self.update_find_preview();
        let mut cursor = None;
        // The editor's caret as drawn by `draw_doc` (hidden under the picture window, see below).
        let mut caret = None;
        let mut goto_rows = None;
        let mut pick_rows = None;
        let mut lookup_rows = None;
        let mut doc_text = None;
        #[cfg_attr(not(feature = "find-in-path"), allow(unused_mut))]
        let mut find_rows = None;
        {
            let buf = f.buffer_mut();
            // Left column (Spec 7.7): project tree above, notes tree below; one alone takes the full height.
            let cw = if (self.tree.open || self.notes.open) && area.width >= 20 { 30.min(area.width / 3) } else { 0 };
            let col_h = area.height - 1;
            let tree_h = match (self.tree.open, self.notes.open) {
                (true, true) => col_h.div_ceil(2),
                (true, false) => col_h,
                _ => 0,
            };
            let tw = if self.tree.open { cw } else { 0 };
            let nw = if self.notes.open { cw } else { 0 };
            if nw == 0 && self.notes_focused() {
                // Hidden for lack of room: it must not swallow keys unseen.
                self.notes.focused = false;
                self.status = Some(("Fenster zu schmal für das Notizfenster".into(), false));
            }
            let tree_area = Rect::new(area.x, area.y, tw, tree_h);
            let notes_area = Rect::new(area.x, area.y + tree_h, nw, col_h - tree_h);
            self.layout.notes = notes_area;
            let status = Rect::new(area.x, area.bottom() - 1, area.width, 1);
            // Code and notes panel side by side (Spec 7.7); the panel's first column is its border.
            let main = Rect::new(area.x + cw, area.y, area.width - cw, area.height - 1);
            let find_h = match &self.overlay {
                Overlay::Find(fs) if fs.replace.is_some() => 2,
                Overlay::Find(_) => 1,
                _ => 0,
            }
            .min(main.height.saturating_sub(1));
            // Problems, Run and Terminal share one slot below code and notes panel, across the whole
            // width right of the left column (Spec 7.8): a third of the height, at least 6 rows.
            // The find bar does not count: opening it must not resize a program in the slot.
            let avail = main.height.saturating_sub(1);
            let slot_h = (avail / 3).max(6).min(avail.saturating_sub(2 + find_h));
            self.layout.console_size = Some((slot_h.saturating_sub(1).max(1), main.width.max(1)));
            let bottom = self.problems.is_some() || self.term.open || self.run.open || self.debug.open;
            let panel_h = if bottom && avail >= 8 && main.width > 0 { slot_h } else { 0 };
            let bottom_focused = self.term.focused
                || self.run.focused
                || self.debug.focused
                || self.problems.as_ref().is_some_and(|p| p.focused);
            if panel_h == 0 && bottom_focused {
                // Hidden for lack of room: it must not swallow keys unseen.
                self.term.focused = false;
                self.run.focused = false;
                self.debug.focused = false;
                if let Some(p) = &mut self.problems {
                    p.focused = false;
                }
                // An error (e.g. a failed build that focused the Run window) stays readable.
                if !self.status.as_ref().is_some_and(|s| s.1) {
                    self.status = Some(("Fenster zu niedrig für das untere Fenster".into(), false));
                }
            }
            let panes_h = main.height - panel_h;
            let panel = Rect::new(main.x, main.y + panes_h, main.width, panel_h);
            self.layout.problems = if panel_h > 0 && self.problems.is_some() { panel } else { Rect::default() };
            self.layout.console = if panel_h > 0 && self.problems.is_none() { panel } else { Rect::default() };
            let (code_w, side_w) = self.pane_widths(main.width);
            let code_r = Rect::new(main.x, main.y, code_w, panes_h);
            // Alone (narrow terminal) the panel needs no border.
            let border = u16::from(code_w > 0);
            let side_r = Rect::new(main.x + code_w + border, main.y, side_w.saturating_sub(border), panes_h);
            if side_w > 0 && code_w > 0 {
                let border = Style::default().bg(self.theme.gutter_bg).fg(self.theme.dialog_border);
                for y in main.y..main.y + panes_h {
                    buf.set_string(main.x + code_w, y, "│", border);
                }
            }
            let side_focus = self.active_doc().is_some_and(|d| d.side);
            // The find bar sits over the focused pane.
            let below_tabs = |r: Rect, find: u16| {
                let full = Rect::new(r.x, r.y + 1, r.width, r.height.saturating_sub(1));
                let find = find.min(full.height);
                (
                    Rect::new(full.x, full.y, full.width, find),
                    Rect::new(full.x, full.y + find, full.width, full.height - find),
                )
            };
            let (code_find, code_body) = below_tabs(code_r, if side_focus { 0 } else { find_h });
            let (side_find, side_body) = below_tabs(side_r, if side_focus { find_h } else { 0 });
            let (body, find_area) = if side_focus { (side_body, side_find) } else { (code_body, code_find) };

            let editor_focused = !self.tool_focused();
            let mut position = None;
            let mut panes = [crate::app::Pane::default(), crate::app::Pane::default()];
            for (k, (r, b)) in [(code_r, code_body), (side_r, side_body)].into_iter().enumerate() {
                if r.width == 0 {
                    continue;
                }
                let side = k == 1;
                let tabs = Rect::new(r.x, r.y, r.width, 1);
                let idx: Vec<usize> = (0..self.docs.len()).filter(|&i| self.docs[i].side == side).collect();
                let infos: Vec<TabInfo> = idx
                    .iter()
                    .map(|&i| TabInfo {
                        title: self.docs[i].title(),
                        dirty: self.docs[i].doc.is_dirty(),
                        color: self.git_color(&self.docs[i].doc.path, false),
                    })
                    .collect();
                let shown = self.shown_in(side);
                let at = idx.iter().position(|&i| Some(i) == shown).unwrap_or(0);
                let hits = chrome::render_tabs(buf, tabs, &infos, at, &self.theme);
                let pane = &mut panes[k];
                pane.tabs = tabs;
                pane.body = b;
                pane.tab_hits = hits.into_iter().map(|(x0, x1, j)| (x0, x1, idx[j])).collect();
                match shown {
                    Some(i) => {
                        let focused = editor_focused && i == self.active;
                        let (c, p, g) = self.draw_doc(buf, i, b, focused);
                        panes[k].gutter = g;
                        if i == self.active {
                            // The caret blinks only where the keys go.
                            cursor = c.filter(|_| editor_focused);
                            caret = cursor;
                            position = p;
                        }
                    }
                    None => {
                        buf.set_style(b, Style::default().bg(self.theme.bg).fg(self.theme.fg));
                        overlays::render_message(
                            buf,
                            b,
                            "myDE",
                            &format!(
                                "Keine Datei geöffnet.\n\nStart: myde <datei.c>\nBeenden: Ctrl+F4 oder {}",
                                self.key_hint("Exit", "Ctrl+Shift+Q")
                            ),
                            &self.theme,
                        );
                    }
                }
            }
            let [code_pane, side_pane] = panes;
            let focused_pane = if side_focus { &side_pane } else { &code_pane };
            self.layout.tabs = focused_pane.tabs;
            self.layout.editor = focused_pane.body;
            self.layout.gutter = focused_pane.gutter;
            self.layout.tab_hits = focused_pane.tab_hits.clone();
            #[cfg(feature = "media")]
            {
                self.image_want = if side_pane.body.width > 0 { self.wanted_image(side_pane.body) } else { None };
                self.draw_pictures(buf, side_pane.body, Rect::new(main.x, main.y, main.width, panes_h));
            }
            self.layout.code = code_pane;
            self.layout.side = side_pane;

            self.layout.tree = tree_area;
            if tw > 0 {
                let active = self
                    .active_doc()
                    .and_then(|d| d.doc.path.strip_prefix(&self.root).ok().map(Path::to_path_buf))
                    .and_then(|r| self.tree.tree.index_of(&r));
                // Only rows that can be on screen this frame get their Git color (a path join and a
                // lookup each): `render_tree` starts at the selection or the previous first row.
                let sel = self.tree.selected.min(self.tree.tree.rows.len().saturating_sub(1));
                let shown = sel.min(self.tree.first)..sel.max(self.tree.first) + usize::from(tree_area.height) + 1;
                let rows: Vec<TreeRow> = self
                    .tree
                    .tree
                    .rows
                    .iter()
                    .enumerate()
                    .map(|(i, e)| TreeRow {
                        depth: e.depth,
                        name: &e.name,
                        dir: e.dir,
                        expanded: e.expanded,
                        dimmed: e.dimmed,
                        color: shown.contains(&i).then(|| self.git_color(&self.root.join(&e.rel), e.dir)).flatten(),
                    })
                    .collect();
                let v = TreeView {
                    title: "Projekt",
                    border_left: false,
                    rows: &rows,
                    selected: self.tree.selected,
                    focused: self.tree.focused,
                    active,
                    speed: &self.tree.speed,
                    first: self.tree.first,
                };
                let first = render_tree(buf, tree_area, &v, &self.theme);
                drop(rows);
                self.tree.first = first;
                if self.tree.focused {
                    cursor = None;
                }
            }
            #[cfg(feature = "notes")]
            if nw > 0 {
                let active = self
                    .active_doc()
                    .and_then(|d| self.notes.notes.rel_of(&d.doc.path))
                    .and_then(|r| self.notes.rows.iter().position(|e| e.rel == Path::new(&r)));
                let rows: Vec<TreeRow> = self
                    .notes
                    .rows
                    .iter()
                    .map(|e| TreeRow {
                        depth: e.depth,
                        name: &e.name,
                        dir: e.dir,
                        expanded: e.expanded,
                        dimmed: false,
                        color: None,
                    })
                    .collect();
                let v = TreeView {
                    title: "Notizen",
                    border_left: false,
                    rows: &rows,
                    selected: self.notes.selected,
                    focused: self.notes.focused,
                    active,
                    speed: &self.notes.speed,
                    first: self.notes.first,
                };
                let first = render_tree(buf, notes_area, &v, &self.theme);
                drop(rows);
                self.notes.first = first;
                if self.notes.rows.is_empty() {
                    let hint = [
                        "Keine Notizen.",
                        "Ordner notes/ im Projekt,",
                        "neben myde oder in",
                        "~/.config/myde anlegen.",
                    ];
                    let style = ratatui::style::Style::default().fg(self.theme.gutter_fg).bg(self.theme.gutter_bg);
                    for (i, h) in hint.iter().enumerate().take(notes_area.height.saturating_sub(1) as usize) {
                        let w = notes_area.width.saturating_sub(2) as usize;
                        buf.set_stringn(notes_area.x + 2, notes_area.y + 1 + i as u16, h, w, style);
                    }
                }
                if self.notes.focused {
                    cursor = None;
                }
            }

            if let (Some(c), Some(pos), Overlay::None | Overlay::Find(_)) = (&self.completion, cursor, &self.overlay) {
                let rows: Vec<LookupRow> = c
                    .shown
                    .iter()
                    .map(|&i| &c.items[i])
                    .map(|it| LookupRow { kind: kind_char(it.kind), label: &it.label, detail: &it.detail })
                    .collect();
                lookup_rows = popups::render_lookup(buf, body, pos, &rows, c.selected, &self.theme);
            }
            if let (Some(s), Some(pos)) = (&self.signature, cursor) {
                if let Some(sig) = &s.sig {
                    popups::render_signature(buf, body, pos, &sig.label, sig.active, &self.theme);
                }
            }
            if let (Overlay::Find(fs), true) = (&self.overlay, find_h > 0) {
                let fb = FindBar {
                    query: &fs.query,
                    replace: fs.replace.as_ref(),
                    focus_replace: fs.focus_replace,
                    focused: editor_focused,
                    case_sensitive: fs.opts.case_sensitive,
                    whole_words: fs.opts.whole_words,
                    regex: fs.opts.regex,
                    current: fs.current,
                    total: fs.matches.len(),
                    error: fs.error.as_deref(),
                };
                let at = overlays::render_find_bar(buf, find_area, &fb, &self.theme);
                // A focused tool window keeps the keys; the bar stays open.
                if editor_focused {
                    cursor = Some(at);
                }
            }

            if let Some(p) = &self.problems {
                if panel_h > 0 {
                    let list = self.problem_list();
                    let rope = self.active_doc().map(|d| d.doc.rope());
                    let rows: Vec<ProblemRow> = list
                        .iter()
                        .map(|(from, sev, msg)| {
                            let (line, col) = rope.map_or((0, 0), |r| {
                                let f = (*from).min(r.len_chars());
                                let l = r.char_to_line(f);
                                (l, f - r.line_to_char(l))
                            });
                            ProblemRow { severity: *sev, line: line + 1, col: col + 1, message: msg }
                        })
                        .collect();
                    let file = self.active_doc().map(|d| d.title()).unwrap_or_default();
                    toolwin::render_problems(
                        buf,
                        panel,
                        &file,
                        &rows,
                        p.selected.min(rows.len().saturating_sub(1)),
                        p.focused,
                        &self.theme,
                    );
                    if p.focused {
                        cursor = None;
                    }
                }
            }
            #[cfg(feature = "terminal")]
            if self.term.open && panel_h > 0 && self.problems.is_none() {
                let copy = self.console_copy_key();
                if let Some(c) = &mut self.term.console {
                    c.resize(panel_h - 1, panel.width);
                    let top = c.top_row();
                    let at = myde_tui::console::render_console(
                        buf,
                        panel,
                        &format!(
                            " Terminal   (Alt+F12 verstecken · {copy} kopiert · Shift+PgUp blättert · Esc geht an die Shell)"
                        ),
                        c.screen(),
                        &[],
                        self.term.sel.as_ref().map(|s| (s, top)),
                        self.term.focused,
                        &self.theme,
                    );
                    if self.term.focused {
                        cursor = at;
                    }
                }
            }
            #[cfg(feature = "run")]
            if self.run.open && !self.term.open && panel_h > 0 && self.problems.is_none() {
                self.resize_run(panel_h - 1, panel.width);
                let marks = self.run_marks();
                let title = self.run_title();
                let top = self.run.console.top_row();
                let at = myde_tui::console::render_console(
                    buf,
                    panel,
                    &title,
                    self.run.console.screen(),
                    &marks,
                    self.run.sel.as_ref().map(|s| (s, top)),
                    self.run.focused,
                    &self.theme,
                );
                if self.run.focused {
                    cursor = if self.run.phase == crate::run::Phase::Running { at } else { None };
                }
            }
            #[cfg(feature = "debugger")]
            if self.debug.open && !self.run.open && !self.term.open && panel_h > 0 && self.problems.is_none() {
                cursor = self.draw_debug(buf, panel).or(cursor);
            }

            let (message, error) = match (&self.status, &diag, &self.hint) {
                (Some((m, e)), _, _) => (Some(m.as_str()), *e),
                (None, Some((m, e)), _) => (Some(m.as_str()), *e),
                (None, None, _) if hint.is_some() => (hint, false),
                (None, None, Some(h)) if !self.hint_read => (Some(h.as_str()), false),
                _ => (None, false),
            };
            let lsp_label = self.active_doc().and_then(|d| self.lsp.label_for(d));
            // Switched-off components first: the labels are cut from their end (crate::health).
            let lsp_label = match (self.health.marker(), lsp_label) {
                (Some(m), Some(l)) => Some(format!("{m}  {l}")),
                (m, l) => m.or(l),
            };
            // A deferred conflict (Esc in its dialog) keeps autosave off for that file: it stays
            // named here until it is resolved, not only until the next key clears the message.
            let mut conflicts = self.docs.iter().filter(|d| d.conflict);
            let conflict = conflicts.next().map(|d| match conflicts.count() {
                0 => format!("⚠ {}: Konflikt – Ctrl+S", d.title()),
                n => format!("⚠ {} +{n}: Konflikt – Ctrl+S", d.title()),
            });
            let lsp_label = match (conflict, lsp_label) {
                (Some(c), Some(l)) => Some(format!("{c}  {l}")),
                (c, l) => c.or(l),
            };
            let vim_mode = self.vim_status();
            let clock = self
                .config
                .editor
                .clock
                .then(myde_core::clock::local_hm)
                .flatten()
                .map(|hm| myde_core::clock::status(hm, myde_core::clock::parse_hm(&self.config.editor.exam_end)));
            let info = StatusInfo {
                message,
                error,
                position: position.map(|p| (p.0, p.1)),
                line_ending: position.map_or("", |p| p.2),
                encoding: position.map_or("", |p| p.3),
                read_only: position.is_some_and(|p| p.4),
                lsp: lsp_label.as_deref(),
                branch: self.git_branch(),
                mode: vim_mode.as_deref(),
                clock: clock.as_ref().map(|(t, w)| (t.as_str(), *w)),
            };
            let free = chrome::render_status(buf, status, &info, &self.theme);
            if let (None, Some(h)) = (message, &self.hint) {
                chrome::render_hint(buf, free, h);
            }
            if let Some((line, at)) = self.vim_cmdline() {
                if status.width > 2 {
                    // Vim command line over the status bar; a long line shows its end. Cells, not
                    // chars, place the cursor (`/日本` is five cells wide).
                    let room = (status.width - 2) as usize;
                    let field = myde_tui::field::TextField { cursor: at, ..myde_tui::field::TextField::new(&line) };
                    let (shown, _, x) = field.view(room);
                    let style = ratatui::style::Style::default().bg(self.theme.status_bg).fg(self.theme.status_fg);
                    buf.set_stringn(
                        status.x,
                        status.y,
                        " ".repeat(status.width as usize),
                        status.width as usize,
                        style,
                    );
                    buf.set_stringn(status.x + 1, status.y, &shown, room, style);
                    if editor_focused {
                        cursor = Some((status.x + 1 + x as u16, status.y));
                    }
                }
            }

            match &self.overlay {
                #[cfg(feature = "git")]
                Overlay::Commit(c) => {
                    let rows: Vec<myde_tui::vcs::CommitRow> = c
                        .files
                        .iter()
                        .map(|f| myde_tui::vcs::CommitRow {
                            on: f.on,
                            state: f.entry.state.letter(),
                            path: &f.entry.path,
                            color: crate::git::color(&self.theme, f.entry.state),
                        })
                        .collect();
                    let title = format!("Commit – {}{}", self.git.branch, if c.list_focus { "   (Liste)" } else { "" });
                    let v = myde_tui::vcs::CommitView {
                        title: &title,
                        rows: &rows,
                        selected: c.selected,
                        message: &c.message,
                        amend: c.amend,
                        diff: &c.diff,
                        note: c.note.as_deref(),
                    };
                    let at = myde_tui::vcs::render_commit(buf, area, &v, &self.theme);
                    cursor = (!c.list_focus).then_some(at);
                }
                Overlay::Diff(d) => {
                    let v = myde_tui::vcs::DiffView { title: &d.title, diff: &d.diff, top: d.top };
                    myde_tui::vcs::render_diff(buf, area, &v, &self.theme);
                    cursor = None;
                }
                #[cfg(feature = "debugger")]
                Overlay::Evaluate(field) => {
                    cursor = Some(overlays::render_prompt(
                        buf,
                        area,
                        "Ausdruck auswerten",
                        " Ausdruck: ",
                        field,
                        &self.theme,
                    ));
                }
                Overlay::GotoLine(field) => {
                    cursor = Some(overlays::render_prompt(
                        buf,
                        area,
                        "Gehe zu Zeile",
                        " Zeile[:Spalte]: ",
                        field,
                        &self.theme,
                    ));
                }
                Overlay::ManPage(field) => {
                    cursor = Some(overlays::render_prompt(
                        buf,
                        area,
                        "Handbuch öffnen – z. B. 8 iptables",
                        " Seite: ",
                        field,
                        &self.theme,
                    ));
                }
                Overlay::Message(m) => {
                    overlays::render_message(buf, area, "myDE", m, &self.theme);
                    cursor = None;
                }
                Overlay::Mnemonic => {
                    let text = "Kennung für das Lesezeichen: 0–9 oder A–Z\n(Esc: abbrechen)";
                    overlays::render_message(buf, area, "Lesezeichen", text, &self.theme);
                    cursor = None;
                }
                Overlay::ExternalChange(i) => {
                    let path = self.docs.get(*i).map(|d| d.doc.path.clone()).unwrap_or_default();
                    let name = self.rel_text(&path);
                    let text = if path.exists() {
                        format!(
                            "{name}\nwurde außerhalb von myDE geändert; hier gibt es ungespeicherte Änderungen.\n\n[R] Neu laden (eigene Änderungen verwerfen)\n[K] Meine Version behalten (überschreibt die Datei)"
                        )
                    } else {
                        format!(
                            "{name}\nwurde außerhalb von myDE gelöscht oder verschoben;\nhier gibt es ungespeicherte Änderungen.\n\n[K] Datei mit meiner Version neu anlegen\n[Esc] Später entscheiden"
                        )
                    };
                    overlays::render_message(buf, area, "Datei extern geändert", &text, &self.theme);
                    cursor = None;
                }
                Overlay::Recovery(r) => {
                    let now = now_ms();
                    // The name first: the list is narrow and cuts the end.
                    let items: Vec<String> = r
                        .items
                        .iter()
                        .map(|x| {
                            let name = x.doc_path.file_name().unwrap_or_default().to_string_lossy();
                            let dir = x.doc_path.parent().unwrap_or(&x.doc_path).display();
                            format!("{name} · {} · {dir}", age(x.edited_ms, now))
                        })
                        .collect();
                    let d = ListDialog {
                        title: "Ungespeicherte Änderungen wiederherstellen",
                        items: &items,
                        selected: r.selected,
                        diff: &r.diff,
                        help: " Enter wiederherstellen · A alle · Entf verwerfen · Esc später",
                    };
                    overlays::render_list_dialog(buf, area, &d, &self.theme);
                    cursor = None;
                }
                Overlay::History(h) => {
                    let now = now_ms();
                    let items: Vec<String> = h.entries.iter().map(|t| age(*t, now)).collect();
                    let d = ListDialog {
                        title: "Local History",
                        items: &items,
                        selected: h.selected,
                        diff: &h.diff,
                        help: " ↑↓ Version · Enter wiederherstellen · Esc schließen   (- aktuell, + Version)",
                    };
                    overlays::render_list_dialog(buf, area, &d, &self.theme);
                    cursor = None;
                }
                Overlay::Doc(d) => {
                    doc_text =
                        Some(popups::render_doc(buf, area, &d.title, &d.lines, d.scroll, d.sel.as_ref(), &self.theme));
                    cursor = None;
                }
                // Without lsp and run no choice list exists (`PickKind` has no variant).
                #[cfg_attr(
                    not(any(feature = "lsp", feature = "run", feature = "git")),
                    allow(unreachable_code, unused_variables)
                )]
                Overlay::Pick(p) => {
                    let help = match p.kind {
                        #[cfg(feature = "lsp")]
                        crate::overlay::PickKind::Usages(_) => " ↑↓ wählen · Enter springen · Esc schließen",
                        #[cfg(feature = "lsp")]
                        crate::overlay::PickKind::Actions(..) => " ↑↓ wählen · Enter ausführen · Esc schließen",
                        #[cfg(feature = "run")]
                        crate::overlay::PickKind::Program(_) => " ↑↓ wählen · Enter starten · Esc abbrechen",
                        #[cfg(feature = "run")]
                        crate::overlay::PickKind::RunConfig(_) => {
                            " ↑↓ · Enter starten · F4 bearbeiten · Entf löschen · Esc"
                        }
                        #[cfg(feature = "git")]
                        crate::overlay::PickKind::Vcs(_) => " ↑↓ wählen · Enter ausführen · Esc schließen",
                        crate::overlay::PickKind::Paste => " ↑↓ wählen · Enter einfügen · Entf entfernen · Esc",
                        crate::overlay::PickKind::Constant(..) => " ↑↓ wählen · Enter ausführen · Esc schließen",
                        crate::overlay::PickKind::Unwrap(..) => " ↑↓ wählen · Enter ausführen · Esc schließen",
                        crate::overlay::PickKind::Surround(..) => " 1–9 oder ↑↓ Enter · Esc schließen",
                        crate::overlay::PickKind::Menu(_) => " ↑↓ wählen · Enter ausführen · Esc schließen",
                        crate::overlay::PickKind::NewScratch(_) => " ↑↓ wählen · Enter anlegen · Esc schließen",
                        crate::overlay::PickKind::Scratches(_) => " ↑↓ · Enter öffnen · Entf in den Papierkorb · Esc",
                        #[cfg(feature = "lsp")]
                        crate::overlay::PickKind::Calls(..) => {
                            " ↑↓ · → auf · ← zu · Enter springen · Ctrl+Alt+H Richtung · Esc"
                        }
                    };
                    pick_rows = popups::render_pick(buf, area, &p.title, &p.rows, p.selected, help, &self.theme);
                    cursor = None;
                }
                #[cfg(feature = "lsp")]
                Overlay::Signature(st) => {
                    let rows = App::signature_rows(st);
                    let title = format!("Signatur von {}", st.name);
                    let help = " ↑↓ · Alt+↑↓ verschieben · Alt+Einfg neu (Typ Name = Wert) · Alt+Entf weg · Enter";
                    cursor = overlays::render_form(buf, area, &title, &rows, st.selected, help, &self.theme);
                }
                #[cfg(feature = "run")]
                Overlay::RunConfig(f) if f.build => {
                    let rows: Vec<(String, &myde_tui::field::TextField)> = crate::runconfig::BUILD_LABELS
                        .iter()
                        .zip(&f.fields)
                        .map(|(l, field)| (format!("{l:<14}"), field))
                        .collect();
                    let info = self.build_options_info(f);
                    let help = " ↑↓ Feld · Optionen wie in der Shell · Enter speichern · Esc";
                    cursor = overlays::render_form_info(
                        buf,
                        area,
                        "Compiler-Optionen",
                        &rows,
                        f.selected,
                        &info,
                        help,
                        &self.theme,
                    );
                }
                #[cfg(feature = "run")]
                Overlay::RunConfig(f) => {
                    let rows: Vec<(String, &myde_tui::field::TextField)> = crate::runconfig::LABELS
                        .iter()
                        .zip(&f.fields)
                        .map(|(l, field)| (format!("{l:<14}"), field))
                        .collect();
                    let help = " ↑↓ Feld · Argumente wie in der Shell · Enter speichern · Esc";
                    cursor =
                        overlays::render_form(buf, area, "Run-Konfiguration", &rows, f.selected, help, &self.theme);
                }
                #[cfg(feature = "lsp")]
                Overlay::Rename(st) => {
                    cursor =
                        Some(overlays::render_prompt(buf, area, "Umbenennen", " Neuer Name: ", &st.field, &self.theme));
                }
                Overlay::Settings(st) => {
                    let rows = self.settings_rows(st);
                    let refs: Vec<(char, &str, &str)> =
                        rows.iter().map(|(c, n, d)| (*c, n.as_str(), d.as_str())).collect();
                    let help = " Tippen filtert · Enter ändern · Alt+Entf Standardwert · Esc schließen";
                    let view = GotoView {
                        title: "Einstellungen",
                        tabs: &[],
                        field: &st.filter,
                        rows: &refs,
                        selected: st.selected,
                        footer: help,
                        preview: &[],
                    };
                    cursor = Some(render_goto(buf, area, &view, &self.theme).cursor);
                    if let Some((label, field)) = self.settings_editing(st) {
                        cursor = Some(overlays::render_prompt(buf, area, &label, " Wert: ", field, &self.theme));
                    }
                }
                Overlay::Goto(st) => {
                    let tabs: Vec<(&str, bool)> = if GotoTab::CYCLE.contains(&st.tab) {
                        GotoTab::CYCLE.iter().map(|&t| (t.title(), t == st.tab)).collect()
                    } else {
                        vec![(st.tab.title(), true)]
                    };
                    let rows: Vec<(char, &str, &str)> = st
                        .shown
                        .iter()
                        .map(|&i| (st.items[i].kind, st.items[i].name.as_str(), st.items[i].detail.as_str()))
                        .collect();
                    let footer = st.footer(&self.key_hint("RecentLocations", "Ctrl+Shift+E"));
                    let preview = match st.current().map(|it| &it.target) {
                        Some(crate::goto::Target::Place(p, line, _))
                            if matches!(st.tab, GotoTab::Locations | GotoTab::Changes) =>
                        {
                            self.place_preview(p, *line)
                        }
                        Some(crate::goto::Target::Glossary(i)) => self.glossary_preview(*i),
                        _ => Vec::new(),
                    };
                    let view = GotoView {
                        title: if st.compare.is_some() { "Vergleichen mit …" } else { "Suchen" },
                        tabs: &tabs,
                        field: &st.field,
                        rows: &rows,
                        selected: st.selected,
                        footer: &footer,
                        preview: &preview,
                    };
                    let hits = render_goto(buf, area, &view, &self.theme);
                    cursor = Some(hits.cursor);
                    goto_rows = Some((hits.rows, hits.first));
                }
                Overlay::FileOp(st) => {
                    let (title, label) = match st.kind {
                        FileOpKind::New => ("Neu – Ordner mit / beenden, Tab ergänzt", " Pfad: "),
                        FileOpKind::Rename(_) => ("Umbenennen", " Name: "),
                        FileOpKind::Copy(_) => ("Kopieren – Tab ergänzt", " Ziel: "),
                        FileOpKind::Move(_) => ("Verschieben – Tab ergänzt", " Ziel: "),
                    };
                    cursor = Some(overlays::render_prompt(buf, area, title, label, &st.field, &self.theme));
                }
                Overlay::Confirm(c) => {
                    overlays::render_message(buf, area, "Bitte bestätigen", &c.text, &self.theme);
                    cursor = None;
                }
                #[cfg(feature = "find-in-path")]
                Overlay::FindPath(st) => {
                    let places: Vec<String> = st
                        .hits
                        .iter()
                        .map(|h| match self.note_rel(&h.path) {
                            Some(rel) => format!("Notiz: {rel}:{}", h.line + 1),
                            None => format!(
                                "{}:{}",
                                h.path.strip_prefix(&self.root).unwrap_or(&h.path).display(),
                                h.line + 1
                            ),
                        })
                        .collect();
                    let rows: Vec<PathRow> = st
                        .hits
                        .iter()
                        .zip(&places)
                        .map(|(h, p)| {
                            let indent = h.text.chars().take_while(|c| c.is_whitespace()).count();
                            PathRow {
                                text: &h.text[h.text.char_indices().nth(indent).map_or(h.text.len(), |x| x.0)..],
                                hl: (
                                    h.col.saturating_sub(h.from + indent),
                                    (h.col + h.len).saturating_sub(h.from + indent),
                                ),
                                place: p,
                            }
                        })
                        .collect();
                    let lang = st.hits.get(st.selected).map_or(myde_core::Lang::from_path(Path::new("x.txt")), |h| {
                        myde_core::Lang::from_path(&h.path)
                    });
                    let re = st.replace.as_ref().and_then(|_| st.opts.compile().ok().flatten());
                    let repl = st.replace.as_ref().map_or("", |f| f.text.as_str());
                    let mut preview: Vec<PreviewLine> = Vec::new();
                    let mut replaced = String::new();
                    // A hit far right: every line from the same column on, so it is in view.
                    let from = st.hits.get(st.selected).map_or(0, |h| h.from);
                    for (n, t) in &st.preview {
                        let t = &t[t.char_indices().nth(from).map_or(t.len(), |(b, _)| b)..];
                        let t = &t[..t.char_indices().nth(PREVIEW_CHARS).map_or(t.len(), |(b, _)| b)];
                        let hit = st.hits.get(st.selected).filter(|h| h.line == *n);
                        let spans = myde_core::lexer::lex_line(lang, t, Default::default()).0;
                        let kind = match (hit, &re) {
                            (Some(h), Some(re)) => {
                                replaced = myde_core::pathsearch::replaced_line(h, re, repl, st.opts.regex);
                                PreviewKind::Old
                            }
                            (Some(_), None) => PreviewKind::Hit,
                            _ => PreviewKind::Context,
                        };
                        preview.push(PreviewLine {
                            number: n + 1,
                            text: t,
                            spans,
                            hl: hit.map(|h| (h.col - from, h.col - from + h.len)),
                            kind,
                        });
                    }
                    if let Some(i) = preview.iter().position(|l| l.kind == PreviewKind::Old) {
                        let number = preview[i].number;
                        preview.insert(
                            i + 1,
                            PreviewLine {
                                number,
                                text: &replaced,
                                spans: myde_core::lexer::lex_line(lang, &replaced, Default::default()).0,
                                hl: None,
                                kind: PreviewKind::New,
                            },
                        );
                    }
                    let count = if st.more { "2000+".to_string() } else { st.hits.len().to_string() };
                    let keys = if st.replace.is_some() {
                        "Tab Feld · Enter ersetzen · Ctrl+Alt+Enter alle ersetzen · Alt+C/W/X Optionen · Esc schließen"
                    } else {
                        "↑↓ wählen · Enter öffnen · Alt+C/W/X Optionen · Esc schließen"
                    };
                    let left_out = match st.left_out() {
                        s if s.is_empty() => s,
                        s => format!(" ({s} ausgelassen)"),
                    };
                    let footer = format!(" {count} Treffer{}{left_out} · {keys}", if st.done { "" } else { " …" });
                    let scope = match &st.scope {
                        _ if st.notes => "Bereich: Notizen (Alt+N)".to_string(),
                        Some(s) => format!("In: {}/", s.display()),
                        None if st.replace.is_none() => "Bereich: Projekt (Alt+N)".to_string(),
                        None => String::new(),
                    };
                    let v = FindPathView {
                        replace_mode: st.replace.is_some(),
                        scope: &scope,
                        query: &st.query,
                        replace: st.replace.as_ref(),
                        focus_replace: st.focus_replace,
                        case_sensitive: st.opts.case_sensitive,
                        whole_words: st.opts.whole_words,
                        regex: st.opts.regex,
                        error: st.error.as_deref(),
                        rows: &rows,
                        selected: st.selected,
                        first: st.first,
                        preview: &preview,
                        footer: &footer,
                    };
                    let hits = render_find_path(buf, area, &v, &self.theme);
                    cursor = Some(hits.cursor);
                    find_rows = Some((hits.rows, hits.first));
                }
                Overlay::None | Overlay::Find(_) => {}
            }
        }
        self.layout.goto_rows = goto_rows;
        self.layout.pick_rows = pick_rows;
        self.layout.lookup_rows = lookup_rows;
        self.layout.doc_text = doc_text;
        self.layout.find_rows = find_rows;
        #[cfg(feature = "find-in-path")]
        if let (Overlay::FindPath(st), Some((_, first))) = (&mut self.overlay, find_rows) {
            st.first = first;
        }
        // The editor's caret under the picture window: no cursor blinking inside the picture. A
        // cursor of the find bar or a popup is another place and stays.
        let under_picture =
            |(x, y)| Some((x, y)) == caret && self.layout.preview.contains(ratatui::layout::Position::new(x, y));
        if let Some((x, y)) = cursor.filter(|&p| !under_picture(p)) {
            f.set_cursor_position((x, y));
        }
    }
}
