//! Git dialogs (Spec 11.5): commit with file list and diff preview, diff in full screen.

use crate::field::TextField;
use crate::overlays::{centered, dialog, draw_box, draw_diff, field, first_change, focus, share};
use crate::shapes::{self, Shape};
use crate::theme::Theme;
use myde_core::diff::{DiffLine, Tag};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};

pub struct CommitRow<'a> {
    pub on: bool,
    pub state: char,
    pub path: &'a str,
    pub color: Color,
}

pub struct CommitView<'a> {
    pub title: &'a str,
    pub rows: &'a [CommitRow<'a>],
    pub selected: usize,
    pub message: &'a TextField,
    pub amend: bool,
    pub diff: &'a [DiffLine],
    /// Shown instead of the diff (e.g. a file too large for the preview).
    pub note: Option<&'a str>,
}

pub const COMMIT_HELP: &str =
    " Enter Commit · Ctrl+Alt+K mit Push · Tab Liste/Nachricht · Space an/aus · Ctrl+D Diff · Alt+M Amend · Esc";

/// Draws the commit dialog; returns the cursor position in the message field.
pub fn render_commit(buf: &mut Buffer, area: Rect, v: &CommitView, theme: &Theme) -> (u16, u16) {
    let r = centered(area, share(area.width, 90), share(area.height, 85));
    let inner = draw_box(buf, r, v.title, theme);
    if inner.height < 4 || inner.width < 20 {
        return (inner.x, inner.y);
    }
    let style = dialog(theme);
    let flag = " Amend ";
    let fw = inner.width.saturating_sub(flag.len() as u16 + 1);
    let cx = field(buf, (inner.x, inner.y, fw), " Nachricht: ", v.message, style, focus(theme, true));
    let fs = if v.amend { Style::default().bg(theme.selection).fg(theme.fg) } else { style.fg(theme.gutter_fg) };
    buf.set_stringn(inner.right() - flag.len() as u16, inner.y, flag, flag.len(), fs);
    let body = Rect::new(inner.x, inner.y + 2, inner.width, inner.height - 3);
    let list_w = (body.width / 3).max(16).min(body.width);
    let first = v.selected.saturating_sub((body.height as usize).saturating_sub(1));
    for (row, (i, f)) in v.rows.iter().enumerate().skip(first).take(body.height as usize).enumerate() {
        let y = body.y + row as u16;
        let sel = i == v.selected;
        let bg = if sel { theme.selection } else { theme.dialog_bg };
        if sel {
            shapes::record(Shape::Pick { area: Rect::new(body.x, y, list_w, 1), base: theme.dialog_bg, fill: bg });
        }
        let text = format!(" [{}] {} {}", if f.on { 'x' } else { ' ' }, f.state, f.path);
        let w = list_w as usize;
        // On the selection the Git color would vanish in the blue.
        let fg = if sel { theme.fg } else { f.color };
        buf.set_stringn(body.x, y, format!("{text:<w$}"), w, Style::default().bg(bg).fg(fg));
    }
    if v.rows.is_empty() {
        buf.set_stringn(body.x, body.y, " Keine Änderungen", list_w as usize, style.fg(theme.gutter_fg));
    }
    let dx = body.x + list_w + 1;
    let diff = Rect::new(dx, body.y, body.right().saturating_sub(dx), body.height);
    match v.note {
        Some(n) => {
            buf.set_stringn(diff.x, diff.y, n, diff.width as usize, style.fg(theme.gutter_fg));
        }
        None => draw_diff(buf, diff, v.diff, first_change(v.diff), theme),
    }
    buf.set_stringn(inner.x, inner.bottom() - 1, COMMIT_HELP, inner.width as usize, style.fg(theme.gutter_fg));
    (cx, inner.y)
}

pub struct DiffView<'a> {
    pub title: &'a str,
    pub diff: &'a [DiffLine],
    /// First diff line shown.
    pub top: usize,
}

pub const DIFF_HELP: &str = " ↑/↓ PgUp/PgDn blättern · F7/Shift+F7 nächste/vorige Änderung · Esc zurück";

/// Rows of the diff area for a frame of `area` (paging).
pub fn diff_rows(area: Rect) -> usize {
    area.height.saturating_sub(3) as usize
}

/// Width from which a diff shows old and new side by side.
pub const SIDE_BY_SIDE: u16 = 120;

