//! Colors for terminals that misread some color sequences. An unknown `58;2;255;107;104` (colored
//! underline) or `38;2;…` is not skipped there: its numbers are taken as codes of their own, and
//! 107/104 are bright backgrounds.

use ratatui::buffer::Buffer;
use ratatui::style::Color;

/// What the terminal understands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TermColors {
    /// `38;2`/`48;2`; else the 256-color palette.
    pub rgb: bool,
    /// `58;2`; else the marked text itself takes the color.
    pub underline: bool,
}

impl TermColors {
    /// `modern`: the terminal speaks the kitty keyboard protocol (all of those know both).
    pub fn detect(modern: bool, env: impl Fn(&str) -> Option<String>) -> Self {
        let has = |name: &str| env(name).is_some_and(|v| !v.is_empty());
        let term = env("TERM").unwrap_or_default();
        if modern {
            return Self { rgb: true, underline: true };
        }
        // GNU screen. tmux may use the same TERM but reads both sequences itself; with both
        // variables set nobody knows which one is the inner one.
        if term.starts_with("screen") && (has("STY") || !has("TMUX")) {
            return Self { rgb: false, underline: false };
        }
        // XTERM_VERSION and TERM first: an xterm started from GNOME Terminal inherits VTE_VERSION.
        let underline = term.starts_with("tmux")
            || has("TMUX")
            || (!has("XTERM_VERSION")
                && !term.starts_with("rxvt")
                && term != "linux"
                && (has("VTE_VERSION") || has("KONSOLE_VERSION")));
        Self { rgb: true, underline }
    }

    /// Rewrites the finished frame to what the terminal understands.
    pub fn adapt(self, buf: &mut Buffer) {
        if self.rgb && self.underline {
            return;
        }
        for cell in &mut buf.content {
            if !self.underline && cell.underline_color != Color::Reset {
                cell.fg = cell.underline_color;
                cell.underline_color = Color::Reset;
            }
            if !self.rgb {
                cell.fg = indexed(cell.fg);
                cell.bg = indexed(cell.bg);
            }
        }
    }
}

/// The nearest color of the 256-color palette (6×6×6 cube or gray ramp).
fn indexed(c: Color) -> Color {
    let Color::Rgb(r, g, b) = c else { return c };
    const STEPS: [u8; 6] = [0, 95, 135, 175, 215, 255];
    let step = |v: u8| (0..6).min_by_key(|&i| STEPS[i].abs_diff(v)).unwrap_or(0);
    let dist = |x: [u8; 3]| -> u32 { x.iter().zip([r, g, b]).map(|(a, b)| u32::from(a.abs_diff(b)).pow(2)).sum() };
    let (ri, gi, bi) = (step(r), step(g), step(b));
    let mean = (u16::from(r) + u16::from(g) + u16::from(b)) / 3;
    // Halfway goes to the darker gray: the editor background stays apart from the caret row.
    let gray = (mean.saturating_sub(4) / 10).min(23) as u8;
    let level = 8 + 10 * gray;
    if dist([level; 3]) < dist([STEPS[ri], STEPS[gi], STEPS[bi]]) {
        Color::Indexed(232 + gray)
    } else {
        Color::Indexed((16 + 36 * ri + 6 * gi + bi) as u8)
    }
}

#[cfg(test)]
mod qa2_tests {
    use super::*;
    use crate::theme::Theme;
    use ratatui::backend::{Backend, CrosstermBackend};
    use ratatui::layout::Rect;
    use ratatui::style::{Modifier, Style};

    fn detect(vars: &[(&str, &str)]) -> TermColors {
        TermColors::detect(false, |n| vars.iter().find(|(k, _)| *k == n).map(|(_, v)| v.to_string()))
    }

    /// The bytes an error mark on the editor background sends to the terminal.
    fn sent(c: TermColors) -> String {
        let t = Theme::darcula();
        let mut buf = Buffer::empty(Rect::new(0, 0, 3, 1));
        let style = Style::default().fg(t.fg).bg(t.bg).add_modifier(Modifier::UNDERLINED).underline_color(t.error);
        buf.set_string(0, 0, "y", style);
        c.adapt(&mut buf);
        let mut out = Vec::new();
        CrosstermBackend::new(&mut out).draw([(0, 0, &buf[(0, 0)])].into_iter()).unwrap();
        String::from_utf8(out).unwrap()
    }

    /// xterm and urxvt showed every error as a bright blue block, GNU screen a yellow editor.
    #[test]
    fn no_terminal_gets_a_color_sequence_it_misreads() {
        for vars in [
            &[("TERM", "xterm"), ("XTERM_VERSION", "XTerm(398)")][..],
            &[("TERM", "xterm-256color"), ("XTERM_VERSION", "XTerm(398)"), ("VTE_VERSION", "8001")],
            &[("TERM", "rxvt-unicode-256color"), ("VTE_VERSION", "8001")],
            &[("TERM", "linux")],
        ] {
            let s = sent(detect(vars));
            assert!(!s.contains("58;2"), "{vars:?}: {s:?}");
            assert!(s.contains("38;2;255;107;104"), "the error stays red, {vars:?}: {s:?}");
        }
        for vars in [
            &[("TERM", "screen"), ("STY", "1.pts"), ("COLORTERM", "truecolor")][..],
            &[("TERM", "screen.xterm-256color"), ("STY", "1.pts"), ("TMUX", "/tmp/t")],
            &[("TERM", "screen-256color")],
        ] {
            let s = sent(detect(vars));
            assert!(!s.contains("8;2;"), "{vars:?}: {s:?}");
            assert!(s.contains("38;5;203") && s.contains("48;5;235"), "{vars:?}: {s:?}");
        }
    }

    #[test]
    fn capable_terminals_keep_the_colored_underline() {
        assert!(sent(TermColors::detect(true, |_| None)).contains("58;2;255;107;104"));
        for vars in [
            &[("TERM", "xterm-256color"), ("VTE_VERSION", "8001")][..],
            &[("TERM", "xterm-256color"), ("KONSOLE_VERSION", "250402")],
            &[("TERM", "tmux-256color"), ("TMUX", "/tmp/t"), ("XTERM_VERSION", "XTerm(398)")],
            &[("TERM", "screen"), ("TMUX", "/tmp/t")],
        ] {
            assert!(sent(detect(vars)).contains("58;2;255;107;104"), "{vars:?}");
        }
    }

    #[test]
    fn the_nearest_palette_color() {
        for (rgb, i) in [((0, 0, 0), 16), ((255, 255, 255), 231), ((43, 43, 43), 235), ((255, 0, 0), 196)] {
            assert_eq!(indexed(Color::Rgb(rgb.0, rgb.1, rgb.2)), Color::Indexed(i), "{rgb:?}");
        }
        assert_eq!(indexed(Color::Reset), Color::Reset);
        let t = Theme::darcula();
        assert_ne!(indexed(t.bg), indexed(t.current_line), "caret row");
        assert_ne!(indexed(t.bg), indexed(t.selection), "selection");
    }
}
