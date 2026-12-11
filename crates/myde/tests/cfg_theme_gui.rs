//! `[theme]` colors and `[gui]` font/size of config.toml.

use myde::app::{App, Options};
use myde::config::{Config, GuiConfig};
use myde_core::edit;
use myde_tui::theme::{FIELDS, Theme};
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers as M};
use ratatui::style::Color;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-cfg-theme-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(d.join("config")).unwrap();
    d
}

/// A project with `main.c`; `config`: content of config.toml (`None`: no file).
fn app(d: &Path, config: Option<&str>, file: &Path) -> App {
    if let Some(c) = config {
        fs::write(d.join("config/config.toml"), c).unwrap();
    }
    // The caret line has its own background: `return` stands below it.
    fs::write(d.join("main.c"), "// a\nint main(void) { return 0; }\n").unwrap();
    App::new(Options {
        files: vec![file.to_path_buf()],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    })
}

fn problems(d: &Path, config: &str) -> String {
    fs::write(d.join("config/config.toml"), config).unwrap();
    match Config::read(&d.join("config")) {
        Ok((_, p)) => p.unwrap_or_default(),
        Err(e) => e,
    }
}

fn same(a: &Theme, b: &Theme) -> bool {
    format!("{a:?}") == format!("{b:?}")
}

/// Foreground and background of the first cell showing `text`.
fn cell_colors(a: &mut App, text: &str) -> (Color, Color) {
    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(100, 30)).unwrap();
    term.draw(|f| a.render(f)).unwrap();
    let buf = term.backend().buffer().clone();
    for y in 0..buf.area.height {
        let row: Vec<String> = (0..buf.area.width).map(|x| buf[(x, y)].symbol().to_string()).collect();
        if let Some(x) = row.concat().find(text) {
            let x = row.concat()[..x].chars().count() as u16;
            return (buf[(x, y)].fg, buf[(x, y)].bg);
        }
    }
    panic!("{text} not on screen");
}

#[test]
fn without_theme_section_the_colors_stay_darcula() {
    let d = tmp("default");
    let a = app(&d, None, &d.join("main.c"));
    assert!(same(&a.theme, &Theme::darcula()));
    let b = app(&d, Some("[editor]\ntab_width = 4\n"), &d.join("main.c"));
    assert!(same(&b.theme, &Theme::darcula()));
    assert_eq!(b.status(), None);
}

#[test]
fn theme_colors_reach_the_screen() {
    let d = tmp("apply");
    let mut a = app(&d, Some("[theme]\nkeyword = \"#123456\"\nbg = \"#000\"\nFG = \"x\"\n"), &d.join("main.c"));
    assert_eq!(a.theme.keyword, Color::Rgb(0x12, 0x34, 0x56));
    assert_eq!(a.theme.bg, Color::Rgb(0, 0, 0));
    let (fg, bg) = cell_colors(&mut a, "return");
    assert_eq!(fg, Color::Rgb(0x12, 0x34, 0x56), "keyword color");
    assert_eq!(bg, Color::Rgb(0, 0, 0), "editor background");
    let status = a.status().unwrap_or_default().to_string();
    assert!(status.contains("[theme] FG"), "names are exact: {status}");
}

#[test]
fn wrong_names_and_colors_are_reported_and_keep_the_builtin_color() {
    let d = tmp("wrong");
    let text = "[theme]\nkeywrod = \"#123456\"\nfg = \"pink\"\nbg = 5\nstring = \"#12345\"\n\
                error = \"\"\ncomment = \"#ZZZZZZ\"\n\"ä\" = \"#000000\"\nnumber = \"darkgray\"\n";
    let p = problems(&d, text);
    for part in ["[theme] keywrod", "„pink“", "[theme] bg", "„#12345“", "[theme] error", "„#ZZZZZZ“", "[theme] ä"]
    {
        assert!(p.contains(part), "{part} in {p}");
    }
    assert!(!p.contains("number"), "terminal color names are fine: {p}");
    // `bg = 5` is no text: the whole file is unusable, like any type mistake in config.toml.
    let text = text.replace("bg = 5\n", "");
    let a = app(&d, Some(&text), &d.join("main.c"));
    let t = Theme::darcula();
    assert_eq!((a.theme.fg, a.theme.string, a.theme.error, a.theme.comment), (t.fg, t.string, t.error, t.comment));
    assert_eq!(a.theme.number, Color::DarkGray);
    assert!(a.status().unwrap_or_default().contains("keywrod"), "{:?}", a.status());
}

