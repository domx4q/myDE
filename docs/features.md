# Funktionen und Programmgröße

Gemessen mit `scripts/feature-sizes.sh` am 2026-10-15 (Release, musl, `opt-level = "z"`, LTO).
Neu messen nach größeren Änderungen. Was eingebaut und eingeschaltet ist, zeigt `myde --features`.

| | Bytes |
|---|---|
| Voreinstellung `klausur` (alle Funktionen) | 3412896 |
| ohne alle Funktionen (nur der Kern) | 2368288 |

| Weggelassen | Funktion | Programm kleiner um |
|---|---|---|
| `lsp` | Sprachserver | 196 KB |
| `format` | Formatieren | 36 KB |
| `templates` | Live Templates | 44 KB |
| `run + debugger` | Bauen und Ausführen | 148 KB |
| `terminal` | Terminal | 4 KB |
| `find-in-path` | Suchen in Dateien | 44 KB |
| `notes + media` | Notizen | 436 KB |
| `media` | PDFs und Bilder | 28 KB |
| `debugger` | Debugger | 68 KB |

Sprachen außer C (Voreinstellung `alltag`), jeweils zusätzlich zu `klausur`:

| Sprache | Umfang | Programm größer um |
|---|---|---|
| `lang-cpp` | C++ | 4 KB |
| `lang-rust` | Rust | 4 KB |
| `lang-python` | Python | unter 4 KB |
| `lang-shell` | Shell | unter 4 KB |
| `lang-go` | Go | unter 4 KB |
| `lang-js` | JavaScript, TypeScript | 8 KB |
| `lang-java` | Java | unter 4 KB |
| `lang-data` | Markdown, TOML, JSON, YAML, Makefile, CMake | 8 KB |
| alle zusammen (`alltag`) | | 36 KB |

Die Summe der Zeilen ist kleiner als der Unterschied zwischen beiden Programmen: Code, den
mehrere Funktionen gemeinsam nutzen (z. B. Terminal und Run das Konsolenfenster), fällt erst weg,
wenn keine ihn mehr braucht. Die Datei wächst in Schritten von 4 KB.

Bauen ohne einzelne Funktionen:

```sh
MYDE_FEATURES="lsp run terminal notes" scripts/release.sh   # Archiv
cargo build --release --no-default-features --features "lsp run"   # nur das Programm
```

Abschalten ohne neu zu bauen: `config.toml`, Abschnitt `[features]` (z. B. `terminal = false`).
