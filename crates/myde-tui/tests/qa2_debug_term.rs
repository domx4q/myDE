//! QA round 2 (area debug-term): windows the debugger uses.

use myde_tui::overlays::render_message;
use myde_tui::theme::Theme;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

/// The message as drawn: its rows joined, without frame and padding.
fn shown(text: &str, width: u16) -> String {
    let area = Rect::new(0, 0, width, 12);
    let mut buf = Buffer::empty(area);
    render_message(&mut buf, area, "T", text, &Theme::darcula());
    let mut out = String::new();
    for y in 0..area.height {
        let row: String = (0..area.width).map(|x| buf[(x, y)].symbol()).collect();
        if let Some(inner) = row.trim().strip_prefix('│').and_then(|r| r.strip_suffix('│')) {
            out += inner.trim();
        }
    }
    out.replace(' ', "")
}

#[test]
fn a_long_message_wraps_instead_of_losing_its_end() {
    // Alt+F8 on an array: one line, longer than the window.
    let list: Vec<String> = (0..60).map(|i| i.to_string()).collect();
    let text = format!("f = {{{}, … weitere 440}}", list.join(", "));
    assert_eq!(shown(&text, 60), text.replace(' ', ""));
    // Wide characters take two cells.
    let wide = "你好".repeat(30);
    assert_eq!(shown(&wide, 41), wide);
    assert_eq!(shown("kurz", 60), "kurz");
}
