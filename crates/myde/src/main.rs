use myde::actions::IMPLEMENTED;
use myde::app::Options;
use myde_core::{journal, paths};
use myde_keymap::Keymap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const HELP: &str = "myde – leichtgewichtige IDE mit JetBrains-Bedienung

Aufruf:
  myde [DATEI…]        Dateien öffnen (datei.c:12 oder datei.c:12:5: an Zeile und Spalte)
  myde -- DATEI…       auch Dateien, deren Name mit - beginnt
  myde --recover       ungespeicherte Änderungen als <datei>.recovered sichern
  myde --list-unbound  Keymap-Actions anzeigen, die myDE noch nicht umsetzt
  myde --check         prüfen, ob dieser Rechner alles für myDE hat (vor der Klausur!)
  myde --features      eingebaute und eingeschaltete Funktionen anzeigen
  myde --version

Alle JetBrains-Kürzel (auch Strg+Umschalt+…) in kitty: myde-kitty [DATEI…]
Einstellungen: Ordner config/ neben dem Programm, sonst ~/.config/myde
  (config.toml, keymap.xml im JetBrains-Format, templates.toml)
";

/// Writes to `base`, `base.1`, … whichever does not exist yet. Never follows or replaces an
/// existing entry (O_EXCL) and keeps the recovered source readable only by the user.
fn write_new_private(base: &Path, text: &str) -> std::io::Result<PathBuf> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    for n in 0..100 {
        let mut path = base.as_os_str().to_owned();
        if n > 0 {
            path.push(format!(".{n}"));
        }
        let path = PathBuf::from(path);
        match std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&path) {
            Ok(mut f) => {
                // A cut file (full disk) would look like the recovered text: remove it again.
                return match f.write_all(text.as_bytes()).and_then(|()| f.sync_all()) {
                    Ok(()) => Ok(path),
                    Err(e) => {
                        let _ = std::fs::remove_file(&path);
                        Err(e)
                    }
                };
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::other("zu viele .recovered-Dateien"))
}

fn main() -> ExitCode {
    // File names need not be UTF-8; options are.
    let mut args: Vec<OsString> = std::env::args_os().skip(1).collect();
    // `--` ends the options: what follows are files, also `-v` or `--check`.
    let after_dashes = args.iter().position(|a| a == "--").map(|i| args.split_off(i).split_off(1));
    let first = args.first().map(|a| a.to_string_lossy());
    // `myde --list-unbound | head`: end quietly like other tools instead of with a panic. Not for
    // the editor and --check, which write to pipes of their own programs.
    if matches!(first.as_deref(), Some("--version" | "-V" | "--help" | "-h" | "--list-unbound" | "--features")) {
        // SAFETY: sets a default signal action before any thread starts.
        unsafe { libc::signal(libc::SIGPIPE, libc::SIG_DFL) };
    }
    match first.as_deref() {
        Some("--version" | "-V") => println!(
            "myde {}\nCopyright (C) 2026 {}\n\
             Lizenz: GPL-3.0-or-later – freie Software ohne jede Gewähr (LICENSE, Quellcode beiliegend)",
            env!("CARGO_PKG_VERSION"),
            env!("CARGO_PKG_AUTHORS")
        ),
        Some("--help" | "-h") => print!("{HELP}"),
        Some("--list-unbound") => {
            let (km, err) = Keymap::load_file(&paths::config_dir().join("keymap.xml"));
            if let Some(e) = err {
                eprintln!("{e}");
            }
            for id in km.action_ids() {
                if !km.shortcuts(id).is_empty()
                    && !(IMPLEMENTED.contains(&id.as_str()) && myde::features::built_action(id))
                {
                    println!("{id}\t{}", km.label(id).unwrap_or_default());
                }
            }
        }
        Some("--recover") => {
            let found = journal::scan(&paths::state_dir().join("journal"));
            if found.is_empty() {
                println!("Keine ungespeicherten Änderungen gefunden.");
            }
            // One file that cannot be written (folder gone, no rights) must not keep the others
            // from being exported; its journal stays for the next start.
            let mut failed = false;
            for r in found {
                // Built from the raw path: a lossy name would land next to the wrong file.
                let mut base = r.doc_path.clone().into_os_string();
                base.push(".recovered");
                let base = PathBuf::from(base);
                match write_new_private(&base, &r.text) {
                    Ok(out) => println!("{} -> {}", r.doc_path.display(), out.display()),
                    Err(e) => {
                        eprintln!("{}: {e} (Journal bleibt erhalten: {})", base.display(), r.journal.display());
                        failed = true;
                    }
                }
            }
            if failed {
                return ExitCode::FAILURE;
            }
        }
        Some("--check") => return myde::check::main(),
        Some("--features") => {
            let dir = paths::config_dir();
            let (cfg, err) = myde::config::Config::load(&dir);
            print!("{}", myde::features::overview(&cfg, &dir.join("config.toml")));
            if let Some(e) = err {
                eprintln!("{e}");
                return ExitCode::FAILURE;
            }
        }
        Some(a) if a.starts_with("--") => {
            eprint!("Unbekannte Option {a}\n\n{HELP}");
            return ExitCode::FAILURE;
        }
        _ => {
            // An option after a file (`myde a.c --check`) would open a new file of that name.
            if let Some(a) = args.iter().find(|a| a.as_encoded_bytes().starts_with(b"--")) {
                eprint!("Unbekannte Option {}\n\n{HELP}", a.to_string_lossy());
                return ExitCode::FAILURE;
            }
            let files: Vec<PathBuf> =
                args.into_iter().chain(after_dashes.into_iter().flatten()).map(PathBuf::from).collect();
            // A missing folder would open as a new file without the slash.
            if let Some(f) = files.iter().find(|f| f.as_os_str().as_encoded_bytes().ends_with(b"/") && !f.exists()) {
                eprintln!("myde: {}: Ordner gibt es nicht", f.display());
                return ExitCode::FAILURE;
            }
            let opts = Options {
                files,
                state_dir: paths::state_dir(),
                config_dir: paths::config_dir(),
                system_clipboard: true,
            };
            if let Err(e) = myde::runtime::run(opts) {
                eprintln!("myde: {e}");
                return ExitCode::FAILURE;
            }
        }
    }
    ExitCode::SUCCESS
}
