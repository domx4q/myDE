//! Code folding (impl App, Spec 12.2): the fold actions, keeping folds in step with edits and
//! opening a fold when a caret lands in it.

use crate::app::App;
use crate::docview::DocView;
use myde_core::folds::{self, Fold, FoldKind};
use myde_core::transaction::Change;

/// The fold actions; `None` for other ids.
pub fn dispatch(app: &mut App, id: &str) -> Option<bool> {
    let level =
        |prefix: &str| id.strip_prefix(prefix).and_then(|n| n.parse::<usize>().ok()).filter(|n| (1..=5).contains(n));
    let done = match id {
        "CollapseRegion" => app.collapse_region(false),
        "CollapseRegionRecursively" => app.collapse_region(true),
        "ExpandRegion" => app.expand_region(false),
        "ExpandRegionRecursively" => app.expand_region(true),
        "CollapseAllRegions" => app.fold_levels(None, 0),
        "ExpandAllRegions" => app.fold_levels(None, usize::MAX),
        "CollapseSelection" => app.collapse_selection(),
        "CollapseBlock" => app.collapse_block(),
        // Vim `za`: open the fold on the caret line, else fold.
        "ToggleFold" => {
            let folded = app.docs.get(app.active).is_some_and(|dv| {
                let line = dv.doc.rope().char_to_line(dv.doc.sels().primary().head);
                dv.folds.iter().any(|f| lines(dv, f).0 == line)
            });
            if folded { app.expand_region(false) } else { app.collapse_region(false) }
        }
        _ => match level("ExpandAllToLevel") {
            Some(n) => app.fold_levels(None, n),
            None => {
                let n = level("ExpandToLevel")?;
                match app.caret_regions().first().copied() {
                    Some(r) => app.fold_levels(Some(r), n),
                    None => app.nothing_to_fold(),
                }
            }
        },
    };
    Some(done)
}

/// Lines `open..=close` of a region.
fn lines(dv: &DocView, f: &Fold) -> (usize, usize) {
    let r = dv.doc.rope();
    (r.char_to_line(f.open.min(r.len_chars())), r.char_to_line(f.close.min(r.len_chars())))
}

fn inside(inner: &Fold, outer: &Fold) -> bool {
    inner.open > outer.open && inner.close < outer.close
}

impl App {
    fn nothing_to_fold(&mut self) -> bool {
        self.set_status("Hier gibt es nichts zu falten");
        true
    }

    /// Foldable regions of the active tab.
    fn regions(&mut self) -> Vec<Fold> {
        let Some(dv) = self.docs.get_mut(self.active) else { return Vec::new() };
        let list = dv.bracket_list().to_vec();
        folds::regions(dv.doc.rope(), dv.doc.lang, &list)
    }

    /// Regions around the caret line, innermost first.
    fn caret_regions(&mut self) -> Vec<Fold> {
        let regions = self.regions();
        let Some(dv) = self.docs.get(self.active) else { return Vec::new() };
        let line = dv.doc.rope().char_to_line(dv.doc.sels().primary().head);
        let mut around: Vec<Fold> = regions
            .into_iter()
            .filter(|f| {
                let (a, b) = lines(dv, f);
                a <= line && line <= b
            })
            .collect();
        around.sort_by_key(|f| f.close - f.open);
        around
    }

    /// `Ctrl+-`: the innermost open region around the caret (again: the next outer one).
    fn collapse_region(&mut self, recursive: bool) -> bool {
        let around = self.caret_regions();
        let regions = if recursive { self.regions() } else { Vec::new() };
        let Some(dv) = self.docs.get_mut(self.active) else { return false };
        let Some(r) = around.into_iter().find(|f| !dv.folds.contains(f)) else { return self.nothing_to_fold() };
        dv.folds.push(r);
        if recursive {
            dv.folds.extend(regions.into_iter().filter(|f| inside(f, &r)));
        }
        self.folds_changed(self.active);
        true
    }

