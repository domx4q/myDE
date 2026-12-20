//! The shipped kitty config must hand every shortcut to myDE, and the launcher must find it.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

const CONF: &str = include_str!("../../../dist/kitty/myde.conf");

#[test]
fn kitty_config_clears_all_terminal_shortcuts() {
    let lines: Vec<&str> = CONF.lines().map(str::trim).filter(|l| !l.starts_with('#') && !l.is_empty()).collect();
    assert!(lines.contains(&"clear_all_shortcuts yes"));
    assert!(lines.iter().all(|l| !l.starts_with("map ") && !l.starts_with("kitty_mod")), "no shortcut may be re-added");
}

const LAUNCHER: &str = include_str!("../../../dist/myde-kitty");

/// A copy of the repository layout with a fake `kitty` that prints its arguments.
fn checkout(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let root = std::env::temp_dir().join(format!("myde dist-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(root.join("dist/kitty")).unwrap();
    fs::create_dir_all(root.join("bin")).unwrap();
    script(&root.join("dist/myde-kitty"), LAUNCHER);
    fs::write(root.join("dist/kitty/myde.conf"), CONF).unwrap();
    script(&root.join("bin/kitty"), "#!/bin/sh\nprintf '%s\\n' \"$@\"\n");
    root
}

fn script(path: &Path, body: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, body).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

/// Runs a script this test just wrote. Another test thread may fork while our write handle is
/// still open; the child holds it until its exec, and Linux then refuses ours with ETXTBSY.
fn output(cmd: &mut Command) -> std::process::Output {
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

fn launch(root: &Path) -> std::process::Output {
    output(
        Command::new(root.join("dist/myde-kitty"))
            .arg("test.c")
            .env("DISPLAY", ":99")
            .env("PATH", format!("{}:/usr/bin:/bin", root.join("bin").display())),
    )
}

/// `root/bin` with links to the few tools the launcher needs: nothing installed on this computer
/// (a real kitty or myde in /usr/bin) is in reach.
fn bare_path(root: &Path) -> PathBuf {
    for tool in ["dirname", "readlink"] {
        let real = ["/usr/bin", "/bin"].iter().map(|d| Path::new(d).join(tool)).find(|p| p.exists()).unwrap();
        std::os::unix::fs::symlink(real, root.join("bin").join(tool)).unwrap();
    }
    root.join("bin")
}

#[test]
fn launcher_without_a_graphical_session_runs_in_this_terminal() {
    let root = checkout("console");
    let exe = root.join("target/release/myde");
    script(&exe, "#!/bin/sh\necho direkt \"$@\"\n");
    let out = output(
        Command::new(root.join("dist/myde-kitty"))
            .arg("test.c")
            .env_remove("DISPLAY")
            .env_remove("WAYLAND_DISPLAY")
            .env("PATH", format!("{}:/usr/bin:/bin", root.join("bin").display())),
    );
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(String::from_utf8_lossy(&out.stdout), "direkt test.c\n", "kitty must not start");
    assert!(String::from_utf8_lossy(&out.stderr).contains("grafische"), "{}", String::from_utf8_lossy(&out.stderr));
}

#[test]
fn launcher_finds_the_binary_built_in_the_checkout() {
    let root = checkout("built");
    let exe = root.join("target/x86_64-unknown-linux-musl/release/myde");
    script(&exe, "#!/bin/sh\n");
    let out = launch(&root);
    let args = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(args.lines().any(|l| Path::new(l) == exe), "kitty got: {args}");
    assert!(args.lines().any(|l| l == "test.c"));
}

#[test]
fn launcher_explains_a_missing_binary_instead_of_opening_an_empty_window() {
    let root = checkout("missing");
    // An installed myde in /usr/bin would be found by `command -v`.
    let out = output(
        Command::new(root.join("dist/myde-kitty")).arg("test.c").env("DISPLAY", ":99").env("PATH", bare_path(&root)),
    );
    assert!(!out.status.success());
    assert!(out.stdout.is_empty(), "kitty must not start");
    assert!(String::from_utf8_lossy(&out.stderr).contains("cargo build"));
}

#[test]
fn launcher_falls_back_to_the_current_terminal_without_kitty() {
    let root = checkout("nokitty");
    // Only the tools the launcher needs: the real kitty in /usr/bin must stay out of reach.
    fs::remove_file(root.join("bin/kitty")).unwrap();
    let exe = root.join("dist/myde");
    script(&exe, "#!/bin/sh\necho \"myde-direkt $*\"\n");
    // A graphical session, as in `launch`: without one the launcher never looks for kitty.
    let out = output(
        Command::new(root.join("dist/myde-kitty")).arg("test.c").env("DISPLAY", ":99").env("PATH", bare_path(&root)),
    );
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(String::from_utf8_lossy(&out.stdout), "myde-direkt test.c\n");
    assert!(String::from_utf8_lossy(&out.stderr).contains("kitty nicht gefunden"));
}

#[test]
fn launcher_falls_back_when_kitty_cannot_open_a_window() {
    let root = checkout("brokenkitty");
    // e.g. no OpenGL 3.3 on an old graphics card or in a VM
    script(&root.join("bin/kitty"), "#!/bin/sh\necho 'GLFW error: GLX: Failed to create context' >&2\nexit 1\n");
    script(&root.join("dist/myde"), "#!/bin/sh\necho \"myde-direkt $*\"\n");
    let out = launch(&root);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(String::from_utf8_lossy(&out.stdout), "myde-direkt test.c\n");
    assert!(String::from_utf8_lossy(&out.stderr).contains("kitty ließ sich nicht starten"));
}

#[test]
fn launcher_uses_kitty_conf_beside_it() {
    let root = checkout("beside");
    fs::write(root.join("dist/kitty.conf"), "# archive\n").unwrap();
    script(&root.join("dist/myde"), "#!/bin/sh\n");
    let out = launch(&root);
    let args = String::from_utf8_lossy(&out.stdout);
    assert!(args.lines().any(|l| Path::new(l) == root.join("dist/kitty.conf")), "kitty got: {args}");
}

const INSTALL: &str = include_str!("../../../dist/install.sh");

#[test]
fn install_never_overwrites_settings() {
    let root = checkout("install");
    let pkg = root.join("pkg dir");
    script(&pkg.join("install.sh"), INSTALL);
    script(&pkg.join("myde"), "#!/bin/sh\n");
    script(&pkg.join("myde-kitty"), "#!/bin/sh\n");
    fs::write(pkg.join("kitty.conf"), "neu\n").unwrap();
    fs::create_dir_all(pkg.join("config")).unwrap();
    fs::write(pkg.join("config/config.toml"), "neu\n").unwrap();
    fs::write(pkg.join("config/keymap.xml"), "neu\n").unwrap();
    let home = root.join("home");
    fs::create_dir_all(home.join(".config/myde")).unwrap();
    fs::write(home.join(".config/myde/config.toml"), "alt\n").unwrap();
    let out = output(
        Command::new(pkg.join("install.sh"))
            .env("HOME", &home)
            .env_remove("XDG_CONFIG_HOME")
            .env("PATH", "/usr/bin:/bin"),
    );
    let s = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{s}{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(fs::read_to_string(home.join(".config/myde/config.toml")).unwrap(), "alt\n");
    assert_eq!(fs::read_to_string(home.join(".config/myde/keymap.xml")).unwrap(), "neu\n");
    assert_eq!(fs::read_to_string(home.join(".config/myde/kitty.conf")).unwrap(), "neu\n");
    let mode = fs::metadata(home.join(".local/bin/myde")).unwrap().permissions().mode();
    assert_eq!(mode & 0o111, 0o111);
    assert!(home.join(".local/bin/myde-kitty").exists());
    assert!(s.contains("übersprungen"), "{s}");
    assert!(s.contains("nicht im PATH"), "{s}");
}

/// A package without myde-gui (`./install.sh --no-gui`, or its build failed) leaves an older one
/// in place: the start menu would keep launching it unless the install says so.
#[test]
fn install_names_an_old_window_program_it_does_not_replace() {
    let root = checkout("install-old-gui");
    let pkg = root.join("pkg");
    script(&pkg.join("install.sh"), INSTALL);
    script(&pkg.join("myde"), "#!/bin/sh\n");
    script(&pkg.join("myde-kitty"), "#!/bin/sh\n");
    fs::write(pkg.join("kitty.conf"), "neu\n").unwrap();
    let home = root.join("home");
    let run = || {
        output(
            Command::new(pkg.join("install.sh"))
                .env("HOME", &home)
                .env_remove("XDG_CONFIG_HOME")
                .env_remove("XDG_DATA_HOME")
                .env("PATH", "/usr/bin:/bin"),
        )
    };
    let out = run();
    let s = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(out.status.success() && !s.contains("myde-gui"), "{s}");
    script(&home.join(".local/bin/myde-gui"), "#!/bin/sh\necho alt\n");
    let out = run();
    let s = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(out.status.success(), "{s}");
    assert!(s.contains("Hinweis") && s.contains(".local/bin/myde-gui") && s.contains("myde.desktop"), "{s}");
}

const REPO: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");

/// release.sh lists the licenses through cargo: a reduced PATH keeps cargo's folder (rustup puts
/// it in ~/.cargo/bin, not /usr/bin).
fn cargo_dir() -> PathBuf {
    Path::new(env!("CARGO")).parent().expect("cargo folder").to_path_buf()
}

fn release(name: &str, bin_size: usize) -> (PathBuf, std::process::Output) {
    release_limit(name, bin_size, None)
}

fn release_limit(name: &str, bin_size: usize, limit: Option<&str>) -> (PathBuf, std::process::Output) {
    let root = checkout(name);
    let bin = root.join("fake-myde");
    fs::write(&bin, vec![b'x'; bin_size]).unwrap();
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
    fs::create_dir_all(root.join("xdg/myde")).unwrap();
    fs::write(root.join("xdg/myde/keymap.xml"), "<keymap/>\n").unwrap();
    let out = output(
        Command::new(format!("{REPO}/scripts/release.sh"))
            .env("MYDE_BIN", &bin)
            .env("MYDE_PKG_OUT", root.join("out"))
            .env("XDG_CONFIG_HOME", root.join("xdg"))
            .envs(limit.map(|l| ("MYDE_PKG_LIMIT", l))),
    );
    (root.join("out"), out)
}

/// zip and unzip are separate Debian packages; release.sh needs zip, the checks unzip.
fn has_zip() -> bool {
    let ok = ["zip", "unzip"].iter().all(|t| Command::new(t).arg("-v").output().is_ok());
    if !ok {
        eprintln!("zip/unzip fehlt – Test übersprungen");
    }
    ok
}

#[test]
fn release_packs_everything_with_execute_bits() {
    if !has_zip() {
        return;
    }
    let (out_dir, out) = release("pkg", 1000);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let list = Command::new("unzip").arg("-Z").arg(out_dir.join("myde.zip")).output().unwrap();
    let list = String::from_utf8_lossy(&list.stdout);
    for f in [
        "myde/myde",
        "myde/myde-kitty",
        "myde/install.sh",
        "myde/kitty.conf",
        "myde/README.md",
        "myde/config/config.toml",
        "myde/config/keymap.xml",
        "myde/notes/",
        "myde/notes/myDE-Anleitung.md",
        "myde/THIRD-PARTY-LICENSES.txt",
        "myde/PRUEFSUMME.txt",
        "myde/LICENSE",
        "myde/myde-quellcode.tar.gz",
    ] {
        assert!(list.lines().any(|l| l.ends_with(f)), "{f} fehlt:\n{list}");
    }
    for f in ["myde/myde", "myde/myde-kitty", "myde/install.sh"] {
        assert!(list.lines().any(|l| l.starts_with("-rwx") && l.ends_with(f)), "{f} nicht ausführbar:\n{list}");
    }
    let tar = Command::new("tar").arg("-tzf").arg(out_dir.join("myde.tar.gz")).output().unwrap();
    assert!(String::from_utf8_lossy(&tar.stdout).lines().any(|l| l == "myde/config/keymap.xml"));
    let sum = fs::read_to_string(out_dir.join("myde/PRUEFSUMME.txt")).unwrap();
    let want = Command::new("sha256sum").arg("myde").current_dir(out_dir.join("myde")).output().unwrap();
    assert!(sum.contains(String::from_utf8_lossy(&want.stdout).trim()), "{sum}");
    let src = Command::new("tar").arg("-tzf").arg(out_dir.join("myde/myde-quellcode.tar.gz")).output().unwrap();
    let src = String::from_utf8_lossy(&src.stdout);
    for f in ["myde-quellcode/Cargo.lock", "myde-quellcode/LICENSE", "myde-quellcode/scripts/repro.sh"] {
        assert!(src.lines().any(|l| l == f), "{f} fehlt im Quellcode-Archiv");
    }
    let lic = fs::read_to_string(out_dir.join("myde/THIRD-PARTY-LICENSES.txt")).unwrap();
    for part in ["ratatui ", "Rust standard library", "musl libc", "IntelliJ IDEA Community", "Apache License"] {
        assert!(lic.contains(part), "{part} fehlt in den Lizenzen");
    }
    assert!(String::from_utf8_lossy(&out.stdout).contains("entpackt:"));
}

#[test]
fn release_ignores_a_group_writable_umask() {
    if !has_zip() {
        return;
    }
    let root = checkout("umask");
    let bin = root.join("fake-myde");
    fs::write(&bin, "x").unwrap();
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
    fs::create_dir_all(root.join("xdg/myde")).unwrap();
    let mut cmd = Command::new(format!("{REPO}/scripts/release.sh"));
    cmd.env("MYDE_BIN", &bin).env("MYDE_PKG_OUT", root.join("out")).env("XDG_CONFIG_HOME", root.join("xdg"));
    // SAFETY: umask is async-signal-safe.
    unsafe {
        std::os::unix::process::CommandExt::pre_exec(&mut cmd, || {
            libc::umask(0o002);
            Ok(())
        });
    }
    let out = output(&mut cmd);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let list = Command::new("unzip").arg("-Z").arg(root.join("out/myde.zip")).output().unwrap();
    let list = String::from_utf8_lossy(&list.stdout);
    // A group-writable config/ is not trusted on the exam PC (Spec 7.4).
    for l in list.lines().filter(|l| l.starts_with('d') || l.starts_with('-')) {
        assert_eq!(&l[5..6], "-", "group-writable: {l}");
    }
}

#[test]
fn release_refuses_more_than_the_limit() {
    if !has_zip() {
        return;
    }
    // The default (50 MB) works the same; a small limit keeps the test fast.
    let (out_dir, out) = release_limit("big", 1_000_001, Some("1000000"));
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("zu groß"));
    assert!(!out_dir.join("myde.zip").exists());
}

#[test]
fn release_copies_notes() {
    if !has_zip() {
        return;
    }
    let root = checkout("notes");
    let bin = root.join("fake-myde");
    script(&bin, "#!/bin/sh\n");
    fs::create_dir_all(root.join("xdg/myde/notes/sub")).unwrap();
    fs::write(root.join("xdg/myde/notes/a.md"), "# A\n").unwrap();
    fs::write(root.join("xdg/myde/notes/sub/b.c"), "int b;\n").unwrap();
    let out = output(
        Command::new(format!("{REPO}/scripts/release.sh"))
            .env("MYDE_BIN", &bin)
            .env("MYDE_PKG_OUT", root.join("out"))
            .env("XDG_CONFIG_HOME", root.join("xdg")),
    );
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let list = Command::new("unzip").arg("-Z1").arg(root.join("out/myde.zip")).output().unwrap();
    let list = String::from_utf8_lossy(&list.stdout);
    assert!(list.lines().any(|l| l == "myde/notes/a.md"), "{list}");
    assert!(list.lines().any(|l| l == "myde/notes/sub/b.c"), "{list}");
}

#[test]
fn release_embed_notes_builds_itself() {
    if !has_zip() {
        return;
    }
    let root = checkout("embed");
    let bin = root.join("fake-myde");
    script(&bin, "#!/bin/sh\n");
    let out = output(
        Command::new(format!("{REPO}/scripts/release.sh"))
            .arg("--embed-notes")
            .env("MYDE_BIN", &bin)
            .env("MYDE_PKG_OUT", root.join("out")),
    );
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("MYDE_BIN"), "{}", String::from_utf8_lossy(&out.stderr));
    let out = output(
        Command::new(format!("{REPO}/scripts/release.sh")).arg("--falsch").env("MYDE_PKG_OUT", root.join("out")),
    );
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("--embed-notes"));
}

#[test]
fn release_prepares_pdf_text() {
    if !has_zip() {
        return;
    }
    let root = checkout("pdftext");
    let bin = root.join("fake-myde");
    script(&bin, "#!/bin/sh\n");
    // Fake pdftotext: `-layout in out` writes a line naming the input.
    script(&root.join("bin/pdftotext"), "#!/bin/sh\nprintf 'Text aus %s\\n' \"$(basename \"$2\")\" > \"$3\"\n");
    fs::create_dir_all(root.join("xdg/myde/notes/sub")).unwrap();
    fs::write(root.join("xdg/myde/notes/sub/a b.pdf"), "%PDF").unwrap();
    let out = output(
        Command::new(format!("{REPO}/scripts/release.sh"))
            .env("MYDE_BIN", &bin)
            .env("MYDE_PKG_OUT", root.join("out"))
            .env("XDG_CONFIG_HOME", root.join("xdg"))
            .env("PATH", format!("{}:{}:/usr/bin:/bin", root.join("bin").display(), cargo_dir().display())),
    );
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let txt = root.join("out/myde/notes/.text/sub/a b.pdf.txt");
    assert_eq!(fs::read_to_string(&txt).unwrap(), "Text aus a b.pdf\n");
    assert!(!root.join("xdg/myde/notes/.text").exists(), "the user's notes folder is not changed");
}

#[test]
fn install_copies_notes_without_overwriting() {
    let root = checkout("install-notes");
    let pkg = root.join("pkg");
    script(&pkg.join("install.sh"), INSTALL);
    script(&pkg.join("myde"), "#!/bin/sh\n");
    script(&pkg.join("myde-kitty"), "#!/bin/sh\n");
    fs::write(pkg.join("kitty.conf"), "neu\n").unwrap();
    fs::create_dir_all(pkg.join("notes/sub")).unwrap();
    fs::write(pkg.join("notes/a.md"), "neu\n").unwrap();
    fs::write(pkg.join("notes/sub/b c.md"), "neu\n").unwrap();
    let home = root.join("home");
    fs::create_dir_all(home.join(".config/myde/notes")).unwrap();
    fs::write(home.join(".config/myde/notes/a.md"), "alt\n").unwrap();
    let out = output(
        Command::new(pkg.join("install.sh"))
            .env("HOME", &home)
            .env_remove("XDG_CONFIG_HOME")
            .env("PATH", "/usr/bin:/bin"),
    );
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(fs::read_to_string(home.join(".config/myde/notes/a.md")).unwrap(), "alt\n");
    assert_eq!(fs::read_to_string(home.join(".config/myde/notes/sub/b c.md")).unwrap(), "neu\n");
}

#[test]
fn install_copies_notes_with_odd_names() {
    let root = checkout("install-odd");
    let pkg = root.join("pkg");
    script(&pkg.join("install.sh"), INSTALL);
    script(&pkg.join("myde"), "#!/bin/sh\n");
    script(&pkg.join("myde-kitty"), "#!/bin/sh\n");
    fs::write(pkg.join("kitty.conf"), "neu\n").unwrap();
    fs::create_dir_all(pkg.join("notes/-sub\nzeile")).unwrap();
    fs::write(pkg.join("notes/zwei\nzeilen.md"), "n\n").unwrap();
    fs::write(pkg.join("notes/-sub\nzeile/-strich.md"), "s\n").unwrap();
    let home = root.join("home");
    let out = output(
        Command::new(pkg.join("install.sh"))
            .env("HOME", &home)
            .env_remove("XDG_CONFIG_HOME")
            .env("PATH", "/usr/bin:/bin"),
    );
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let notes = home.join(".config/myde/notes");
    assert_eq!(fs::read_to_string(notes.join("zwei\nzeilen.md")).unwrap(), "n\n");
    assert_eq!(fs::read_to_string(notes.join("-sub\nzeile/-strich.md")).unwrap(), "s\n");
}

#[test]
fn release_never_ships_stale_pdf_text() {
    if !has_zip() {
        return;
    }
    let root = checkout("stale-text");
    let bin = root.join("fake-myde");
    script(&bin, "#!/bin/sh\n");
    script(&root.join("bin/pdftotext"), "#!/bin/sh\nexit 1\n");
    fs::create_dir_all(root.join("xdg/myde/notes/.text")).unwrap();
    fs::write(root.join("xdg/myde/notes/f.pdf"), "%PDF").unwrap();
    fs::write(root.join("xdg/myde/notes/.text/f.pdf.txt"), "ALT").unwrap();
    let out = output(
        Command::new(format!("{REPO}/scripts/release.sh"))
            .env("MYDE_BIN", &bin)
            .env("MYDE_PKG_OUT", root.join("out"))
            .env("XDG_CONFIG_HOME", root.join("xdg"))
            .env("PATH", format!("{}:{}:/usr/bin:/bin", root.join("bin").display(), cargo_dir().display())),
    );
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(!root.join("out/myde/notes/.text/f.pdf.txt").exists(), "old text from the user's folder must not ship");
}

/// Crate metadata and license texts are UTF-8 whatever the locale (an old ISO-8859 one, or C
/// without Python's coercion).
#[test]
fn third_party_list_does_not_depend_on_the_locale() {
    if Command::new("python3").arg("--version").output().is_err() {
        eprintln!("python3 fehlt – Test übersprungen");
        return;
    }
    let root = checkout("licenses");
    let txt = root.join("THIRD-PARTY.txt");
    let out = output(
        Command::new("python3")
            .arg(format!("{REPO}/scripts/third-party.py"))
            .arg(&txt)
            .env("LC_ALL", "C")
            .env("PYTHONCOERCECLOCALE", "0")
            .env("PYTHONUTF8", "0"),
    );
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(fs::read_to_string(&txt).unwrap().contains(" – "), "the dash after each crate is kept");
}
