//! QA round 6: `max_line_length` of the project's `.editorconfig` is the line length the
//! formatters get, unless the project configures the formatter itself (its file wins) or
//! config.toml names the command. One test in its own program: it puts fake formatters first in
//! PATH that print the arguments they got.

#![cfg(all(
    feature = "format",
    feature = "lang-python",
    feature = "lang-rust",
    feature = "lang-js",
    feature = "lang-shell"
))]

use myde::app::{App, Options};
use myde_core::Settings;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

/// A project folder with these files (relative path, text).
fn project(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-qa6-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(d.join("config")).unwrap();
    for (path, text) in files {
        let p = d.join(path);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }
    d
}

/// The arguments the fake formatter got after Ctrl+Alt+L on `file` in `d`, without the fixed ones
/// of the language's default command.
fn args(d: &Path, config: &str, file: &str) -> String {
    fs::write(d.join("config/config.toml"), format!("[lsp]\ncommand = []\n{config}")).unwrap();
    let path = d.join(file);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, "x\n").unwrap();
    let mut a = App::new(Options {
        files: vec![path.clone()],
        state_dir: d.join(format!("state-{}", file.len() + config.len())),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    myde::actions::dispatch(&mut a, "ReformatCode");
    let out = a.docs[a.active].doc.rope().to_string();
    let out = out.trim_end().strip_prefix("args:").unwrap_or(&out).trim().to_string();
    let fixed = [
        format!("--no-config --stdin-filepath {}", path.display()),
        "--emit stdout --edition 2021".into(),
        "-q -".into(),
    ];
    let rest = fixed.iter().find_map(|f| out.strip_prefix(f.as_str()));
    rest.map_or(out.clone(), |r| r.trim().to_string())
}

const EC: &str = "root = true\n[*]\nmax_line_length = 100\n";

#[test]
fn formatters_take_the_line_length_of_the_editorconfig() {
    let bin = project("fakebin", &[]);
    for exe in ["black", "rustfmt", "prettier", "shfmt"] {
        let p = bin.join(exe);
        fs::write(&p, "#!/bin/sh\ncat > /dev/null\necho \"args: $*\"\n").unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default());
    // SAFETY: the only test of this program that starts programs; std locks the environment.
    unsafe { std::env::set_var("PATH", path) };

    let d = project("all", &[(".editorconfig", EC)]);
    assert_eq!(args(&d, "", "a.py"), "-l 100");
    assert_eq!(args(&d, "", "a.rs"), "--config max_width=100");
    assert_eq!(args(&d, "", "a.js"), "--tab-width 4 --print-width 100");
    assert_eq!(args(&d, "", "a.sh"), "-i 4", "shfmt has no line length");
    // A command from config.toml gets no flags.
    assert_eq!(args(&d, "[format.python]\ncommand = [\"black\"]\n", "a.py"), "");

    // The project's own formatter configuration wins: no flag that would beat it.
    let black = "[tool.black]\nline-length = 70\n";
    let d = project("black", &[(".editorconfig", EC), ("pyproject.toml", black)]);
    assert_eq!(args(&d, "", "src/a.py"), "");
    let d = project("pyproject", &[(".editorconfig", EC), ("pyproject.toml", "[project]\nname = \"x\"\n")]);
    assert_eq!(args(&d, "", "a.py"), "-l 100", "a pyproject.toml without [tool.black]");
    for own in ["rustfmt.toml", ".rustfmt.toml"] {
        let d = project("rustfmt", &[(".editorconfig", EC), (own, "max_width = 70\n")]);
        assert_eq!(args(&d, "", "src/a.rs"), "", "{own}");
    }
    let d = project("prettierrc", &[(".editorconfig", EC), (".prettierrc", "{}\n")]);
    assert_eq!(args(&d, "", "a.js"), "");

    // `off` means the formatter's own, also against an outer value; only the matching section.
    let d = project("off", &[(".editorconfig", "root = true\n[*]\nmax_line_length = off\n")]);
    assert_eq!(args(&d, "", "a.py"), "");
    let d = project("nested", &[(".editorconfig", EC), ("sub/.editorconfig", "[*.py]\nmax_line_length = off\n")]);
    assert_eq!(args(&d, "", "sub/a.py"), "");
    assert_eq!(args(&d, "", "sub/a.rs"), "--config max_width=100");
    let d = project("glob", &[(".editorconfig", "root = true\n[*.py]\nmax_line_length = 79\n")]);
    assert_eq!(args(&d, "", "a.py"), "-l 79");
    assert_eq!(args(&d, "", "a.rs"), "");
}

#[test]
fn clang_format_gets_the_column_limit_in_its_built_style() {
    let st = Settings::default();
    let style = |d: &Path, configured: &str| myde::format::style_arg(&d.join("a.c"), configured, &st);
    let d = project("clang", &[(".editorconfig", EC)]);
    assert!(style(&d, "").contains("ColumnLimit: 100,"), "{}", style(&d, ""));
    assert_eq!(style(&d, "Google"), "--style=Google", "a configured style stays as it is");
    let d = project("clang-off", &[(".editorconfig", "root = true\n[*]\nmax_line_length = off\n")]);
    assert!(style(&d, "").contains("ColumnLimit: 120,"), "off: myDE's own");
    let d = project("clang-file", &[(".editorconfig", EC), (".clang-format", "BasedOnStyle: GNU\n")]);
    assert_eq!(style(&d, ""), "--style=file");
    let d = project("clang-huge", &[(".editorconfig", "root = true\n[*]\nmax_line_length = 99999999999\n")]);
    assert!(style(&d, "").contains("ColumnLimit: 1000,"), "{}", style(&d, ""));
}