    /// `Ctrl+=`: opens the fold on the caret line (or the innermost around it).
    fn expand_region(&mut self, recursive: bool) -> bool {
        let Some(dv) = self.docs.get_mut(self.active) else { return false };
        let line = dv.doc.rope().char_to_line(dv.doc.sels().primary().head);
        let mut hit: Vec<Fold> = dv.folds.iter().copied().filter(|f| lines(dv, f).0 == line).collect();
        if hit.is_empty() {
            hit = dv
                .folds
                .iter()
                .copied()
                .filter(|f| {
                    let (a, b) = lines(dv, f);
                    a <= line && line <= b
                })
                .min_by_key(|f| f.close - f.open)
                .into_iter()
                .collect();
        }
        if hit.is_empty() {
            self.set_status("Hier ist nichts gefaltet");
            return true;
        }
        dv.folds.retain(|f| !hit.contains(f) && !(recursive && hit.iter().any(|h| inside(f, h))));
        self.folds_changed(self.active);
        true
    }

    /// Regions nested less than `level` deep stay open, deeper ones fold (0: all fold; MAX: all
    /// open). With `root`: only inside it, counted from it.
    fn fold_levels(&mut self, root: Option<Fold>, level: usize) -> bool {
        let regions = self.regions();
        let Some(dv) = self.docs.get_mut(self.active) else { return false };
        let within = |f: &Fold| root.is_none_or(|r| *f == r || inside(f, &r));
        dv.folds.retain(|f| !within(f) || (f.kind == FoldKind::Selection && root.is_none() && level == 0));
        if root.is_none() && level == usize::MAX {
            dv.folds.clear();
        }
        // Nesting depth from a stack over the regions sorted by start (linear, not quadratic).
        let mut open: Vec<Fold> = Vec::new();
        for f in regions.iter().copied().filter(within) {
            while open.last().is_some_and(|o| !inside(&f, o)) {
                open.pop();
            }
            if open.len() >= level {
                dv.folds.push(f);
            }
            open.push(f);
        }
        self.folds_changed(self.active);
        true
    }

    /// `Ctrl+.`: folds the selected lines; on such a fold it opens it.
    fn collapse_selection(&mut self) -> bool {
        let Some(dv) = self.docs.get_mut(self.active) else { return false };
        let s = dv.doc.sels().primary();
        let line = dv.doc.rope().char_to_line(s.head);
        let own = dv.folds.iter().position(|f| f.kind == FoldKind::Selection && lines(dv, f).0 == line);
        if let Some(i) = own {
            dv.folds.remove(i);
        } else {
            let f = Fold { open: s.from(), close: s.to(), kind: FoldKind::Selection };
            if s.is_empty() || folds::hidden_range(dv.doc.rope(), &f).is_none() {
                self.set_status("Erst mehrere Zeilen markieren");
                return true;
            }
            dv.folds.push(f);
        }
        self.folds_changed(self.active);
        true
    }

    /// `Ctrl+Shift+.`: the `{ }` block around the caret.
    fn collapse_block(&mut self) -> bool {
        let Some(dv) = self.docs.get_mut(self.active) else { return false };
        let head = dv.doc.sels().primary().head;
        let list = dv.bracket_list().to_vec();
        let block = myde_core::brackets::enclosing(&list, head, head, Some('{'))
            .map(|(open, close)| Fold { open, close, kind: FoldKind::Block })
            .filter(|f| folds::hidden_range(dv.doc.rope(), f).is_some() && !dv.folds.contains(f));
        let Some(f) = block else { return self.nothing_to_fold() };
        dv.folds.push(f);
        self.folds_changed(self.active);
        true
    }

    /// After a fold action: carets leave the hidden lines (to the end of the fold's header), the
    /// view learns the hidden lines.
    fn folds_changed(&mut self, i: usize) {
        let Some(dv) = self.docs.get_mut(i) else { return };
        dv.folds.sort();
        dv.folds.dedup();
        let rope = dv.doc.rope().clone();
        let hidden = folds::hidden_lines(&rope, &dv.folds);
        let out = |pos: usize| {
            let line = rope.char_to_line(pos);
            match hidden.iter().find(|h| h.0 <= line && line <= h.1) {
                Some(h) => myde_core::text::line_end(&rope, h.0 - 1),
                None => pos,
            }
        };
        let sels = dv.doc.sels().map(|s| {
            let (a, h) = (out(s.anchor), out(s.head));
            myde_core::Selection::new(a, h)
        });
        if sels != *dv.doc.sels() {
            dv.doc.set_sels(sels);
        }
        dv.view.hidden = hidden;
        dv.view.follow = true;
    }

