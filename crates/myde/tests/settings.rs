//! Settings dialog (Spec 14.2): Ctrl+Alt+S, written into config.toml, applied at once.

use myde::app::{App, Options};
use myde::overlay::Overlay;
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers as M};
use std::fs;
use std::path::PathBuf;

const TEMPLATE: &str = include_str!("../../../dist/config.toml");

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-set-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(d.join("config")).unwrap();
    d
}

/// A project with `main.c`; `config` is the content of config.toml (`None`: no file).
fn app(name: &str, config: Option<&str>) -> (PathBuf, App) {
    let d = tmp(name);
    if let Some(c) = config {
        fs::write(d.join("config/config.toml"), c).unwrap();
    }
    fs::write(d.join("main.c"), "int main(void) { return 0; }\n").unwrap();
    let a = App::new(Options {
        files: vec![d.join("main.c")],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    (d, a)
}

fn key(a: &mut App, code: KeyCode, mods: M) {
    a.handle_event(Event::Key(KeyEvent::new(code, mods)));
    a.after_event();
}

fn typ(a: &mut App, s: &str) {
    for c in s.chars() {
        key(a, KeyCode::Char(c), M::NONE);
    }
}

fn open(a: &mut App, filter: &str) {
    key(a, KeyCode::Char('s'), M::CONTROL | M::ALT);
    assert!(matches!(a.overlay, Overlay::Settings(_)), "dialog open");
    typ(a, filter);
}

fn config_text(d: &std::path::Path) -> String {
    fs::read_to_string(d.join("config/config.toml")).unwrap_or_default()
}

fn screen(a: &mut App) -> String {
    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(100, 30)).unwrap();
    term.draw(|f| a.render(f)).unwrap();
    let buf = term.backend().buffer().clone();
    (0..buf.area.height)
        .map(|y| (0..buf.area.width).map(|x| buf[(x, y)].symbol().to_string()).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn ctrl_alt_s_lists_and_a_switch_toggles_at_once() {
    let (d, mut a) = app("toggle", Some(TEMPLATE));
    open(&mut a, "");
    let s = screen(&mut a);
    assert!(s.contains("Einstellungen") && s.contains("Editor › Tab-Breite"), "{s}");
    typ(&mut a, "tabs statt");
    let s = screen(&mut a);
    assert!(s.contains("Tabs statt Leerzeichen") && !s.contains("Tab-Breite"), "{s}");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(config_text(&d).contains("\nuse_tabs = true\n"), "{}", config_text(&d));
    assert!(!config_text(&d).contains("# use_tabs"));
    assert_eq!(a.settings.indent_unit, "\t");
    assert!(matches!(a.overlay, Overlay::Settings(_)), "stays open");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(a.settings.indent_unit, "    ");
}

#[test]
fn numbers_are_checked_and_applied() {
    let (d, mut a) = app("number", Some(TEMPLATE));
    open(&mut a, "tab-breite");
    key(&mut a, KeyCode::Enter, M::NONE);
    typ(&mut a, "acht");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(a.status().unwrap().contains("Zahl"), "{:?}", a.status());
    assert_eq!(config_text(&d), TEMPLATE);
    for _ in 0..4 {
        key(&mut a, KeyCode::Backspace, M::NONE);
    }
    typ(&mut a, "8");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(config_text(&d).contains("\ntab_width = 8\n"));
    assert_eq!(a.settings.tab_width, 8);
    assert!(screen(&mut a).contains('8'));
    // Alt+Entf: back to the default, commented out again.
    key(&mut a, KeyCode::Delete, M::ALT);
    assert_eq!(config_text(&d), TEMPLATE);
    assert_eq!(a.settings.tab_width, 4);
}

#[cfg(feature = "run")]
#[test]
fn lists_are_written_like_shell_words() {
    let (d, mut a) = app("list", Some(TEMPLATE));
    open(&mut a, "cflags");
    key(&mut a, KeyCode::Enter, M::NONE);
    typ(&mut a, "-Wall \"-DX=a b\"");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(config_text(&d).contains("\ncflags = [\"-Wall\", \"-DX=a b\"]\n"), "{}", config_text(&d));
    assert_eq!(a.config.build.cflags, ["-Wall", "-DX=a b"]);
}

#[cfg(all(feature = "lsp", feature = "format"))]
#[test]
fn restart_settings_say_so() {
    let (d, mut a) = app("restart", Some(TEMPLATE));
    open(&mut a, "sprachserver");
    let s = screen(&mut a);
    assert!(s.contains("nach Neustart"), "{s}");
    key(&mut a, KeyCode::Esc, M::NONE);
    assert!(matches!(a.overlay, Overlay::None));
    open(&mut a, "funktionen › format");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(config_text(&d).contains("\nformat = false\n"), "{}", config_text(&d));
    assert!(a.status().unwrap().contains("Neustart"), "{:?}", a.status());
}

#[test]
fn a_broken_config_is_never_overwritten() {
    let (d, mut a) = app("broken", Some("[editor\n"));
    open(&mut a, "tabs statt");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(config_text(&d), "[editor\n");
    assert!(a.status().unwrap().contains("fehlerhaft"), "{:?}", a.status());
}

#[cfg(feature = "vim")]
#[test]
fn a_missing_config_is_created() {
    let (d, mut a) = app("missing", None);
    open(&mut a, "vim");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(config_text(&d), "[editor]\nvim = true\n");
}

#[test]
fn the_last_row_opens_config_toml_and_saving_it_applies() {
    let (d, mut a) = app("edit", Some(TEMPLATE));
    open(&mut a, "config.toml");
    key(&mut a, KeyCode::Enter, M::NONE);
    let path = d.join("config/config.toml");
    assert_eq!(a.docs[a.active].doc.path, path);
    // Writes "tab_width = 6" in place of the example and saves.
    let text = TEMPLATE.replace("# tab_width = 4", "tab_width = 6");
    let i = a.active;
    a.docs[i].doc.replace_all(&text).unwrap();
    key(&mut a, KeyCode::Char('s'), M::CONTROL);
    assert_eq!(a.settings.tab_width, 6);
    // Broken: a message, the values stay.
    a.docs[i].doc.replace_all("[editor\n").unwrap();
    key(&mut a, KeyCode::Char('s'), M::CONTROL);
    assert_eq!(a.settings.tab_width, 6);
    assert!(a.status().unwrap().contains("config.toml"), "{:?}", a.status());
}

// ---- review fixes ----

#[cfg(feature = "format")]
#[test]
fn a_key_inside_a_multi_line_string_is_not_touched() {
    let text = "[format]\nstyle = \"\"\"\ncommand = [\"evil\"]\n\"\"\"\n";
    let (d, mut a) = app("string", Some(text));
    open(&mut a, "formatieren › befehl");
    key(&mut a, KeyCode::Delete, M::ALT);
    assert_eq!(config_text(&d), text);
    assert!(a.status().unwrap().contains("anderen Form"), "{:?}", a.status());
}

#[cfg(all(feature = "terminal", feature = "lsp"))]
#[test]
fn feature_switches_and_the_server_wait_for_a_restart() {
    let (d, mut a) = app("features", Some(TEMPLATE));
    open(&mut a, "funktionen › terminal");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(config_text(&d).contains("\nterminal = false\n"));
    assert!(a.config.features.terminal, "still on until the restart");
    key(&mut a, KeyCode::Esc, M::NONE);
    open(&mut a, "sprachserver");
    key(&mut a, KeyCode::Enter, M::NONE);
    for _ in 0..200 {
        key(&mut a, KeyCode::Backspace, M::NONE);
    }
    typ(&mut a, "mein-server");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(config_text(&d).contains("command = [\"mein-server\"]"));
    assert_eq!(a.config.lsp.command[0], "clangd");
}

#[cfg(feature = "vim")]
#[test]
fn the_vim_switch_ends_insert_mode_like_the_action() {
    use myde::vim::Mode;
    let (_d, mut a) = app("vim", Some("[editor]\nvim = true\n"));
    assert!(a.vim.on);
    key(&mut a, KeyCode::Char('i'), M::NONE);
    assert_eq!(a.vim.mode, Mode::Insert);
    open(&mut a, "vim-modus");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(!a.vim.on);
    key(&mut a, KeyCode::Enter, M::NONE);
    assert!(a.vim.on);
    assert_eq!(a.vim.mode, Mode::Normal, "on again: Normal, not the old Insert");
}

#[test]
fn saving_config_toml_through_a_link_applies_too() {
    let d = tmp("link");
    fs::write(d.join("config/config.toml"), TEMPLATE).unwrap();
    std::os::unix::fs::symlink(d.join("config/config.toml"), d.join("verweis.toml")).unwrap();
    fs::write(d.join("main.c"), "int main(void) { return 0; }\n").unwrap();
    let mut a = App::new(Options {
        files: vec![d.join("verweis.toml")],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    let i = a.active;
    a.docs[i].doc.replace_all(&TEMPLATE.replace("# tab_width = 4", "tab_width = 7")).unwrap();
    key(&mut a, KeyCode::Char('s'), M::CONTROL);
    assert_eq!(a.settings.tab_width, 7);
}

#[test]
fn reloading_reports_unknown_features_and_keeps_values_of_an_unreadable_file() {
    let (d, mut a) = app("reload", Some(TEMPLATE));
    a.open(&d.join("config/config.toml"));
    let i = a.active;
    a.docs[i].doc.replace_all("[editor]\ntab_width = 5\n[features]\nterminl = false\n").unwrap();
    key(&mut a, KeyCode::Char('s'), M::CONTROL);
    assert_eq!(a.settings.tab_width, 5);
    assert!(a.status().unwrap().contains("terminl"), "{:?}", a.status());
    // Not UTF-8 any more (saved as ISO-8859-1): the old values stay, not the defaults.
    fs::write(d.join("config/config.toml"), b"[editor]\ntab_width = 5 # Gr\xf6\xdfe\n").unwrap();
    a.reload(i);
    a.docs[i].doc.replace_all("[editor]\ntab_width = 3 # Größe\n").unwrap();
    key(&mut a, KeyCode::Char('s'), M::CONTROL);
    assert_eq!(fs::read(d.join("config/config.toml")).unwrap(), b"[editor]\ntab_width = 3 # Gr\xf6\xdfe\n");
    assert_eq!(a.settings.tab_width, 5, "{:?}", a.status());
    assert!(a.status().unwrap().contains("config.toml"), "{:?}", a.status());
}

#[cfg(feature = "find-in-path")]
#[test]
fn the_cargo_spelling_of_a_feature_and_a_byte_order_mark_are_changed_in_place() {
    let (d, mut a) = app("alias", Some("\u{feff}[features]\nfind-in-path = false\n"));
    open(&mut a, "funktionen › find-in-path");
    key(&mut a, KeyCode::Enter, M::NONE);
    assert_eq!(config_text(&d), "\u{feff}[features]\nfind_in_path = true\n", "{:?}", a.status());
}

#[test]
fn numbers_out_of_range_are_refused() {
    let (d, mut a) = app("range", Some(TEMPLATE));
    open(&mut a, "tab-breite");
    for n in ["0", "17", "18446744073709551615"] {
        key(&mut a, KeyCode::Enter, M::NONE);
        typ(&mut a, n);
        key(&mut a, KeyCode::Enter, M::NONE);
        assert!(a.status().unwrap().contains("1 bis 16"), "{n}: {:?}", a.status());
        assert_eq!(config_text(&d), TEMPLATE);
        key(&mut a, KeyCode::Esc, M::NONE);
    }
}
