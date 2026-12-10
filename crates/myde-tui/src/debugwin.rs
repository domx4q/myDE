//! Debug window (Spec 11.4): call stack on the left, the variables of the chosen frame as a tree
//! on the right, a header with the state and the keys.

use crate::theme::Theme;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};

/// Which list has the selection keys.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Pane {
    #[default]
    Frames,
    Vars,
}

pub struct VarRow<'a> {
    pub depth: usize,
    pub name: &'a str,
    pub value: &'a str,
    pub expandable: bool,
    pub expanded: bool,
}

pub struct DebugWin<'a> {
    pub title: &'a str,
    /// Function and place per frame, innermost first.
    pub frames: &'a [String],
    pub frame: usize,
    pub vars: &'a [VarRow<'a>],
    pub var: usize,
    pub pane: Pane,
    pub focused: bool,
}

/// Width of the call stack column.
pub fn frames_width(area: Rect) -> u16 {
    (area.width / 3).clamp(10.min(area.width), 40)
}

/// First visible row so that `selected` shows in `body` rows.
pub fn first(selected: usize, body: usize) -> usize {
    selected.saturating_sub(body.saturating_sub(1))
}

pub fn render_debug(buf: &mut Buffer, area: Rect, w: &DebugWin, theme: &Theme) {
    let base = Style::default().bg(theme.bg).fg(theme.fg);
    buf.set_style(area, base);
    if area.height == 0 || area.width == 0 {
        return;
    }
    let width = area.width as usize;
    let hs = if w.focused { base.bg(theme.tab_active_bg).add_modifier(Modifier::BOLD) } else { base.bg(theme.tab_bg) };
    buf.set_stringn(area.x, area.y, format!("{:<width$}", w.title), width, hs);
    let body = (area.height - 1) as usize;
    if body == 0 {
        return;
    }
    let fw = frames_width(area);
    let sel = |on: bool, mine: bool| match (on, w.focused && mine) {
        (true, true) => theme.selection,
        (true, false) => theme.current_line,
        _ => theme.bg,
    };
    let start = first(w.frame, body);
    for (row, (i, f)) in w.frames.iter().enumerate().skip(start).take(body).enumerate() {
        let y = area.y + 1 + row as u16;
        let s = base.bg(sel(i == w.frame, w.pane == Pane::Frames));
        buf.set_stringn(area.x, y, format!(" {f:<0$}", fw as usize), fw as usize, s);
    }
    if fw + 1 >= area.width {
        return;
    }
    for y in area.y + 1..area.bottom() {
        buf.set_string(area.x + fw, y, "│", base.fg(theme.dialog_border));
    }
    let vx = area.x + fw + 1;
    let vw = (area.right() - vx) as usize;
    if w.vars.is_empty() {
        let hint = if w.frames.is_empty() { " Programm läuft" } else { " Keine Variablen" };
        buf.set_stringn(vx, area.y + 1, hint, vw, base.fg(theme.gutter_fg));
        return;
    }
    let start = first(w.var, body);
    for (row, (i, v)) in w.vars.iter().enumerate().skip(start).take(body).enumerate() {
        let y = area.y + 1 + row as u16;
        let s = base.bg(sel(i == w.var, w.pane == Pane::Vars));
        buf.set_stringn(vx, y, " ".repeat(vw), vw, s);
        let marker = match (v.expandable, v.expanded) {
            (true, true) => "▾ ",
            (true, false) => "▸ ",
            _ => "  ",
        };
        let indent = " ".repeat(1 + 2 * v.depth);
        let head = format!("{indent}{marker}");
        let hw = head.chars().count();
        buf.set_stringn(vx, y, &head, vw, s.fg(theme.gutter_fg));
        let name_w = v.name.chars().count();
        buf.set_stringn(vx + hw as u16, y, v.name, vw.saturating_sub(hw), s.fg(theme.keyword));
        if !v.value.is_empty() {
            let at = hw + name_w;
            let text = format!(" = {}", v.value);
            buf.set_stringn(vx + at.min(vw) as u16, y, text, vw.saturating_sub(at), s);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::buffer_lines;

    fn win<'a>(frames: &'a [String], vars: &'a [VarRow<'a>], pane: Pane) -> DebugWin<'a> {
        DebugWin { title: " Debug", frames, frame: 0, vars, var: 1, pane, focused: true }
    }

    #[test]
    fn stack_left_variables_as_a_tree_right() {
        let frames = vec!["add  p.c:3".to_string(), "main  p.c:11".to_string()];
        let vars = [
            VarRow { depth: 0, name: "Locals", value: "", expandable: true, expanded: true },
            VarRow { depth: 1, name: "p", value: "{…}", expandable: true, expanded: false },
            VarRow { depth: 1, name: "n", value: "40", expandable: false, expanded: false },
        ];
        let area = Rect::new(0, 0, 60, 5);
        let mut buf = Buffer::empty(area);
        let t = Theme::darcula();
        render_debug(&mut buf, area, &win(&frames, &vars, Pane::Vars), &t);
        let l = buffer_lines(&buf);
        assert!(l[0].starts_with(" Debug"));
        assert!(l[1].starts_with(" add  p.c:3"), "{l:#?}");
        assert!(l[1].contains("│ ▾ Locals"), "{l:#?}");
        assert!(l[2].contains("│   ▸ p = {…}"), "{l:#?}");
        assert!(l[3].contains("│     n = 40"), "{l:#?}");
        let fw = frames_width(area);
        assert_eq!(buf[(fw + 3, 2)].bg, t.selection, "selected variable, its pane has the keys");
        assert_eq!(buf[(1, 1)].bg, t.current_line, "selected frame, other pane");
    }

    #[test]
    fn while_running_there_is_nothing_to_show() {
        let area = Rect::new(0, 0, 50, 3);
        let mut buf = Buffer::empty(area);
        render_debug(&mut buf, area, &win(&[], &[], Pane::Frames), &Theme::darcula());
        assert!(buffer_lines(&buf)[1].contains("Programm läuft"));
        let tiny = Rect::new(0, 0, 3, 1);
        render_debug(&mut Buffer::empty(tiny), tiny, &win(&[], &[], Pane::Frames), &Theme::darcula());
    }
}
