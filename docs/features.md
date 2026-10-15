# Funktionen und Programmgröße

Gemessen mit `scripts/feature-sizes.sh` am 2026-10-15 (Release, musl, `opt-level = "z"`, LTO).
Neu messen nach größeren Änderungen. Was eingebaut und eingeschaltet ist, zeigt `myde --features`.

| | Bytes |
|---|---|
| Voreinstellung `klausur` (alle Funktionen) | 3306400 |
| ohne alle Funktionen (nur der Kern) | 2347808 |

| Weggelassen | Funktion | Programm kleiner um |
|---|---|---|
| `lsp` | Sprachserver | 240 KB |
| `format` | Formatieren | 36 KB |
| `templates` | Live Templates | 48 KB |
| `run` | Bauen und Ausführen | 80 KB |
| `terminal` | Terminal | 12 KB |
| `find-in-path` | Suchen in Dateien | 52 KB |
| `notes + media` | Notizen | 440 KB |
| `media` | PDFs und Bilder | 36 KB |

Sprachen außer C (Voreinstellung `alltag`), jeweils zusätzlich zu `klausur`:

| Sprache | Umfang | Programm größer um |
|---|---|---|
| `lang-cpp` | C++ | unter 4 KB |
| `lang-rust` | Rust | unter 4 KB |
| `lang-python` | Python | unter 4 KB |
| `lang-shell` | Shell | unter 4 KB |
| `lang-go` | Go | unter 4 KB |
| `lang-js` | JavaScript, TypeScript | unter 4 KB |
| `lang-java` | Java | unter 4 KB |
| `lang-data` | Markdown, TOML, JSON, YAML, Makefile, CMake | unter 4 KB |
| alle zusammen (`alltag`) | | 28 KB |

Die Summe der Zeilen ist kleiner als der Unterschied zwischen beiden Programmen: Code, den
mehrere Funktionen gemeinsam nutzen (z. B. Terminal und Run das Konsolenfenster), fällt erst weg,
wenn keine ihn mehr braucht. Die Datei wächst in Schritten von 4 KB.

Bauen ohne einzelne Funktionen:

```sh
MYDE_FEATURES="lsp run terminal notes" scripts/release.sh   # Archiv
cargo build --release --no-default-features --features "lsp run"   # nur das Programm
```

Abschalten ohne neu zu bauen: `config.toml`, Abschnitt `[features]` (z. B. `terminal = false`).
