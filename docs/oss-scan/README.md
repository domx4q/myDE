# Open-Source-Abgleich (Herkunft des Codes)

myDE ist zum größten Teil mit KI-Unterstützung (Claude) geschrieben. Damit kein fremder Code
unbemerkt übernommen wurde, wird der Quellcode mit
[SCANOSS](https://www.scanoss.com) abgeglichen, einer offenen Datenbank mit dem Code öffentlicher
Open-Source-Projekte (GitHub, GitLab, crates.io, npm, PyPI, Maven, Go …). SCANOSS findet ganze
übereinstimmende Dateien und übernommene Ausschnitte (Snippets) ab wenigen Zeilen.

Nachprüfen: `pip install scanoss`, dann `scripts/oss-scan.sh`. Das Skript prüft genau den
aktuellen Commit (alle versionierten Dateien) und schreibt das Ergebnis nach
`docs/oss-scan/results-<commit>.json`. An SCANOSS gehen nur Fingerabdrücke (Hashes), nicht der Code.

## Lauf vom 2026-10-16

- Commit: `08985d98384928685121cb7787c235bd1af6b855` (vor der Bereinigung der History für die
  Veröffentlichung; heute `a28acd749f45567280e5126a4e57b27f8760630a`). Die damals mitgeprüften
  Arbeitsnotizen unter `docs/superpowers/` sind seitdem aus der History entfernt; am Code ändert das nichts.
- Werkzeug: scanoss-py 1.54.2, freie API (api.osskb.org), alle Dateitypen
- Rohdaten: [`results-08985d9.json`](results-08985d9.json)

**Ergebnis: 204 Dateien geprüft, 199 ohne jeden Treffer.** Die 5 Treffer:

| Datei | Treffer | Fundstelle | Bewertung |
|---|---|---|---|
| `docs/reference/jetbrains-keymaps/Default for XWin.xml` | ganze Datei | IntelliJ IDEA Community (Apache-2.0) | **Gewollt.** Unveränderte Kopie, Herkunft und Lizenz dokumentiert (`docs/reference/jetbrains-keymaps/README.md`, `THIRD-PARTY-LICENSES.txt`). Zeigt nebenbei, dass der Abgleich Kopien erkennt. |
| `dist/licenses/musl.txt` | 97 % | musl, Datei `COPYRIGHT` (MIT) | **Gewollt.** Lizenztext von musl, den die MIT-Lizenz beizulegen verlangt. |
| `Cargo.lock` | 19 % Ausschnitte | eine andere Rust-`Cargo.lock` | **Kein Code.** Von cargo erzeugte Liste der Bausteine mit Versionen und Prüfsummen; dieselben Einträge stehen in jedem Projekt mit diesen Bausteinen. |
| `rustfmt.toml` | ganze Datei | Projekt „odonata“ (AGPL-3.0) | **Nicht schutzfähig.** Zwei Einstellungszeilen (`max_width = 120`, `use_small_heuristics = "Max"`), wie sie tausendfach vorkommen. |
| `crates/myde-lsp/src/rpc.rs` | 5 %, Zeilen 12–17 | Projekt „kakehashi“ (MIT) | **Nicht schutzfähig.** Drei Zeilen, die das LSP-Protokoll vorschreibt: Kopfzeile `Content-Length: …\r\n\r\n` vor den Nachrichtentext setzen. Die Gegenstelle ist eine Testhilfe mit anderem Namen und anderer Aufgabe. |

Damit stammt nach diesem Abgleich kein Programmcode von myDE aus einem fremden Projekt; die beiden
übernommenen Dateien sind gewollt, lizenzgerecht und dokumentiert.

## Grenzen

Der Abgleich findet nur, was in der SCANOSS-Datenbank steht, und erst ab einer gewissen Länge
gleicher Zeilen. Ein negatives Ergebnis ist starke Evidenz, aber kein mathematischer Beweis. Sehr
kurze Stücke (wenige Zeilen Standardcode) sind ohnehin nicht urheberrechtlich geschützt.

Die Fremdbausteine, die als Bibliotheken eingebunden sind (crates.io), sind nicht Teil dieses
Abgleichs; ihre Lizenzen listet `scripts/third-party.py` (`THIRD-PARTY-LICENSES.txt` im Archiv).
