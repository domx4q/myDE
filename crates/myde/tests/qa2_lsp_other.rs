//! QA round 2: language servers and language support besides C.

use myde::app::{App, Options};
use myde::overlay::Overlay;
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers as M};
use std::fs;
use std::path::{Path, PathBuf};

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-qa2-lspo-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(d.join("config")).unwrap();
    fs::create_dir_all(d.join("p/.git")).unwrap();
    fs::canonicalize(d).unwrap()
}

fn write(d: &Path, rel: &str, text: &str) -> PathBuf {
    let p = d.join("p").join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(&p, text).unwrap();
    p
}

fn app(d: &Path, files: &[&str], config: &str) -> App {
    fs::write(d.join("config/config.toml"), config).unwrap();
    App::new(Options {
        files: files.iter().map(|f| d.join("p").join(f)).collect(),
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    })
}

fn key(a: &mut App, code: KeyCode, mods: M) {
    a.handle_event(Event::Key(KeyEvent::new(code, mods)));
    a.after_event();
}

fn caret(a: &mut App, marker: &str, off: usize) {
    let i = a.active;
    let text = a.docs[i].doc.rope().to_string();
    let at = text[..text.find(marker).unwrap()].chars().count() + off;
    a.docs[i].doc.set_sels(myde_core::Selections::caret(at));
}

fn text(a: &App) -> String {
    a.docs[a.active].doc.rope().to_string()
}

#[cfg(feature = "lsp")]
mod server {
    use super::*;
    use myde_core::textpos::Enc;
    use myde_lsp::protocol::path_to_uri;
    use myde_lsp::serde_json::{Value, json};
    use std::time::{Duration, Instant};

    /// `examples/fake_lsp` under the name of the real server `name` (some are known by it).
    fn fake(d: &Path, lang: &str, name: &str, mut script: Value) -> String {
        let bin = Path::new(env!("CARGO_BIN_EXE_myde")).with_file_name("examples/fake_lsp");
        let link = d.join(name);
        std::os::unix::fs::symlink(bin, &link).unwrap();
        script["record"] = json!(d.join("record.txt").display().to_string());
        let file = d.join(format!("{name}.json"));
        fs::write(&file, script.to_string()).unwrap();
        format!("[lsp.{lang}]\ncommand = [{:?}, {:?}]\n", link.display().to_string(), file.display().to_string())
    }

    fn record(d: &Path) -> String {
        fs::read_to_string(d.join("record.txt")).unwrap_or_default()
    }

