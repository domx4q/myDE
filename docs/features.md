# Funktionen und Programmgröße

Gemessen mit `scripts/feature-sizes.sh` am 2026-10-15 (Release, musl, `opt-level = "z"`, LTO).
Neu messen nach größeren Änderungen. Was eingebaut und eingeschaltet ist, zeigt `myde --features`.

| | Bytes |
|---|---|
| Voreinstellung `klausur` (alle Funktionen) | 3425184 |
| ohne alle Funktionen (nur der Kern) | 2388768 |

| Weggelassen | Funktion | Programm kleiner um |
|---|---|---|
| `lsp` | Sprachserver | 192 KB |
| `format` | Formatieren | 28 KB |
| `templates` | Live Templates | 36 KB |
| `run + debugger` | Bauen und Ausführen | 140 KB |
| `terminal` | Terminal | unter 4 KB |
| `find-in-path` | Suchen in Dateien | 40 KB |
| `notes + media` | Notizen | 428 KB |
| `media` | PDFs und Bilder | 20 KB |
| `debugger` | Debugger | 60 KB |

Sprachen außer C (Voreinstellung `alltag`), jeweils zusätzlich zu `klausur`:

| Sprache | Umfang | Programm größer um |
|---|---|---|
| `lang-cpp` | C++ | 8 KB |
| `lang-rust` | Rust | 8 KB |
| `lang-python` | Python | 8 KB |
| `lang-shell` | Shell | 8 KB |
| `lang-go` | Go | 8 KB |
| `lang-js` | JavaScript, TypeScript | 8 KB |
| `lang-java` | Java | 8 KB |
| `lang-data` | Markdown, TOML, JSON, YAML, Makefile, CMake | 8 KB |
| `lang-sql` | SQL | (neu, nicht gemessen) |

Weitere Funktionen nur in `alltag`, jeweils zusätzlich zu `klausur`:

| Feature | Funktion | Programm größer um |
|---|---|---|
| `git` | Git | 108 KB |
| `vim` | Vim-Modus | 92 KB |
| alles zusammen (`alltag`) | | 240 KB |

Die Summe der Zeilen ist kleiner als der Unterschied zwischen beiden Programmen: Code, den
mehrere Funktionen gemeinsam nutzen (z. B. Terminal und Run das Konsolenfenster), fällt erst weg,
wenn keine ihn mehr braucht. Die Datei wächst in Schritten von 4 KB.

Bauen ohne einzelne Funktionen:

```sh
MYDE_FEATURES="lsp run terminal notes" scripts/release.sh   # Archiv
cargo build --release --no-default-features --features "lsp run"   # nur das Programm
```

Abschalten ohne neu zu bauen: `config.toml`, Abschnitt `[features]` (z. B. `terminal = false`).
