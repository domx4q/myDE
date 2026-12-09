## Was und warum

<!-- Kurz: was ändert sich für Nutzer, welches Issue wird gelöst (z. B. "Behebt #12")? -->

## Geprüft

- [ ] `./scripts/check.sh` läuft durch (oder wenigstens `cargo fmt --all`, `cargo clippy` und `cargo test --workspace`)
- [ ] baut mit Rust 1.85 (keine neueren std-APIs, keine `let`-Ketten)
- [ ] neue oder geänderte Tasten stehen in `docs/anleitung.md`
- [ ] Test für den Fehler bzw. die neue Funktion

Siehe [CONTRIBUTING.md](https://github.com/domx4q/myDE/blob/master/CONTRIBUTING.md).
