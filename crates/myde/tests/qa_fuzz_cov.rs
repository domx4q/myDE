//! Found by the fuzz and coverage pass: deterministic reproductions of bugs at the edges
//! (encodings, odd input) of the app's features, and property tests for the files a user (or a
//! foreign project) puts into the config and project folders.

use myde::app::{App, Options};
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers as M};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-qa-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(d.join("config")).unwrap();
    fs::write(d.join("config/config.toml"), "[lsp]\ncommand = []\n").unwrap();
    d
}

fn app(file: &Path, d: &Path) -> App {
    App::new(Options {
        files: vec![file.to_path_buf()],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    })
}

fn key(a: &mut App, code: KeyCode, mods: M) {
    a.handle_event(Event::Key(KeyEvent::new(code, mods)));
    a.after_event();
}

fn wait(a: &mut App, what: &str, f: impl Fn(&App) -> bool) {
    let end = Instant::now() + Duration::from_secs(20);
    while !f(a) {
        assert!(Instant::now() < end, "timeout: {what}");
        std::thread::sleep(Duration::from_millis(10));
        a.tick(Instant::now());
        a.after_event();
    }
}

#[cfg(feature = "git")]
mod git {
    use super::*;
    use std::process::Command;

    fn git(dir: &Path, args: &[&str]) -> bool {
        Command::new("git").args(args).current_dir(dir).output().is_ok_and(|o| o.status.success())
    }

    /// A Latin-1 file in git (old Windows sources with umlauts): its HEAD text is decoded as the
    /// editor decodes the file, so unchanged lines are no changes and a rollback restores the
    /// umlauts instead of writing U+FFFD into the file.
    #[test]
    fn latin1_files_compare_and_roll_back_against_head() {
        let d = tmp("latin1");
        let r = d.join("repo");
        fs::create_dir_all(&r).unwrap();
        if !git(&r, &["init", "-q", "-b", "main"]) {
            eprintln!("git fehlt – Test übersprungen");
            return;
        }
        for (k, v) in [("user.name", "Ann"), ("user.email", "a@example.org"), ("commit.gpgsign", "false")] {
            assert!(git(&r, &["config", k, v]));
        }
        // "/* Grüße */\nint a;\n" in ISO-8859-1.
        let bytes = b"/* Gr\xfc\xdfe */\nint a;\n";
        fs::write(r.join("a.c"), bytes).unwrap();
        assert!(git(&r, &["add", "."]) && git(&r, &["commit", "-q", "-m", "x"]));
        let mut a = app(&r.join("a.c"), &d);
        wait(&mut a, "HEAD text", |a| a.active_doc().is_some_and(|d| myde::git::base_of(d).is_some()));
        assert_eq!(a.active_doc().unwrap().doc.rope().to_string(), "/* Grüße */\nint a;\n");
        assert_eq!(myde::git::base_of(a.active_doc().unwrap()), Some("/* Grüße */\nint a;\n"));
        // Change line 1, then roll it back with Ctrl+Alt+Z.
        key(&mut a, KeyCode::End, M::NONE);
        key(&mut a, KeyCode::Char('x'), M::NONE);
        key(&mut a, KeyCode::Char('z'), M::CONTROL | M::ALT);
        assert_eq!(a.active_doc().unwrap().doc.rope().to_string(), "/* Grüße */\nint a;\n");
        key(&mut a, KeyCode::Char('s'), M::CONTROL);
        assert_eq!(fs::read(r.join("a.c")).unwrap(), bytes, "status {:?}", a.status());
    }
}

/// The user's and a project's settings files are untrusted text: any values load or are
/// reported, and the app then still edits and draws.
mod untrusted_files {
    use super::*;
    use proptest::prelude::*;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    fn cases(n: u32) -> u32 {
        std::env::var("PROPTEST_CASES").ok().and_then(|v| v.parse().ok()).unwrap_or(n)
    }

    fn number() -> impl Strategy<Value = String> {
        prop_oneof![
            Just("0".to_string()),
            Just("1".to_string()),
            Just("-1".to_string()),
            Just("9223372036854775807".to_string()),
            Just("18446744073709551615".to_string()),
            (0u64..100_000).prop_map(|n| n.to_string()),
        ]
    }

    fn string() -> impl Strategy<Value = String> {
        prop_oneof![
            Just("\"\"".to_string()),
            Just("\"25:99\"".to_string()),
            Just("\"9:05\"".to_string()),
            Just("\"x\\u0000y\"".to_string()),
            Just("\"$x$ $$ $a:b$\"".to_string()),
            Just("\"\\n\\t日本👍\"".to_string()),
            "[a-z:/ ]{0,8}".prop_map(|s| format!("{s:?}")),
        ]
    }

    fn value() -> impl Strategy<Value = String> {
        prop_oneof![
            number(),
            string(),
            Just("true".to_string()),
            Just("[]".to_string()),
            prop::collection::vec(string(), 0..3).prop_map(|v| format!("[{}]", v.join(", "))),
        ]
    }