    fn pump(a: &mut App, mut done: impl FnMut(&mut App) -> bool) -> bool {
        let end = Instant::now() + Duration::from_secs(10);
        while Instant::now() < end {
            a.poll_lsp();
            a.tick(Instant::now());
            if done(a) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        false
    }

    fn range(l: u32, a: u32, b: u32) -> Value {
        json!({"start": {"line": l, "character": a}, "end": {"line": l, "character": b}})
    }

    fn typ(a: &mut App, s: &str) {
        for c in s.chars() {
            key(a, KeyCode::Char(c), M::NONE);
        }
    }

    fn complete(name: &str, lang: &str, file: &str, content: &str, marker: &str, items: Value) -> (PathBuf, App) {
        let d = tmp(name);
        write(&d, file, content);
        let cfg = fake(&d, lang, "server", json!({"textDocument/completion": items}));
        let mut a = app(&d, &[file], &cfg);
        assert!(pump(&mut a, |a| a.lsp.is_ready()));
        caret(&mut a, marker, marker.chars().count());
        a.request_completion(None, true);
        pump(&mut a, |a| a.completion.as_ref().is_none_or(|c| c.waiting.is_none()));
        (d, a)
    }

    /// rust-analyzer's and gopls' postfix items (`opt.dbg`) delete the receiver in an additional
    /// edit, gopls' `strings` adds the import there: without them `opt.dbg!(opt)` was inserted.
    #[cfg(feature = "lang-rust")]
    #[test]
    fn accepting_a_completion_applies_its_additional_edits() {
        let src = "use a;\nfn main() {\n    opt.db\n}\n";
        let items = json!([{"label": "dbg", "filterText": "dbg", "insertTextFormat": 2,
            "textEdit": {"range": range(2, 8, 10), "newText": "dbg!(opt, $0)"},
            "additionalTextEdits": [{"range": range(2, 4, 8), "newText": ""}, {"range": range(0, 0, 0), "newText": "use dbg;\n"}]}]);
        let (d, mut a) = complete("extra", "rust", "a.rs", src, "opt.db", items);
        // Typed on after the question: the edits before the word still fit.
        typ(&mut a, "g");
        key(&mut a, KeyCode::Enter, M::NONE);
        assert_eq!(text(&a), "use dbg;\nuse a;\nfn main() {\n    dbg!(opt, )\n}\n");
        typ(&mut a, "1");
        assert!(text(&a).contains("dbg!(opt, 1)"), "caret in the field: {}", text(&a));
        key(&mut a, KeyCode::Char('z'), M::CONTROL);
        key(&mut a, KeyCode::Char('z'), M::CONTROL);
        assert!(text(&a).starts_with("use a;\n"), "undone together: {}", text(&a));
        let _ = fs::remove_dir_all(d);
    }

    /// typescript-language-server: `$knopf` without a range, `#geheim` filtered as `geheim`,
    /// `?.bcd` for an optional member. `$` and `#` are no word characters of myDE.
    #[cfg(feature = "lang-js")]
    #[test]
    fn names_with_dollar_hash_and_optional_members_complete() {
        for (src, marker, item, want) in [
            ("$kn", "$kn", json!({"label": "$knopf"}), "$knopf"),
            ("this.#ge", "#ge", json!({"label": "#geheim", "filterText": "geheim"}), "this.#geheim"),
            (
                "u.a.b",
                "a.b",
                json!({"label": "bcd", "filterText": "?.bcd", "textEdit": {"range": range(0, 3, 5), "newText": "?.bcd"}}),
                "u.a?.bcd",
            ),
        ] {
            let (d, mut a) = complete("dollar", "typescript", "a.ts", src, marker, json!([item]));
            assert!(a.completion.is_some(), "{src}: nothing offered");
            key(&mut a, KeyCode::Enter, M::NONE);
            assert_eq!(text(&a), want);
            let _ = fs::remove_dir_all(d);
        }
    }

    fn workspace_edit(uri: &str, edits: &[(Value, &str)]) -> Value {
        let edits: Vec<Value> = edits.iter().map(|(r, t)| json!({"range": r, "newText": t})).collect();
        json!({"documentChanges": [{"textDocument": {"uri": uri, "version": null}, "edits": edits}]})
    }

    /// `P { x }` is field and variable: replacing the name there (as the references say) renames
    /// the field too and breaks the code; the server writes `x: neu`.
    #[cfg(feature = "lang-rust")]
    #[test]
    fn renaming_a_variable_keeps_the_field_of_a_shorthand() {
        let d = tmp("shorthand");
        let src = "fn f(a: i32) -> P {\n    let x = a;\n    P { x }\n}\n";
        let uri = path_to_uri(&write(&d, "a.rs", src));
        let edit = |n: &str, suffix: &str| workspace_edit(&uri, &[(range(1, 8, 9), n), (range(2, 9, 9), suffix)]);
        let cfg = fake(
            &d,
            "rust",
            "server",
            json!({"capabilities": {"positionEncoding": "utf-32", "renameProvider": {"prepareProvider": true}},
                "textDocument/prepareRename": range(1, 8, 9),
                "textDocument/references": [{"uri": uri, "range": range(1, 8, 9)}, {"uri": uri, "range": range(2, 8, 9)}],
                "textDocument/rename": {"__seq": [edit("mydeProbe", ": mydeProbe"), edit("neu", ": neu")]}}),
        );
        let mut a = app(&d, &["a.rs"], &cfg);
        assert!(pump(&mut a, |a| a.lsp.is_ready()));
        caret(&mut a, "let x", 4);
        key(&mut a, KeyCode::F(6), M::SHIFT);
        // Typed at once, as the manual allows.
        typ(&mut a, "neu");
        key(&mut a, KeyCode::Enter, M::NONE);
        assert!(pump(&mut a, |a| text(a).contains("P { x: neu }")), "{}", text(&a));
        assert!(text(&a).contains("let neu = a;"), "{}", text(&a));
        let _ = fs::remove_dir_all(d);
    }

    /// The server refuses after something was typed ahead: that is not applied, and said so.
    #[cfg(feature = "lang-rust")]
    #[test]
    fn a_refused_rename_says_that_the_typed_name_is_dropped() {
        let d = tmp("refused");
        write(&d, "a.rs", "mod geo;\n");
        let cfg = fake(
            &d,
            "rust",
            "server",
            json!({"textDocument/prepareRename": range(0, 4, 7), "textDocument/rename": {"__error": "no"}}),
        );
        let mut a = app(&d, &["a.rs"], &cfg);
        assert!(pump(&mut a, |a| a.lsp.is_ready()));
        caret(&mut a, "geo", 1);
        key(&mut a, KeyCode::F(6), M::SHIFT);
        typ(&mut a, "neu");
        assert!(pump(&mut a, |a| a.status().is_some_and(|s| s.contains("nicht möglich"))), "{:?}", a.status());
        assert!(a.status().unwrap().contains("Getipptes verworfen"), "{:?}", a.status());
        assert_eq!(text(&a), "mod geo;\n");
        let _ = fs::remove_dir_all(d);
    }

    /// Nothing but the name changes: still renamed in place, other files on Enter.
    #[cfg(feature = "lang-js")]
    #[test]
    fn a_plain_rename_outside_c_stays_in_place() {
        let d = tmp("plain");
        let (a_uri, b_uri) =
            (path_to_uri(&write(&d, "a.ts", "let abc = 1;\nabc;\n")), path_to_uri(&write(&d, "b.ts", "abc;\n")));
        let edit = json!({"changes": {a_uri: [{"range": range(0, 4, 7), "newText": "mydeProbe"}, {"range": range(1, 0, 3), "newText": "mydeProbe"}],
                                      b_uri: [{"range": range(0, 0, 3), "newText": "mydeProbe"}]}});
        let cfg = fake(
            &d,
            "typescript",
            "server",
            json!({"textDocument/prepareRename": range(0, 4, 7), "textDocument/rename": edit}),
        );
        let mut a = app(&d, &["a.ts"], &cfg);
        assert!(pump(&mut a, |a| a.lsp.is_ready()));
        caret(&mut a, "abc", 1);
        key(&mut a, KeyCode::F(6), M::SHIFT);
        assert!(pump(&mut a, |a| a.in_inplace_rename()), "{:?}", a.status());
        typ(&mut a, "neu");
        assert_eq!(text(&a), "let neu = 1;\nneu;\n");
        key(&mut a, KeyCode::Enter, M::NONE);
        let other = a.docs.iter().find(|v| v.doc.path.ends_with("b.ts")).expect("opened");
        assert_eq!(other.doc.rope().to_string(), "neu;\n");
        let _ = fs::remove_dir_all(d);
    }

    /// As `typescript` every tag of a `.tsx` file is an error.
    #[cfg(feature = "lang-js")]
    #[test]
    fn tsx_and_jsx_files_are_announced_as_react() {
        for (file, lang, want) in [
            ("a.tsx", "typescript", "typescriptreact"),
            ("a.jsx", "javascript", "javascriptreact"),
            ("a.ts", "typescript", "typescript"),
        ] {
            let d = tmp("tsx");
            write(&d, file, "x\n");
            let cfg = fake(&d, lang, "server", json!({}));
            let mut a = app(&d, &[file], &cfg);
            assert!(pump(&mut a, |_| record(&d).contains("languageId\t")));
            assert!(record(&d).contains(&format!("languageId\t{want}\n")), "{}", record(&d));
            let _ = fs::remove_dir_all(d);
        }
    }

    /// pylsp says nothing about its positions but counts characters, not UTF-16; what it passes on
    /// from pyflakes counts bytes.
    #[cfg(feature = "lang-python")]
    #[test]
    fn pylsp_counts_characters_and_pyflakes_bytes() {
        let d = tmp("pylsp");
        let f = write(&d, "a.py", "print(\"äöü\", nix)\n");
        // nix is at char 13, byte 16.
        let diags =
            json!([{"range": range(0, 16, 24), "severity": 1, "source": "pyflakes", "message": "undefined name"}]);
        let cfg = fake(&d, "python", "pylsp", json!({"capabilities": {"renameProvider": true}, "diagnostics": diags}));
        let mut a = app(&d, &["a.py"], &cfg);
        assert!(pump(&mut a, |a| !a.docs[0].diags.is_empty()));
        assert_eq!(a.lsp.enc_of(&f), Enc::Utf32);
        assert_eq!(a.docs[0].diags[0].from, 13);
        let _ = fs::remove_dir_all(d);
    }

    /// gopls does not watch files: `go get` in the terminal or a `git checkout` left old errors.
    #[cfg(feature = "lang-go")]
    #[test]
    fn gopls_hears_of_files_changed_outside() {
        let d = tmp("watch");
        write(&d, "main.go", "package main\n");
        let gomod = write(&d, "go.mod", "module p\n");
        let old = write(&d, "old.go", "package main\n");
        let cfg = fake(&d, "go", "gopls", json!({}));
        let mut a = app(&d, &["main.go"], &cfg);
        assert!(pump(&mut a, |a| a.lsp.is_ready()));
        let mut now = Instant::now();
        let mut step = |a: &mut App| {
            now += Duration::from_secs(4);
            a.lsp.tick(now);
            std::thread::sleep(Duration::from_millis(300));
            a.lsp.tick(now);
        };
        step(&mut a);
        assert!(!record(&d).contains("didChangeWatchedFiles"), "nothing changed yet");
        fs::write(&gomod, "module p\n\nrequire x v1.0.0\n").unwrap();
        fs::remove_file(&old).unwrap();
        let new = write(&d, "neu.go", "package main\n");
        write(&d, "notiz.txt", "x");
        step(&mut a);
        assert!(pump(&mut a, |_| record(&d).contains("changes\t")), "{}", record(&d));
        let line = record(&d).lines().find_map(|l| l.strip_prefix("changes\t").map(String::from)).unwrap();
        let mut got: Vec<(String, u64)> = myde_lsp::serde_json::from_str::<Value>(&line)
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .map(|c| (c["uri"].as_str().unwrap().to_string(), c["type"].as_u64().unwrap()))
            .collect();
        got.sort();
        let mut want = vec![(path_to_uri(&new), 1), (path_to_uri(&gomod), 2), (path_to_uri(&old), 3)];
        want.sort();
        assert_eq!(got, want);
        let _ = fs::remove_dir_all(d);
    }

    /// rust-analyzer looks for Cargo.toml in the project folder and one level below only.
    #[cfg(feature = "lang-rust")]
    #[test]
    fn rust_analyzer_is_told_of_deep_projects_and_single_files() {
        let d = tmp("deep");
        write(&d, "a/b/c/Cargo.toml", "[package]\n");
        let manifest = d.join("p/a/b/c/Cargo.toml");
        write(&d, "a/b/c/src/main.rs", "fn main() {}\n");
        let lone = write(&d, "allein.rs", "fn main() {}\n");
        let cfg = fake(&d, "rust", "rust-analyzer", json!({}));
        let mut a = app(&d, &["a/b/c/src/main.rs"], &cfg);
        assert!(pump(&mut a, |a| a.lsp.is_ready()));
        let options = |d: &Path| -> Vec<Value> {
            let rec = record(d);
            rec.lines()
                .filter_map(|l| l.strip_prefix("initializationOptions\t"))
                .map(|l| myde_lsp::serde_json::from_str(l).unwrap())
                .collect()
        };
        assert_eq!(options(&d), [json!({"linkedProjects": [manifest.display().to_string()], "detachedFiles": []})]);
        // A single file opened later: started again with it.
        a.open(&lone);
        assert!(pump(&mut a, |a| options(&d).len() == 2 && a.lsp.is_ready()), "{}", record(&d));
        assert_eq!(options(&d)[1]["detachedFiles"], json!([lone.display().to_string()]));
        let _ = fs::remove_dir_all(&d);

        // A single file beside a project one level below: with options of ours rust-analyzer
        // looks for no project itself, so that one has to be named too.
        let d = tmp("beside");
        write(&d, "sub/Cargo.toml", "[package]\n");
        write(&d, "allein.rs", "fn main() {}\n");
        let cfg = fake(&d, "rust", "rust-analyzer", json!({}));
        let mut a = app(&d, &["allein.rs"], &cfg);
        assert!(pump(&mut a, |a| a.lsp.is_ready()));
        assert_eq!(options(&d)[0]["linkedProjects"], json!([d.join("p/sub/Cargo.toml").display().to_string()]));
        let _ = fs::remove_dir_all(&d);

        // Found on its own: no options, as before.
        let d = tmp("flat");
        write(&d, "sub/Cargo.toml", "[package]\n");
        write(&d, "sub/src/main.rs", "fn main() {}\n");
        let cfg = fake(&d, "rust", "rust-analyzer", json!({}));
        let mut a = app(&d, &["sub/src/main.rs"], &cfg);
        assert!(pump(&mut a, |a| a.lsp.is_ready()));
        assert!(options(&d).is_empty(), "{}", record(&d));
        let _ = fs::remove_dir_all(d);
    }

    /// gopls answers Alt+F7 on a keyword with an error, rust-analyzer any question while it loads:
    /// the key seemed dead.
    #[cfg(feature = "lang-go")]
    #[test]
    fn an_error_answer_is_not_silent() {
        let d = tmp("silent");
        write(&d, "a.go", "package main\n\nfunc main() {}\n");
        let err = json!({"__error": "no identifier found"});
        let cfg = fake(
            &d,
            "go",
            "server",
            json!({"textDocument/references": err, "textDocument/definition": err, "textDocument/hover": err}),
        );
        let mut a = app(&d, &["a.go"], &cfg);
        assert!(pump(&mut a, |a| a.lsp.is_ready()));
        for (code, mods, want) in [
            (KeyCode::F(7), M::ALT, "Keine Verwendungen"),
            (KeyCode::Char('b'), M::CONTROL, "Keine Deklaration"),
            (KeyCode::Char('q'), M::CONTROL, "Keine Dokumentation"),
            (KeyCode::Char('P'), M::CONTROL | M::SHIFT, "Kein Typ"),
        ] {
            caret(&mut a, "func", 1);
            a.set_status("");
            key(&mut a, code, mods);
            assert!(pump(&mut a, |a| a.status().is_some_and(|s| s.contains(want))), "{want}: {:?}", a.status());
        }
        let _ = fs::remove_dir_all(d);
    }

    /// Ctrl+Shift+P read only clangd's wording.
    #[cfg(feature = "lang-rust")]
    #[test]
    fn expression_type_from_other_servers() {
        for (hover, want) in [
            ("p::geo\n\nfn quadrat(z: i32) -> i32\n\nLiefert z hoch zwei.", "fn quadrat(z: i32) -> i32"),
            ("let z: usize\n\n\nsize = 8, align = 0x8", "let z: usize"),
        ] {
            let d = tmp("type");
            write(&d, "a.rs", "abc\n");
            let cfg = fake(
                &d,
                "rust",
                "server",
                json!({"textDocument/hover": {"contents": {"kind": "plaintext", "value": hover}}}),
            );
            let mut a = app(&d, &["a.rs"], &cfg);
            assert!(pump(&mut a, |a| a.lsp.is_ready()));
            a.expression_type();
            assert!(pump(&mut a, |a| matches!(a.overlay, Overlay::Doc(_))), "{:?}", a.status());
            let Overlay::Doc(st) = &a.overlay else { unreachable!() };
            assert_eq!(st.lines, [want]);
            let _ = fs::remove_dir_all(d);
        }
    }

    fn label(name: &str, cfg: &str, done: impl Fn(&str) -> bool) -> String {
        let d = tmp(name);
        write(&d, "a.py", "x\n");
        let mut a = app(&d, &["a.py"], cfg);
        let mut got = String::new();
        pump(&mut a, |a| {
            got = a.lsp.label_for(&a.docs[0]).unwrap_or_default();
            done(&got)
        });
        let _ = fs::remove_dir_all(d);
        got
    }

    #[cfg(feature = "lang-python")]
    #[test]
    fn the_label_names_what_is_wrong_with_the_command() {
        // The path in the settings is wrong: installing a package would not help.
        let l = label("path", "[lsp.python]\ncommand = [\"/gibt/es/nicht/pylsp\"]\n", |l| !l.is_empty());
        assert!(l.contains("/gibt/es/nicht/pylsp") && !l.contains("apt"), "{l}");
        // A folder cannot be started however often it is tried.
        let l = label("folder", "[lsp.python]\ncommand = [\"/usr/bin\"]\n", |l| !l.is_empty());
        assert!(l.contains("/usr/bin") && l.contains("nicht ausführbar"), "{l}");
        // Switched off: the part that helps comes first, the status bar cuts the rest.
        let l = label("gated", "", |l| !l.is_empty());
        assert!(l.chars().take(38).collect::<String>().contains("[lsp.python]"), "{l}");
        // An empty name is no command.
        let l = label("empty", "[lsp.python]\ncommand = [\"\"]\n", |_| true);
        assert_eq!(l, "");
    }

    /// A project with TypeScript 7 (no tsserver.js): the server refuses to start with it.
    #[cfg(feature = "lang-js")]
    #[test]
    fn typescript_7_in_the_project_does_not_hide_the_usable_one() {
        let d = tmp("ts7");
        write(&d, "a.ts", "x\n");
        write(&d, "node_modules/typescript/package.json", "{}");
        // `npm -g`: TypeScript beside the server.
        fs::create_dir_all(d.join("typescript/lib")).unwrap();
        fs::write(d.join("typescript/lib/tsserver.js"), "").unwrap();
        let script = d.join("typescript-language-server");
        let bin = Path::new(env!("CARGO_BIN_EXE_myde")).with_file_name("examples/fake_lsp");
        fs::copy(bin, &script).unwrap();
        let json = d.join("s.json");
        fs::write(&json, json!({"record": d.join("record.txt").display().to_string()}).to_string()).unwrap();
        let cfg = format!(
            "[lsp.typescript]\ncommand = [{:?}, {:?}]\n",
            script.display().to_string(),
            json.display().to_string()
        );
        let mut a = app(&d, &["a.ts"], &cfg);
        assert!(pump(&mut a, |a| a.lsp.is_ready()));
        assert!(record(&d).contains("typescript/lib/tsserver.js"), "{}", record(&d));
        let _ = fs::remove_dir_all(d);
    }

    /// `rustc` of rustup downloads the toolchain of the project first: the editor stood still.
    #[cfg(feature = "lang-rust")]
    #[test]
    fn a_slow_rustc_does_not_block_the_editor() {
        const CHILD: &str = "MYDE_QA2_SLOW_RUSTC";
        if std::env::var_os(CHILD).is_some() {
            let d = tmp("slowrustc");
            write(&d, "Cargo.toml", "[package]\n");
            write(&d, "a.rs", "x\n");
            let cfg = fake(&d, "rust", "rust-analyzer", json!({}));
            let start = Instant::now();
            let _a = app(&d, &["a.rs"], &cfg);
            let took = start.elapsed();
            let _ = fs::remove_dir_all(d);
            assert!(took < Duration::from_secs(3), "{took:?}");
            return;
        }
        use std::os::unix::fs::PermissionsExt;
        let d = tmp("rustc");
        fs::write(d.join("rustc"), "#!/bin/sh\nexec sleep 4\n").unwrap();
        fs::set_permissions(d.join("rustc"), fs::Permissions::from_mode(0o755)).unwrap();
        // Another PATH needs another process.
        let path = format!("{}:{}", d.display(), std::env::var("PATH").unwrap());
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "server::a_slow_rustc_does_not_block_the_editor"])
            .env("PATH", path)
            .env(CHILD, "1")
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stdout));
        let _ = fs::remove_dir_all(d);
    }
}