/// Rows side by side as diff indices (old, new): equal lines on both sides, and in a changed
/// block the n-th deleted line beside the n-th inserted one.
pub fn side_rows(diff: &[DiffLine]) -> Vec<(Option<usize>, Option<usize>)> {
    let mut rows = Vec::new();
    let mut i = 0;
    while i < diff.len() {
        if diff[i].tag == Tag::Equal {
            rows.push((Some(i), Some(i)));
            i += 1;
            continue;
        }
        let end = (i..diff.len()).find(|&j| diff[j].tag == Tag::Equal).unwrap_or(diff.len());
        let dels: Vec<usize> = (i..end).filter(|&j| diff[j].tag == Tag::Delete).collect();
        let ins: Vec<usize> = (i..end).filter(|&j| diff[j].tag == Tag::Insert).collect();
        for k in 0..dels.len().max(ins.len()) {
            rows.push((dels.get(k).copied(), ins.get(k).copied()));
        }
        i = end;
    }
    rows
}

/// A diff over the whole `area` is drawn side by side.
pub fn side_by_side(area: Rect) -> bool {
    area.width.saturating_sub(2) >= SIDE_BY_SIDE
}

/// First diff line of a side-by-side row (every row has at least one side).
fn row_start((a, b): (Option<usize>, Option<usize>)) -> usize {
    a.min(b).or(a).or(b).unwrap_or(0)
}

/// First diff line of each side-by-side row.
fn row_starts(diff: &[DiffLine]) -> Vec<usize> {
    side_rows(diff).into_iter().map(row_start).collect()
}

/// `top` moved by `delta` side-by-side rows (from the row that contains it).
pub fn side_step(diff: &[DiffLine], top: usize, delta: isize) -> usize {
    let starts = row_starts(diff);
    let Some(last) = starts.len().checked_sub(1) else { return 0 };
    let here = starts.iter().rposition(|&s| s <= top).unwrap_or(0);
    starts[here.saturating_add_signed(delta).min(last)]
}

/// The diff in full screen with old and new line numbers; side by side when wide enough.
pub fn render_diff(buf: &mut Buffer, area: Rect, v: &DiffView, theme: &Theme) {
    let inner = draw_box(buf, area, v.title, theme);
    if inner.height < 2 || inner.width < 12 {
        return;
    }
    let style = dialog(theme);
    if inner.width >= SIDE_BY_SIDE {
        render_side(buf, inner, v, theme);
        buf.set_stringn(inner.x, inner.bottom() - 1, DIFF_HELP, inner.width as usize, style.fg(theme.gutter_fg));
        return;
    }
    let (mut old, mut new) = (0, 0);
    for l in v.diff.iter().take(v.top) {
        old += usize::from(l.tag != Tag::Insert);
        new += usize::from(l.tag != Tag::Delete);
    }
    let digits = v.diff.len().max(1).to_string().len();
    let nw = (2 * digits + 2) as u16;
    let rows = (inner.height - 1) as usize;
    for (row, l) in v.diff.iter().skip(v.top).take(rows).enumerate() {
        let y = inner.y + row as u16;
        let (a, b) = match l.tag {
            Tag::Equal => (Some(old + 1), Some(new + 1)),
            Tag::Delete => (Some(old + 1), None),
            Tag::Insert => (None, Some(new + 1)),
        };
        old += usize::from(l.tag != Tag::Insert);
        new += usize::from(l.tag != Tag::Delete);
        let num = |n: Option<usize>| n.map_or(String::new(), |n| n.to_string());
        let nums = format!("{:>digits$} {:>digits$} ", num(a), num(b));
        buf.set_stringn(inner.x, y, nums, nw as usize, style.fg(theme.gutter_fg));
        let text = Rect::new(inner.x + nw, y, inner.width.saturating_sub(nw), 1);
        draw_diff(buf, text, std::slice::from_ref(l), 0, theme);
    }
    buf.set_stringn(inner.x, inner.bottom() - 1, DIFF_HELP, inner.width as usize, style.fg(theme.gutter_fg));
}

