//! The way onto the exam PCs: build scripts, the installer for all users, `--check` and the links
//! in the documentation.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const REPO: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde qa2-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(&d).unwrap();
    d
}

fn script(path: &Path, body: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, body).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

/// Another test thread may fork while a script is still open for writing: exec then says ETXTBSY.
fn output(cmd: &mut Command) -> Output {
    for _ in 0..100 {
        match cmd.output() {
            Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy => {
                std::thread::sleep(std::time::Duration::from_millis(10))
            }
            r => return r.unwrap(),
        }
    }
    panic!("script stays busy")
}

fn text(out: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr))
}

fn has(tools: &[&str]) -> bool {
    let ok = tools.iter().all(|t| Command::new(t).arg("--version").output().is_ok());
    if !ok {
        eprintln!("{tools:?} fehlt – Test übersprungen");
    }
    ok
}

/// What the scripts need from the repository, with a fake cargo (writes its arguments to
/// `cargo.log` and "builds" small files) and a fake rustc for an ARM machine.
fn fake_repo(name: &str) -> PathBuf {
    let root = tmp(name);
    let repo = root.join("repo");
    for dir in ["scripts", "dist", "dist/kitty", "dist/licenses"] {
        fs::create_dir_all(repo.join(dir)).unwrap();
        for e in fs::read_dir(Path::new(REPO).join(dir)).unwrap().flatten().filter(|e| e.path().is_file()) {
            fs::copy(e.path(), repo.join(dir).join(e.file_name())).unwrap();
        }
    }
    fs::create_dir_all(repo.join("docs")).unwrap();
    for f in ["README.md", "LICENSE", "Cargo.toml", "docs/anleitung.md"] {
        fs::copy(Path::new(REPO).join(f), repo.join(f)).unwrap();
    }
    script(
        &root.join("bin/cargo"),
        &format!(
            "#!/bin/sh\necho \"$*\" >>'{}'\ncase \"$*\" in\n\
             *metadata*) echo '{{\"packages\": [], \"workspace_members\": []}}' ;;\n\
             build*) echo \"notes=${{MYDE_EMBED_NOTES:-}}\" >>'{}'\n\
             for d in release x86_64-unknown-linux-musl/release; do mkdir -p \"$CARGO_TARGET_DIR/$d\"\n\
             for p in myde myde-gui; do echo $p >\"$CARGO_TARGET_DIR/$d/$p\"; done; done ;;\n\
             esac\n",
            root.join("cargo.log").display(),
            root.join("cargo.log").display()
        ),
    );
    script(
        &root.join("bin/rustc"),
        "#!/bin/sh\ncase $1 in -vV) echo 'host: aarch64-unknown-linux-gnu' ;; *) echo 'rustc 1.85.1 (test)' ;; esac\n",
    );
    root
}

fn system_build(root: &Path) -> Command {
    let mut c = Command::new(root.join("repo/scripts/system-build.sh"));
    c.env("PATH", format!("{}:/usr/bin:/bin", root.join("bin").display()))
        .env_remove("MYDE_FEATURES")
        .env_remove("MYDE_EMBED_NOTES")
        .env_remove("MYDE_PKG_OUT");
    c
}

const BUILD_TOOLS: &[&str] = &["git", "python3", "cc"];

/// MYDE_PKG_OUT may be the desktop, and a folder `myde` there the user's own (homework, or an
/// unpacked archive with changed settings).
#[test]
fn system_build_never_deletes_a_foreign_folder() {
    if !has(BUILD_TOOLS) {
        return;
    }
    let root = fake_repo("foreign");
    let desk = root.join("desk");
    fs::create_dir_all(desk.join("myde")).unwrap();
    fs::write(desk.join("myde/hausarbeit.c"), "int x;\n").unwrap();
    let out = output(system_build(&root).env("MYDE_PKG_OUT", &desk));
    assert!(desk.join("myde/hausarbeit.c").exists(), "deleted: {}", text(&out));
    assert!(!out.status.success());
    assert!(text(&out).contains("desk/myde"), "names the folder: {}", text(&out));
    assert!(!root.join("cargo.log").exists(), "says so before the long build");

    // Its own output of the last run is replaced, until somebody puts a file into it.
    let own = root.join("own");
    for _ in 0..2 {
        let out = output(system_build(&root).env("MYDE_PKG_OUT", &own));
        assert!(out.status.success(), "{}", text(&out));
    }
    std::thread::sleep(std::time::Duration::from_millis(20));
    fs::write(own.join("myde/notiz.md"), "wichtig\n").unwrap();
    let out = output(system_build(&root).env("MYDE_PKG_OUT", &own));
    assert!(!out.status.success());
    assert!(own.join("myde/notiz.md").exists());
}

