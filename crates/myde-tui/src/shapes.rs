//! Hints for a graphical front end (Spec 11.3a): where dialogs, popups, tabs, input fields and selected
//! rows are. The terminal ignores them; myde-gui draws them like window elements. Collected only on a
//! thread that called [`enable`], so the terminal program keeps no memory for them.

use ratatui::layout::Rect;
use ratatui::style::Color;
use std::cell::RefCell;

#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    /// A bordered box with its title in the top border row (`draw_box`).
    Dialog { area: Rect, bg: Color, border: Color },
    /// A borderless popup next to the caret (completion, parameter info).
    Popup { area: Rect, bg: Color, border: Color },
    /// One tab of the tab bar; `sep`: a `│` separator follows in the next cell.
    Tab { area: Rect, active: bool, accent: Color, sep: bool },
    /// A one-line input field; `color` marks the focused one.
    Field { area: Rect, color: Color },
    /// The selected row of a list: `fill` on `base`.
    Pick { area: Rect, base: Color, fill: Color },
}

thread_local! {
    static SHAPES: RefCell<Option<Vec<Shape>>> = const { RefCell::new(None) };
}

/// This thread collects hints from now on.
pub fn enable() {
    SHAPES.with_borrow_mut(|s| {
        s.get_or_insert_with(Vec::new);
    });
}

/// Notes a hint; does nothing unless [`enable`] was called on this thread.
pub fn record(shape: Shape) {
    SHAPES.with_borrow_mut(|s| {
        if let Some(v) = s {
            v.push(shape);
        }
    });
}