    const KEYS: &[&str] = &[
        "tab_width",
        "indent_size",
        "use_tabs",
        "autosave_idle_ms",
        "vim",
        "highlight_usages",
        "inlay_hints",
        "clock",
        "exam_end",
        "max_versions",
        "max_mb",
        "command",
        "style",
        "cc",
        "cxx",
        "cflags",
        "ldflags",
        "shell",
        "engine",
        "database",
        "viewer",
        "pdf_text",
        "abbr",
        "description",
        "text",
        "lang",
        "topic",
        "name",
        "file",
        "args",
        "cwd",
        "env",
        "standard",
        "warnings",
        "sanitizers",
        "optimize",
        "defines",
    ];
    const SECTIONS: &[&str] = &[
        "[editor]",
        "[history]",
        "[format]",
        "[build]",
        "[terminal]",
        "[lsp]",
        "[sql]",
        "[notes]",
        "[features]",
        "[[template]]",
        "[[entry]]",
        "[[config]]",
        "[lsp.c]",
        "[format.rust]",
    ];

    fn toml_file() -> impl Strategy<Value = String> {
        let line = prop_oneof![
            1 => prop::sample::select(SECTIONS).prop_map(str::to_string),
            4 => (prop::sample::select(KEYS), value()).prop_map(|(k, v)| format!("{k} = {v}")),
            1 => "[a-z=\\[\\]\" ]{0,10}",
        ];
        prop::collection::vec(line, 0..20).prop_map(|v| v.join("\n"))
    }

    proptest! {
        #![proptest_config(ProptestConfig { cases: cases(64), ..ProptestConfig::default() })]

        #[test]
        fn any_settings_files_load_and_the_app_works(
            config in toml_file(), templates in toml_file(), glossary in toml_file(), run in toml_file(),
            build in toml_file(), keymap in "[<>a-z =\"/!-]{0,40}",
        ) {
            let d = tmp("files");
            fs::write(d.join("config/config.toml"), format!("{config}\n[lsp]\ncommand = []\n")).unwrap();
            fs::write(d.join("config/templates.toml"), &templates).unwrap();
            fs::write(d.join("config/glossary.toml"), &glossary).unwrap();
            fs::write(d.join("config/keymap.xml"), &keymap).unwrap();
            fs::create_dir_all(d.join(".myde")).unwrap();
            fs::write(d.join(".myde/run.toml"), &run).unwrap();
            fs::write(d.join(".myde/build.toml"), &build).unwrap();
            fs::write(d.join("compile_flags.txt"), "-Wall\n").unwrap();
            fs::write(d.join("a.c"), "int main(void) {\n\tif (x)\n\t\treturn 1;\n}\n").unwrap();
            let _ = myde::config::Config::load(&d.join("config"));
            let _ = myde::glossary::load(&d.join("config"));
            let mut a = app(&d.join("a.c"), &d);
            let mut t = Terminal::new(TestBackend::new(60, 12)).unwrap();
            for code in [KeyCode::Down, KeyCode::End, KeyCode::Enter, KeyCode::Tab, KeyCode::Char('m'), KeyCode::Tab] {
                key(&mut a, code, M::NONE);
                a.tick(Instant::now());
                t.draw(|f| a.render(f)).unwrap();
            }
            // Settings (Ctrl+Alt+S), glossary (Shift+F1) and the run configurations list.
            for (code, mods) in [(KeyCode::Char('s'), M::CONTROL | M::ALT), (KeyCode::F(1), M::SHIFT), (KeyCode::F(10), M::ALT | M::SHIFT)] {
                key(&mut a, code, mods);
                t.draw(|f| a.render(f)).unwrap();
                key(&mut a, KeyCode::Down, M::NONE);
                t.draw(|f| a.render(f)).unwrap();
                key(&mut a, KeyCode::Esc, M::NONE);
            }
            let _ = fs::remove_dir_all(&d);
        }

        #[test]
        fn terminal_replies_of_any_bytes(bytes in prop::collection::vec(prop_oneof![any::<u8>(), Just(0x1b), Just(b'['), Just(b'?')], 0..60)) {
            let _ = myde::check::terminal_item(Some(myde::check::parse_replies(&bytes)), None, None);
        }

        #[test]
        fn goto_line_suffix_of_any_text(s in "[a-z.:0-9日]{0,12}") {
            let (rest, line) = myde::goto::split_line(&s);
            prop_assert!(s.starts_with(rest));
            prop_assert!(line.is_none() || rest.len() < s.len());
        }
    }

    #[cfg(feature = "format")]
    proptest! {
        #![proptest_config(ProptestConfig { cases: cases(256), ..ProptestConfig::default() })]

        /// clang-format's answer, or what a wrapper script prints instead.
        #[test]
        fn formatter_replies_of_any_text(s in "[<>/a-z0-9='&;#x \n]{0,60}", n in any::<u64>()) {
            let _ = myde::format::parse_replacements(&s);
            let xml = format!("<replacements><replacement offset='{n}' length='{n}'>{s}</replacement><replacement offset='1' length='0'/></replacements>");
            let _ = myde::format::parse_replacements(&xml);
        }
    }
}