    /// After edits (`log`) and caret moves of tab `i`: folds move with the text, broken ones go,
    /// and a fold with a caret in its hidden lines opens.
    pub(crate) fn folds_after_event(&mut self, i: usize, log: &[Vec<Change>]) {
        let Some(dv) = self.docs.get_mut(i) else { return };
        if dv.folds.is_empty() {
            if !dv.view.hidden.is_empty() {
                dv.view.hidden.clear();
            }
            return;
        }
        let rope = dv.doc.rope().clone();
        let before = dv.folds.len();
        if !log.is_empty() {
            folds::map(&mut dv.folds, log);
            dv.folds.retain(|f| folds::valid(&rope, f));
        }
        let lines_of_carets: Vec<usize> =
            dv.doc.sels().ranges().iter().flat_map(|s| [s.anchor, s.head]).map(|p| rope.char_to_line(p)).collect();
        // Most events leave every caret visible: only then look at each fold.
        let hidden = |l: usize| dv.view.hidden.iter().any(|h| h.0 <= l && l <= h.1);
        if !log.is_empty() || lines_of_carets.iter().any(|&l| hidden(l)) {
            dv.folds.retain(|f| {
                folds::hidden_range(&rope, f).is_none_or(|(a, b)| !lines_of_carets.iter().any(|&l| a <= l && l <= b))
            });
        }
        if !log.is_empty() || dv.folds.len() != before {
            dv.view.hidden = folds::hidden_lines(&rope, &dv.folds);
        }
    }

    /// Header lines with their placeholder, for drawing.
    pub(crate) fn fold_marks(dv: &DocView) -> Vec<(usize, String)> {
        let rope = dv.doc.rope();
        // Headers inside another fold are not drawn: no placeholder for them.
        let mut out: Vec<(usize, String)> = dv
            .folds
            .iter()
            .filter_map(|f| folds::hidden_range(rope, f).map(|(a, _)| (a - 1, f)))
            .filter(|(h, _)| dv.view.visible_line(*h) == *h)
            .map(|(h, f)| (h, folds::placeholder(rope, f)))
            .collect();
        out.sort_by_key(|m| m.0);
        out.dedup_by_key(|m| m.0);
        out
    }

    /// A click on screen row `y`, column `x` of the text: on a placeholder it opens that fold.
    pub(crate) fn fold_click(&mut self, x: usize, y: usize) -> bool {
        let tab = self.settings.tab_width;
        let Some(dv) = self.docs.get_mut(self.active) else { return false };
        if dv.folds.is_empty() {
            return false;
        }
        let rope = dv.doc.rope();
        let Some(line) = dv.view.line_at_row(rope, y) else { return false };
        // With wrap only the line's last row carries the placeholder.
        if dv.view.wrap && dv.view.line_at_row(rope, y + 1) == Some(line) {
            return false;
        }
        let end = myde_core::text::visual_col(rope, myde_core::text::line_end(rope, line), tab);
        let col = if dv.view.wrap { dv.view.x_of(rope, myde_core::text::line_end(rope, line), tab) } else { end };
        let shown = if dv.view.wrap { x } else { x + dv.view.left };
        // The placeholder starts one column after the text.
        let Some(len) = dv.folds.iter().find_map(|f| {
            folds::hidden_range(rope, f)
                .filter(|h| h.0 - 1 == line)
                .map(|_| folds::placeholder(rope, f).chars().count())
        }) else {
            return false;
        };
        if shown <= col || shown > col + len {
            return false;
        }
        dv.folds.retain(|f| folds::hidden_range(rope, f).is_none_or(|(a, _)| a - 1 != line));
        self.folds_changed(self.active);
        true
    }
}
