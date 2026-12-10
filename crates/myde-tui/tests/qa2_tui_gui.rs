//! QA round 2: status bar and dialogs in small terminals.

use myde_tui::chrome::{self, StatusInfo};
use myde_tui::overlays;
use myde_tui::theme::Theme;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

fn status(width: u16, branch: Option<&str>, lsp: Option<&str>, message: Option<&str>) -> String {
    let area = Rect::new(0, 0, width, 1);
    let mut buf = Buffer::empty(area);
    let info = StatusInfo {
        message,
        error: false,
        position: Some((12, 34)),
        line_ending: "LF",
        encoding: "UTF-8",
        read_only: false,
        lsp,
        branch,
        mode: None,
        clock: Some(("11:18", false)),
    };
    chrome::render_status(&mut buf, area, &info, &Theme::darcula());
    myde_tui::buffer_lines(&buf).remove(0)
}

const BRANCH: &str = "feature/ein-langer-zweigname";

/// Branch and server label took the whole bar: at 45 columns no message was visible at all.
#[test]
fn a_message_wins_over_the_labels() {
    for width in [45, 60, 80] {
        let l = status(width, Some(BRANCH), Some("clangd"), Some("Alle Dateien gespeichert"));
        assert!(l.contains("Alle Dateien gespeichert"), "{width}: {l:?}");
        assert!(l.contains("12:34"), "{width}: {l:?}");
    }
    // Without a message, or with one that fits, the labels stay.
    assert!(status(80, Some("main"), Some("clangd"), None).contains("Git: main  clangd  12:34"));
    assert!(status(80, Some("main"), Some("clangd"), Some("Gespeichert")).contains("Git: main  clangd  12:34"));
}

/// At 40 columns the bar was empty with a long branch, even the position was gone.
#[test]
fn a_narrow_bar_is_never_empty() {
    for width in [20, 30, 40] {
        let l = status(width, Some(BRANCH), Some("clangd"), None);
        assert!(l.contains("12:34"), "{width}: {l:?}");
        let l = status(width, Some(BRANCH), Some("clangd"), Some("Fehler: Platte voll"));
        assert!(l.contains("Fehler"), "{width}: {l:?}");
    }
}

/// Long lines were cut at the border, so the question of the dialog was not readable.
#[test]
fn a_message_dialog_wraps_long_lines() {
    let text = "/home/u/projekt/main.c\nwurde außerhalb von myDE gelöscht oder verschoben; hier gibt es \
                ungespeicherte Änderungen.\n\n[K] Datei neu anlegen\n[Esc] Später entscheiden";
    for (w, h) in [(80, 24), (40, 14)] {
        let area = Rect::new(0, 0, w, h);
        let mut buf = Buffer::empty(area);
        overlays::render_message(&mut buf, area, "Datei extern geändert", text, &Theme::darcula());
        let all = myde_tui::buffer_lines(&buf).join("\n");
        for word in ["main.c", "verschoben;", "ungespeicherte", "Änderungen.", "[K] Datei", "[Esc] Später"] {
            assert!(all.contains(word), "{w}x{h} {word}:\n{all}");
        }
    }
    // A path without spaces breaks anywhere instead of being cut.
    let area = Rect::new(0, 0, 30, 10);
    let mut buf = Buffer::empty(area);
    overlays::render_message(&mut buf, area, "T", &format!("/{}/ende.c", "a".repeat(40)), &Theme::darcula());
    assert!(myde_tui::buffer_lines(&buf).join("\n").contains("ende.c"));
}

/// Popups over underlined, bold and wide text: nothing of it shows through, and a wide char half
/// under the left border does not swallow the border.
#[test]
fn nothing_shows_through_a_popup() {
    use myde_tui::popups::{self, LookupRow};
    use ratatui::style::{Modifier, Style};
    let t = Theme::darcula();
    let below = Style::default()
        .add_modifier(Modifier::UNDERLINED | Modifier::BOLD | Modifier::ITALIC)
        .underline_color(t.error);
    let area = Rect::new(0, 0, 41, 12);
    type Draw<'a> = &'a dyn Fn(&mut Buffer);
    let rows = [LookupRow { kind: 'f', label: "printf", detail: "int" }];
    let draws: [(&str, Draw); 3] = [
        ("message", &|b| overlays::render_message(b, area, "Titel", "Text", &t)),
        ("lookup", &|b| {
            popups::render_lookup(b, area, (5, 2), &rows, 0, &t);
        }),
        ("signature", &|b| popups::render_signature(b, area, (5, 5), "int f(int a)", None, &t)),
    ];
    for (name, draw) in draws {
        for shift in [0, 1] {
            let mut buf = Buffer::empty(area);
            for y in 0..area.height {
                buf.set_string(shift, y, "日".repeat(20), below);
            }
            let before = buf.clone();
            draw(&mut buf);
            let mut covered = 0;
            for y in 0..area.height {
                for x in 0..area.width {
                    let cell = &buf[(x, y)];
                    if cell.bg == before[(x, y)].bg {
                        continue;
                    }
                    covered += 1;
                    assert!(!cell.modifier.contains(Modifier::UNDERLINED), "{name} {x},{y}");
                    assert!(!cell.modifier.contains(Modifier::ITALIC), "{name} {x},{y}");
                    assert_eq!(cell.underline_color, ratatui::style::Color::Reset, "{name} {x},{y}");
                    if x > 0 && buf[(x - 1, y)].bg == before[(x - 1, y)].bg {
                        assert_ne!(buf[(x - 1, y)].symbol(), "日", "{name} {x},{y}: covers the popup's first cell");
                    }
                }
            }
            assert!(covered > 0, "{name}");
        }
    }
}
