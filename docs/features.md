# Funktionen und Programmgröße

Gemessen mit `scripts/feature-sizes.sh` am 2026-10-15 (Release, musl, `opt-level = "z"`, LTO).
Neu messen nach größeren Änderungen. Was eingebaut und eingeschaltet ist, zeigt `myde --features`.

| | Bytes |
|---|---|
| Voreinstellung `klausur` (alle Funktionen) | 3249024 |
| ohne alle Funktionen (nur der Kern) | 2310944 |

| Weggelassen | Funktion | Programm kleiner um |
|---|---|---|
| `lsp` | Sprachserver | 232 KB |
| `format` | Formatieren | 28 KB |
| `templates` | Live Templates | 40 KB |
| `run` | Bauen und Ausführen | 60 KB |
| `terminal` | Terminal | unter 4 KB |
| `find-in-path` | Suchen in Dateien | 40 KB |
| `notes + media` | Notizen | 432 KB |
| `media` | PDFs und Bilder | 24 KB |

Die Summe der Zeilen ist kleiner als der Unterschied zwischen beiden Programmen: Code, den
mehrere Funktionen gemeinsam nutzen (z. B. Terminal und Run das Konsolenfenster), fällt erst weg,
wenn keine ihn mehr braucht. Die Datei wächst in Schritten von 4 KB.

Bauen ohne einzelne Funktionen:

```sh
MYDE_FEATURES="lsp run terminal notes" scripts/release.sh   # Archiv
cargo build --release --no-default-features --features "lsp run"   # nur das Programm
```

Abschalten ohne neu zu bauen: `config.toml`, Abschnitt `[features]` (z. B. `terminal = false`).