#[test]
fn release_never_deletes_a_foreign_folder() {
    if !has(&["git", "python3", "zip"]) {
        return;
    }
    let root = tmp("release-foreign");
    script(&root.join("fake-myde"), "#!/bin/sh\n");
    fs::create_dir_all(root.join("desk/myde/config")).unwrap();
    fs::write(root.join("desk/myde/config/config.toml"), "# meine\n").unwrap();
    let out = output(
        Command::new(format!("{REPO}/scripts/release.sh"))
            .env("MYDE_BIN", root.join("fake-myde"))
            .env("MYDE_PKG_OUT", root.join("desk"))
            .env("XDG_CONFIG_HOME", root.join("xdg")),
    );
    assert_eq!(fs::read_to_string(root.join("desk/myde/config/config.toml")).unwrap(), "# meine\n");
    assert!(!out.status.success());
    assert!(text(&out).contains("desk/myde"), "{}", text(&out));
}

#[test]
fn relative_output_folder_belongs_to_the_callers_folder() {
    if !has(BUILD_TOOLS) {
        return;
    }
    let root = fake_repo("relative");
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .current_dir(root.join("repo"))
            .args(["-c", "user.name=t", "-c", "user.email=t@example.org", "-c", "commit.gpgsign=false"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", text(&out));
    };
    git(&["init", "-q"]);
    git(&["add", "."]);
    git(&["commit", "-qm", "x"]);
    let out = output(system_build(&root).current_dir(&root).env("MYDE_PKG_OUT", "aus"));
    assert!(out.status.success(), "{}", text(&out));
    assert!(root.join("aus/myde/myde-quellcode.tar.gz").exists());
    assert!(root.join("aus/myde-system.tar.gz").exists());
}

/// Cargo takes lists with commas too; myde-gui needs `myde/` before every single name.
#[test]
fn feature_lists_may_use_commas() {
    if !has(BUILD_TOOLS) {
        return;
    }
    let root = fake_repo("commas");
    let out = output(system_build(&root).env("MYDE_FEATURES", "lsp,run, notes"));
    assert!(out.status.success(), "{}", text(&out));
    let log = fs::read_to_string(root.join("cargo.log")).unwrap();
    let gui = log.lines().find(|l| l.starts_with("build") && l.contains("myde-gui")).expect("gui build");
    assert!(gui.contains("myde/lsp myde/run myde/notes"), "{gui}");
}

/// The build script of the crate runs in another folder than the caller.
#[test]
fn relative_notes_folder_reaches_the_build() {
    let root = fake_repo("notes");
    script(&root.join("bin/rustup"), "#!/bin/sh\n");
    fs::create_dir_all(root.join("notizen")).unwrap();
    let out = output(
        Command::new(root.join("repo/scripts/repro.sh"))
            .current_dir(&root)
            .env("PATH", format!("{}:/usr/bin:/bin", root.join("bin").display()))
            .env("MYDE_EMBED_NOTES", "notizen")
            .env_remove("MYDE_TARGET"),
    );
    assert!(out.status.success(), "{}", text(&out));
    let log = fs::read_to_string(root.join("cargo.log")).unwrap();
    assert!(log.contains(&format!("notes={}\n", root.join("notizen").display())), "{log}");
}

#[test]
fn license_list_is_made_for_this_machine() {
    if !has(BUILD_TOOLS) {
        return;
    }
    let root = fake_repo("arm");
    let out = output(system_build(&root).arg("--no-gui"));
    assert!(out.status.success(), "{}", text(&out));
    let log = fs::read_to_string(root.join("cargo.log")).unwrap();
    let tree = log.lines().find(|l| l.starts_with("tree")).expect("license list");
    assert!(tree.contains("--target aarch64-unknown-linux-gnu"), "{tree}");
}

/// Git refuses a repository of another user: the folder is packed as it is, but `.git/config` may
/// hold an access token.
#[test]
fn packed_source_never_contains_the_git_folder() {
    if !has(BUILD_TOOLS) {
        return;
    }
    let root = fake_repo("dotgit");
    fs::create_dir_all(root.join("repo/.git")).unwrap();
    fs::write(root.join("repo/.git/config"), "token\n").unwrap();
    let out = output(system_build(&root).arg("--no-gui"));
    assert!(out.status.success(), "{}", text(&out));
    let tar = root.join("repo/target/system-pkg/myde/myde-quellcode.tar.gz");
    let list = text(&Command::new("tar").arg("-tzf").arg(tar).output().unwrap());
    assert!(list.lines().any(|l| l == "myde-quellcode/Cargo.toml"), "{list}");
    assert!(!list.contains("/.git/"), "{list}");
}

/// A folder as system-build.sh makes it.
fn system_pkg(name: &str, gui: bool) -> PathBuf {
    let root = tmp(name);
    let pkg = root.join("pkg");
    script(&pkg.join("install-system.sh"), include_str!("../../../dist/install-system.sh"));
    for p in ["myde", "myde-kitty"] {
        script(&pkg.join(p), "#!/bin/sh\n");
    }
    if gui {
        script(&pkg.join("myde-gui"), "#!/bin/sh\n");
    }
    fs::write(pkg.join("kitty.conf"), "\n").unwrap();
    fs::write(pkg.join("myDE-Anleitung.md"), "\n").unwrap();
    root
}

#[test]
fn system_install_into_a_relative_folder_writes_a_working_menu_entry() {
    let root = system_pkg("prefix", true);
    let out = output(Command::new(root.join("pkg/install-system.sh")).arg("ziel").current_dir(&root));
    assert!(out.status.success(), "{}", text(&out));
    let entry = fs::read_to_string(root.join("ziel/share/applications/myde.desktop")).unwrap();
    let exec = entry.lines().find_map(|l| l.strip_prefix("Exec=")).expect("Exec");
    assert_eq!(exec, format!("\"{}\" %F", root.join("ziel/bin/myde-gui").display()));
    assert!(text(&out).contains("myDE-Anleitung.md"), "says where the manual is: {}", text(&out));
}

#[test]
fn system_install_names_an_old_window_program_it_does_not_replace() {
    let root = system_pkg("old-gui", false);
    let run = || output(Command::new(root.join("pkg/install-system.sh")).arg(root.join("ziel")));
    let out = run();
    assert!(out.status.success() && !text(&out).contains("myde-gui"), "{}", text(&out));
    script(&root.join("ziel/bin/myde-gui"), "#!/bin/sh\necho alt\n");
    let out = run();
    assert!(out.status.success(), "{}", text(&out));
    assert!(text(&out).contains("Hinweis") && text(&out).contains("ziel/bin/myde-gui"), "{}", text(&out));
}

#[test]
fn system_install_explains_options_and_missing_rights() {
    let root = system_pkg("rights", true);
    let out = output(Command::new(root.join("pkg/install-system.sh")).arg("--help").current_dir(&root));
    assert_eq!(out.status.code(), Some(2), "{}", text(&out));
    assert!(text(&out).contains("Aufruf:"), "{}", text(&out));
    // SAFETY: geteuid has no preconditions.
    if unsafe { libc::geteuid() } == 0 {
        return; // root may write everywhere
    }
    let locked = root.join("locked");
    fs::create_dir(&locked).unwrap();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o555)).unwrap();
    let out = output(Command::new(root.join("pkg/install-system.sh")).arg(locked.join("ziel")));
    assert!(!out.status.success());
    assert!(text(&out).contains("sudo"), "{}", text(&out));
}