fn render_side(buf: &mut Buffer, inner: Rect, v: &DiffView, theme: &Theme) {
    let style = dialog(theme);
    // Line numbers on each side.
    let (mut old, mut new) = (Vec::with_capacity(v.diff.len()), Vec::with_capacity(v.diff.len()));
    let (mut o, mut n) = (0, 0);
    for l in v.diff {
        o += usize::from(l.tag != Tag::Insert);
        n += usize::from(l.tag != Tag::Delete);
        old.push(o);
        new.push(n);
    }
    let digits = o.max(n).max(1).to_string().len();
    let half = (inner.width - 1) / 2;
    let rows = (inner.height - 1) as usize;
    // From the row that contains `top`.
    let all = side_rows(v.diff);
    let first = all.iter().rposition(|&r| row_start(r) <= v.top).unwrap_or(0);
    for (row, &(a, b)) in all.iter().skip(first).take(rows).enumerate() {
        let y = inner.y + row as u16;
        for (side, i, nums) in [(0, a, &old), (1, b, &new)] {
            let x = inner.x + side * (half + 1);
            let w = if side == 0 { half } else { inner.width - half - 1 };
            let Some(i) = i else { continue };
            buf.set_stringn(x, y, format!("{:>digits$} ", nums[i]), w as usize, style.fg(theme.gutter_fg));
            let nw = (digits + 1) as u16;
            let text = Rect::new(x + nw, y, w.saturating_sub(nw), 1);
            draw_diff(buf, text, std::slice::from_ref(&v.diff[i]), 0, theme);
        }
        buf.set_string(inner.x + half, y, "│", style.fg(theme.gutter_fg));
    }
}