/// `[lsp.py]` did nothing, and nothing said so.
#[test]
fn unknown_languages_in_the_settings_are_named() {
    let d = tmp("unknown");
    for (cfg, bad) in [
        ("[lsp.py]\ncommand = [\"pylsp\"]\n", Some("[lsp.py]")),
        ("[format.shell]\ncommand = [\"shfmt\"]\n", Some("[format.shell]")),
        ("[lsp.python]\ncommand = [\"pylsp\"]\n[format.shellscript]\ncommand = []\n[lsp]\ncommand = []\n", None),
    ] {
        fs::write(d.join("config/config.toml"), cfg).unwrap();
        let (_, err) = myde::config::Config::load(&d.join("config"));
        match bad {
            Some(b) => assert!(err.as_ref().is_some_and(|e| e.contains(b)), "{cfg}: {err:?}"),
            None => assert_eq!(err, None, "{cfg}"),
        }
    }
    let _ = fs::remove_dir_all(d);
}

#[cfg(all(feature = "format", feature = "lang-python"))]
mod formatter {
    use super::*;

    /// Formats `text` with the shell command `sh` as formatter.
    fn formatted(name: &str, text: &str, sh: &str, marker: &str) -> (PathBuf, App) {
        let d = tmp(name);
        write(&d, "a.py", text);
        let mut a = app(&d, &["a.py"], &format!("[format.python]\ncommand = [\"sh\", \"-c\", {sh:?}]\n"));
        caret(&mut a, marker, 1);
        key(&mut a, KeyCode::Char('l'), M::CONTROL | M::ALT);
        (d, a)
    }