/// `myde --check` with only `path` and no settings.
#[cfg(feature = "alltag")]
fn check(path: &Path, root: &Path) -> String {
    let out = output(
        Command::new(env!("CARGO_BIN_EXE_myde"))
            .arg("--check")
            .env("PATH", path)
            .env("MYDE_CONFIG_DIR", root.join("config"))
            .env("MYDE_STATE_DIR", root.join("state")),
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// The exam PCs get their packages once: a package that only shows up after the first ones are
/// installed (rust-src after rust-analyzer, tsc after node) would be missing for good.
#[cfg(feature = "alltag")]
#[test]
fn check_names_follow_up_packages_at_once() {
    let root = tmp("check-all");
    fs::create_dir_all(root.join("empty")).unwrap();
    let s = check(&root.join("empty"), &root);
    let apt = s.lines().last().unwrap_or_default();
    for pkg in ["rust-analyzer", "rust-src", "nodejs", "node-typescript", "python3-pylsp", "python3-pyflakes"] {
        assert!(apt.split(' ').any(|p| p == pkg), "{pkg} fehlt: {apt}");
    }
}

/// gopls knows `gopls version`, not `--version`.
#[cfg(feature = "alltag")]
#[test]
fn check_accepts_an_installed_gopls() {
    let root = tmp("check-gopls");
    script(
        &root.join("bin/gopls"),
        "#!/bin/sh\n[ \"$1\" = version ] && echo 'golang.org/x/tools/gopls v0.16.1' && exit 0\n\
         echo 'flag provided but not defined: -version' >&2\nexit 2\n",
    );
    let s = check(&root.join("bin"), &root);
    assert!(s.lines().any(|l| l.starts_with("✓ gopls ") && l.contains("einschalten")), "{s}");
    fs::create_dir_all(root.join("config")).unwrap();
    fs::write(root.join("config/config.toml"), "[lsp.go]\ncommand = [\"gopls\"]\n").unwrap();
    let s = check(&root.join("bin"), &root);
    assert!(s.lines().any(|l| l.starts_with("✓ gopls ") && l.contains("v0.16.1")), "{s}");
}

/// GitHub's anchor of a heading: lower case, punctuation dropped, every space a hyphen.
fn anchor(heading: &str) -> String {
    heading
        .trim()
        .to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric() || " -_".contains(*c))
        .map(|c| if c == ' ' { '-' } else { c })
        .collect()
}

#[test]
fn links_in_the_documentation_lead_somewhere() {
    let mut dead = Vec::new();
    for file in
        ["README.md", "CONTRIBUTING.md", "SECURITY.md", "docs/anleitung.md", "docs/bauen.md", "docs/features.md"]
    {
        let path = Path::new(REPO).join(file);
        let body = fs::read_to_string(&path).unwrap();
        for link in body.split("](").skip(1).filter_map(|p| p.split(')').next()) {
            if link.starts_with("http") {
                continue;
            }
            let (to, part) = link.split_once('#').unwrap_or((link, ""));
            let target = if to.is_empty() { path.clone() } else { path.parent().unwrap().join(to) };
            let found = target.exists()
                && (part.is_empty()
                    || fs::read_to_string(&target)
                        .unwrap()
                        .lines()
                        .any(|l| l.starts_with('#') && anchor(l.trim_start_matches('#')) == part));
            if !found {
                dead.push(format!("{file}: {link}"));
            }
        }
    }
    assert!(dead.is_empty(), "{}", dead.join("\n"));
}

/// Both scripts list the features by hand.
#[test]
fn scripts_know_every_language_feature() {
    let manifest = include_str!("../Cargo.toml");
    let langs: Vec<&str> =
        manifest.lines().filter(|l| l.starts_with("lang-")).filter_map(|l| l.split(" =").next()).collect();
    assert!(langs.len() >= 9, "{langs:?}");
    for (name, body) in [
        ("check-features.sh", include_str!("../../../scripts/check-features.sh")),
        ("feature-sizes.sh", include_str!("../../../scripts/feature-sizes.sh")),
    ] {
        for l in &langs {
            assert!(body.split(|c: char| !c.is_alphanumeric() && c != '-').any(|w| w == *l), "{name}: {l} fehlt");
        }
    }
}

const MANUAL: &str = include_str!("../../../docs/anleitung.md");

/// The number before `what` in the manual is about `real` ("rund 160 Einträgen").
fn about(what: &str, real: usize) {
    let before = MANUAL.split(what).next().filter(|b| b.len() < MANUAL.len()).expect("named in the manual");
    let n: usize = before.split_whitespace().last().and_then(|w| w.parse().ok()).expect("a number");
    assert!(n.abs_diff(real) <= 5, "manual: {n} {what}, really {real}");
}

#[test]
fn manual_counts_and_status_text_match_the_program() {
    about("Einträgen zu Bash", include_str!("../glossary.toml").lines().filter(|l| l.starts_with("[[")).count());
    about("Funktionen der C-Bibliothek", myde_core::libc::FUNCTIONS.len());
    let status = MANUAL.split("die Statusleiste zeigt\n„").nth(1).and_then(|r| r.split('“').next()).expect("status");
    assert!(include_str!("../src/lsp.rs").contains(&format!("\"{status}\"")), "{status}");
}

/// The table under "Live Templates" names every built-in abbreviation in the row of its language.
#[test]
fn manual_lists_every_built_in_template() {
    let table = MANUAL.split("\n## Live Templates\n").nth(1).and_then(|r| r.split("\n## ").next()).expect("section");
    let all: toml::Table = include_str!("../templates.toml").parse().unwrap();
    let mut missing = Vec::new();
    for t in all.values().filter_map(|v| v.as_array()).flatten() {
        let (abbr, lang) = (t["abbr"].as_str().unwrap(), t.get("lang").and_then(|l| l.as_str()).unwrap_or("c"));
        let label = match lang {
            "c" => "C",
            "cpp" => "C++",
            "python" => "Python",
            "java" => "Java",
            "go" => "Go",
            "rust" => "Rust",
            "javascript" | "typescript" => "JavaScript, TypeScript",
            "shellscript" => "Shell",
            "sql" => "SQL",
            "makefile" => "Makefile",
            "markdown" => "Markdown",
            other => panic!("language {other} has no row"),
        };
        let row = table.lines().find(|l| l.starts_with(&format!("| {label} |"))).expect(label);
        if !row.contains(&format!("`{abbr}`")) {
            missing.push(format!("{lang}: {abbr}"));
        }
    }
    assert!(missing.is_empty(), "{missing:?}");
}