/// The hints noted since the last call, in drawing order.
pub fn take() -> Vec<Shape> {
    SHAPES.with_borrow_mut(|s| s.as_mut().map(std::mem::take).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chrome::{TabInfo, render_tabs};
    use crate::field::TextField;
    use crate::goto::{GotoView, render_goto};
    use crate::overlays::{FindBar, ListDialog, render_find_bar, render_list_dialog, render_message, render_prompt};
    use crate::popups::{LookupRow, render_lookup, render_pick, render_signature};
    use crate::theme::Theme;
    use ratatui::buffer::Buffer;

    /// Every test runs on its own thread, so enabling here does not leak into other tests.
    fn on() {
        enable();
        take();
    }

    fn goto(buf: &mut Buffer, area: Rect) {
        let field = TextField::default();
        let rows = [('F', "main.c", "proj"), ('F', "util.c", "proj")];
        let tabs = [("Alles", false), ("Dateien", true)];
        let v = GotoView {
            title: "Suchen",
            tabs: &tabs,
            field: &field,
            rows: &rows,
            selected: 1,
            footer: "Enter öffnen",
            preview: &[],
        };
        render_goto(buf, area, &v, &Theme::darcula());
    }

    #[test]
    fn nothing_is_kept_unless_enabled() {
        let area = Rect::new(0, 0, 60, 20);
        let mut buf = Buffer::empty(area);
        render_message(&mut buf, area, "Titel", "Text", &Theme::darcula());
        assert!(take().is_empty());
    }

    #[test]
    fn dialogs_report_their_box() {
        on();
        let area = Rect::new(0, 0, 60, 20);
        let mut buf = Buffer::empty(area);
        let t = Theme::darcula();
        render_message(&mut buf, area, "Titel", "Text", &t);
        let shapes = take();
        let [Shape::Dialog { area: r, bg, border }] = shapes.as_slice() else { panic!("{shapes:?}") };
        assert_eq!(buf[(r.x, r.y)].symbol(), "┌");
        assert_eq!(buf[(r.right() - 1, r.bottom() - 1)].symbol(), "┘");
        assert_eq!((*bg, *border), (t.dialog_bg, t.dialog_border));
        assert!(take().is_empty(), "taken once");
    }

    #[test]
    fn prompt_reports_dialog_and_field() {
        on();
        let area = Rect::new(0, 0, 60, 20);
        let mut buf = Buffer::empty(area);
        render_prompt(&mut buf, area, "Neue Datei", "Name: ", &TextField::default(), &Theme::darcula());
        let shapes = take();
        assert!(matches!(shapes[0], Shape::Dialog { .. }));
        let Shape::Field { area: f, .. } = shapes[1] else { panic!("{shapes:?}") };
        assert_eq!(f.height, 1);
        assert_eq!(buf[(f.x - 2, f.y)].symbol(), ":", "the field starts after the label");
    }

    #[test]
    fn tabs_report_which_is_active() {
        on();
        let area = Rect::new(0, 0, 40, 1);
        let mut buf = Buffer::empty(area);
        let tabs = [
            TabInfo { title: "a.c".into(), dirty: false, color: None },
            TabInfo { title: "b.c".into(), dirty: true, color: None },
        ];
        render_tabs(&mut buf, area, &tabs, 1, &Theme::darcula());
        let shapes = take();
        let actives: Vec<(u16, u16, bool)> = shapes
            .iter()
            .map(|s| match s {
                Shape::Tab { area, active, .. } => (area.x, area.width, *active),
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(actives, vec![(0, 5, false), (6, 6, true)]);
    }

    #[test]
    fn only_drawn_tab_separators_are_reported() {
        on();
        let area = Rect::new(0, 0, 12, 1);
        let mut buf = Buffer::empty(area);
        let tabs = [
            TabInfo { title: "eins.c".into(), dirty: false, color: None },
            TabInfo { title: "zwei.c".into(), dirty: false, color: None },
        ];
        render_tabs(&mut buf, area, &tabs, 0, &Theme::darcula());
        let seps: Vec<bool> = take()
            .iter()
            .map(|s| match s {
                Shape::Tab { sep, .. } => *sep,
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(seps, vec![true, false], "the clipped last tab has none");
    }

    #[test]
    fn goto_reports_field_and_picks() {
        on();
        let area = Rect::new(0, 0, 80, 24);
        let mut buf = Buffer::empty(area);
        goto(&mut buf, area);
        let shapes = take();
        assert!(matches!(shapes[0], Shape::Dialog { .. }));
        let fields: Vec<&Shape> = shapes.iter().filter(|s| matches!(s, Shape::Field { .. })).collect();
        assert_eq!(fields.len(), 1);
        let picks: Vec<Rect> = shapes
            .iter()
            .filter_map(|s| match s {
                Shape::Pick { area, .. } => Some(*area),
                _ => None,
            })
            .collect();
        assert_eq!(picks.len(), 2, "active tab and selected row: {shapes:?}");
        let row = picks[1];
        assert!(crate::buffer_lines(&buf)[row.y as usize].contains("util.c"));
        assert_eq!(buf[(row.x, row.y)].bg, Theme::darcula().selection);
    }

    #[test]
    fn popups_report_box_and_selected_row() {
        on();
        let area = Rect::new(0, 0, 40, 10);
        let mut buf = Buffer::empty(area);
        let rows = [
            LookupRow { kind: 'f', label: "printf", detail: "int" },
            LookupRow { kind: 'v', label: "x", detail: "int" },
        ];
        render_lookup(&mut buf, area, (5, 2), &rows, 1, &Theme::darcula());
        let shapes = take();
        let Shape::Popup { area: p, .. } = shapes[0] else { panic!("{shapes:?}") };
        assert_eq!((p.y, p.height), (3, 2));
        let Shape::Pick { area: r, .. } = shapes[1] else { panic!("{shapes:?}") };
        assert_eq!((r.x, r.y, r.width), (p.x, 4, p.width));
        render_signature(&mut buf, area, (5, 2), "int f(int a)", Some((6, 11)), &Theme::darcula());
        assert!(matches!(take()[..], [Shape::Popup { .. }]));
    }

    #[test]
    fn pick_and_list_dialogs_report_the_selected_row() {
        on();
        let area = Rect::new(0, 0, 60, 20);
        let mut buf = Buffer::empty(area);
        let rows = vec!["eins".to_string(), "zwei".to_string()];
        render_pick(&mut buf, area, "Wählen", &rows, 0, "Enter", &Theme::darcula());
        let shapes = take();
        assert!(matches!(shapes[..], [Shape::Dialog { .. }, Shape::Pick { .. }]), "{shapes:?}");
        let d = ListDialog { title: "Liste", items: &rows, selected: 1, diff: &[], help: "Esc" };
        render_list_dialog(&mut buf, area, &d, &Theme::darcula());
        let shapes = take();
        assert!(matches!(shapes[..], [Shape::Dialog { .. }, Shape::Pick { .. }]), "{shapes:?}");
    }

    #[test]
    fn find_bar_marks_the_focused_field() {
        on();
        let area = Rect::new(0, 0, 80, 2);
        let mut buf = Buffer::empty(area);
        let (q, r) = (TextField::default(), TextField::default());
        let fb = FindBar {
            query: &q,
            replace: Some(&r),
            focus_replace: true,
            focused: true,
            case_sensitive: false,
            whole_words: false,
            regex: false,
            current: None,
            total: 0,
            error: None,
        };
        let t = Theme::darcula();
        let colors = |buf: &mut Buffer, fb: &FindBar| -> Vec<(u16, Color)> {
            render_find_bar(buf, area, fb, &t);
            take()
                .into_iter()
                .map(|s| match s {
                    Shape::Field { area, color } => (area.y, color),
                    other => panic!("{other:?}"),
                })
                .collect()
        };
        assert_eq!(colors(&mut buf, &fb), vec![(0, t.dialog_border), (1, t.accent)]);
        // A tool window has the keys: no field looks focused.
        let fb = FindBar { focused: false, ..fb };
        assert_eq!(colors(&mut buf, &fb), vec![(0, t.dialog_border), (1, t.dialog_border)]);
    }

    #[test]
    fn terminal_picture_is_the_same_with_hints() {
        let area = Rect::new(0, 0, 80, 24);
        let mut plain = Buffer::empty(area);
        goto(&mut plain, area);
        on();
        let mut hinted = Buffer::empty(area);
        goto(&mut hinted, area);
        assert_eq!(plain, hinted);
    }
}
