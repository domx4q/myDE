use myde::actions::IMPLEMENTED;
use myde::app::Options;
use myde_core::{journal, paths};
use myde_keymap::Keymap;
use std::path::PathBuf;
use std::process::ExitCode;

const HELP: &str = "myde – leichtgewichtige IDE mit JetBrains-Bedienung

Aufruf:
  myde [DATEI…]        Dateien öffnen
  myde --recover       ungespeicherte Änderungen als <datei>.recovered sichern
  myde --list-unbound  Keymap-Actions anzeigen, die myDE noch nicht umsetzt
  myde --version

Konfiguration: ~/.config/myde/config.toml und ~/.config/myde/keymap.xml (JetBrains-Format)
";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("--version" | "-V") => println!("myde {}", env!("CARGO_PKG_VERSION")),
        Some("--help" | "-h") => print!("{HELP}"),
        Some("--list-unbound") => {
            let user = std::fs::read_to_string(paths::config_dir().join("keymap.xml")).ok();
            let (km, _) = Keymap::load(user.as_deref());
            for id in km.action_ids() {
                if !km.shortcuts(id).is_empty() && !IMPLEMENTED.contains(&id.as_str()) {
                    println!("{id}\t{}", km.label(id).unwrap_or_default());
                }
            }
        }
        Some("--recover") => {
            let found = journal::scan(&paths::state_dir().join("journal"));
            if found.is_empty() {
                println!("Keine ungespeicherten Änderungen gefunden.");
            }
            for r in found {
                let out = PathBuf::from(format!("{}.recovered", r.doc_path.display()));
                if let Err(e) = std::fs::write(&out, &r.text) {
                    eprintln!("{}: {e}", out.display());
                    return ExitCode::FAILURE;
                }
                println!("{} -> {}", r.doc_path.display(), out.display());
            }
        }
        Some(a) if a.starts_with("--") => {
            eprint!("Unbekannte Option {a}\n\n{HELP}");
            return ExitCode::FAILURE;
        }
        _ => {
            let opts = Options {
                files: args.iter().map(PathBuf::from).collect(),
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
