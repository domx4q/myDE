//! QA round 4: prettier gets the indentation of the project's `.editorconfig` (read by myDE, data
//! only; prettier keeps `--no-config`), shfmt reads it itself. One test in its own program: it
//! puts fake formatters first in PATH that print the arguments they got.

#![cfg(all(feature = "format", feature = "lang-shell", feature = "lang-js"))]

use myde::app::{App, Options};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-qa4-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(d.join("config")).unwrap();
    d
}

/// A project folder with these `.editorconfig` files (relative path, text).
fn project(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let d = tmp(name);
    for (path, text) in files {
        let p = d.join(path);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }
    d
}

/// The arguments the fake formatter got after Ctrl+Alt+L on `file` in `d`, without the fixed
/// `--no-config --stdin-filepath <file>` of prettier.
fn args(d: &Path, config: &str, file: &str) -> String {
    args_for(d, config, file, "x\n")
}

/// `args` for a file with `text`.
fn args_for(d: &Path, config: &str, file: &str, text: &str) -> String {
    fs::write(d.join("config/config.toml"), format!("[lsp]\ncommand = []\n{config}")).unwrap();
    let path = d.join(file);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, text).unwrap();
    let mut a = App::new(Options {
        files: vec![path.clone()],
        state_dir: d.join(format!("state-{}", file.len() + config.len())),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    myde::actions::dispatch(&mut a, "ReformatCode");
    let out = a.docs[a.active].doc.rope().to_string();
    let out = out.trim_end().strip_prefix("args:").unwrap_or(&out).trim().to_string();
    let fixed = format!("--no-config --stdin-filepath {}", path.display());
    out.strip_prefix(&fixed).map_or(out.clone(), |r| r.trim().to_string())
}

#[test]
fn prettier_takes_the_indentation_of_the_editorconfig() {
    let bin = tmp("fakebin");
    for exe in ["shfmt", "prettier"] {
        let p = bin.join(exe);
        fs::write(&p, "#!/bin/sh\ncat > /dev/null\necho \"args: $*\"\n").unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default());
    // SAFETY: the only test of this program; no other thread reads the environment yet.
    unsafe { std::env::set_var("PATH", path) };

    // Tabs from a section with alternatives; `tab_width` is the width of a tab.
    let d = project("tabs", &[(".editorconfig", "root = true\n\n[*.{js,ts}]\nindent_style = tab\ntab_width = 8\n")]);
    assert_eq!(args(&d, "", "a.js"), "--use-tabs --tab-width 8");
    assert_eq!(args(&d, "", "src/b.ts"), "--use-tabs --tab-width 8", "a glob without / matches in subfolders");
    // `[*]`, comments, upper case and an inline comment; the editor's spaces stay.
    let d = project("all", &[(".editorconfig", "# Projekt\nroot = true\n; alle\n[*]\nIndent_Size = 3 # drei\n")]);
    assert_eq!(args(&d, "", "a.js"), "--tab-width 3");
    // `indent_size = tab`: tabs of `tab_width`.
    let d = project("sizetab", &[(".editorconfig", "root = true\n[*]\nindent_size = tab\ntab_width = 2\n")]);
    assert_eq!(args(&d, "", "a.js"), "--use-tabs --tab-width 2");
    // The closer file and the later section win; `root = true` ends the search.
    let d = project(
        "nested",
        &[
            ("top/.editorconfig", "root = true\n[*]\nindent_style = space\nindent_size = 3\n[*.ts]\nindent_size = 5\n"),
            ("top/sub/.editorconfig", "[*.js]\nindent_size = 6\n"),
            ("top/own/.editorconfig", "root = true\n[*.ts]\nindent_size = 7\n"),
        ],
    );
    assert_eq!(args(&d, "", "top/a.js"), "--tab-width 3");
    assert_eq!(args(&d, "", "top/a.ts"), "--tab-width 5");
    assert_eq!(args(&d, "", "top/sub/a.js"), "--tab-width 6");
    assert_eq!(args(&d, "", "top/sub/a.ts"), "--tab-width 5");
    assert_eq!(args(&d, "", "top/own/a.js"), "--tab-width 4", "root = true below: top/ does not count");
    assert_eq!(args(&d, "", "top/own/a.ts"), "--tab-width 7");
    // Path globs: relative to the file's folder; `**` also over folders.
    let d = project(
        "paths",
        &[(
            ".editorconfig",
            "root = true\n[lib/**.js]\nindent_size = 5\n[/web/*.js]\nindent_size = 6\n[[xb].js]\nindent_size = 2\n",
        )],
    );
    assert_eq!(args(&d, "", "lib/x/y/a.js"), "--tab-width 5");
    assert_eq!(args(&d, "", "web/c.js"), "--tab-width 6");
    assert_eq!(args(&d, "", "web/x/c.js"), "--tab-width 4");
    assert_eq!(args(&d, "", "b.js"), "--tab-width 2");
    assert_eq!(args(&d, "", "c.js"), "--tab-width 4");
    // No section for the file: the editor's indentation as before.
    let d = project("other", &[(".editorconfig", "root = true\n[*.py]\nindent_size = 2\n")]);
    assert_eq!(args(&d, "[editor]\nuse_tabs = true\n", "a.js"), "--use-tabs --tab-width 4");
    // prettier's own files (not read: --no-config) and the user's command still get nothing.
    let d = project("rc", &[(".editorconfig", "root = true\n[*]\nindent_size = 3\n"), (".prettierrc", "{}\n")]);
    assert_eq!(args(&d, "", "a.js"), "");
    let d = project("own", &[(".editorconfig", "root = true\n[*]\nindent_size = 3\n")]);
    assert_eq!(args(&d, "[format.javascript]\ncommand = [\"prettier\"]\n", "a.js"), "");

    // shfmt reads the .editorconfig itself, but on stdin only with the file's name for `[*.sh]`.
    let d = project("sh", &[(".editorconfig", "root = true\n[*.sh]\nindent_style = space\nindent_size = 2\n")]);
    assert_eq!(args(&d, "", "a.sh"), format!("--filename {}", d.join("a.sh").display()));
    // Nothing for shell scripts in it: the editor's indentation instead of shfmt's tabs.
    // QA5: the formatter indents like the editor: a file indented with tabs keeps them.
    let tabbed = "f() {\n\tx\n}\n";
    assert_eq!(args_for(&d, "", "t.sh", tabbed), "-i 0");
    let d = project("js-tabbed", &[(".editorconfig", "root = true\n[*]\nindent_style = space\nindent_size = 2\n")]);
    assert_eq!(args_for(&d, "", "a.js", tabbed), "--use-tabs --tab-width 2");
    assert_eq!(args_for(&d, "", "b.js", "f() {\n  x\n}\n"), "--tab-width 2");
    let d = project("sh-other", &[(".editorconfig", "root = true\n[*]\ncharset = utf-8\n[*.py]\nindent_size = 2\n")]);
    assert_eq!(args(&d, "", "a.sh"), "-i 4");
}
