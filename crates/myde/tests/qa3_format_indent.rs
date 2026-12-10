//! QA round 3: shfmt and prettier get the editor's indentation unless the project has a config of
//! its own. One test in its own program: it puts fake formatters first in PATH.

#![cfg(all(feature = "format", feature = "lang-shell", feature = "lang-js"))]

use myde::app::{App, Options};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-qa3-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(d.join("config")).unwrap();
    d
}

/// The text after Ctrl+Alt+L on `file` (written with `text`) in folder `d`: the fake formatter
/// prints the arguments it got.
fn formatted(d: &Path, config: &str, file: &str, text: &str) -> String {
    fs::write(d.join("config/config.toml"), format!("[lsp]\ncommand = []\n{config}")).unwrap();
    let path = d.join(file);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, text).unwrap();
    let mut a = App::new(Options {
        files: vec![path],
        state_dir: d.join(format!("state-{}", file.len() + config.len())),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    myde::actions::dispatch(&mut a, "ReformatCode");
    let doc = &a.docs[a.active].doc;
    doc.rope().to_string().trim_end().to_string()
}

#[test]
fn shfmt_and_prettier_indent_like_the_editor_unless_the_project_says_otherwise() {
    let bin = tmp("fakebin");
    for exe in ["shfmt", "prettier"] {
        let p = bin.join(exe);
        fs::write(&p, "#!/bin/sh\ncat > /dev/null\necho \"args: $*\"\n").unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default());
    // SAFETY: the only test of this program; no other thread reads the environment yet.
    unsafe { std::env::set_var("PATH", path) };

    let d = tmp("fmt");
    assert_eq!(formatted(&d, "", "a.sh", "echo a\n"), "args: -i 4");
    assert_eq!(formatted(&d, "[editor]\nindent_size = 2\n", "b.sh", "echo a\n"), "args: -i 2");
    assert_eq!(formatted(&d, "", "c.sh", "if x; then\n\techo a\nfi\n"), "args: -i 0", "a file indented with tabs");
    let js = |f: &str| format!("args: --no-config --stdin-filepath {} ", d.join(f).display());
    assert_eq!(formatted(&d, "", "a.js", "f()\n"), js("a.js") + "--tab-width 4");
    assert_eq!(formatted(&d, "[editor]\nuse_tabs = true\n", "b.js", "f()\n"), js("b.js") + "--use-tabs --tab-width 4");
    // The user's own command is left alone.
    assert_eq!(formatted(&d, "[format.shellscript]\ncommand = [\"shfmt\"]\n", "d.sh", "echo a\n"), "args:");

    // A project config: shfmt reads .editorconfig only without flags; prettier's own files.
    let p = tmp("fmt-own");
    fs::write(p.join(".editorconfig"), "root = true\n[*]\nindent_size = 3\n").unwrap();
    assert_eq!(formatted(&p, "", "sub/a.sh", "echo a\n"), format!("args: --filename {}", p.join("sub/a.sh").display()));
    let q = tmp("fmt-prettierrc");
    fs::write(q.join(".prettierrc.json"), "{}\n").unwrap();
    assert_eq!(
        formatted(&q, "", "a.js", "f()\n"),
        format!("args: --no-config --stdin-filepath {}", q.join("a.js").display())
    );
}