#[test]
fn odd_theme_input_never_panics() {
    let d = tmp("odd");
    let long = format!("#{}", "f".repeat(100_000));
    for text in [
        "[theme]\n".to_string(),
        "[theme.keyword]\ncolor = \"#fff\"\n".to_string(),
        format!("[theme]\nkeyword = \"{long}\"\n"),
        "[theme]\nkeyword = [\"#fff\"]\n".to_string(),
        "[theme]\nkeyword = \"#\u{1F600}\u{1F600}\"\n".to_string(),
        "theme = 3\n".to_string(),
    ] {
        let _ = problems(&d, &text);
        let mut a = app(&d, Some(&text), &d.join("main.c"));
        cell_colors(&mut a, "return");
    }
    assert!(problems(&d, "[theme.keyword]\ncolor = \"#fff\"\n").contains("[theme] keyword"));
}

#[test]
fn saving_config_toml_in_myde_changes_the_colors_at_once() {
    let d = tmp("live");
    let cfg = d.join("config/config.toml");
    let mut a = app(&d, Some("[lsp]\ncommand = []\n"), &cfg);
    assert!(same(&a.theme, &Theme::darcula()));
    let e = edit::insert_text(&a.docs[0].doc, "[theme]\nstring = \"#abcdef\"\nkeyword = \"nope\"\n\n");
    a.docs[0].doc.apply(e).unwrap();
    a.docs[0].last_edit = Some(Instant::now());
    a.handle_event(Event::Key(KeyEvent::new(KeyCode::Char('s'), M::CONTROL)));
    a.after_event();
    assert!(fs::read_to_string(&cfg).unwrap().contains("#abcdef"));
    assert_eq!(a.theme.string, Color::Rgb(0xAB, 0xCD, 0xEF));
    assert_eq!(a.theme.keyword, Theme::darcula().keyword, "invalid one not applied");
    assert!(a.status().unwrap_or_default().contains("„nope“"), "{:?}", a.status());
}

#[test]
fn gui_size_zero_is_builtin_and_odd_sizes_are_clamped_and_reported() {
    let d = tmp("size");
    let gui = |size| GuiConfig { size, ..GuiConfig::default() };
    assert_eq!(gui(0).font_size(), None);
    assert_eq!(gui(18).font_size(), Some(18.0));
    assert_eq!(gui(6).font_size(), Some(6.0));
    assert_eq!(gui(96).font_size(), Some(96.0));
    assert_eq!(gui(200).font_size(), Some(96.0));
    assert_eq!(gui(1).font_size(), Some(6.0));
    assert_eq!(gui(u32::MAX).font_size(), Some(96.0));
    for ok in ["size = 0", "size = 6", "size = 18", "size = 96"] {
        assert_eq!(problems(&d, &format!("[gui]\n{ok}\n")), "", "{ok}");
    }
    for bad in ["size = 5", "size = 97", "size = 4294967295"] {
        let p = problems(&d, &format!("[gui]\n{bad}\n"));
        assert!(p.contains("[gui] size") && p.contains("6 und 96"), "{bad}: {p}");
    }
    let (c, _) = Config::load(&d.join("config"));
    assert_eq!(c.gui.size, u32::MAX, "kept, clamped where used");
}

#[test]
fn gui_font_resolves_beside_config_toml_and_a_missing_one_is_reported() {
    let d = tmp("font");
    let dir = d.join("config");
    let gui = |font: &str| GuiConfig { font: font.into(), ..GuiConfig::default() };
    assert_eq!(gui("").font_file(&dir), None);
    assert_eq!(gui("  ").font_file(&dir), None);
    assert_eq!(gui("fonts/a.ttf").font_file(&dir), Some(dir.join("fonts/a.ttf")));
    assert_eq!(gui("/usr/x.ttf").font_file(&dir), Some(PathBuf::from("/usr/x.ttf")));
    if let Some(home) = std::env::var_os("HOME") {
        assert_eq!(gui("~/x.ttf").font_file(&dir), Some(PathBuf::from(home).join("x.ttf")));
    }
    assert_eq!(problems(&d, "[gui]\nfont = \"\"\n"), "");
    let p = problems(&d, "[gui]\nfont = \"gibtsnicht.ttf\"\n");
    assert!(p.starts_with("config.toml: [gui] font") && p.contains("gibtsnicht.ttf"), "{p}");
    let p = problems(&d, "[gui]\nfont = \"gibtsnicht.ttf\"\nsize = 500\n[theme]\nfg = \"x\"\n");
    assert!(p.contains("[gui] size 500") && p.contains("gibtsnicht.ttf") && p.contains("„x“"), "{p}");
    fs::write(dir.join("mine.ttf"), b"not really a font").unwrap();
    assert_eq!(problems(&d, "[gui]\nfont = \"mine.ttf\"\n"), "", "a file is there; myde-gui checks the rest");
}

#[test]
fn manual_lists_every_color_name() {
    let manual = include_str!("../../../docs/anleitung.md");
    let start = manual.find("### Farben und Schrift").expect("section");
    let rest = &manual[start + 4..];
    let section = &rest[..rest.find("\n### ").or_else(|| rest.find("\n## ")).unwrap_or(rest.len())];
    for name in FIELDS {
        assert!(section.contains(&format!("`{name}`")), "`{name}` missing in „Farben und Schrift“");
    }
}