/// First line of the next (`forward`) or previous change block from `top`.
pub fn next_change(diff: &[DiffLine], top: usize, forward: bool) -> Option<usize> {
    let mut starts =
        (0..diff.len()).filter(|&i| diff[i].tag != Tag::Equal && (i == 0 || diff[i - 1].tag == Tag::Equal));
    if forward { starts.find(|&i| i > top) } else { starts.rfind(|&i| i < top) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::buffer_lines;
    use myde_core::diff::diff_lines;

    #[test]
    fn commit_dialog_lists_files_message_and_diff() {
        let area = Rect::new(0, 0, 100, 20);
        let mut buf = Buffer::empty(area);
        let t = Theme::darcula();
        let rows = [
            CommitRow { on: true, state: 'M', path: "src/a.c", color: t.vcs_modified },
            CommitRow { on: false, state: '?', path: "neu.c", color: t.vcs_untracked },
        ];
        let msg = TextField::new("Fix");
        let diff = diff_lines("int a;\nint b;", "int a;\nint c;");
        let v = CommitView {
            title: "Commit – main",
            rows: &rows,
            selected: 0,
            message: &msg,
            amend: true,
            diff: &diff,
            note: None,
        };
        let cur = render_commit(&mut buf, area, &v, &t);
        let text = buffer_lines(&buf).join("\n");
        assert!(text.contains("Commit – main"), "{text}");
        assert!(text.contains("Nachricht: Fix"), "{text}");
        assert!(text.contains("[x] M src/a.c"), "{text}");
        assert!(text.contains("[ ] ? neu.c"), "{text}");
        assert!(text.contains("- int b;") && text.contains("+ int c;"), "{text}");
        assert!(text.contains("Ctrl+Alt+K"));
        let l = buffer_lines(&buf);
        let y = l.iter().position(|r| r.contains("Nachricht: Fix")).unwrap();
        assert_eq!(cur.1 as usize, y);
        let x = l[y].chars().position(|c| c == 'F').unwrap() as u16;
        assert_eq!(cur.0, x + 3, "after the text");
        let sy = l.iter().position(|r| r.contains("src/a.c")).unwrap() as u16;
        let sx = l[sy as usize].chars().position(|c| c == 's').unwrap() as u16;
        assert_eq!(buf[(sx, sy)].fg, t.fg, "readable on the selection");
        let ny = l.iter().position(|r| r.contains("neu.c")).unwrap() as u16;
        let nx = l[ny as usize].chars().position(|c| c == 'n').unwrap() as u16;
        assert_eq!(buf[(nx, ny)].fg, t.vcs_untracked);
    }

    #[test]
    fn dialogs_survive_tiny_areas() {
        let msg = TextField::new("");
        let v = CommitView { title: "C", rows: &[], selected: 0, message: &msg, amend: false, diff: &[], note: None };
        let d = DiffView { title: "D", diff: &[], top: 0 };
        for (w, h) in [(3, 2), (20, 5), (100, 30)] {
            let area = Rect::new(0, 0, w, h);
            let mut buf = Buffer::empty(area);
            render_commit(&mut buf, area, &v, &Theme::darcula());
            render_diff(&mut buf, area, &d, &Theme::darcula());
        }
    }

    #[test]
    fn full_diff_shows_both_line_numbers() {
        let diff = diff_lines("a\nb\nc", "a\nB\nc");
        let area = Rect::new(0, 0, 40, 8);
        let mut buf = Buffer::empty(area);
        render_diff(&mut buf, area, &DiffView { title: "Diff", diff: &diff, top: 0 }, &Theme::darcula());
        let l = buffer_lines(&buf);
        assert!(l[1].contains("1 1   a"), "{l:#?}");
        assert!(l[2].contains("│2   - b"), "{l:#?}");
        assert!(l[3].contains("│  2 + B"), "{l:#?}");
        assert!(l[4].contains("3 3   c"), "{l:#?}");
        let mut buf = Buffer::empty(area);
        render_diff(&mut buf, area, &DiffView { title: "Diff", diff: &diff, top: 3 }, &Theme::darcula());
        assert!(buffer_lines(&buf)[1].contains("3 3   c"), "numbers count the lines above the top");
    }

    #[test]
    fn wide_diffs_stand_side_by_side() {
        // a, -b, -x, +B, c, +n
        let diff = diff_lines("a\nb\nx\nc", "a\nB\nc\nn");
        assert_eq!(
            side_rows(&diff),
            [(Some(0), Some(0)), (Some(1), Some(3)), (Some(2), None), (Some(4), Some(4)), (None, Some(5))]
        );
        let area = Rect::new(0, 0, 130, 10);
        let mut buf = Buffer::empty(area);
        render_diff(&mut buf, area, &DiffView { title: "Diff", diff: &diff, top: 0 }, &Theme::darcula());
        let l = buffer_lines(&buf);
        let words = |s: &str| s.replace('│', " │ ").split_whitespace().collect::<Vec<_>>().join(" ");
        let row = |i: usize| words(&l[i]);
        assert!(row(1).contains("1 a │ 1 a"), "{l:#?}");
        assert!(row(2).contains("2 - b │ 2 + B"), "{l:#?}");
        assert!(row(3).contains("3 - x │"), "{l:#?}");
        assert!(row(4).contains("4 c │ 3 c"), "{l:#?}");
        assert!(row(5).contains("│ 4 + n"), "{l:#?}");
        // The top line of the diff is the first row shown.
        let mut buf = Buffer::empty(area);
        render_diff(&mut buf, area, &DiffView { title: "Diff", diff: &diff, top: 4 }, &Theme::darcula());
        assert!(words(&buffer_lines(&buf)[1]).contains("4 c │ 3 c"));
    }

    #[test]
    fn side_by_side_scrolls_row_by_row() {
        // Rows (0,0) (1,3) (2,-) (4,4) (-,5): starts 0 1 2 4 5.
        let diff = diff_lines("a\nb\nx\nc", "a\nB\nc\nn");
        let downs: Vec<usize> = (0..5)
            .scan(0, |top, _| {
                *top = side_step(&diff, *top, 1);
                Some(*top)
            })
            .collect();
        assert_eq!(downs, [1, 2, 4, 5, 5]);
        assert_eq!(side_step(&diff, 4, -1), 2);
        assert_eq!(side_step(&diff, 3, -1), 1, "from inside a row");
        assert_eq!(side_step(&diff, 0, 10), 5);
        // A top inside a row shows that row.
        let area = Rect::new(0, 0, 130, 10);
        let mut buf = Buffer::empty(area);
        render_diff(&mut buf, area, &DiffView { title: "Diff", diff: &diff, top: 3 }, &Theme::darcula());
        assert!(buffer_lines(&buf)[1].contains("3 - x"), "{:#?}", buffer_lines(&buf));
        assert!(side_by_side(Rect::new(0, 0, 122, 5)) && !side_by_side(Rect::new(0, 0, 121, 5)));
    }

    #[test]
    fn change_blocks_are_found_in_both_directions() {
        let diff = diff_lines("a\nb\nc\nd\ne", "a\nB\nc\nd\nE");
        // a, -b, +B, c, d, -e, +E
        assert_eq!(next_change(&diff, 0, true), Some(1));
        assert_eq!(next_change(&diff, 1, true), Some(5));
        assert_eq!(next_change(&diff, 5, true), None);
        assert_eq!(next_change(&diff, 5, false), Some(1));
        assert_eq!(next_change(&diff, 1, false), None);
    }
}
