# Mitmachen

Fehlerberichte, Ideen und Pull Requests sind willkommen. myDE wird auf Klausur-PCs installiert,
die danach nicht mehr aktualisiert werden: Stabilität geht vor neuen Funktionen.

## Fehler melden

Bitte angeben: Version (`myde --version`), Ausgabe von `myde --check`, Terminal (kitty, GNOME
Terminal, Konsole, `myde-gui` …) und die Schritte bis zum Fehler. Nach einem Absturz bietet myDE beim
nächsten Start die Wiederherstellung an; die Meldung im Terminal hilft beim Finden der Ursache.

## Entwickeln

    cargo build                  # Debug-Build aller Programme
    cargo run -p myde -- datei.c
    cargo test --workspace       # alle Tests
    ./scripts/check.sh           # vollständige Prüfung vor einem Pull Request (dauert >10 min)

Aufbau:

| Crate | Inhalt |
|---|---|
| `myde-core` | Editor-Kern: Puffer, Dateien, Bauen, Git, Notizen, Sprachen |
| `myde-keymap` | JetBrains-Keymaps lesen, Tastenauflösung |
| `myde-lsp` | Sprachserver-Client |
| `myde-term` | Pseudo-Terminal für Run-Fenster und Terminal |
| `myde-tui` | Zeichnen mit ratatui |
| `myde` | App, Aktionen, Tool-Fenster, `main` |
| `myde-gui` | eigenes Fenster (winit + softbuffer) um dieselbe App |

Regeln:

- **Rust 1.85 muss reichen** (Debian 13 baut damit): keine `let`-Ketten, keine std-APIs neuer als
  1.85. `check.sh` prüft das mit `cargo +1.85`. Abhängigkeiten nur mit MSRV ≤ 1.85.
- Jede Funktion lässt sich abschalten (`[features]` in `crates/myde/Cargo.toml`); Code einer Funktion
  steht hinter ihrem `#[cfg(feature = …)]`, `check.sh` baut jede Funktion einzeln.
- Tasten über Keymap-Aktionen binden, nie über feste Tastencodes; neue Tasten in die Tabelle in
  `docs/anleitung.md` (ein Test prüft, dass jede Taste dort eine Aktion erreicht).
- Oberfläche und Anleitung auf Deutsch, Code-Kommentare auf Englisch.
- Neue Glossar-Einträge und Live Templates: `crates/myde/glossary.toml` bzw. `templates.toml`;
  Tests laden jeden eingebauten Eintrag.
- `cargo fmt --all` vor dem Commit; Clippy ohne Warnungen.

Die CI (GitHub Actions) prüft jeden Pull Request mit Rust 1.85 (Format, Clippy, Tests, jede
Funktion einzeln, Bau auf dem Klausur-PC, Mutationstests der geänderten Zeilen) und `cargo audit`.
Sie prüft nur, was die Änderung betreffen kann: Bei reinen Text-Änderungen laufen nur die Tests,
die Texte lesen (`scripts/ci-changes.sh`). Für die Zusammenführung zählt der Job „CI fertig“.

### Mutationstests

Mutationstests prüfen die Tests selbst: [cargo-mutants](https://mutants.rs) ändert den Code an
einer Stelle (aus `<` wird `<=`, eine Funktion gibt nur noch einen Standardwert zurück) und baut
und testet jede dieser Mutanten. Fällt dabei kein Test durch, hat die Mutante „überlebt“ – das
Verhalten an dieser Stelle prüft niemand.

    cargo install --locked cargo-mutants@27.1.0
    scripts/mutants.sh --diff                     # nur die Zeilen, die seit origin/master geändert sind
    scripts/mutants.sh --file crates/myde-core/src/journal.rs
    scripts/mutants.sh --crate myde-keymap        # ein ganzes Crate (myde allein dauert Stunden)

Ergebnisse stehen in `target/mutants/<crate>/mutants.out/` (`missed.txt` sind die Überlebenden).
Eine Mutante kann aus einer begrenzten Schleife eine endlose Speicheranforderung machen: Wo
`systemd-run --user` geht, deckelt das Skript den Lauf auf 8 GB (`MYDE_MUTANTS_MEM`).
Für `myde` lässt das Skript die langsamsten Testdateien weg (Liste `SLOW` im Skript); eine
Mutante, die dann überlebt, mit `--all-tests` gegenprüfen. `myde-core` baut es mit allen
`lang-*`-Features (ohne sie wären die Sprachdefinitionen gar nicht übersetzt und jede Mutante darin
„überlebte“). Für jede überlebende Mutante gilt:
einen Test schreiben, der sie tötet – oder, wenn sie sich gar nicht anders verhält
(gleichwertig), sie mit Begründung in `.cargo/mutants.toml` ausschließen. Die CI lässt
`--diff` für jeden Pull Request mit Rust-Änderungen laufen und schlägt bei Überlebenden fehl.

## Lizenz

Beiträge stehen unter derselben Lizenz wie myDE (GPL-3.0-or-later).