    fn caret_at(a: &App) -> String {
        let doc = &a.docs[a.active].doc;
        let h = doc.sels().primary().head;
        let rope = doc.rope();
        rope.slice(h - 1..(h + 3).min(rope.len_chars())).to_string()
    }

    /// Changes above and below: the caret jumped to the first one, the top of the file.
    #[test]
    fn the_caret_stays_at_its_code() {
        let src = "a  = 1\nb = 2\nc  =  (mitte,  ende)\nd  = 4\n";
        for (marker, want) in [("b =", "b = "), ("mitte", "mitt"), ("ende", "ende")] {
            let (d, a) = formatted("caret", src, "tr -s ' '", marker);
            assert_eq!(text(&a), "a = 1\nb = 2\nc = (mitte, ende)\nd = 4\n");
            assert_eq!(caret_at(&a), want);
            let _ = fs::remove_dir_all(d);
        }
    }

    /// sqlformat prints no line break after the last line.
    #[test]
    fn the_last_line_break_stays() {
        let (d, a) = formatted("eol", "a  = 1\n", "printf 'a = 1'", "a");
        assert_eq!(text(&a), "a = 1\n");
        let _ = fs::remove_dir_all(d);
        // Missing in the file, added by the formatter: the last line is otherwise the same.
        for (src, want) in [("a = 1", "a = 1\n"), ("a  = 1\nb = 2\nc = 3", "a = 1\nb = 2\nc = 3\n")] {
            let (d, a) = formatted("eol-new", src, "tr -s ' '; echo", "a");
            assert_eq!(text(&a), want);
            let _ = fs::remove_dir_all(d);
        }
        let (d, a) = formatted("eol-crlf", "a = 1\n", "printf 'a = 1\\r\\n'", "a");
        assert_eq!(a.status(), Some("Bereits formatiert"));
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn a_missing_formatter_is_named_with_its_source() {
        let run = |cmd: &str, dir: &str| myde::format::pipe(&[cmd.to_string()], "x", Path::new(dir)).unwrap_err();
        let m = run("/gibt/es/nicht/black", "/");
        assert!(m.contains("/gibt/es/nicht/black gibt es nicht"), "{m}");
        assert!(myde::format::missing("black").contains("apt install black"));
        assert!(myde::format::missing("prettier").contains("npm install -g prettier"));
        assert!(myde::format::missing("foo").contains("foo nicht gefunden"));
        // A new file in a folder that does not exist yet: the program is there.
        let d = tmp("newdir");
        let mut a = app(&d, &["neu/a.py"], "[format.python]\ncommand = [\"tr\", \"-s\", \" \"]\n");
        for c in "x  y".chars() {
            key(&mut a, KeyCode::Char(c), M::NONE);
        }
        key(&mut a, KeyCode::Char('l'), M::CONTROL | M::ALT);
        assert_eq!(text(&a), "x y", "{:?}", a.status());
        let _ = fs::remove_dir_all(d);
    }

    /// `cargo fmt` takes the edition from Cargo.toml: with another one myDE formatted differently
    /// (2024 sorts names in another way) or not at all (2015: `async` is a name).
    #[cfg(feature = "lang-rust")]
    #[test]
    fn rustfmt_gets_the_edition_of_the_package() {
        let d = tmp("edition");
        let f = write(&d, "m/src/main.rs", "");
        let edition = || myde::format::rust_edition(&f);
        assert_eq!(edition(), "2021", "no Cargo.toml");
        write(&d, "m/Cargo.toml", "[package]\nname = \"m\"\nedition = \"2024\"\n");
        assert_eq!(edition(), "2024");
        write(&d, "m/Cargo.toml", "[package]\nname = \"m\"\n");
        assert_eq!(edition(), "2015");
        write(&d, "m/Cargo.toml", "[package]\nname = \"m\"\nedition.workspace = true\n");
        write(&d, "Cargo.toml", "[workspace]\nmembers = [\"m\"]\n[workspace.package]\nedition = \"2018\"\n");
        assert_eq!(edition(), "2018");
        write(&d, "m/Cargo.toml", "[package]\nedition = \"--config-path=/x\"\n");
        assert_eq!(edition(), "2021", "only a year");
        let _ = fs::remove_dir_all(d);
    }
}

/// Ctrl+B without a server knew only C's symbols and blamed clangd.
#[cfg(feature = "lang-python")]
#[test]
fn ctrl_b_without_a_server_finds_symbols_of_the_language() {
    let d = tmp("ctrlb");
    write(&d, "lib.py", "# x\ndef quadrat(z):\n    return z * z\n");
    write(&d, "falsch.c", "int quadrat(int z) { return z; }\n");
    write(&d, "a.py", "from lib import quadrat\n\nprint(quadrat(3), fehlt)\n");
    let mut a = app(&d, &["a.py"], "[lsp]\ncommand = []\n");
    caret(&mut a, "fehlt", 1);
    key(&mut a, KeyCode::Char('b'), M::CONTROL);
    assert!(a.status().is_some_and(|s| s.contains("fehlt") && s.contains("pylsp")), "{:?}", a.status());
    caret(&mut a, "quadrat(3", 1);
    key(&mut a, KeyCode::Char('b'), M::CONTROL);
    assert!(a.docs[a.active].doc.path.ends_with("lib.py"), "{:?}", a.status());
    assert_eq!(a.docs[a.active].doc.sels().primary().head, 8);
    let _ = fs::remove_dir_all(d);
}
