# myDE – Design-Spezifikation

Stand: 2026-10-14 · Status: vom Nutzer abschnittsweise freigegeben, Spec-Review ausstehend

## 1. Ziel und Kontext

myDE ("my IDE") ist eine leichtgewichtige, in Rust geschriebene IDE, die sich in Bedienung und Keybinds wie die JetBrains-IDEs (CLion, RustRover, PyCharm, IntelliJ) anfühlt.

**Auslöser:** Eine C-Klausur an Uni-PCs (Debian). Erlaubt sind beliebige apt-Pakete plus maximal **10 MB eigene Daten** (gezählt im entpackten Zustand, hochgeladen als Archiv). myDE soll davon möglichst wenig belegen, damit Platz für Notizen bleibt. Danach soll myDE schrittweise zur Alltags-IDE werden.

**Erfolgskriterien**

| Kriterium | Ziel |
|---|---|
| Binary-Größe (Release, ohne eingebettete Notizen) | ≤ 5 MB (CI-Gate) |
| Laufzeitabhängigkeiten auf Debian | keine eigenen; nur apt-Pakete (`clangd`, `gcc`, …) |
| Start | < 50 ms bis erstes Bild |
| Tastendruck → Bild | < 5 ms (ohne LSP-Roundtrip) |
| RAM (ohne clangd) | < 30 MB bei typischen Klausurprojekten |
| Datenverlust bei Crash/`kill -9` | höchstens der letzte Tastendruck |
| Bedienung | Keybinds aus JetBrains `$default.xml` + Nutzer-Overrides |
| Completion | kontextabhängig (nach `.`, `->`, `::`, `#include <`, Bezeichner), **keine** KI/Full-Line-Completion |

**Annahmen (bestätigt):** `clangd`, `clang-format`, `gcc`, `make`, `cmake`, `kitty`, `manpages-dev` sind auf dem Klausur-PC per apt installierbar und zählen nicht zum 10-MB-Limit. Die "Intelligenz" (Completion, Navigation, Diagnostics) liefert clangd via LSP.

## 2. Referenz: JetBrains-Tastenbelegungen

Die Tastenbelegungen stammen aus IntelliJ IDEA Community (https://github.com/JetBrains/intellij-community, Apache-2.0):

- Ordner `platform/platform-resources/src/keymaps/` (Commit `14e2fff0a9b3`).
- Enthält `keymaps/$default.xml` (426 Actions, Windows/Linux-Default), `Default for XWin.xml`, `Default for GNOME.xml`, `Default for KDE.xml` u. a.
- Kopien liegen unter `docs/reference/jetbrains-keymaps/` (Quelle: intellij-community, Apache-2.0):
  - `$default.xml` – SHA-256 `e19ba094…f6f1`
  - `Default for XWin.xml` – SHA-256 `4b7863f5…7b`
  - `user-windows-copy.xml` – Nutzer-Keymap aus PyCharm 2026.2 (Parent `$default`)
- Nutzer-Overrides (beobachtet): `CommentByLineComment` zusätzlich `ctrl number_sign` (`Ctrl+#`), `EditorCloneCaretAbove/Below` = `Alt+PgUp/PgDn`, `NextTab`/`PreviousTab` ohne Binding, `Refactorings.QuickListPopupAction` = `Ctrl+Shift+Alt+T`.

Kern-Bindings aus `$default.xml` (beobachtet):

| Action-ID | Binding |
|---|---|
| `CodeCompletion` | `Ctrl+Space` |
| `SmartTypeCompletion` | `Ctrl+Shift+Space` |
| `ParameterInfo` | `Ctrl+P` |
| `QuickJavaDoc` | `Ctrl+Q` |
| `GotoDeclaration` | `Ctrl+B` |
| `GotoClass` / `GotoFile` / `GotoSymbol` | `Ctrl+T` (myDE-Ebene, statt `Ctrl+N`) / `Ctrl+Shift+N` / `Ctrl+Shift+Alt+N` |
| `NewFile` | `Ctrl+N` (myDE-Ebene; Popup „Neu“, Pfad relativ zur Projektwurzel) |
| `GotoAction` | `Ctrl+Shift+A` |
| `FindInPath` / `ReplaceInPath` | `Ctrl+Shift+F` / `Ctrl+Shift+R` |
| `ShowIntentionActions` | `Alt+Enter` |
| `RenameElement` | `Shift+F6` – im Code (alle Stellen der Datei verknüpft, Enter übernimmt auch in anderen Dateien, Esc/Ctrl+Z bricht ab); nochmal `Shift+F6`: Dialog mit vorausgewähltem Namen |
| `ReformatCode` | `Ctrl+Alt+L` |
| `EditorDuplicate` / `EditorDeleteLine` | `Ctrl+D` / `Ctrl+Y` |
| `CommentByLineComment` / `CommentByBlockComment` | `Ctrl+/` / `Ctrl+Shift+/` |
| `MoveLineUp` / `MoveStatementUp` | `Alt+Shift+↑` / `Ctrl+Shift+↑` |
| `EditorSelectWord` / `EditorUnSelectWord` | `Ctrl+W` / `Ctrl+Shift+W` |
| `RecentFiles` | `Ctrl+E` |
| `Back` / `Forward` | `Ctrl+Alt+←` / `Ctrl+Alt+→` |
| `FileStructurePopup` | `Ctrl+F12` |
| `FindUsages` / `ShowUsages` | `Alt+F7` / `Ctrl+Alt+7` (Linux-Keymap „Default for XWin“: Ctrl+Alt+F-Tasten wechseln das TTY) |
| `GotoLine` | `Ctrl+G` |
| `GotoNextError` | `F2` |
| `Run` / `Debug` | `Shift+F10` / `Shift+F9` |
| `CompileDirty` / `Rerun` / `Stop` | `Ctrl+F9` / `Ctrl+F5` / `Ctrl+F2` |
| `NextOccurence` / `PreviousOccurence` | `Ctrl+Alt+↓` / `Ctrl+Alt+↑` (Fundstellen im Run-Fenster) |
| `ActivateProjectToolWindow` / `ActivateRunToolWindow` / `ActivateTerminalToolWindow` | `Alt+1` / `Alt+4` / `Alt+F12` |
| `SurroundWith` / `InsertLiveTemplate` / `Generate` | `Ctrl+Alt+T` / `Ctrl+J` / `Alt+Insert` |
| `HideAllWindows` | `Ctrl+Shift+F12` |
| `EditorChooseLookupItemReplace` | `Tab` |

`SearchEverywhere` (Double-Shift) ist nicht in `$default.xml` gebunden, sondern Sonderlogik der IDE → in myDE als eigene Erkennung im Keymap-Modul.

## 3. Entscheidungen

| Frage | Entscheidung | Begründung |
|---|---|---|
| Oberfläche | TUI zuerst, GUI später, gemeinsamer Kern | SSH/überall lauffähig, klein; GUI-Option offen |
| Ansatz | Eigene Rust-TUI, clangd als Sprachintelligenz | Helix-Fork: modal, ~20 MB; Neovim-Config: keine eigene IDE |
| Bedienmodell | nicht-modal wie JetBrains | Nutzerwunsch; Vim-Modus erst nach Klausur, optional |
| Highlighting | eigener Mini-Lexer + LSP Semantic Tokens | kein Tree-sitter → spart MB und Abhängigkeiten |
| Nebenläufigkeit | Threads + Channels, ein State-Owner | kein tokio → kleiner, einfacher, deterministischer |
| Keyboard | crossterm mit kitty-Keyboard-Protokoll | sonst fehlen `Ctrl+Shift+…`; `kitty` per apt in der Klausur |
| Linken | `x86_64-unknown-linux-musl`, statisch | unabhängig von Debians glibc-Version |
| Notizen | Ordner + optional komprimiert eingebettet | spart Platz bei Text (Faktor 3–5) |

**Hinweis Notizen-Einbettung:** Formal wird das entpackte Archiv gezählt; ob komprimiert eingebettete Notizen mitzählen, vor der Klausur mit der Aufsicht klären. Die Notizen funktionieren ebenso als normaler Ordner, das Feature ist daher verzichtbar.

## 4. Architektur

Cargo-Workspace. Abhängigkeiten zeigen nur nach unten; `myde-core` kennt weder UI noch Prozesse.

```
myde (bin) ──► myde-tui ──► myde-core
   │              │  ▲          ▲
   │              ▼  │          │
   ├──────────► myde-keymap ────┘
   ├──────────► myde-lsp ───────► (lsp-types, serde_json)
   └──────────► myde-term ──────► (portable-pty, vt100)
```

### 4.1 `myde-core`
- **Buffer:** `ropey::Rope`, Zeilenende-Erkennung (LF/CRLF, beim Speichern erhalten), UTF-8; Dateien mit ungültigem UTF-8 oder > 10 MB / Binärdateien → read-only mit Hinweis.
- **Undo/Redo:** Transaktionen aus `Change { range, inserted, removed }`; Gruppierung aufeinanderfolgender Tipp-Edits (Wortgrenze oder 1 s Pause), Cursorzustand je Transaktion gespeichert. Linear (Redo-Zweig wird verworfen wie in JetBrains).
- **Auswahl/Carets:** Liste von `Selection { anchor, head }`, sortiert und verschmolzen nach jedem Edit; alle Edit-Kommandos sind multi-caret-fähig.
- **Edit-Kommandos:** reine Funktionen `fn(&Buffer, &Selections, args) -> Transaction` (duplizieren, Zeile löschen, verschieben, kommentieren, einrücken, Auto-Klammern, Smart-Enter, Smart-Home usw.).
- **Projekt:** Wurzel = nächster Ordner mit `.git`, `CMakeLists.txt`, `Makefile`, `compile_commands.json`; gibt es keinen, der nächste mit `Cargo.toml`, `go.mod`, `package.json`, `pyproject.toml` (nicht `~` oder darüber; Mitglied eines Cargo-Workspace → der Workspace); sonst der Ordner der Datei bzw. das Startverzeichnis; Dateiliste mit `.gitignore`-Berücksichtigung (einfacher eigener Matcher).
- **Suche:** `regex` über Buffer bzw. Dateien; Fuzzy-Matcher im JetBrains-Stil (CamelHumps, snake_case-Segmente, Präfix-Bonus).
- **Persistenz:** siehe Abschnitt 6.

### 4.2 `myde-lsp`
- JSON-RPC über stdio, `Content-Length`-Framing, eigener Reader-Thread + Writer-Thread pro Server; Antworten als `LspEvent` über `std::sync::mpsc` an den Hauptthread.
- Unterstützte Requests: `initialize`, `textDocument/didOpen|didChange (inkrementell)|didSave|didClose`, `completion` (+ `completionItem/resolve`), `signatureHelp`, `hover`, `definition`, `declaration`, `references`, `rename`, `formatting`, `codeAction`, `documentSymbol`, `workspace/symbol`, `selectionRange`, `semanticTokens/full` (+ `/delta`), `publishDiagnostics`.
- Request-IDs mit Versionsnummer des Dokuments; veraltete Antworten (Buffer-Version zu alt) werden verworfen.
- Server-Konfiguration pro Sprache in TOML (`c`/`cpp` → `clangd --header-insertion=never`).
- Watchdog: Server-Exit oder > 5 s ohne Antwort auf einen Request → Neustart mit Backoff (1 s, 2 s, 4 s, max. 30 s), offene Dokumente werden neu gesendet.

### 4.3 `myde-keymap`
- Parser (`quick-xml`) für das JetBrains-Keymap-Format inklusive `parent`-Vererbung, `first-keystroke`/`second-keystroke` (Chords), leere `<action/>` = Binding entfernen.
- `$default.xml` wird komprimiert eingebettet; Nutzer-Keymap aus `~/.config/myde/keymap.xml` (direkt aus JetBrains kopierbar). Immer darunter: `Default for XWin` (JetBrains-Linux-Keymap), weil Ctrl+Alt+F1–F12 unter Linux das TTY wechseln.
- Action-Registry: Action-ID → Handler. Nicht implementierte Actions werden beim Laden gelistet (`myde --list-unbound`), nicht als Fehler behandelt.
- Kontexte: Editor, Popup (Lookup), Tool-Window, Dialog — gleiche Taste kann je Kontext anders wirken (z. B. `Tab` im Lookup = `EditorChooseLookupItemReplace`).
- Double-Shift-Erkennung (zwei `Shift`-Press innerhalb 300 ms ohne andere Taste; erfordert kitty-Protokoll mit Event-Typen). Fallback ohne Event-Typen: `Ctrl+Shift+A` öffnet denselben Dialog, Tab "All" durchsucht alles.
- Fallback-Bindings für Terminals ohne kitty-Protokoll werden beim Start ermittelt und im Statusbar-Hinweis angezeigt (Details 7.11).

### 4.4 `myde-term`
- PTY über `libc` (eigene ~150 Zeilen statt `portable-pty`, siehe 7.3), Shell = `$SHELL` oder `/bin/sh`; VT-Emulation via `vt100::Parser`; Scrollback 5000 Zeilen.
- Run-Konfiguration nutzt dieselbe Komponente (Programm mit echtem stdin).

### 4.5 `myde-tui`
- `ratatui` + `crossterm`; Layout: Tool-Window-Streifen links (Projekt `Alt+1`, Struktur `Alt+7`), Editor-Tabs Mitte, unten (Run `Alt+4`, Problems `Alt+6`, Terminal `Alt+F12`), Statusbar.
- Popups: Lookup (Completion, max. 12 Zeilen, Typ rechtsbündig, Doku-Vorschau optional), Parameter-Info über der Zeile, Quick-Doc, Goto-/Search-Everywhere-Dialog, Find-Action, Rename-Inline, Intention-Liste.
- Rendering nur bei Dirty-Flag; nur sichtbare Zeilen; Highlight-Spans pro Zeile gecacht und bei Edits invalidiert.
- Theme: Darcula-Farben (24-bit, Fallback 256 Farben).
- Maus: Klick setzt Caret, `Alt+Klick` Multi-Caret, `Ctrl+Klick` Go-to, Scrollen, Tab-Klick, Baum-Klick.

### 4.6 `myde` (Binary)
- Hauptthread: `loop { event = rx.recv_timeout(..); state.handle(event); if dirty { render } }`.
- Eingabequellen als Threads: Terminal-Input, LSP-Server, PTYs, File-Watcher (`notify`), Timer (Autosave, Journal-Flush, Double-Shift).
- CLI: `myde [pfad]`, `myde --list-unbound`, `myde --recover`, `myde --version`, ab M5a `myde --check` (7.4). Eigenes Argument-Parsing ohne clap.

## 5. Sprachunterstützung (C zuerst)

- **Highlighting:** Mini-Lexer (Keywords, Typen-Keywords, Literale, Strings/Chars mit Escapes, Kommentare inkl. mehrzeilig, Präprozessor-Direktiven) → danach Overlay aus `semanticTokens` (Funktion, Variable, Parameter, Makro, Typ, Enum-Member, Feld).
- **Completion-Trigger:** automatisch nach `.`, `->`, `::`, `#include <`/`"`, und nach ≥ 1 Bezeichner-Zeichen (Verzögerung 0 ms für Trigger-Zeichen, 50 ms sonst). Clientseitiges Nachfiltern/Sortieren beim Weitertippen ohne neuen Request, solange `isIncomplete == false`.
- **Snippets:** LSP-Snippet-Syntax (`${1:name}`, `$0`) mit Tab-Navigation zwischen Platzhaltern.
- **Live Templates** (Ergänzung 2026-10-14, eigener Plan vor M2b):
  - Auslösen: Kürzel + `Tab` (`ExpandLiveTemplateByTab`), Eintrag mit Markierung `T` im Completion-Popup (`Enter`/`Tab` fügt ein), Liste mit `Ctrl+J` (`InsertLiveTemplate`). Funktioniert ohne clangd; nur in C-Dateien, nicht in Kommentaren, Strings und `#include`-Zeilen. Steht vor dem Cursor genau ein Kürzel, gewinnt beim `Tab` die Vorlage vor dem Popup-Eintrag.
  - Felder: nach dem Einfügen ist das erste Feld markiert; gleichnamige Felder sind Multi-Carets und ändern sich gemeinsam; das erste getippte Zeichen ersetzt den Startwert. `Tab`/`Enter` nächstes Feld (`NextTemplateVariable`), `Shift+Tab` voriges (`PreviousTemplateVariable`); nach dem letzten Feld Cursor an `$END$` (sonst Textende). `Esc`, Mausklick, Undo/Redo oder Cursor außerhalb des Feldes beenden die Sitzung. Ein offenes Popup bekommt `Tab`/`Enter`/`Esc` zuerst.
  - Einfügen ist ein Undo-Schritt; Folgezeilen erhalten die Einrückung der Cursorzeile, Tabs am Zeilenanfang der Vorlage werden zur eingestellten Einrückungseinheit.
  - Format (JetBrains-Schreibweise) in `templates.toml`: `[[template]]` mit `abbr` (Bezeichnerzeichen), `description`, `text`. `$name$` = Feld mit Startwert „name“, `$name:wert$` = Feld mit Startwert, `$END$` = Endposition, `$$` = `$`.
  - Eingebaut (im Binary): `main`, `maina`, `prog`, `fori`, `forr`, `while`, `do`, `if`, `ife`, `sw`, `pf`, `sf`, `inc`, `incl`, `def`, `guard`, `st`, `mal`, `fop`. `~/.config/myde/templates.toml` ergänzt und ersetzt gleichnamige; fehlerhafte Einträge werden übersprungen und in der Statusleiste gemeldet.
- **Auswahl umschließen und Einrückung von Vorlagen** (M11a, Ergänzung 2026-10-18, Wunsch des Nutzers; Details autonom entschieden – Review durch den Nutzer ausstehend):
  - Wie JetBrains „Surround selection on typing quote or brace“: `(` `[` `{` `"` `'` und jetzt auch `` ` `` über einer Auswahl umschließen sie (jede Auswahl bei Mehrfach-Carets, auch mehrzeilig, ein Undo-Schritt); der Inhalt bleibt in seiner Richtung markiert, also ergibt zweimal `(` `((x))`. Schließende Zeichen ersetzen die Auswahl wie bisher. `<` umschließt nicht (meist ein Vergleich); `` ` `` wird ohne Auswahl nicht gepaart. Abschaltbar: `[editor] surround_selection` (Einstellungsdialog „Auswahl mit Klammer/Anführungszeichen umschließen“, Standard an).
  - In einer Vorlagen-, Umgeben-mit- oder Umbenennungs-Sitzung ersetzt die erste Taste nur einen ganz markierten Feldwert; ein von Hand markierter Teil (z. B. `n` in `while (n > 0)`) wird umschlossen. Vorher löschte `(` die Auswahl.
  - Mehrzeilige Completion-Einträge (clangd-Snippets für `while`, `if`, `for` … kommen ohne jede Einrückung, z. B. `while (${1:expression}) {\n${0:statements}\n}`) erhalten auf den Folgezeilen die Einrückung der Cursorzeile, vom Server nicht eingerückte Zeilen eine Ebene je offener `{`: der Rumpf steht eine Ebene tiefer, `}` unter der Anweisung. Vorher landete `}` in Spalte 0 – das war der Fehler hinter „schließende Klammer auf 0“; die eigenen Vorlagen (`Tab`, Popup-Eintrag `T`) rückten schon richtig ein. Ist die Zeile mit Tabs eingerückt, gehen Vorlagen und Snippets eine Ebene per Tab tiefer (wie Complete Statement) statt Tabs und Leerzeichen zu mischen. `.clang-format` wird dafür nicht gelesen (nur von `Ctrl+Alt+L`).
- **Quick-Doc (`Ctrl+Q`):** clangd-Hover; für Symbole aus Systemheadern zusätzlich `man -P cat 3 <name>` (falls verfügbar, Ausgabe gekürzt, ANSI entfernt).
- **compile flags:** siehe 7.3 (Rückfrage beim ersten automatischen Bau, Inhalt `-Wall -Wextra -I.`; CMake-Projekte: `-DCMAKE_EXPORT_COMPILE_COMMANDS=ON`).
- **Format:** `clang-format` direkt (`--output-replacements-xml`, Auswahl über `--offset/--length`), weil clangd als Fallback-Style nur Namen wie `LLVM` annimmt. Vorrang: `.clang-format` im Projekt → `[format] style` → LLVM mit Einrückung aus `[editor]` (Default 4 Leerzeichen) und `ColumnLimit` aus `max_line_length` der `.editorconfig` (sonst 120).

## 6. Datensicherheit und Stabilität

1. **Autosave:** bei Tab-Wechsel, Fokus auf Tool-Window, Build/Run, Beenden und nach 2 s Leerlauf. Atomar: `<datei>.myde-tmp` schreiben → `fsync` → `rename` → `fsync` des Verzeichnisses. Dateirechte werden übernommen.
2. **Crash-Journal:** pro dirty Buffer `~/.local/state/myde/journal/<hash(pfad)>.log`, append-only. Einträge: `[len u32][crc32 u32][payload]`, Payload = Basis-Hash der Datei + Änderung. Schreiben vor dem Rendern; `fsync` gebündelt alle 200 ms. Nach erfolgreichem Speichern wird das Journal gelöscht. Beim Start: Journal vorhanden → Recovery-Dialog (Diff anzeigen, übernehmen/verwerfen). Abgeschnittene/korrupte Einträge am Ende werden ignoriert (CRC).
3. **Local History:** Snapshot bei jedem Speichern unter `~/.local/state/myde/history/<projekt-hash>/`, zstd-komprimiert, Ringpuffer (Standard 50 Versionen pro Datei, max. 20 MB pro Projekt). Ansicht mit Diff und "Revert".
4. **Panic-Hook:** Terminal-Zustand zurücksetzen (raw mode aus, alternate screen verlassen, kitty-Flags pop), alle dirty Buffer als Recovery-Dateien schreiben, Backtrace nach `~/.local/state/myde/crash.log`. `panic = "unwind"` im Release-Profil.
5. **Signale:** `SIGTERM`/`SIGHUP` (z. B. SSH-Abbruch) und `SIGINT`/`SIGQUIT` von außen (`kill -INT`; im Rohmodus sind Ctrl+C und Ctrl+\ Tasten) → wie Beenden mit Autosave.
6. **Externe Änderungen:** `notify`-Watcher; ungeänderter Buffer → still neu laden; geänderter Buffer → Dialog "Datei extern geändert: neu laden / behalten / diff".
7. **LSP-Ausfall:** Editor bleibt voll nutzbar; Statusbar zeigt Zustand (`clangd: bereit | indexiert | neu gestartet | fehlt`).

## 7. Meilensteine

| # | Inhalt | Abnahme |
|---|---|---|
| M1 | Editor-Kern: Öffnen/Speichern, Tabs, Autosave, Journal, Local History, Mini-Lexer, alle Editor-Actions inkl. Multi-Caret, Suchen/Ersetzen in Datei, `Ctrl+G`, Maus | Tests grün; manuelle Bearbeitung einer C-Datei rein per JetBrains-Keybinds; `kill -9` + Recovery funktioniert |
| M2 | clangd: Completion-Popup, Snippets, Parameter-Info, Quick-Doc + man, Go-to, Usages, Rename, Format, `Alt+Enter`, Diagnostics, Problems-Fenster, `F2`, Semantic Tokens, `Ctrl+W` | Integrationstest gegen echten clangd |
| M3a | Suchen & Springen: Search Everywhere (Double-Shift), Goto File/Class/Symbol, Recent Files, File Structure, Find Action (Details 7.1) | Snapshot-Tests; Navigation in Beispielprojekt |
| M3b | Projektbaum mit Dateioperationen, Find/Replace in Path, Mausrad in Popups (Details 7.2) | Snapshot-Tests; Dateioperationen im Beispielprojekt |
| M4 | Build/Run (`Shift+F10`, `Ctrl+F9`) mit Erkennung CMake/Make/automatisch (Include-Verfolgung, siehe 7.3), klickbare Compiler-Fehler, Run-Fenster mit stdin, Terminal (`Alt+F12`), `compile_flags.txt` | Beispielprojekt baut/läuft aus myDE |
| M5a | Paket und Systemcheck: Release-Archiv (Start aus dem entpackten Ordner), mitgelieferte Einstellungen, `install.sh`, README mit apt-Checkliste, `myde --check`, Debian-Container-Generalprobe (Details 7.4) | Größen-Gate ≤ 5 MB (Programm), ≤ 10 MB (entpackt); Generalprobe grün |
| M5b | Ersatz-Tasten für Terminals ohne kitty-Tastaturprotokoll (Wunsch 2026-10-14: kitty in der Klausur nicht sicher) | 7.11; allgemein umgesetzt vor dem Probelauf, Feinschliff nach der `--check`-Ausgabe aus dem Praktikum |
| M5c | Notizen als Text: Notizfenster `Alt+2` rechts, Markdown-Leseansicht, C-/Text-Notizen schreibgeschützt mit Freigabe (`F4`), Suche in Notizen, komprimiert eingebettet (Feature `embedded-notes`; Einbetten nach Absprache erlaubt) (Details 7.5) | Tests grün; Live-Test mit Notizsammlung in kitty |
| M5d | PDFs als durchsuchbarer Text, Bilder in kitty direkt (PNG), Originale im externen Betrachter, Text-Vorbereitung im Release-Archiv (Details 7.6) | Tests grün; Live-Test in kitty |
| M5e | Layout wie JetBrains: Projekt- und Notizbaum teilen sich die linke Spalte, Notizen öffnen rechts in einem eigenen, ausblendbaren und in der Breite verschiebbaren Notizbereich (`Alt+3`) neben dem Code; `notes/` im Projekt als zusätzliche Notizquelle (Details 7.7) | Tests grün; Live-Test in kitty |
| M5f | Unteres Fenster (Problems, Run, Terminal) über die ganze Breite unter Code und Notizbereich (Details 7.8) | Tests grün; Live-Test in kitty |
| M5g | Zeilenumbruch (Soft-Wrap) je Tab umschaltbar mit `Alt+Z`, für Code und Notizen (Details 7.9) | Tests grün; Live-Test in kitty |

### 7.1 M3a – Suchen & Springen (Ergänzung 2026-10-14)

Back/Forward (`Ctrl+Alt+←/→`) gibt es seit M2; jeder Sprung aus M3a landet auf dem Back-Stack.

**Gemeinsames Such-Popup.** Ein Popup in der Bildschirmmitte: Eingabezeile oben, Treffer darunter (Name, rechts grau Datei:Zeile bzw. Shortcut). `↑/↓`, `PgUp/PgDn` wählen, `Enter` öffnet/führt aus, `Esc` schließt, Maus-Klick wählt. Höchstens 200 Treffer werden angezeigt (Zähler „200+“).

**Einstiege:**

| Action | Taste | Inhalt |
|---|---|---|
| `SearchEverywhere` | `Shift` `Shift` | Reiter Alle · Typen · Dateien · Symbole · Aktionen; `Tab`/`Shift+Tab` wechseln den Reiter |
| `GotoAction` | `Ctrl+Shift+A` | dasselbe Popup im Reiter Aktionen (zugleich Fallback, wenn Double-Shift nicht erkannt wird) |
| `GotoFile` | `Ctrl+Shift+N` | Dateien des Projekts; `name:12` springt in Zeile 12 |
| `GotoClass` | `Ctrl+T` (bis M3b `Ctrl+N`) | Typen: `struct`, `union`, `enum`, `typedef` |
| `GotoSymbol` | `Ctrl+Shift+Alt+N` | Funktionen, Makros, globale Variablen, Enum-Konstanten (Typen auch) |
| `RecentFiles` | `Ctrl+E` | zuletzt geöffnete Dateien, die vorletzte vorausgewählt (`Ctrl+E` `Enter` = zurück zur vorigen Datei) |
| `FileStructurePopup` | `Ctrl+F12` | Funktionen, Typen, globale Variablen, Makros der aktuellen Datei; Eintrag am Caret vorausgewählt |

**Treffer-Sortierung (JetBrains-artig).** Groß-/Kleinschreibung egal; die Zeichen der Eingabe müssen in Reihenfolge vorkommen. Punkte für Wortanfänge (Anfang, nach `_`, `-`, `.`, `/`, Klein→Groß: `fmc` → `free_my_cache`, `FiMa` → `FileManager`), für zusammenhängende Zeichen und für Präfix; exakter Treffer zuerst, dann kürzere Namen, dann alphabetisch. Leere Eingabe: Dateien in Zuletzt-Reihenfolge, sonst alphabetisch. Enthält die Eingabe `/`, wird der relative Pfad durchsucht, sonst der Dateiname.

**Projektdateien.** Rekursiv ab Projektwurzel (4.1), ohne Symlinks zu folgen, höchstens 20 000 Einträge und Tiefe 20. Übersprungen: versteckte Ordner (`.git` usw.), `build`, `cmake-build-*`, `target`, `node_modules` und alles, was eine `.gitignore` (Wurzel und Unterordner) ausschließt. Eigener Matcher: `*`, `?`, `**`, `/` am Anfang (verankert) und Ende (nur Ordner), `!` (Ausnahme), `#` (Kommentar). Gescannt wird beim Öffnen des Popups.

**Symbole über einen eigenen Scanner** (statt clangd `workspace/symbol`, weil clangd ohne `compile_commands.json` nur geöffnete und eingebundene Dateien kennt). Für jede `.c`/`.h`-Datei ≤ 1 MB (geöffnete Dateien: Buffer-Inhalt, sonst Platte; Cache nach Änderungszeit und Größe) mit dem vorhandenen Lexer (Kommentare, Strings, Präprozessor erkannt), auf oberster Ebene (Klammertiefe 0):
- Funktion: `name (` … `)` gefolgt von `{` = Definition; Prototypen nur, wenn es nirgends eine Definition gibt.
- Typ: `struct|union|enum Name {`; `typedef … Name;` (letzter Bezeichner vor `;`, bei Funktionszeigern der Name in `(*Name)`).
- Makro: `#define NAME`.
- Globale Variable: Deklaration auf oberster Ebene ohne `typedef`, `extern`, Funktion — der Bezeichner vor `=`, `;`, `,` oder `[`.
- Enum-Konstante: Bezeichner am Anfang eines Elements in `enum … { … }`.

Fehlerhafter Code darf nie zum Absturz führen; im Zweifel fehlt ein Symbol.

**File Structure (`Ctrl+F12`).** clangd `textDocument/documentSymbol` (präzise, Datei ist offen), verschachtelt eingerückt; ohne clangd der Scanner.

**Find Action.** Alle implementierten Actions; Anzeigename aus der Action-ID (CamelCase getrennt: `ReformatCode` → „Reformat Code“), rechts der Shortcut aus dem aktiven Keymap. Die Suche trifft auch die Tasten (alle einer Action, unscharf wie Namen; `+` gilt als Leerzeichen: `ctrl d`, `ctrl+d`, `csa` für `Ctrl+Shift+A`); rechts steht dann die Taste, die am besten passt. `Enter` führt die Action im Editor aus, nachdem das Popup geschlossen ist.

**Double-Shift.** kitty meldet ein einzelnes `Shift` nur mit `REPORT_EVENT_TYPES` **und** `REPORT_ALL_KEYS_AS_ESCAPE_CODES` (geprüft in kitty mit echten Tastenereignissen, deutsches Layout: Buchstaben, `Shift`-Zeichen wie `/` `(`, `Ctrl`/`Alt`-Kombinationen, `Shift+F6`, `Ctrl+Shift+N`, `Ctrl+Alt+7` kommen unverändert an). Zwei `Shift`-Press innerhalb 300 ms ohne andere Taste dazwischen öffnen das Popup. Einzelne Modifier-Tasten und Release-Events lösen sonst nichts aus: kein Tippen, kein Abbruch eines Tastenkürzel-Präfixes, kein Schließen von Dialogen, keine Änderung der Statuszeile. Ohne diese Modi kommt `Shift` allein nicht an; dann gilt `Ctrl+Shift+A`.

**Zuletzt geöffnet.** Pro Projekt im State-Verzeichnis (`recent.txt`, höchstens 50 Pfade, atomar geschrieben); nicht mehr existierende Dateien werden beim Anzeigen weggelassen.

### 7.2 M3b – Projektbaum, Dateioperationen, Find/Replace in Path (Ergänzung 2026-10-14)

**Mausrad (überall gleich).** Ist ein Popup offen (Search Everywhere/Goto/Recent/Struktur, Usages, `Alt+Enter`, Completion, Recovery, History, Find/Replace in Path, Einstellungen, Commit), bekommt es das Rad, egal wo die Maus steht: eine Raststufe = `↑`/`↓`, am Listenende bleibt die Auswahl stehen. Quick-Doc (`Ctrl+Q`) blättert 3 Zeilen je Stufe. Ohne Popup wirkt das Rad im Bereich unter der Maus: Projektbaum und Problems bewegen die Auswahl wie `↑`/`↓`, der Editor scrollt wie bisher.

**Auswahl als Suchtext.** `Ctrl+F`, `Ctrl+R`, `Ctrl+Shift+F` und `Ctrl+Shift+R` übernehmen eine einzeilige Auswahl im Editor als Suchtext. Der übernommene Text ist im Feld markiert, Tippen ersetzt ihn. Ohne Auswahl (oder bei mehrzeiliger) startet das Feld mit der letzten Suche, ebenfalls markiert.

**Projektbaum (`ActivateProjectToolWindow`, `Alt+1`).**
- Seitenleiste links, 30 Spalten (höchstens ein Drittel der Terminalbreite). `Alt+1`: öffnen + fokussieren → fokussieren → schließen, wenn fokussiert (wie Problems). `Esc` → Editor.
- Start mit Ordner: Baum offen; Start mit Datei: geschlossen.
- Inhalt: Ordner vor Dateien, alphabetisch ohne Groß-/Kleinschreibung. `.git` ausgeblendet; andere versteckte Einträge und alles, was `.gitignore` bzw. die festen Ausnahmen aus 7.1 (`build`, `cmake-build-*`, `target`, `node_modules`) ausschließen, grau. Datei des aktiven Tabs hervorgehoben.
- Ordner werden erst beim Aufklappen gelesen (`read_dir`, Symlinks nicht verfolgt). Aufgeklappte Ordner werden neu gelesen bei Fokus, nach eigenen Dateioperationen und alle 2 s, solange der Baum sichtbar ist. Auswahl und Aufklappzustand überleben das Neulesen (über den Pfad).
- Tasten: `↑/↓`, `PgUp/PgDn`, `Home/End`; `→` klappt auf bzw. springt zum ersten Kind; `←` klappt zu bzw. springt zum Elternordner; `Enter`/`F4` öffnet Datei (Fokus → Editor) bzw. klappt Ordner um.
- Speed Search: getippte Zeichen springen zum nächsten sichtbaren Eintrag, dessen Name sie (fuzzy, 7.1) enthält; Treffer markiert. Erstes `Esc` löscht die Eingabe, zweites → Editor.
- `SelectIn` (`Alt+F1`): aktuelle Datei im Baum zeigen (Ordner dorthin aufklappen, Baum öffnen und fokussieren).
- Maus: Klick wählt, Doppelklick öffnet bzw. klappt um, Klick auf `▸`/`▾` klappt um.

**Dateioperationen.** Gemeinsame Regeln: nie überschreiben (Ziel existiert → Meldung, Dialog bleibt offen); vorher werden betroffene offene Dateien gespeichert; offene Tabs folgen dem neuen Pfad; Projektwurzel kann nicht gelöscht/umbenannt werden; Symlinks werden als Link kopiert/verschoben; Pfade außerhalb der Projektwurzel (`..`, absolut) werden abgelehnt.

| Action | Taste | Wirkung |
|---|---|---|
| `NewFile` | `Ctrl+N` (Editor und Baum) | Popup „Neu“: ein Feld, Pfad relativ zur Projektwurzel, vorbelegt mit dem Ordner der aktuellen Datei (bzw. im Baum dem ausgewählten Ordner) samt `/`. `Tab` ergänzt Ordnernamen. Endet auf `/` → Ordner; fehlende Zwischenordner werden angelegt; neue Datei öffnet sich sofort. |
| `NewElement` | `Alt+Insert` (nur Baum) | dasselbe Popup, vorbelegt mit dem ausgewählten Ordner (bei Datei: deren Ordner). Im Editor bleibt `Alt+Insert` = `Generate`. |
| `RenameElement` | `Shift+F6` (Baum) | Name ohne Endung vorausgewählt; `/` im Namen verschiebt zugleich. |
| `CopyElement` / `Move` | `F5` / `F6` (Baum) | Feld mit Zielpfad relativ zur Projektwurzel, vorbelegt mit dem Quellpfad; `Tab` ergänzt Ordnernamen. |
| `$Copy` / `$Cut` / `$Paste` | `Ctrl+C` / `Ctrl+X` / `Ctrl+V` (Baum) | Eintrag merken, im ausgewählten Ordner einfügen; Name existiert → `F5`/`F6`-Dialog mit `name_2.c`. |
| `$Delete` | `Entf` (Baum) | Rückfrage, dann in den myDE-Papierkorb; offene Tabs der Dateien werden gespeichert und geschlossen. |
| `CopyPaths` | `Ctrl+Shift+C` | absoluter Pfad in die Zwischenablage (Baum: Auswahl, Editor: aktuelle Datei). |
| `$Undo` | `Ctrl+Z` (Baum) | letzte Dateioperation der Sitzung rückgängig (bis 20): Neu/Kopie → Papierkorb, Umbenennen/Verschieben → zurück, Löschen → wiederherstellen. |

**Papierkorb.** `~/.local/state/myde/trash/<zeitstempel>-<name>/`, höchstens 50 MB (älteste Einträge zuerst gelöscht). Anderes Dateisystem → kopieren, dann löschen. Eintrag > 50 MB → ausdrückliche Rückfrage „endgültig löschen?“. Local History einer umbenannten Datei bleibt unter dem alten Pfad (bewusst).

**Find in Path (`FindInPath`, `Ctrl+Shift+F`).**
- Popup ~80 % des Bildschirms: Suchfeld (Vorbelegung wie oben) mit Schaltern `Aa`/`W`/`.*` (`Alt+C`/`Alt+W`/`Alt+X` wie `Ctrl+F`), Trefferliste (Zeile mit markiertem Treffer, rechts grau `datei:zeile`), darunter Vorschau ±3 Zeilen mit Syntaxfarben.
- `↑/↓`, `PgUp/PgDn`, Mausrad wählen; `Enter`/Doppelklick öffnet die Fundstelle mit Treffer markiert (Back-Stack); `Esc` schließt.
- Bereich: Projekt (Dateiliste aus 7.1); im Baum auf einem Ordner geöffnet → nur dieser Ordner, Kopfzeile „In: src/“. Übersprungen: Dateien > 1 MB (Anzahl in der Fußzeile), Binärdateien (Null-Byte in den ersten 8 KB). Offene Dateien: Buffer-Inhalt.
- Live: 150 ms nach dem letzten Tastendruck im Hintergrund-Thread; Treffer erscheinen nach und nach; neue Eingabe/Schließen bricht die laufende Suche ab. Höchstens 2000 Treffer („2000+“). Regex-Fehler rot in der Kopfzeile.

**Replace in Path (`ReplaceInPath`, `Ctrl+Shift+R`).** Dasselbe Popup mit zweitem Feld (`Tab` wechselt), bei Regex `$1` usw.; Vorschau zeigt die Zeile vorher (rot) und nachher (grün). `Enter` ersetzt den gewählten Treffer und wählt den nächsten; `Ctrl+Alt+Enter` ersetzt alle nach Rückfrage „37 Treffer in 5 Dateien ersetzen?“. Jede betroffene Datei wird als Tab geöffnet und der Ersatz als normale Bearbeitung angewendet (Journal, Autosave, Local History, `Ctrl+Z` je Datei ein Schritt). Fundstellen, deren Text sich inzwischen geändert hat, werden übersprungen und gemeldet („3 übersprungen (inzwischen geändert)“).

**Tests:** Snapshot-Tests für Baum und Popup; Dateioperationen, Papierkorb und `Ctrl+Z` in temporären Ordnern; Abbruch der Hintergrundsuche; Ersetzen + Undo; Mausrad in jedem Popup; Vorbelegung aus der Auswahl in allen vier Suchen; `Ctrl+N`/`Ctrl+T`.

### 7.3 M4 – Bauen, Ausführen, Run-Fenster, Terminal (Ergänzung 2026-10-14)

**Tasten.**

| Action | Taste | Wirkung |
|---|---|---|
| `CompileDirty` | `Ctrl+F9` | nur bauen; Run-Fenster zeigt die Ausgabe, Fokus nur bei Fehlern |
| `Run` | `Shift+F10` | bauen, bei Erfolg starten; läuft schon ein Programm: stoppen, neu bauen, starten |
| `Rerun` | `Ctrl+F5` | zuletzt gestartetes Ziel erneut bauen und starten, egal welche Datei offen ist |
| `Stop` | `Ctrl+F2` | laufendes Programm (ganze Prozessgruppe) beenden |
| `ActivateRunToolWindow` | `Alt+4` | Run-Fenster: öffnen + fokussieren → fokussieren → verstecken (wie Problems) |
| `ActivateTerminalToolWindow` | `Alt+F12` | Terminal, gleiche Logik |
| `NextOccurence` / `PreviousOccurence` | `Ctrl+Alt+↓` / `Ctrl+Alt+↑` | nächste/vorige Fundstelle (`datei:zeile`) im Run-Fenster wählen und im Editor öffnen |

Vor jedem Bauen werden alle geänderten Dateien gespeichert (Autosave-Regel aus 6).

**Was gebaut wird** (Prüfung in dieser Reihenfolge, jeweils in der Projektwurzel):
1. `Makefile`, `makefile` oder `GNUmakefile` → `make`.
2. `CMakeLists.txt` → solange `build/` nicht fertig konfiguriert ist (kein `CMakeCache.txt`, oder ein Fehler verhinderte `Makefile`/`build.ninja`) `cmake -S . -B build -DCMAKE_BUILD_TYPE=Debug -DCMAKE_EXPORT_COMPILE_COMMANDS=ON`, danach `cmake --build build`. Stammt der Cache aus einem anderen Ordner (Projekt kopiert oder verschoben), wird er vorher gelöscht – sonst baute CMake das Original. clangd findet `build/compile_commands.json` selbst.
3. Sonst **automatischer Bau**: Die aktuelle Datei muss eine `.c`-Datei mit `main()` auf oberster Ebene sein (Symbol-Scanner aus 7.1). Mitgebaut wird jede `x.c`, die neben einem eingebundenen `x.h` liegt: ausgehend von der Hauptdatei werden alle `#include "…"` (nur Anführungszeichen) aufgelöst – relativ zur einbindenden Datei, dann zur Projektwurzel –, und für jeden gefundenen Header wird die gleichnamige `.c` daneben aufgenommen und selbst wieder durchsucht (transitiv, jede Datei einmal). Eine solche `.c` mit eigenem `main()` wird nicht mitgebaut. Aufruf in der Projektwurzel, Pfade relativ:
   `gcc -Wall -Wextra -O3 -g -fsanitize=address,undefined aufgabe1.c liste.c -o build/aufgabe1 -lm`
   (`-Wall -O3` nach Vorgabe der Vorlesung; `-g` für Zeilenangaben der Prüfungen; `-lm` damit `math.h` ohne Zusatz funktioniert.) `build/` wird bei Bedarf angelegt.

Hat die aktuelle Datei keine `main()` (oder ist keine `.c`), startet `Shift+F10` das zuletzt gestartete Ziel; gibt es keins: Statusmeldung „Keine main()-Funktion in dieser Datei“.

Bau-Prozesse laufen ohne Pseudo-Terminal (stdout und stderr zusammen über eine Pipe) mit `LC_MESSAGES=C` (englische Meldungen, einheitlich erkennbar) im Hintergrund; myDE bleibt bedienbar, `Ctrl+F2` bricht auch den Bau ab.

**Welches Programm startet** (make/cmake): Kandidaten sind ausführbare ELF-Dateien (Magic `\x7fELF`) – bei make in der Projektwurzel und ihren Unterordnern (Tiefe ≤ 3, ohne versteckte Ordner), bei cmake in `build/` (ohne `CMakeFiles`), ist dort keine, wie bei make. Heißt ein Kandidat wie die aktuelle Datei ohne Endung (`aufgabe1.c` → `aufgabe1`), läuft dieser; gibt es genau einen, läuft dieser; sonst Auswahlliste (wie bei Usages, neueste zuerst), die Wahl gilt für den Rest der Sitzung, solange die Datei existiert. Keine Kandidaten: „Kein Programm gefunden“. Arbeitsverzeichnis: Projektwurzel; beim automatischen Bau der Ordner der Hauptdatei (damit `fopen("daten.txt")` neben der Quelle findet).

**Run-Fenster** (unterer Bereich).
- Kopfzeile grau mit dem Bau-Aufruf, darunter die Bau-Ausgabe, dann `$ build/aufgabe1` und das laufende Programm an einem Pseudo-Terminal (echtes stdin, `printf` ohne `\n` erscheint sofort). Nach `Shift+F10` hat das Run-Fenster den Fokus.
- Läuft das Programm, gehen alle Tasten an das Programm (`Ctrl+C` = SIGINT, `Ctrl+D` = EOF) außer `Esc` (→ Editor), `Alt+4`, `Alt+F12`, `Alt+1`, `Alt+6`, `Ctrl+F2`, `Shift+F10`, `Ctrl+F5`.
- Ende: grau „Prozess beendet mit Code 0“, sonst rot „Prozess beendet mit Code 3“ bzw. „Prozess beendet durch Signal 11 (Segmentation fault)“. Bau fehlgeschlagen: rot „Bauen fehlgeschlagen: 2 Fehler, 1 Warnung“, kein Start, Run-Fenster fokussiert, erste Fehlerzeile gewählt.
- Ist kein Programm aktiv: `↑/↓` wählen Fundstellen, `Enter`, `F4` oder Klick öffnet sie, `Esc` → Editor. Mausrad blättert.
- **Fundstellen:** Jede Ausgabezeile mit `pfad:zeile[:spalte]`, deren Pfad (absolut oder relativ zum Ordner des Bauschritts, zum Arbeitsverzeichnis, zur Projektwurzel – in dieser Reihenfolge) auf eine existierende Datei zeigt, ist unterstrichen und anklickbar: gcc-Meldungen (`main.c:12:5: error: …`, Fehler rot, Warnungen gelb), Linker (`main.c:5:(.text+0x9): undefined reference to …`) und Sanitizer-Stacks (`#0 0x… in main /pfad/main.c:12`). Bei Sanitizer-Stacks wird zusätzlich die erste Zeile innerhalb des Projekts beim Ende des Programms gewählt.
- **Hinweis bei „undefined reference to `foo`“** im automatischen Bau: Findet der Symbol-Scanner `foo` in einer nicht mitgebauten `.c`, zeigt das Run-Fenster gelb „`foo` steht in util.c, die nicht mitgebaut wurde – fehlt `#include "util.h"`?“.

**Terminal (`Alt+F12`).** Shell aus `$SHELL`, sonst `/bin/sh`, im Projektordner, beim ersten Öffnen gestartet. Läuft weiter, wenn versteckt; nach `exit` schließt das Terminal, das nächste `Alt+F12` startet eine neue Shell. Alle Tasten gehen an die Shell (auch `Esc`, `Ctrl+C`, `Ctrl+D`), außer `Alt+F12` (zurück in den Editor, verstecken), `Alt+1`, `Alt+4`, `Alt+6`. Vollbildprogramme (`vim`, `less`, `htop`) funktionieren. Verlauf 5000 Zeilen; Mausrad blättert zurück, jede Taste springt ans Ende. Text kopieren: Shift + Ziehen (kittys eigene Auswahl, `copy_on_select clipboard` in `dist/kitty/myde.conf`); `Ctrl+Shift+V`/`Shift+Einfg` fügt die Zwischenablage ein (gilt auch für ein laufendes Programm im Run-Fenster), `Ctrl+Shift+C` wird nicht als `^C` weitergegeben.

**Unterer Bereich.** Run, Problems und Terminal teilen sich einen Platz, nur eines ist sichtbar; Höhe ein Drittel der Terminalhöhe (mindestens 6 Zeilen). Größenänderung passt Pseudo-Terminals an (`TIOCSWINSZ`).

**`compile_flags.txt`.** Beim ersten automatischen Bau, wenn in der Projektwurzel weder `compile_commands.json` noch `compile_flags.txt` (noch `build/compile_commands.json`) liegt: Rückfrage „compile_flags.txt anlegen, damit clangd dieselben Warnungen zeigt?“ (`Enter` ja, `Esc` nein; „nein“ gilt für die Sitzung). Inhalt: `-Wall`, `-Wextra`, `-I.` je Zeile; danach wird clangd neu gestartet. Ersetzt die Regel aus 5.

**Konfiguration** (`config.toml`):
```toml
[build]
cc = "gcc"
cflags = ["-Wall", "-Wextra", "-O3", "-g", "-fsanitize=address,undefined"]
ldflags = ["-lm"]

[terminal]
shell = []   # leer: $SHELL, sonst /bin/sh
```

**Robustheit.**
- Eigenes Pseudo-Terminal über `libc` (`posix_openpt`, Kind mit `setsid` + `TIOCSCTTY`), Darstellung mit `vt100`. Ein Lese-Thread je Prozess schickt Blöcke über einen begrenzten Kanal an die Hauptschleife; ein Programm, das endlos ausgibt (`while (1) printf(…)`), bremst sich dadurch selbst aus, myDE bleibt bedienbar und `Ctrl+F2` wirkt sofort.
- Stoppen: `SIGTERM` an die Prozessgruppe, nach 500 ms `SIGKILL`. Beenden von myDE stoppt alle Programme und Shells. Kindprozesse werden eingesammelt (keine Zombies).
- **Verwaiste Kindprozesse** (entschieden ohne Rücksprache, 2026-10-15): Die Ausgabe jedes Prozesses, den das Programm startet, erscheint im Run-Fenster, auch nachdem das Programm selbst beendet ist (typisch: `fork()`, der Elternprozess endet, das Kind gibt nach `sleep(1)` aus – wie in einer echten Shell). Dazu startet myDE das Programm nicht selbst als Sitzungsleiter, sondern über einen Wächterprozess: Er bleibt Sitzungsleiter des Pseudo-Terminals (sonst legt der Kernel beim Ende des Programms auf und die Kinder bekommen `EIO`/`SIGHUP`), adoptiert verwaiste Nachfahren (`PR_SET_CHILD_SUBREAPER`) und sammelt sie ein. Der Lauf gilt als beendet, wenn das Programm **und** alle seine Nachfahren in seiner Prozessgruppe beendet sind; gemeldet wird der Status des Programms selbst (Exit-Code oder Signal), nach `Ctrl+F2` mit dem Zusatz „(abgebrochen)“. Ein Daemon, der die Gruppe mit `setsid()` verlässt, hält den Lauf nicht auf (wie in einer Shell) und läuft weiter. Der Wächter ignoriert `SIGINT`, `SIGQUIT`, `SIGTSTP`, `SIGTTIN`, `SIGTTOU` und `SIGTERM`, damit `Ctrl+C` und Co. nur das Programm treffen und ein `SIGTERM`-Handler des Programms beim Stoppen noch ausgeben kann; `Ctrl+F2`, erneuter Start und Beenden von myDE treffen weiterhin die ganze Prozessgruppe (`SIGKILL` erreicht auch den Wächter). Das Terminal (`Alt+F12`) startet die Shell ohne Wächter. Folge: `getppid()` im Programm liefert die PID des Wächters.
- Fehlt `gcc`/`make`/`cmake`: rote Meldung im Run-Fenster „gcc nicht gefunden (sudo apt install gcc)“.

**Tests:** Fundstellen-Erkennung (gcc, Linker, Sanitizer, Pfadauflösung); Bau-Erkennung und Include-Verfolgung in temporären Ordnern; automatischer Bau und Lauf mit echtem gcc (übersprungen ohne gcc), inklusive `printf` ohne `\n` vor `scanf` über das Pseudo-Terminal; Ausgabe eines Kindes nach `fork()`, dessen Elternprozess schon beendet ist; Stoppen einer Endlosschleife; Programm-Auswahl bei make; Tastenweitergabe (Kodierung von Pfeilen, `Ctrl`, `Alt`); Snapshot-Tests von Run-Fenster und Terminal; `compile_flags.txt`-Rückfrage.

### 7.4 M5a – Paket und Systemcheck (Ergänzung 2026-10-14)

**Hintergrund.** Der Klausurrechner ist offline; was fehlt, kann in der Klausur nicht nachinstalliert werden. Benötigte apt-Pakete lassen sich vorher installieren lassen. Ob kitty dort sein wird, ist offen. Die 10-MB-Grenze zählt den entpackten Inhalt und ist eine grobe Obergrenze (gegen ZIP-Bomben), eigene Programme und Einbettungen sind erlaubt. Der Nutzer testet `myde --check` vorher in einem Praktikum am Klausurrechner.

**Archiv.** `scripts/release.sh` baut `cargo build --release --target x86_64-unknown-linux-musl` und erzeugt `target/release-pkg/myde.zip` und `target/release-pkg/myde.tar.gz` (gleicher Inhalt, ZIP für Upload-Formulare, tar als Rückfall; beide erhalten die Ausführungsrechte):
```
myde/
  myde          Programm
  myde-kitty    Startskript (aus dist/myde-kitty)
  kitty.conf    (aus dist/kitty/myde.conf)
  config/       config.toml, keymap.xml, templates.toml
  notes/        leer (M5c)
  install.sh
  README.md
```
- `config/`: `release.sh` kopiert `config.toml`, `keymap.xml`, `templates.toml` aus `~/.config/myde` (bzw. `$XDG_CONFIG_HOME/myde`), sofern vorhanden. Fehlt `config.toml`, kommt eine Vorlage mit allen Standardwerten hinein, jede Zeile auskommentiert, so dass sie nichts ändert (`dist/config.toml`, ein Test hält sie mit `Config::default()` in Einklang).
- `dist/config.toml`: jede Einstellung als auskommentierte Zeile (`# key = wert`); der Test entfernt die `# ` vor Schlüsselzeilen, lädt das Ergebnis und erwartet `Config::default()`.
- Am Ende meldet `release.sh` die entpackte Größe (Summe der Dateigrößen in `myde/`) und bricht mit Fehler ab, wenn sie 10 MB (10 000 000 Bytes) übersteigt.

**Einstellungsordner.** Reihenfolge: `MYDE_CONFIG_DIR` → Ordner `config/` neben dem Programm (`std::env::current_exe()`, Symlinks aufgelöst), falls vorhanden → `$XDG_CONFIG_HOME/myde` → `~/.config/myde`. Leere Variablen gelten als nicht gesetzt, relative `XDG_…`-Pfade werden übergangen (XDG-Spezifikation). Damit liest das entpackte Archiv seine eigenen Einstellungen, eine Installation über `install.sh` (kein `config/` neben `~/.local/bin/myde`) die aus `~/.config`.

**Sicherungsordner** (Journal, Local History, Papierkorb). Reihenfolge: `MYDE_STATE_DIR` → `$XDG_STATE_HOME/myde` bzw. `~/.local/state/myde`, wenn er sich anlegen und beschreiben lässt (Probedatei schreiben und löschen) → Ordner `state/` neben dem Programm. Lässt sich keiner beschreiben, meldet die Statusleiste rot „Sicherungen nicht möglich: kein beschreibbarer Ordner“ (Bearbeiten bleibt möglich, Speichern auch).

**Start.**
- `./myde datei.c` läuft im aktuellen Terminal.
- `./myde-kitty datei.c` öffnet ein kitty-Fenster mit `kitty.conf` daneben. Fehlt kitty: Meldung „kitty nicht gefunden – myDE startet im aktuellen Terminal (manche Tasten fehlen, siehe ./myde --check)“ auf stderr, dann `exec` des Programms im aktuellen Terminal.

**`install.sh`** (für den eigenen Rechner): kopiert `myde`, `myde-kitty` nach `~/.local/bin`, `kitty.conf` und den Inhalt von `config/` nach `~/.config/myde/`. Vorhandene Dateien werden nicht überschrieben, sondern gemeldet („übersprungen: … existiert schon“); das Programm selbst wird ersetzt. Am Ende Hinweis, falls `~/.local/bin` nicht im `PATH` ist. `myde-kitty` findet `kitty.conf` dann über den bestehenden Rückfall `~/.config/myde/kitty.conf`.

**`myde --check`.** Prüft im temporären Ordner (wird danach gelöscht) und gibt je Punkt eine Zeile aus: `✓`, `⚠` oder `✗`, Name, Ergebnis, bei Problemen die Folge für myDE und das apt-Paket. Letzte Zeile „Alles bereit.“ oder „2 Probleme, 1 Warnung.“. Exit-Code 1 bei mindestens einem ✗, sonst 0. Der Einstellungsordner wird wie beim normalen Start ermittelt, `cc`, `cflags`, `ldflags`, `[format] command` und der clangd-Aufruf kommen aus dessen `config.toml`. Farben nur, wenn stdout ein Terminal ist (Aufruf mit `| tee check.txt` liefert reinen Text).

| Punkt | Prüfung | Fehlt/scheitert |
|---|---|---|
| gcc | `[build] cc` (Standard `gcc`) baut ein Hallo-Welt-Programm ohne Zusatzflags, es läuft mit Code 0 | ✗ „kein Bauen und Ausführen (apt: gcc)“ |
| Bau-Einstellungen | nur wenn gcc ✓: Hallo-Welt mit `[build] cflags`/`ldflags` bauen, läuft mit Code 0; enthält `cflags` `-fsanitize=address`, muss zusätzlich ein Programm mit absichtlichem Pufferüberlauf eine Ausgabe mit `AddressSanitizer` liefern | ✗ „Programme stürzen ab oder Fehler bleiben unbemerkt – `-fsanitize=…` aus `cflags` in config/config.toml entfernen“ |
| gcc -m32 | nur wenn gcc ✓ und auf x86: Hallo-Welt mit `[build] cc -m32` bauen (eigener Unterordner, danach gelöscht) | ⚠ „-m32 (32-Bit-Programme) geht nicht, nur 64 Bit (apt: gcc-multilib)“ |
| clangd | Mini-Projekt (`struct punkt { int x; int y; };` und `p.` in `main`) über `myde-lsp`: Completion an der Stelle nach `p.` muss `x` und `y` liefern, Zeitlimit 20 s; Ergebnis nennt die clangd-Version | ✗ „keine Completion, Fehleranzeige, Navigation, Umbenennen (apt: clangd)“ |
| clang-format | `[format] command` formatiert `int  x;` zu `int x;` | ⚠ „kein Ctrl+Alt+L (apt: clang-format)“ |
| man-Seiten | `man -w 3 printf` | ⚠ „Ctrl+Q ohne man-Seiten (apt: manpages-dev)“ |
| make | `make --version` | ⚠ „Makefile-Projekte lassen sich nicht bauen (apt: make)“ |
| cmake | `cmake --version` | ⚠ „CMake-Projekte lassen sich nicht bauen (apt: cmake)“ |
| kitty | `kitty --version` | ⚠ „myDE läuft im vorhandenen Terminal; manche Tasten fehlen (apt: kitty)“ |
| Terminal | über `/dev/tty` (funktioniert auch mit `\| tee`); nur wenn es sich öffnen lässt: Raw-Modus, Abfragen XTVERSION (`CSI > q`), kitty-Tastaturprotokoll (`CSI ? u`), abgeschlossen mit DA1 (`CSI c`), 1 s Zeitlimit; dazu `TERM` und `COLORTERM` | Ergebnis nennt Terminalname/-version (oder „unbekannt“) und `TERM`; ⚠ ohne Tastaturprotokoll „Ctrl+Shift-Tasten und doppeltes Shift fehlen – myDE nimmt Alt+Shift (README „Terminal ohne kitty“)“; ⚠ ohne `COLORTERM=truecolor`/`24bit` „Farben vereinfacht“; ohne Terminal: ⚠ „nicht geprüft (kein Terminal)“ |
| UTF-8 | erster gesetzter Wert aus `LC_ALL`, `LC_CTYPE`, `LANG` enthält `UTF-8`/`utf8` (Groß-/Kleinschreibung egal) | ⚠ „Umlaute und Sonderzeichen werden evtl. falsch dargestellt“ |
| Sicherungen | Sicherungsordner wie oben ermitteln | ✓ mit Pfad; ⚠ wenn der Ausweichordner neben dem Programm benutzt wird; ✗ wenn keiner beschreibbar ist |
| Einstellungen | Einstellungsordner wie oben; `config.toml`, `keymap.xml`, `templates.toml` laden | ✓ mit Pfad; ✗ mit der Fehlermeldung des Ladens |

Jeder externe Aufruf hat ein Zeitlimit (10 s, clangd 20 s); ein hängendes Programm wird beendet und zählt als gescheitert.

**README.md** (Deutsch, im Archiv und im Repo-Wurzelordner):
1. Kurzbeschreibung.
2. Checkliste für den Klausurrechner: apt-Zeile zum Weitergeben `sudo apt install gcc make cmake clangd clang-format manpages-dev kitty poppler-utils xdg-utils`, was jedes Paket bringt, was ohne es fehlt.
3. Probelauf: Archiv entpacken, `./myde --check | tee check.txt`, Ergebnis mitnehmen (Foto oder Datei).
4. Start und Einstellungen (`config/`), Sicherungen.
5. Tastenübersicht der wichtigsten JetBrains-Tasten.
6. Für den eigenen Rechner: `install.sh`; Archiv selbst bauen: `scripts/release.sh`.

**Generalprobe** `scripts/rehearsal.sh` (Docker, nicht Teil von `check.sh`): baut das Archiv mit `release.sh`, startet `debian:stable`, installiert die apt-Zeile aus dem README, entpackt das ZIP als normaler Nutzer (mit `unzip` aus dem Container; es wird dafür mitinstalliert) und führt `./myde --version` und `./myde --check` aus. Erwartung: Exit-Code 0, kein ✗; Terminal-Punkt „nicht geprüft“. Zweiter Lauf im selben Container nach `apt-get remove -y clangd`: Exit-Code 1 und eine ✗-Zeile für clangd. Das Skript endet mit Fehler, wenn eine Erwartung nicht stimmt. Der Container läuft mit `--cap-add SYS_PTRACE`, weil LeakSanitizer (Teil von ASan) sonst in Docker scheitern kann; ein echter Klausurrechner braucht das nicht.

**Tests:** Auswertung der Einzelpunkte (Texte, ✓/⚠/✗, Zusammenfassung, Exit-Code) mit präpariertem `PATH` (fehlendes Programm → ✗ bzw. ⚠ mit apt-Paket); Locale-Auswertung; Antwortauswertung der Terminal-Abfragen (mit/ohne Tastaturprotokoll, mit/ohne XTVERSION); Einstellungs- und Sicherungsordner-Reihenfolge (Ordner `config/` neben dem Programm, nicht beschreibbarer Sicherungsordner → Ausweichordner); Vorlage `dist/config.toml` passt zu `Config::default()`; `release.sh` erzeugt beide Archive mit vollständigem Inhalt, Ausführungsrechten und Größe ≤ 10 MB; `install.sh` in temporärem `HOME` überschreibt keine vorhandene Einstellung.

### 7.5 M5c – Notizen (Ergänzung 2026-10-15)

**Quellen.**
- Notizordner: `notes/` neben dem Programm (`paths::exe_dir()`), wenn vorhanden, sonst `<Einstellungsordner>/notes` (normal `~/.config/myde/notes`). Unterordner erlaubt, versteckte Einträge (Name beginnt mit `.`) werden übergangen. Keine Vertrauensprüfung wie bei `config/`: Notizen werden nur angezeigt, nie ausgeführt.
- Eingebettete Notizen (Cargo-Feature `embedded-notes`): Beim Bauen packt `build.rs` alle Dateien aus dem Ordner in `MYDE_EMBED_NOTES` (Pfad, Pflicht wenn das Feature an ist) in ein eigenes Format (je Datei: Pfadlänge `u32` LE, relativer Pfad UTF-8 mit `/`, Datenlänge `u64` LE, Daten; sortiert nach Pfad), komprimiert mit zstd (Build-Abhängigkeit `zstd`, Stufe 19) und bettet es mit `include_bytes!` ein. Entpackt wird erst beim ersten Zugriff (Notizfenster, Suche) mit `ruzstd`.
- Beide Quellen erscheinen zusammen in einem Baum; gibt es denselben relativen Pfad in beiden, gilt die Datei im Ordner.

**Notizfenster `Alt+2`** (Action `ActivateBookmarksToolWindow`; Lage und Öffnen geändert durch 7.7). Rechts im Editorbereich, Breite wie der Projektbaum; Projektbaum (links) und Notizfenster können gleichzeitig offen sein. Umschalten wie `Alt+1`: geschlossen → öffnen + fokussieren; offen ohne Fokus → fokussieren; fokussiert → verstecken. Bedienung wie der Projektbaum (7.2): `↑/↓`, `←/→` auf-/zuklappen, `Enter`/Doppelklick öffnet, Tippen = Schnellsuche, `Esc` → Editor. Kopfzeile „Notizen“, darunter ggf. grau „(eingebettet)“ hinter eingebetteten Einträgen. Kein Notizordner und nichts eingebettet: Hinweis „Keine Notizen – Ordner notes/ neben myde oder ~/.config/myde/notes anlegen“. Der Baum lädt den Ordner beim Öffnen und alle 2 s neu (wie der Projektbaum). Dateioperationen (neu, umbenennen, löschen) gibt es im Notizfenster nicht.

**Öffnen.** Tab-Titel „Notiz: name.md“.
- `.md`/`.markdown` → Leseansicht (unten).
- Sonst, wenn Text (UTF-8, sonst ISO-8859-1; kein Null-Byte): schreibgeschützter Editor-Tab (`.c`/`.h` mit C-Farben, sonst ohne), Grund „Notiz – F4 zum Bearbeiten“.
- Sonst Statusmeldung „name.pdf kann noch nicht angezeigt werden (PDFs und Bilder: M5d)“.
- Eine schon offene Notiz wird nur aktiviert.

**Bearbeiten (`F4`, Action `EditSource`)** in der Leseansicht oder einem schreibgeschützten Notiz-Tab: Die Notiz wird als normaler Editor-Tab geöffnet (bearbeitbar, Autosave, Journal, Local History) und ersetzt den bisherigen Tab. Bei einer eingebetteten Notiz ohne Datei im Ordner wird sie vorher in den Notizordner geschrieben (Unterordner werden angelegt; ist kein Ordner da, wird `<Einstellungsordner>/notes` angelegt), Statusmeldung „Notiz nach … kopiert“. In einem bearbeitbaren `.md`-Notiz-Tab schaltet `F4` (nach Speichern) zurück zur Leseansicht.

**Leseansicht** (`.md`). Einlesen mit `pulldown-cmark` (`default-features = false`, Optionen Tabellen und Durchstreichen). Die Darstellung wird bei jeder Breitenänderung neu umgebrochen (Wortgrenzen; Wörter länger als die Breite werden hart getrennt).

| Element | Darstellung |
|---|---|
| `#` / `##` / `###`–`######` | fett + Akzentfarbe + unterstrichen / fett + Akzentfarbe / fett; Leerzeile davor |
| Absatz | umgebrochen, Leerzeile danach |
| `**fett**`, `*kursiv*`, `~~durch~~` | Formatierung, Zeichen verschwinden |
| `` `code` `` | grauer Hintergrund |
| Codeblock | ganze Breite grau hinterlegt, eine Spalte Rand; Sprache `c`, `h`, `C` oder keine → C-Farben (Mini-Lexer), sonst ohne; zu lange Zeilen umgebrochen, Folgezeilen beginnen mit `↪` |
| Listen | `•` (Ebene 1), `◦` (Ebene 2+), nummeriert `1.`; Einrückung 2 je Ebene, Folgezeilen hängend eingerückt |
| Zitat | `│ ` vor jeder Zeile, grau |
| Tabelle | Rahmen mit `─│┼`, Spalten nach Inhalt; zu breit → Spalten anteilig schmaler (nicht unter dem längsten Wort, solange Platz ist), Zellen umgebrochen |
| `---` | `─` über die ganze Breite |
| Link | Text unterstrichen, danach grau ` (adresse)` (entfällt, wenn gleich dem Text) |
| Bild | grau `[Bild: alt-text]` (ohne Text: Dateiname) |
| HTML | als Text |

Bedienung:
- Zeilenzeiger (aktuelle Zeile dezent hinterlegt): `↑/↓`, `PgUp/PgDn`, `Ctrl+Home/Ctrl+End` Anfang/Ende, `Ctrl+G` dargestellte Zeile, Mausrad blättert, Klick setzt den Zeiger.
- `Shift+↑/↓` und Ziehen mit der Maus markieren ganze Zeilen. `Ctrl+C` (Action `$Copy`) kopiert die markierten Zeilen als Text ohne Markdown-Zeichen (Codeblock-Zeilen als reiner Code ohne Rand und `↪`; umgebrochene Zeilen eines Absatzes werden mit Leerzeichen verbunden). Ohne Markierung in einem Codeblock: ganzer Codeblock als reiner Code, Statusmeldung „Codeblock kopiert (N Zeilen)“; ohne Markierung sonst: die aktuelle Zeile.
- `Ctrl+F`: Suchleiste wie im Editor (ohne Ersetzen), Treffer im dargestellten Text hervorgehoben, `Enter`/`F3` nächster, `Shift+F3` voriger, `Esc` schließt.
- `Ctrl+F12`: Popup mit allen Überschriften (eingerückt nach Ebene), Auswahl springt dorthin.
- Ändert sich die Datei auf der Platte (Prüfung wie bei Editor-Tabs), wird neu eingelesen; der Zeiger bleibt auf derselben Zeilennummer (begrenzt).
- Die Leseansicht ist kein Editor: Tippen, `Ctrl+V` usw. tun nichts, Statusmeldung „Notiz – F4 zum Bearbeiten“.

**Suche.**
- `Ctrl+Shift+N` und Search Everywhere (Double-Shift) listen auch Notizen (Ordner + eingebettet), Pfad als `Notiz: pfad`, und öffnen sie wie oben.
- `Ctrl+Shift+F`: Schalter „Bereich: Projekt / Notizen“ (`Alt+N` wechselt, Anzeige in der Kopfzeile). Aus dem Notizfenster, einer Leseansicht oder einem Notiz-Tab geöffnet ist „Notizen“ voreingestellt, sonst „Projekt“. Notizen-Bereich durchsucht Ordner und eingebettete Notizen (Text wie beim Öffnen). `Ctrl+Shift+R` (Ersetzen) gilt immer nur im Projekt. Ein Treffer öffnet die Notiz: Leseansicht mit Zeiger auf der ersten dargestellten Zeile, die den Treffertext enthält (sonst Anfang); andere Notizen im Notiz-Tab mit Cursor am Treffer.

**`myde --check`.** Neuer Punkt „Notizen“ (immer ✓): „N Dateien in <Ordner>, M eingebettet“ bzw. „keine“.

**`scripts/release.sh`.** Ohne Option: Inhalt von `<Einstellungsordner des Bauenden>/notes` (falls vorhanden) nach `myde/notes/`. Mit `--embed-notes`: baut mit `--features embedded-notes` und `MYDE_EMBED_NOTES=<dieser Ordner>`, `myde/notes/` bleibt leer. Die 5-MB-Grenze (`scripts/check.sh`) gilt für das Programm ohne Notizen; mit eingebetteten Notizen gilt nur die 10-MB-Grenze des entpackten Archivs.

**Tests:** Leseansicht als Zeilenausgabe bei mehreren Breiten (Überschriften, Absätze mit Umbruch, verschachtelte Listen, Codeblock mit und ohne Sprache, Tabelle breit/schmal, Zitat, Link, Bild, Trennlinie); Kopieren (Markierung, ganzer Codeblock, aktuelle Zeile); Suche und Überschriften-Sprung; Packen/Entpacken des Einbettungsformats (Rundreise, Ordner gewinnt); Notizbaum aus Ordner + eingebettet; `F4` (Ordner-Notiz, eingebettete Notiz wird kopiert, zurück zur Leseansicht); Snapshot Notizfenster neben Projektbaum; Suche mit Bereich Notizen, Notizen in `Ctrl+Shift+N`; `release.sh` mit/ohne `--embed-notes`; Check-Punkt Notizen.

### 7.6 M5d – PDFs und Bilder in den Notizen (Ergänzung 2026-10-15, autonom entschieden – Review durch den Nutzer ausstehend)

Der Nutzer hat am Abend des 2026-10-15 um selbstständige Umsetzung gebeten; die folgenden Entscheidungen sind nicht abgesprochen und werden am Folgetag geprüft.

**PDFs.**
- Öffnen einer `.pdf`-Notiz zeigt ihren Text schreibgeschützt in einem Tab „Notiz: name.pdf“ (keine Leseansicht, Seitenwechsel als Leerzeile mit `── Seite N ──`, Formfeed `\f` von `pdftotext` → diese Zeile).
- Woher der Text kommt, in dieser Reihenfolge:
  1. vorbereitete Textdatei `.text/<pfad>.txt` (legt `release.sh` an, siehe unten): für eine PDF im Ordner nur aus dem Ordner und nur, wenn sie mindestens so neu ist wie die PDF; für eine eingebettete PDF aus den eingebetteten Notizen; leerer Text (eingescannte PDF) zählt nicht;
  2. sonst Aufruf `[notes] pdf_text` (Standard `["pdftotext", "-layout"]`, aus apt `poppler-utils`) mit Datei und `-` (Ausgabe auf stdout), Zeitlimit 10 s; eingebettete PDFs werden dafür in eine temporäre Datei geschrieben;
  3. sonst Statusmeldung „Kein Text für name.pdf – F4 öffnet das Original (apt: poppler-utils)“.
- Ordner, deren Name mit `.` beginnt (also `.text/`), erscheinen nie im Notizfenster, auch nicht aus den eingebetteten Notizen.
- Die Notizsuche (`Alt+N`) durchsucht den PDF-Text (nur vorbereiteter Text, damit die Suche nicht für jede PDF ein Programm startet).

**Bilder** (`.png`, `.jpg`, `.jpeg`, `.gif`, `.webp`, `.bmp`, `.svg`).
- Öffnen zeigt einen Tab „Notiz: name.png“ mit einer Infozeile (Dateityp, Größe in KB, bei PNG die Pixelmaße) und darunter, wenn möglich, das Bild selbst.
- Bild im Terminal nur, wenn das Terminal kitty ist (`TERM=xterm-kitty` oder `KITTY_WINDOW_ID` gesetzt) und das Bild ein PNG ist: kitty-Grafikprotokoll (`a=T,f=100`, Daten base64 in Blöcken zu 4096 Zeichen, Platzierung über die Cursorposition, Größe in Zellen mit erhaltenem Seitenverhältnis bei angenommener Zellgröße 1:2). Das Bild wird nur neu gesendet, wenn sich Datei oder Fläche ändern; beim Wechsel des Tabs, bei Overlays über dem Editor und beim Beenden wird es gelöscht (`a=d`).
- Andere Formate oder andere Terminals: nur die Infozeile plus „F4 öffnet das Bild im Betrachter“.

**Original öffnen (`F4`)** bei PDF- und Bild-Notizen: Aufruf `[notes] viewer` (Standard `["xdg-open"]`) im Hintergrund, Ausgabe verworfen; eingebettete Dateien werden vorher in eine temporäre Datei geschrieben: Ordner `$TMPDIR/myde-<pid>-<zufall>`, je Programmlauf neu angelegt (wie `mkdtemp`), nur für den Nutzer lesbar, beim Beenden gelöscht. Fehlt der Betrachter: Statusmeldung „xdg-open nicht gefunden (apt: xdg-utils)“.

**`release.sh`**: Ist `pdftotext` auf dem bauenden Rechner vorhanden, wird für jede PDF in den Notizen `.text/<pfad>.txt` erzeugt (im kopierten `notes/` bzw. im eingebetteten Bestand); sonst Hinweis „pdftotext fehlt – PDFs ohne vorbereiteten Text“. Die Notizen werden dafür in einen temporären Ordner kopiert, der Original-Notizordner bleibt unverändert.

**`myde --check`**: neue Punkte „pdftotext“ (⚠ „PDFs ohne vorbereiteten Text nicht lesbar (apt: poppler-utils)“) und „Betrachter“ (⚠ „PDFs und Bilder nicht extern zu öffnen (apt: xdg-utils)“), geprüft mit `[notes] pdf_text`/`viewer` (`-v` bzw. `--version`).

**README:** apt-Zeile um `poppler-utils xdg-utils` ergänzt.

**Tests:** PDF-Text aus vorbereiteter Datei und über ein Ersatzprogramm (Konfiguration), Seitenwechsel, fehlendes Programm; versteckte `.text/` im Baum; Bild-Infozeile mit PNG-Maßen; Erzeugung der kitty-Sequenzen (Blöcke, Größe, Löschen) und „nur bei Änderung“; F4 ruft den Betrachter (Ersatzprogramm schreibt seine Argumente in eine Datei); eingebettete Datei wird für Betrachter/pdftotext in eine private temporäre Datei geschrieben; `release.sh` legt `.text/` an (übersprungen ohne pdftotext); Check-Punkte.

### 7.7 M5e – Linke Spalte geteilt, Notizbereich rechts, Projekt-Notizen (Ergänzung 2026-10-15, mit dem Nutzer abgestimmt)

Ersetzt aus 7.5 die Lage des Notizfensters und das Öffnen von Notizen als Haupteditor-Tab. Leseansicht, Schreibschutz, PDF/Bild (7.6) bleiben, nur der Ort ändert sich.

**Linke Spalte.** Projektbaum (`Alt+1`) oben, Notizbaum (`Alt+2`) unten, Breite wie bisher der Projektbaum. Beide offen: je halbe Höhe (der obere bekommt die ungerade Zeile), getrennt durch die Kopfzeile „Notizen“. Nur einer offen: volle Höhe. Beide zu: keine linke Spalte. Bedienung und Umschalten beider Bäume unverändert (7.2, 7.5).

**Notizbereich rechts (`Alt+3`, Action `ActivateFindToolWindow` – in JetBrains das Find-Fenster, das es in myDE nicht gibt).**
- Eigener Bereich rechts neben dem Code mit eigener Tab-Leiste. Jede Notiz öffnet sich dort: aus dem Notizbaum (`Enter`/Doppelklick), aus `Ctrl+Shift+N`/Search Everywhere (Treffer `Target::Note`), aus Find in Path mit Bereich Notizen und aus der Überschriften-Liste (`Ctrl+F12`) einer Notiz. Öffnen fokussiert den Notizbereich.
- `Alt+3` wie `Alt+1`/`Alt+2`: kein Notiz-Tab offen → Statusmeldung „Keine Notiz offen – Alt+2 öffnet den Notizbaum“; ausgeblendet → einblenden + fokussieren; sichtbar ohne Fokus → fokussieren; fokussiert → ausblenden, Fokus zum Code. Mausklick in den Bereich fokussiert ihn, Klick in den Code fokussiert den Code.
- `Esc` in der Leseansicht oder einem schreibgeschützten Notiz-Tab → Fokus zum Code (Bereich bleibt sichtbar). `Shift+Esc` (`HideActiveWindow`) im Bereich → ausblenden, Fokus zum Code. Ausblenden schließt keine Tabs; `Alt+3` zeigt sie wieder. Wird der letzte Notiz-Tab geschlossen, verschwindet der Bereich, Fokus zum Code.
- Breite: anfangs 45 % der Fläche rechts der linken Spalte. Verschieben mit der Maus (linke Taste auf dem linken Rand des Bereichs gedrückt halten und ziehen) und mit `Ctrl+Alt+Shift+←/→` (JetBrains `ResizeToolWindowLeft/Right`, je 2 Spalten; `←` verbreitert den Bereich) im fokussierten Bereich, auch in einem bearbeitbaren Notiz-Tab. Grenzen: Bereich ≥ 30, Code ≥ 40 Spalten. Die Breite gilt für den Programmlauf (wird nicht gespeichert). Reicht die Fläche nicht für beide (< 70 Spalten), bekommt der fokussierte Bereich die ganze Fläche.
- Tab-Befehle (`Ctrl+Tab`, `Alt+←/→`, `Ctrl+F4`, Tab-Klick) wirken in dem Bereich, der den Fokus hat. Kein Verschieben von Tabs zwischen Code und Notizbereich.
- `F4` macht die Notiz im Notizbereich bearbeitbar (Autosave, Journal, Local History; Text-Notizen und `.md`); in einem bearbeitbaren `.md`-Notiz-Tab schaltet `F4` (nach Speichern) zurück zur Leseansicht – alles rechts. PDF/Bild: `F4` öffnet wie bisher den Betrachter (7.6). Eingebettete Notizen werden vorher wie bisher in den Programm- bzw. Einstellungsordner kopiert.
- Bilder (kitty, PNG) werden in der Fläche des Notizbereichs gezeigt und gelöscht, wenn der Bereich ausgeblendet wird, sein Tab wechselt oder ein Overlay darüber liegt.
- Eine Datei ist nie doppelt offen: Ist sie schon im Code-Bereich als Tab offen, wird dieser Tab aktiviert statt rechts einen zweiten zu öffnen (und umgekehrt beim Öffnen aus dem Projektbaum).
- Alle Editor-Befehle (Kopieren, Suchen `Ctrl+F`, Speichern, Local History …) wirken auf den Tab, der den Fokus hat.

**Notizquellen.** Der Notizbaum zeigt zusammen, in dieser Reihenfolge (bei gleichem relativen Pfad gewinnt die frühere Quelle):
1. `notes/` im Projekt (`<Projektwurzel>/notes`, 4.1);
2. `notes/` neben dem Programm, sonst `<Einstellungsordner>/notes` (wie 7.5);
3. die eingebetteten Notizen.
Zeigen 1 und 2 auf denselben Ordner (gleicher kanonischer Pfad), zählt er einmal. Versteckte Einträge (`.text/` usw.) bleiben in allen Quellen unsichtbar; vorbereiteter PDF-Text (7.6) wird in der Quelle der PDF gesucht. Projekt-Notizen erscheinen zusätzlich normal im Projektbaum; von dort geöffnet sind sie gewöhnliche Dateien im Code-Bereich. Hinweis ohne Notizen: „Keine Notizen – Ordner notes/ im Projekt, neben myde oder in ~/.config/myde anlegen“.

**Umsetzung (Ansatz).** Alle Tabs bleiben in einer Liste; jeder Tab trägt das Merkmal „Notizbereich“. Der aktive Tab ist der mit Fokus, je Bereich wird der zuletzt aktive Tab gemerkt. So wirken alle bestehenden Editor-Befehle unverändert auf den fokussierten Tab.

**Tests:** Bildschirmausgaben für linke Spalte (beide, nur oben, nur unten), Notizbereich sichtbar/ausgeblendet, schmales Terminal (< 70 Spalten); `Alt+1/2/3`, `Esc`, `Shift+Esc`, letzter Tab geschlossen; Breite per Maus-Ziehen und `Ctrl+Alt+Shift+←/→` mit Grenzen; `Ctrl+Tab`/`Ctrl+F4` bleiben im eigenen Bereich; `F4` rechts (bearbeiten, zurück zur Leseansicht); Datei schon im Code-Bereich offen; Notizquellen (Vorrang, doppelter Ordner, versteckte Ordner); Bildfläche im Notizbereich.

### 7.8 M5f – Unteres Fenster über die ganze Breite (Ergänzung 2026-10-15, autonom entschieden – Review durch den Nutzer ausstehend)

Wunsch des Nutzers: Ist unten Problems, Run oder Terminal offen, soll der Platz unter dem Notizbereich nicht ungenutzt bleiben; zwei Varianten genannt (unteres Fenster über die ganze Breite wie in JetBrains bei geteiltem Editor, oder Run unter dem Code und Problems unter den Notizen), Wahl an Claude übergeben.

**Entscheidung:** Das untere Fenster (eines von Problems/Run/Terminal wie bisher) liegt unter Code **und** Notizbereich, über die ganze Breite rechts der linken Spalte – wie ein unteres Tool-Fenster in JetBrains unter einem geteilten Editor. Code und Notizbereich werden oben entsprechend kürzer; der Rand zwischen beiden reicht nur bis zum unteren Fenster. Höhe wie bisher (ein Drittel, mindestens 6 Zeilen). Die linke Spalte (Projekt-/Notizbaum) behält die volle Höhe. Gründe: ein breites Terminal/Run-Fenster hat mehr Spalten für Ausgaben und Compilerfehler; nur ein Slot, also keine neue Bedienung; im schmalen Terminal (< 70 Spalten) ist das untere Fenster immer sichtbar.

**Mit dabei:** `Alt+2` und `Alt+3` wirken auch, während Terminal oder Run-Fenster den Fokus haben (bisher gingen sie an die Shell bzw. das Programm) – wie `Alt+1`.

**Tests:** unteres Fenster über beide Bereiche (Breite = Code + Rand + Notizbereich), Rand endet über dem unteren Fenster, ohne Notizbereich unverändert, schmales Terminal; `Alt+3` aus dem Terminal fokussiert den Notizbereich.

**Fokusregeln (Fehlerbericht 2026-10-18, `tests/focus.rs`):** Tasten und Terminal-Cursor gehen immer an dieselbe Stelle. Der Caret blinkt nur, wenn der Editor die Tasten hat (bisher blinkte er bei fokussiertem Debug-Fenster weiter, obwohl Tippen verschluckt wurde). Die Suchleiste (`Ctrl+F`) ist kein Dialog: hat ein Werkzeugfenster den Fokus, bekommt es Tasten, Einfügen und Cursor, die Leiste bleibt offen und erscheint ohne Fokusfarbe; `Esc` im Fenster gibt sie zurück; `Ctrl+F` aus einem Werkzeugfenster holt den Fokus in die Leiste. Problems, Run und Debug verschlucken alle Aktionen am Caret des Editors (Bewegen, Auswahl, Bearbeiten, Popups, Refactorings – `actions::at_caret`), globale Tasten gehen weiter. `Shift+Esc` blendet Terminal, Run und Debug auch aus, während ein Programm die Tasten hat.

### 7.9 M5g – Zeilenumbruch (Soft-Wrap) (Ergänzung 2026-10-15, Wunsch des Nutzers, Details autonom entschieden)

Wunsch: Zeilenumbruch schnell einschalten können, für Notizen und Code.

- **Umschalten:** `Alt+Z` (Action `EditorToggleUseSoftWraps`, in JetBrains „View → Active Editor → Soft-Wrap“ ohne Standardtaste; `Alt+Z` wie in VS Code, in JetBrains frei). Gilt für den aktiven Tab (Code oder Notizbereich), Statusmeldung „Zeilenumbruch an“/„Zeilenumbruch aus“. Auch über `Ctrl+Shift+A` („Editor Toggle Use Soft Wraps“). Standard: aus. Der Zustand gilt je Tab für den Programmlauf und bleibt bei `F4` (Notiz freigeben/zurück) erhalten. In der Markdown-Leseansicht wird ohnehin umgebrochen; dort meldet `Alt+Z` „Leseansicht bricht immer um – gilt nach F4“ und schaltet den Tab trotzdem um.
- **Darstellung:** Lange Zeilen werden an der Fensterbreite umgebrochen, bevorzugt nach einem Leerzeichen, sonst hart. Kein waagrechtes Scrollen. Die Zeilennummer steht nur in der ersten Bildschirmzeile einer Zeile. Der Text selbst ändert sich nicht.
- **Bewegen:** `↑/↓` gehen eine Bildschirmzeile weiter (wie JetBrains mit Soft-Wrap) und halten die Spalte innerhalb der Bildschirmzeile; Mausklick, Mausrad und Scrollen zum Cursor arbeiten mit Bildschirmzeilen. `Home`/`End` und alle anderen Befehle bleiben logisch.
- **Tests:** Umbruch nach Leerzeichen und hart, Tabs, breite Zeichen; Zeichnen mit Fortsetzungszeilen; Cursor sichtbar halten bei sehr langen Zeilen; Mausklick in Fortsetzungszeile; `↑/↓` über Bildschirmzeilen; `Alt+Z` je Tab, bleibt bei `F4`.

### 7.10 M5h – Aufräumen (Ergänzung 2026-10-15, autonom entschieden – Review durch den Nutzer ausstehend)

Zurückgestellte Kleinigkeiten aus den Reviews von M4–M5g. Verhalten, das sich dabei sichtbar ändert:

- **Schmales Terminal** (< 70 Spalten, nur ein Bereich sichtbar): Gezeigt wird der Bereich mit dem aktiven Tab. Holt sich ein Werkzeugfenster (Terminal, Run, Problems, Baum) den Fokus, bleibt eine Notiz oben stehen (bisher: Code).
- **Zu niedriges Terminal** für das untere Fenster: Terminal/Run/Problems geben den Fokus ab, Meldung „Fenster zu niedrig für das untere Fenster“; Tasten gehen nie an ein unsichtbares Fenster.
- **Suchleiste** (`Ctrl+F`) verkleinert das untere Fenster nicht mehr; ein laufendes Programm bekommt kein Größensignal.
- **Sprünge** aus Goto-Popups und Find in Path geben den Fokus dem Editor, auch wenn vorher ein Werkzeugfenster ihn hatte.
- **Notizsuche:** Dateien über 8 MB und die Infozeile geöffneter Bilder werden übersprungen; ein Treffer in der Leseansicht springt zum passenden Vorkommen.
- **Markdown:** Listen/Zitate tiefer als 32 Ebenen werden flach weiter dargestellt; Tabellenspalten werden nie schmaler als ihr breitestes Zeichen.
- **`<projekt>/notes`**, nach dem Start angelegt, erscheint ab dann (kein Neustart nötig).
- **`myde-kitty`** ohne grafische Sitzung (`DISPLAY`/`WAYLAND_DISPLAY` leer, z. B. Textkonsole): startet myDE direkt im aktuellen Terminal.
- **`release.sh`** setzt `umask 022`; **`install.sh`** kopiert Notizen mit beliebigen Dateinamen; README-apt-Zeile enthält `man-db`.
- **Temp-Ordner** abgebrochener Läufe (`/tmp/myde-<pid>-…` dieses Nutzers, Prozess beendet) räumt der nächste Start weg. Der externe Betrachter läuft in eigener Sitzung.
- **Bewusst nicht geändert:** Klick hinter das Ende einer hart umgebrochenen Bildschirmzeile landet vor deren letztem Zeichen (bräuchte eine „Cursor-Affinität“); ein breites Zeichen in einem 1 Spalte breiten Editor wird nicht gezeichnet; die Notizsuche liest die Notizen weiter im UI-Thread (durch die 8-MB-Grenze und die 10-MB-Datenmenge begrenzt).

### 7.11 M5b – Ersatz-Tasten ohne kitty-Tastaturprotokoll (Ergänzung 2026-10-15, autonom entschieden – Review durch den Nutzer ausstehend)

Vorgezogen vor die `--check`-Ausgabe aus dem Praktikum, allgemein für jedes Terminal ohne kitty-Protokoll (GNOME Terminal, xterm, Konsole, tmux …). Solche Terminals melden `Ctrl+Shift+Buchstabe` als `Ctrl+Buchstabe`, Enter/Backspace/Esc ohne Ctrl/Shift, `Ctrl+Tab` als `Tab` und einzelne Shift-Tasten gar nicht; `Alt+Taste` kommt als `Esc Taste` an und ist unterscheidbar, auch mit Shift (Großbuchstabe).

- **Erkennung:** beim Start (crossterm-Abfrage wie bisher). Nur dann gilt alles Folgende; mit kitty ändert sich nichts.
- **Alt+Shift statt Ctrl+Shift:** Jede implementierte Action, deren Tasten alle so nicht ankommen, bekommt `Alt+Shift` mit dem Buchstaben ihres `Ctrl+Shift`-Kürzels – nur wenn keine implementierte Action diese Taste schon hat (nicht implementierte JetBrains-Actions werden überdeckt), nie `Alt+Shift+O` (`Esc O` leitet eine Terminal-Sequenz ein). Die Ersatztaste wird erstes Kürzel der Action, Menüs und `Ctrl+Shift+A` zeigen sie. Mit der eingebauten Keymap: N Datei, F/R In Dateien suchen/ersetzen, A Aktion suchen, Z Redo, Q Beenden, B Typdeklaration, M Klammer, U Groß/klein, W Auswahl verkleinern, C Pfad kopieren.
- **Doppel-Shift:** `Alt+Shift+S` öffnet „Überall suchen“.
- **Übersetzung:** `Ctrl+H` (^H, manche Terminals senden so Backspace) gilt als Backspace; `Ctrl+7` (^_, so kommt `Ctrl+/` an) gilt als `Ctrl+/` (Zeilenkommentar).
- **Anzeige:** Statuszeilen-Hinweis beim Start mit den fünf wichtigsten (Datei, In Dateien suchen, Aktion, Überall suchen, Beenden), README-Abschnitt „Terminal ohne kitty“ mit der vollständigen Liste (Test hält sie gleich); `--check` verweist darauf.
- **Ohne Ersatz:** `Shift+Enter`, `Ctrl+Enter`, `Ctrl+Tab`, `Shift+Esc`, `Ctrl+Shift+J` (Alt+Shift+J hat schon eine Action), `Ctrl+Shift+Space`, Block-Kommentar – über `Ctrl+Shift+A` → jetzt `Alt+Shift+A` erreichbar. `Ctrl+Shift+Z` kommt als `Ctrl+Z` (Undo) an; README warnt.
- **Schutz:** In der Suchleiste schalten nur reine `Alt`-Buchstaben Optionen um (Alt+Shift geht an die Keymap); Ersetzen ohne Ersetzen-Feld tut nichts; der Dialog „Datei extern geändert“ antwortet nur auf `R`/`K` ohne Ctrl/Alt (Review-Fund: `Alt+Shift+A` ersetzte alle Treffer durch nichts, `Alt+Shift+R` lud neu und verwarf Änderungen).
- **Tests:** Keymap (welche Tasten fehlen, Ersatz nur wenn frei, nie O, Original bleibt), App (Alt+Shift+N/F/S, Ctrl+7, ^H, Hinweis, ohne Legacy-Modus unverändert), README-Tabelle = Ersatz-Tasten.

**Nach der Klausur:** Debugger über DAP (`gdb --interpreter=dap`, gdb ≥ 14), GUI-Frontend, weitere Sprachen (Rust, Python), optionaler Vim-Modus, Git-Integration – Fahrplan in Abschnitt 11.

**Bewusst ausgeschlossen:** Plugin-System, KI-/Full-Line-Completion, Tree-sitter, Settings-GUI (Konfiguration über `~/.config/myde/config.toml` + `keymap.xml`).

## 8. Konfiguration

- `~/.config/myde/config.toml`: Theme, Editor-Optionen (Tab-Breite, Einrückung, Autosave-Intervall, Local-History-Limits), LSP-Server pro Sprache, `[format] command/style` (clang-format), Build-Kommandos-Overrides (`[build]`, siehe 7.3). M5a: Ordner `config/` neben dem Programm hat Vorrang vor `~/.config/myde` (7.4).
- `~/.config/myde/keymap.xml`: JetBrains-Format, `parent="$default"`.
- `~/.config/myde/templates.toml`: eigene Live Templates (Format s. Abschnitt 5).
- `~/.config/myde/notes/`: eigene Notizen (Markdown/Text).
- Fehlerhafte Config → Defaults + Fehlermeldung in Statusbar, niemals Absturz.

## 9. Tests

- `myde-core`: Unit-Tests pro Edit-Kommando im Format "Text mit `|`-Caret-Markern → erwarteter Text"; `proptest` (dev-dependency) für Rope + Undo/Redo (zufällige Edit-Folgen; vollständiges Undo ergibt Original; Redo nach Undo ergibt Endzustand).
- Journal: abgeschnittene und korrupte Journale → Recovery liefert letzten gültigen Stand.
- Atomares Speichern: Fehler beim Schreiben (z. B. read-only Verzeichnis) lässt Original unverändert und meldet Fehler.
- Keymap: Parsertest gegen `docs/reference/jetbrains-keymaps/$default.xml` und `user-windows-copy.xml` (erwartete Bindings aus Abschnitt 2).
- LSP: Integrationstest gegen echten `clangd` mit Mini-C-Projekt (`struct`-Feld-Completion nach `.` und `->`, Go-to-Definition, Rename); übersprungen, wenn `clangd` fehlt.
- TUI: Snapshot-Tests mit `ratatui::backend::TestBackend` (Layout, Popup-Position am Rand).
- Generalprobe: `scripts/rehearsal.sh`, Docker `debian:stable`, apt-Liste installieren, Archiv entpacken, `--version` und `--check` (baut und führt aus, Completion über clangd; Details 7.4).

## 10. Build und Auslieferung

```toml
[profile.release]
opt-level = "z"
lto = "fat"
codegen-units = 1
strip = true
panic = "unwind"
```

- Target `x86_64-unknown-linux-musl`; CI-Gate: Binary ≤ 5 MB.
- Laufzeit-Abhängigkeiten (Ziel): `ratatui`, `crossterm`, `ropey`, `serde`, `serde_json`, `lsp-types`, `toml`, `quick-xml`, `libc`, `vt100`, `regex`, `notify`, `ruzstd`, `pulldown-cmark` (M5c, Markdown-Leseansicht); Build-Abhängigkeit `zstd` (Notizen-Einbettung, 7.5). Local History komprimiert mit `ruzstd`-Encoder, falls ausreichend, sonst unkomprimiert.
- Archiv `myde.zip` + `myde.tar.gz` über `scripts/release.sh`, Inhalt und `install.sh` siehe 7.4; README mit apt-Liste `gcc make cmake clangd clang-format man-db manpages-dev kitty` (gdb erst mit dem Debugger nach der Klausur).

## 11. Ausbau zur Alltags-IDE (M6, Ergänzung 2026-10-15, autonom entschieden – Review durch den Nutzer ausstehend)

Wunsch des Nutzers (2026-10-15): myDE auch im Alltag nutzen – viele Sprachen statt nur C, eine GUI, die offenen Punkte von „Nach der Klausur“ (Debugger, Vim-Modus, Git); dabei jede Funktion beim Bauen oder per Einstellung an- und abschaltbar, mit schneller Übersicht, was drin ist und wie groß es macht. Die Klausur-Ausgabe bleibt Maßstab: Was dort nicht gebraucht wird, darf sie weder größer noch instabiler machen.

**Grundsatz:** Jede neue Funktion ist ein Cargo-Feature des Pakets `myde` und erscheint in der Übersicht (11.1). Die Klausur-Ausgabe baut die Voreinstellung `klausur`, die Alltags-Ausgabe `alltag`. Ein Feature, das nicht gebaut wurde, kostet keine Bytes; ein gebautes lässt sich in `config.toml` abschalten.

| # | Inhalt | Feature(s) | Reihenfolge / Abhängigkeit |
|---|---|---|---|
| M6a | Feature-Schalter, Voreinstellungen, Übersicht `myde --features`, Größenmessung (Details 11.1) | – | zuerst; gilt schon für die jetzige Version |
| M6b | Mehrsprachigkeit: Sprachtabelle statt `Lang::C` (Endungen, Kommentare, Schlüsselwörter, Klammern, Einrückung), tabellengesteuerter Lexer, ein Sprachserver je Sprache (mehrere gleichzeitig, `languageId` richtig, UTF-16-Positionen), Formatierer und Bauen/Ausführen je Sprache (z. B. `cargo run`, `python3 datei`, `go run`, `node`, `sh`). Erste Sprachen: C, C++, Rust, Python, Shell, Go, JavaScript/TypeScript, Java; Markdown/TOML/JSON/YAML nur Hervorhebung. | `lang-c`, `lang-rust`, … je Sprache | nach M6a; vorher kurzer Entwurf mit dem Nutzer (Sprachliste) |
| M6c | GUI: eigenes Fenster, das dieselbe Oberfläche zeichnet (Zeichenraster wie im Terminal, gezeichnet mit `winit` + `softbuffer` + `fontdue`); volle Tastatur ohne kitty (Doppel-Shift, `Ctrl+Shift+…`), Bilder direkt, Maus pixelgenau. Später echte GUI-Elemente möglich. | `gui` | nach M6b; **Richtungsentscheidung, Freigabe durch den Nutzer nötig** |
| M6d | Debugger über DAP (`gdb --interpreter=dap`, gdb ≥ 14; später `lldb-dap`, `debugpy`) | `debugger` | nach M6b |
| M6e | Git: Änderungsmarken am Rand, Commit-Dialog, Diff, Annotate | `git` | beliebig nach M6a |
| M6f | Optionaler Vim-Modus | `vim` | zuletzt |

**Warum die GUI als „Zeichenraster im Fenster“ (M6c):** Gemessen am 2026-10-15 mit Wegwerf-Prototypen (Release, `opt-level = "z"`, LTO): `winit` + `softbuffer` + `fontdue` ≈ 0,3 MB, `eframe`/`egui` ≈ 4,8 MB – allein so groß wie das ganze Größen-Gate. Das Raster nutzt die vorhandene Oberfläche unverändert (ein weiteres ratatui-Backend), also keine zweite UI, die auseinanderläuft. Einschränkung: Die GUI braucht glibc und X11/Wayland, läuft also nicht im statischen musl-Programm; sie wird ein eigenes Programm `myde-gui` der Alltags-Ausgabe. Die Klausur-Ausgabe bleibt TUI.

**Bewusst weiter ausgeschlossen:** Tree-sitter (Größe; Sprachserver liefern Semantic Tokens), Plugin-System, KI-Completion.

### 11.1 M6a – Feature-Schalter (Details)

**Features des Pakets `myde`** (Name = Cargo-Feature = Schlüssel in `config.toml`, Bindestrich dort als Unterstrich):

| Feature | Inhalt | braucht | Abhängigkeiten, die entfallen |
|---|---|---|---|
| `lsp` | Sprachserver: Completion, Parameter-Info, Quick-Doc, Go-to, Usages, Rename, `Alt+Enter`, Diagnostics/Problems, Semantic Tokens, `Ctrl+W` über den Server, Struktur über den Server | – | `myde-lsp`, `serde_json` |
| `format` | `Ctrl+Alt+L` mit clang-format | – | – |
| `templates` | Live Templates (`Tab`, `Ctrl+J`, `T`-Einträge im Completion-Popup) | – | – |
| `run` | Bauen/Ausführen, Run-Fenster, klickbare Compilerfehler, `compile_flags.txt` | – | `myde-term`, `vt100` (wenn auch ohne `terminal`) |
| `terminal` | Terminal `Alt+F12` | – | wie `run` |
| `find-in-path` | Suchen/Ersetzen in Dateien `Ctrl+Shift+F/R` | – | – |
| `notes` | Notizbaum, Notizbereich, Suche in Notizen, Markdown-Leseansicht | – | `pulldown-cmark` |
| `media` | PDFs als Text, Bilder in kitty, externer Betrachter | `notes` | – |
| `embedded-notes` | Notizen komprimiert ins Programm (wie bisher, nicht in den Voreinstellungen) | `notes` | – |

Immer dabei (Kern, kein Schalter): Editor mit allen Editor-Actions, Tabs, Suchen/Ersetzen in der Datei, Projektbaum mit Dateioperationen, Goto/Search Everywhere/Recent/Struktur (Scanner), Speichern, Journal, Local History, Keymap mit Ersatz-Tasten, `--check`, `--recover`. Begründung: Datensicherheit und Grundbedienung sind nicht verhandelbar und klein.

**Voreinstellungen:** `klausur` = alle oben außer `embedded-notes`; `alltag` = `klausur` plus künftige Alltags-Features (M6b ff.); `default = ["alltag"]`. `scripts/release.sh` baut `--no-default-features --features klausur`, überschreibbar mit `MYDE_FEATURES` (z. B. `MYDE_FEATURES="lsp run"`). `--embed-notes` fügt `embedded-notes` hinzu.

**Abschalten per Einstellung:** Abschnitt `[features]` in `config.toml`, je Feature `name = true|false` (Standard `true`). Abgeschaltet heißt: Die Actions des Features tun nichts außer der Statusmeldung „<Funktion> ist abgeschaltet (config.toml, [features])“, erscheinen nicht in „Aktion suchen“, automatische Teile laufen nicht (kein Sprachserver-Start, keine `T`-Einträge, kein Notiz-Index). Nicht gebaut: dieselbe Wirkung mit „<Funktion> ist in diesem Programm nicht enthalten“. Ein Feature, dessen Voraussetzung aus ist, gilt als aus. Unbekannte Schlüssel → Statusmeldung wie bei anderen Einstellungsfehlern.

**Übersicht:**
- `myde --features` druckt eine Tabelle: Feature, eingebaut (ja/nein), aktiv (ja/nein/–), Beschreibung; darunter die gelesene Einstellungsdatei.
- `myde --check` nennt abgeschaltete und fehlende Features als Hinweis (kein Fehler) und prüft Werkzeuge nur für eingebaute, aktive Features (z. B. kein clangd-Test ohne `lsp`).
- `scripts/feature-sizes.sh` baut das Klausur-Programm einmal vollständig, einmal ohne Features und einmal je ohne ein Feature, und schreibt die Tabelle „Feature – spart ca. … KB“ nach `docs/features.md`. README-Abschnitt „Funktionen ein- und ausschalten“ verweist darauf.

**Umsetzung:** Eine Tabelle `features.rs` (Name, Beschriftung, Beschreibung, Voraussetzung, `cfg!(feature)`, zugehörige Action-IDs) ist die einzige Quelle; ein Test prüft, dass sie mit den `[features]` in `Cargo.toml` übereinstimmt. Nicht gebaute Module werden durch kleine Ersatzmodule mit gleicher Schnittstelle ersetzt, damit die Aufrufstellen ohne `cfg` auskommen, wo das geht. `scripts/check.sh` baut zusätzlich ohne Features und mit jedem Feature einzeln (clippy, ohne Tests) und führt die Feature-Tests auch ohne Features aus.

**Tests:** Tabelle = Cargo.toml; `--features`-Ausgabe; abgeschaltetes Feature: Action meldet sich, fehlt in „Aktion suchen“, Sprachserver startet nicht, keine `T`-Einträge; Voraussetzung aus → abhängiges aus; unbekannter Schlüssel → Meldung; dist/config.toml listet `[features]`; Build ohne Features startet, öffnet, bearbeitet und speichert eine Datei.

**Umsetzung (2026-10-15):** Gemessen (`docs/features.md`): alle Funktionen 3,25 MB, nur Kern 2,31 MB; am meisten sparen `notes` (mit `media`, ≈ 430 KB inkl. Markdown-Parser) und `lsp` (≈ 230 KB). Getroffene Entscheidungen: `pulldown-cmark` bleibt eine normale Abhängigkeit von `myde-core` (ohne `notes` entfernt LTO den Parser, Messung bestätigt); die Codeprüfungen von `--check` für gcc/make/cmake bleiben im Programm und werden nur zur Laufzeit übersprungen (wenige KB); der rechte Notizbereich (Layout) gehört zum Kern. Positionen/Completion-Einträge liegen jetzt in `myde_core::textpos`, Navigation in `nav.rs`, Quick-Doc mit man-Seiten in `quickdoc.rs` – so funktionieren Completion-Popup (Live Templates), `Ctrl+Q` (man), `Ctrl+F12` und `Ctrl+W` auch ohne `lsp`.

### 11.2 M6b – Mehrsprachigkeit (Entwurf 2026-10-15, vom Nutzer freigegeben 2026-10-15: „sehr gut, mache weiter“; Details autonom)

Ziel: Dieselbe Bedienung (Hervorhebung, `Ctrl+/`, Klammern, Einrückung, Completion, Go-to, Rename, Fehler, `Ctrl+Alt+L`, `Shift+F10`) für viele Sprachen; jede Sprache ein Feature `lang-<id>`, die Klausur-Ausgabe nur `lang-c`.

**Sprachtabelle** (`myde-core`, ersetzt `enum Lang { C, Plain }`): je Sprache `id`, Name, Dateiendungen und -namen (`Makefile`, `Dockerfile`), Zeilen-/Blockkommentar, Schlüsselwörter, Typwörter, Stringarten (einfach, mehrzeilig wie `"""`/Backticks, roh wie `r#"…"#`), `#`-Präprozessor ja/nein, Einrückungsregel (nach `{`, nach `:` wie Python, keine), Klammerpaare, `languageId` fürs LSP. `Plain` bleibt für Unbekanntes.

**Erste Sprachen** (Vorschlag, bitte bestätigen oder ändern): C, C++, Rust, Python, Shell, Go, JavaScript/TypeScript, Java; nur Hervorhebung: Markdown, TOML, JSON, YAML, Makefile.

**Lexer:** ein tabellengesteuerter Lexer statt des C-Lexers, Zustände für mehrzeilige Kommentare und Strings; feinere Farben weiter über Semantic Tokens des Servers. Kein Tree-sitter (Größe).

**Sprachserver:** `[lsp.<id>] command = […]` mit Vorgaben `clangd` (c, cpp), `rust-analyzer`, `pylsp` (oder `pyright-langserver --stdio`), `gopls`, `typescript-language-server --stdio`, `jdtls`, `bash-language-server start`. Mehrere Server gleichzeitig, einer je Befehl (c und cpp teilen clangd); Positionskodierung aushandeln (UTF-16 als LSP-Standard, UTF-8/32 wenn angeboten) – heute rechnet myDE nur in Zeichen. Statuszeile nennt den Server der aktiven Datei. Bestehendes `[lsp] command` gilt weiter für C.

**Formatieren:** `[format.<id>] command`; Text über stdin/stdout (`rustfmt --emit stdout`, `black -q -`, `gofmt`, `shfmt`, `prettier --stdin-filepath`), clang-format wie bisher mit Ersetzungsliste.

**Bauen/Ausführen:** Erkennung nach Projektdatei: `Cargo.toml` → `cargo run`, `go.mod` → `go run .`, `package.json` → `npm start`/`node datei`, `pyproject.toml`/`.py` → `python3 datei`, `.sh` → `sh datei`, einzelne `.java` → `java Datei.java`; Make/CMake wie bisher. Klickbare Fehler zusätzlich für rustc (`--> datei:z:s`), Python-Tracebacks (`File "x", line n`) und Go (`datei:z:s:`).

**Live Templates:** `templates.toml` bekommt `lang = "rust"` (fehlt: C); eingebaut zunächst nur C.

**`--check`:** prüft Server/Compiler nur für eingebaute und eingeschaltete Sprachen.

**Reihenfolge:** M6b1 Tabelle, Lexer, Kommentare/Einrückung, Bauen/Ausführen; M6b2 mehrere Sprachserver mit Positionskodierung und Formatierer. Größe: Schätzung 10–30 KB je Sprache (Tabellen), Messung mit `scripts/feature-sizes.sh`.

**Umsetzung M6b1 (2026-10-15):** Sprachtabelle `myde_core::lang`, tabellengesteuerter Lexer (zusätzlich eigene Regeln für Markdown, TOML/YAML, Makefile), `Ctrl+/` je Sprache (`#`-Kommentare mit Leerzeichen), Enter nach `:` (Python, YAML) und in `[]`, Symbole ohne Server (Definitions-Schlüsselwörter) für `Ctrl+F12`/Goto Symbol, `Shift+F10` je Sprache, klickbare Fehler von rustc/Python/Go/Java/node, Vorlagen mit `lang`, `--check` prüft die Werkzeuge eingebauter Sprachen. Größe: jede Sprache < 4 KB, alle zusammen 28 KB; die Klausur-Ausgabe (nur C) wuchs um ≈ 37 KB (allgemeiner Lexer, Ausführ-Pläne) auf 3,31 MB. Entscheidungen (autonom): C ist Kern ohne `lang-c`-Schalter; Sprachen nur beim Bauen wählbar (kein `[features]`-Schlüssel); `()`-Enter in C unverändert; Go ohne eigenen Bau-Schritt (`go run` meldet Fehler selbst); TypeScript über `node` (ab 23.6); Sprachserver für andere Sprachen folgt in M6b2.

**Umsetzung M6b2 (2026-10-15):** `Lsp` ist ein Pool (ein Server je Befehl, Anfragen an den Server der Datei, IDs poolweit eindeutig), Positionen in der Kodierung des Servers (UTF-32/16/8 ausgehandelt), `languageId` aus der Tabelle, Statuszeile nennt den Server der aktiven Datei. Sicherheitsentscheidung (nach zwei Funden der automatischen Sicherheitsprüfung): nur clangd startet von selbst; alle anderen Server erst, wenn `[lsp.<id>] command` sie nennt, weil sie Projektcode ausführen können; prettier läuft mit `--no-config`. `Ctrl+Alt+L` je Sprache über stdin/stdout-Formatierer (`[format.<id>] command`, `{file}`), C/C++ weiter clang-format. `--check` nennt die Server (eingeschaltet: Version, sonst wie man sie einschaltet).

### 11.3 M6c – GUI (Ergänzung 2026-10-15; Richtung aus §11 vom Nutzer mit „sehr gut, mache weiter“ beantwortet – als Freigabe gewertet, Details autonom)

Eigenes Programm `myde-gui` (Crate `myde-gui`, nur Alltags-Ausgabe, glibc): ein Fenster, das dieselbe Oberfläche als Zeichenraster zeichnet. Kein zweites UI: dieselbe `App` und dasselbe `render`, nur ein anderes ratatui-Backend.

- **Zeichnen:** `winit` (Fenster, Ereignisse; X11 und Wayland, Bibliotheken per dlopen) + `softbuffer` (Pixel ohne GPU) + `fontdue` (Glyphen). Zellgröße aus der Schrift; Hintergrund je Zelle, Glyphe mit Deckkraft gemischt, Fett als doppelt gezeichnet, Unterstreichung, Cursor als 2-px-Balken. Breite Zeichen über zwei Zellen.
- **Schrift:** `MYDE_GUI_FONT` (Pfad), sonst `fc-match monospace`, sonst bekannte Pfade (DejaVu Sans Mono, Noto Sans Mono, Liberation Mono); Größe `MYDE_GUI_SIZE` (Pixel, Standard 16). Ohne Schrift: Fehlermeldung, Ende.
- **Tastatur:** volle Tasten wie kitty mit Protokoll: `Ctrl+Shift+…`, einzelne Shift-Drücke (Doppel-Shift), `Shift+Enter`, `Ctrl+Tab`; AltGr-Zeichen (`@`, `{`, `\` auf deutscher Tastatur) tippen, statt Kürzel auszulösen.
- **Maus:** Klick, Ziehen, Rad wie im Terminal (Zelle unter dem Zeiger).
- **Lebenszyklus:** Schließen des Fensters = Beenden wie `Ctrl+Shift+Q` (speichert; gelingt das nicht, bleibt das Fenster mit der Meldung offen). Fokusverlust speichert. `SIGTERM`/`SIGHUP` wie im Terminal. Panic-Schutz wie im Terminal (Zustand bleibt, crash.log).
- **Nicht in M6c:** Bilder in Notizen (kitty-Grafik), eigene Menüs/Dialoge, Schrift-Einstellung in `config.toml`, HiDPI-Skalierung außer über `MYDE_GUI_SIZE`.
- **Tests:** Backend (Zellen, Cursor, Größe), Tastenumsetzung (Ctrl+Shift+N, Shift allein, AltGr-`@`, BackTab), Zeichnen in einen Puffer (Hintergrundfarbe, Glyphe sichtbar), Start unter Xvfb.

**Umsetzung M6c (2026-10-15):** Crate `myde-gui` (Binary 4,5 MB, nur libc gelinkt, X11/Wayland per dlopen). Unter Xvfb geprüft: Zeichnen, Tippen inkl. Umlaute und AltGr, `Shift+F10` baut und startet, Doppel-Shift, `Ctrl+Shift+Q`. Nicht automatisiert getestet: die Ereignisschleife selbst (braucht ein Display); Raster, Zeichnen und Tastenumsetzung haben Unit-Tests.

### 11.3a M6c2 – Fensteraussehen (Wunsch des Nutzers 2026-10-15: „Zeilen oder andere Menüs … etwas mehr fensterlike“; Details autonom)

In `myde-gui` sehen Linien, Dialoge, Popups, Tabs, Eingabefelder und markierte Listenzeilen wie Fensterelemente aus, nicht wie Terminal-Zeichen. Text bleibt im Zellraster (Monospace); `myde` im Terminal zeichnet unverändert.

- **Hinweise (`myde_tui::shapes`):** Die Zeichenfunktionen melden zusätzlich, was sie wohin zeichnen, in Zellen und mit den Themefarben:
  `Dialog` (`draw_box`: Rechteck, Hintergrund, Rahmenfarbe), `Popup` (Completion, Parameter-Info), `Tab` (Tableiste; aktiv ja/nein), `Field` (Eingabezeilen: Suchen-Dialog, Prompt, Suchleiste), `Pick` (markierte Zeile in Dialoglisten, Completion, Baum).
  Gesammelt wird nur nach `shapes::enable()` (thread-lokal, je Bild neu); ohne das kein Speicher, kein Effekt.
- **Zeichnen (myde-gui):** Hintergründe → Formen → Glyphen → Linien → Cursor.
  - Linienzeichen U+2500–U+257F (dünn, dick, doppelt, runde Ecken; gestrichelte als durchgehend) und Blockzeichen U+2580–U+259F geometrisch, lückenlos über Zellgrenzen – auch im eingebauten Terminal (z. B. `htop`, `mc`).
  - **Dialog:** weicher Schatten, runde Ecken, 1-px-Rahmen am Außenrand statt Rahmenzeichen, Titelzeile als hellere Kopfleiste.
  - **Popup:** kleiner Schatten, runde Ecken, 1-px-Rahmen.
  - **Tab:** aktiver Tab mit 2-px-Akzentlinie unten (`theme.accent`, JetBrains-Blau).
  - **Feld:** abgerundeter 1-px-Rahmen in Akzentfarbe um die Eingabezeile.
  - **Pick:** markierte Zeile als abgerundete Fläche, links und rechts eingerückt.
  - Runde Ecken übernehmen außen die Farbe, die neben dem Rechteck liegt.
- **Nicht in M6c2:** Menüleiste, Kontextmenüs, Hover, Proportionalschrift, Scrollbalken, Animation.
- **Klausur:** Darstellung im Terminal bit-gleich (Test), `myde` wächst nur um die Hinweis-Aufrufe.
- **Tests:** Hinweise aus/an; Terminal-Puffer gleich mit und ohne `enable`; Painter: Linienzeichen füllt die Zelle lückenlos, Dialogschatten dunkelt außen ab, runde Ecke behält die Nachbarfarbe, Pick lässt die Ecken in Grundfarbe, aktiver Tab hat die Akzentlinie; Bilder unter Xvfb vorher/nachher.

**Umsetzung M6c2 (2026-10-15):** `myde_tui::shapes` (thread-lokal, aus bis `enable`), Painter mit `lines.rs` (Linien/Blöcke als Geometrie) und `deco.rs` (Schatten, runde Rahmen, Pille; Formen, die später gezeichnet werden, verdecken frühere). Eingabefelder melden ihre Fokusfarbe (Suchleiste: nur das aktive Feld blau). Unter Xvfb mit Vorher/Nachher-Bildern geprüft: Suchen-Dialog, Completion, Tabs, Baum-Trennlinie.

### 11.4 M6d – Debugger (Ergänzung 2026-10-15; Fahrplan aus §11 freigegeben mit „sehr gut, mache weiter“, Details autonom)

C und C++ mit gdb über DAP (`gdb -i dap`, gdb ≥ 14), JetBrains-Tasten. Feature `debugger` (braucht `run`), **auch in `klausur`** – in der Klausur am nützlichsten; ohne passendes gdb nur eine Meldung.

- **Machbarkeit (2026-10-15, gdb 18.1):** Ohne eigenes Terminal liest das Programm die DAP-Leitung (scanf scheitert, Ausgabe zerstört das Protokoll). Mit `-iex "set inferior-tty /dev/pts/N"` laufen Ein- und Ausgabe über ein Pseudo-Terminal von myDE; Haltepunkt, `next`, `stepIn`, `continue`, `scopes`/`variables` (struct und Array aufklappbar), `evaluate` funktionieren.
- **Haltepunkte:** `Ctrl+F8` (ToggleLineBreakpoint) an der Caret-Zeile, Klick in die linke Randspalte; rotes `●` im Rand. Sie wandern mit Änderungen mit (Marken im `Document`, bei jedem `apply`/Undo/Redo umgerechnet; beim Ersetzen des ganzen Texts bleiben die Zeilennummern). Fällt eine Zeile weg, landet der Haltepunkt auf der Nachbarzeile (doppelte fallen zusammen). Schließen eines Tabs behält sie für die Sitzung; nicht über Neustarts.
- **Starten:** `Shift+F9` (Debug) baut wie `Shift+F10`, aber eigene Bau-Projekte (Auto) mit `-O0` statt `-O…` (`-g` erzwungen); Make/CMake wie sie sind. Dann gdb mit eigenem Pseudo-Terminal, `ASAN_OPTIONS=detect_leaks=0:abort_on_error=1` (LeakSanitizer geht unter ptrace nicht; ein ASan-Fehler hält mit SIGABRT an, Statuszeile mit der `SUMMARY`-Zeile; eigenes `ASAN_OPTIONS` aus Umgebung oder Run-Konfiguration bleibt), Haltepunkte aller Dateien, `configurationDone`. Andere Sprachen: Meldung „Debuggen: nur C/C++ (gdb)“.
- **Steuern:** `F8` Schritt (next), `F7` hinein (stepIn), `Shift+F8` heraus (stepOut), `F9` weiter (continue), `Alt+F9` bis zum Caret (vorläufiger Haltepunkt), `Ctrl+F2` beenden (vor dem Lauf-Stopp), `Alt+F8` Ausdruck auswerten (Eingabezeile, Ergebnis in der Meldung). Die Tasten wirken auch, wenn das Debug-Fenster oder die Konsole den Fokus hat.
- **Anzeige:** Beim Anhalten springt der Editor zur Stelle (Datei öffnen, Zeile blau hinterlegt, `▶` im Rand). **Debug-Fenster** (`Alt+5`, unten wie Run): zwei Ansichten, „Debugger“ (links Aufrufstapel, rechts Variablen des gewählten Rahmens als Baum: `→`/Enter aufklappen, `←` zu) und „Konsole“ (Ein-/Ausgabe des Programms, Eingabe wird an das Programm geschickt). `Tab` wechselt; beim Anhalten automatisch „Debugger“, beim Weiterlaufen „Konsole“. Ende: „Programm beendet (Code N)“, Markierung weg.
- **Fehler:** gdb fehlt/zu alt → Meldung mit `apt: gdb` und Version; Antwort bleibt 10 s aus → Meldung, Sitzung beendet; gdb stirbt → Sitzung beendet, Konsole bleibt lesbar.
- **`--check`:** Zeile „gdb“ (Version; ⚠ unter 14: „Debugger braucht gdb ≥ 14“).
- **Nicht in M6d:** bedingte Haltepunkte, Watches, Werte ändern, Threads-Auswahl, Anhängen an Prozesse, andere Sprachen (lldb-dap, debugpy), Haltepunkte über Neustarts, gdb/MI für gdb < 14 (Option, falls der Klausurrechner Debian 12 mit gdb 13 hat).
- **Tests:** DAP-Kodierung/Antwortzuordnung; Haltepunkt-Marken (Einfügen/Löschen/Undo/Ersetzen); Debug-Flags; Fenster-Rendering (Rahmen, Variablenbaum); Ende-zu-Ende mit echtem gdb (übersprungen ohne gdb ≥ 14): Haltepunkt, Eingabe über Pseudo-Terminal, Variable, Schritt, Ende.

**Umsetzung M6d (2026-10-15):** `myde_core::document` Zeilenmarken, `myde_term::proc::Proc::tty`, `myde_lsp::dap`, `myde_tui::debugwin`, `crates/myde/src/debug.rs`. Feature `debugger` kostet 68 KB (Klausurprogramm 3 412 896 Bytes). Ende-zu-Ende-Tests mit echtem gdb 18.1 und Live-Test in tmux. Das Debug-Fenster bekommt beim Start den Fokus (Konsole), damit Eingaben das Programm erreichen.

### 11.5 M6e – Git (Ergänzung 2026-10-15; Fahrplan aus §11 freigegeben mit „sehr gut, mache weiter“, Details autonom)

Git wie in JetBrains, über das Programm `git` (keine Bibliothek: kostet keine Megabytes, kann alles, was die installierte Version kann). Feature `git`, **nur in `alltag`, nicht in `klausur`** (Klausurrechner ohne Repository; weniger Code = stabiler). Ohne `git` oder außerhalb eines Repositorys bleibt alles still; die Aktionen melden „Kein Git-Repository“ bzw. „git nicht gefunden“.

- **Änderungsmarken** in der letzten Randspalte, verglichen mit `HEAD` (wie JetBrains): `▍` grün = neue Zeilen, `▍` blau = geänderte, `▁` grau = gelöschte Zeilen darunter (`▔` auf Zeile 1, wenn am Dateianfang gelöscht wurde). Berechnet aus dem Puffer (nicht der Datei), je Textversion zwischengespeichert, mit dem vorhandenen Zeilen-Diff (`myde_core::diff`). Zeilenenden werden vor dem Vergleich angeglichen.
- **Navigieren/Zurücknehmen:** `Ctrl+Alt+Shift+↓/↑` nächste/vorige Änderung (VcsShowNextChangeMarker/…Prev…), `Ctrl+Alt+Z` (Vcs.RollbackChangedLines) setzt die Änderungsblöcke an der Caret-Zeile bzw. in der Auswahl auf `HEAD` zurück – eine normale, rückgängig machbare Bearbeitung.
- **Commit** `Ctrl+K` (CheckinProject; auch `Alt+0`): speichert alle Dateien, Dialog mit den geänderten Dateien (`[x]`, Status M/A/D/R/?; unversionierte zunächst nicht angehakt), Nachrichtenzeile, Diff der gewählten Datei. `↑/↓` Datei, `Space` an/aus, `Enter` committen, `Ctrl+Alt+K` committen und pushen, `Alt+M` Amend (Nachricht des letzten Commits vorbelegt), `Ctrl+D` Diff im Vollbild, `Esc` schließen (Nachricht bleibt für das nächste Mal). Committet werden genau die angehakten Dateien (`git update-index` für neue, dann `git commit --only` mit den Pfaden), im Hintergrund (Hooks dürfen dauern); Ergebnis in der Statuszeile („Commit a1b2c3d: …“ bzw. die Fehlerzeile mit der Ursache; die ganze Ausgabe über das VCS-Menü).
- **Push** `Ctrl+Shift+K` (Vcs.Push): `git push`; ohne Upstream `git push -u origin HEAD`, wenn `origin` existiert. Im Hintergrund, ohne Rückfragen (kein Terminal für git/ssh: eigene Sitzung, `GIT_TERMINAL_PROMPT=0`; Passwortabfrage → Fehlermeldung statt Hänger; ohne `GPG_TTY`, damit pinentry nicht in myDEs Terminal fragt), nach 10 min abgebrochen. Beenden während Commit oder Push fragt einmal nach.
- **Diff im Vollbild** (aus dem Commit-Dialog `Ctrl+D`, für die aktuelle Datei über „Aktion suchen“: Show Diff): `+`/`-`-Zeilen farbig, `↑/↓/PgUp/PgDn` blättern, `F7`/`Shift+F7` bzw. `Alt+Shift+→/←` nächste/vorige Änderung, `Esc` zurück.
- **Annotate** (Aktion „Annotate“, Umschalten): links neben den Zeilennummern Datum und Autor des letzten Commits je Zeile (`git blame --porcelain --contents -` mit dem Pufferinhalt; nicht committete Zeilen leer). Bei Bearbeitungen wandern die Angaben mit (Diff zwischen annotiertem und aktuellem Text). Klick auf eine Angabe zeigt den Commit (Hash, Autor, Datum, Nachricht).
- **VCS-Menü** `Alt+`` (Vcs.QuickListPopupAction): Commit, Push, Show Diff, Annotate, Rollback Lines.
- **Farben im Projektbaum und in den Tabs:** geändert blau, neu grün, unversioniert rotbraun, Konflikt rot (wie JetBrains). **Statusleiste** rechts „Git: <Zweig>“.
- **Aktualisieren:** beim Start, nach jedem Speichern, nach Commit/Push und wenn sich `.git/HEAD` oder `.git/index` ändern (Zeitstempel, alle 2 s geprüft; also auch nach `git checkout`/`commit` im Terminal). `git status` läuft im Hintergrund.
- **`--check`:** Zeile „git“ (Version; nur Hinweis), wenn das Feature eingebaut ist.
- **Nicht in M6e:** Log-Fenster (`Alt+9`), Zweige wechseln/anlegen, Pull/Update, Merge-Konflikte lösen, mehrzeilige Commit-Nachrichten, Teil-Commits einzelner Blöcke, Stash/Shelve.
- **Tests:** Blöcke aus dem Diff (neu/geändert/gelöscht, Anfang/Ende), Zurücknehmen, Navigation; Parser für `status --porcelain -z` (Umbenennung, Leerzeichen, unversioniert) und `blame --porcelain`; Rand-Rendering; Commit-Dialog-Rendering; Ende-zu-Ende in einem Wegwerf-Repository: Marken nach Bearbeiten, Commit nur angehakter Dateien, Amend, Annotate, Baumfarben, Push in ein lokales Bare-Repository.

**Umsetzung M6e (2026-10-15):** `myde_core::diff::{hunks, gutter_marks, rollback}`, `myde_core::git` (Status-/Blame-Parser, `risky_config`), `myde_tui::vcs` (Commit-Dialog, Vollbild-Diff), `crates/myde/src/git.rs`. Feature `git` kostet 92 KB (nur `alltag`; Klausurprogramm unverändert 3 425 184 Bytes). **Sicherheit:** Bevor myDE in einem Repository `git` startet, prüft es dessen eigene Einstellungen (`git config --list --show-scope --includes`, Bereiche `local`/`worktree`) gegen eine Erlaubnisliste – `git status` würde sonst z. B. `core.fsmonitor` oder Filterprogramme aus einer heruntergeladenen `.git/config` ausführen. Nicht erlaubte Einträge → keine Git-Funktionen in diesem Repository, Meldung nennt sie. Die Prüfung läuft erneut bei jeder Änderung von `HEAD`, Index, `logs/HEAD` oder `config`; `include`/`includeIf` gelten als nicht vertrauenswürdig; nicht lesbare Einstellungen → Git aus. Pfade gehen wörtlich an git (`:(literal)`), `status` mit `--ignore-submodules=all`; Commit immer mit `--only`.

### 11.6 M6f – Vim-Modus (Ergänzung 2026-10-15; Fahrplan aus §11 freigegeben mit „sehr gut, mache weiter“, Details autonom)

Ein Vim-Modus wie IdeaVim in JetBrains: Vim-Bedienung im Editor, die IDE-Tastenkürzel bleiben. Feature `vim`, **nur in `alltag`** (Klausur unverändert). Eingebaut heißt nicht eingeschaltet: Start-Zustand `[editor] vim = false` in `config.toml`; umschalten mit der Aktion „Vim-Modus“ (VimPluginToggle, über `Ctrl+Shift+A`), gilt bis zum Beenden. Begriffe und Voreinstellungen folgen **Neovim** (der Nutzer lernt nvim).

- **Modi:** Normal, Insert, Replace (`R`), Visual (`v`), Visual Line (`V`), Visual Block (`Ctrl+V`, als mehrere Carets), Befehlszeile `:` und Suche `/` `?` in der Statuszeile. Statusleiste rechts: `NORMAL`/`INSERT`/`VISUAL`/`V-LINE`/`V-BLOCK`/`REPLACE`, angefangene Befehle (`2d`) und `recording @q`. Block-Caret in Normal/Visual (als umgekehrte Zelle gezeichnet, gleich in Terminal und GUI).
- **Wer bekommt welche Taste:** Im Insert-Modus ist alles wie bisher (JetBrains-Tasten, Completion, Live Templates, Klammerpaare); nur `Esc` (auch `Ctrl+[`) wechselt nach Normal und schließt dabei offene Popups. Im Normal-/Visual-Modus gehen Tasten ohne Ctrl/Alt an Vim, dazu `Ctrl+R` `Ctrl+D` `Ctrl+U` `Ctrl+O` `Ctrl+I`/`Tab` `Ctrl+V` `Ctrl+A` `Ctrl+X` (in Visual bleiben `Ctrl+A`/`Ctrl+X` Alles auswählen/Ausschneiden); AltGr-Zeichen, die als Ctrl+Alt ankommen, gelten als Zeichen; alle anderen (z. B. `Ctrl+S`, `Ctrl+Shift+A`, `Ctrl+B`, `Ctrl+F`, `Ctrl+E`, `Alt+…`, `F…`, Doppel-Shift) bleiben IDE-Aktionen. Panels (Baum, Run, Terminal, Dialoge) bleiben unberührt.
- **Normal:** Zähler, Register `"x`; Bewegungen `h j k l w W b B e E ge gE 0 ^ $ _ + - Enter gg G f F t T ; , % { } H M L n N * #`, Marken `` `a `` `'a`, Pfeiltasten/Pos1/Ende/Bild↑↓; Operatoren `d c y > < gu gU g~ gc` mit Bewegung, Textobjekt (`iw aw iW aW i( a( ib ab i{ a{ iB aB i[ a[ i< a< i" a" i' a' i` a` ip ap`) oder verdoppelt (`dd`, `cc`, `yy`, `>>`, `gcc` …); `x X D C s S Y`(= `y$` wie nvim) `p P J ~ r R i a I A o O u Ctrl+R .`; `Ctrl+D/U` halbe Seite, `zz zt zb`, `Ctrl+A/X` Zahl ±, `m{a-z}`, `` ` ` ``/`''` zurück, Makros `q{a-z}`…`q`, `@{a-z}`, `@@`, `ZZ` `ZQ`.
- **IDE über Vim-Tasten** (wie nvim 0.10/0.11 und IdeaVim): `gd` Deklaration, `K` Quick-Doc, `grn` Umbenennen, `grr` Verwendungen, `gri` Implementierung, `gra` Alt+Enter-Aktionen, `gO` Struktur, `[d` `]d` voriger/nächster Fehler, `gt` `gT` nächster/voriger Tab, `Ctrl+O`/`Ctrl+I` Zurück/Vor.
- **Visual:** Bewegungen und Textobjekte erweitern; `d x c s y > < ~ u U J gc p P r o`, `D X Y C S R` zeilenweise (im Block `D` und `C` bis zu den Zeilenenden, `X` und `Y` nur der Block), `I`/`A` im Block (Einfügen auf allen Zeilen über mehrere Carets), `:` mit `'<,'>`. Eine Maus- oder IDE-Auswahl (`Ctrl+W`, `Ctrl+A`) wechselt nach Visual, verschwindet sie, zurück nach Normal. Mehrere Auswahlen (`Alt+J`), ein Live Template oder ein In-place-Rename wechseln nach Insert (Tippen ersetzt; wie IdeaVim); `Esc` übernimmt dabei den neuen Namen.
- **Register:** das unbenannte Register ist die Zwischenablage (wie nvim mit `clipboard=unnamedplus`, also `yy` und dann `Ctrl+V` woanders); `"a`–`"z` (`"A` hängt an), `"0` letzter Yank, `"_` verwirft, `"+`/`"*` = Zwischenablage. Systemtext mit Zeilenende am Schluss wird zeilenweise eingefügt.
- **Rückgängig:** ein Vim-Befehl samt seiner Eingabe ist ein Schritt für `u` (auch für `Ctrl+Z`). `.` wiederholt die letzte Änderung samt eingegebenem Text, mit neuem Zähler.
- **Befehlszeile:** `:w` `:q` `:wq` `:x` `:q!` `:wa` `:qa` `:qa!` `:wqa` `:xa`, `:<Zahl>`, `:e <Datei>`, `:bn` `:bp`, `:noh`, `:s/alt/neu/[gi]` mit Bereich (`%`, `N,M`, `.`, `$`, `'<,'>`). `:q` schließt den Tab (wie IdeaVim), `:qa` beendet myDE. **`:q!` verwirft nichts** – myDE speichert immer (Grundsatz „nie Änderungen verlieren“).
- **Suche:** Muster in der Syntax der `Ctrl+F`-Regex (Rust/Perl), nicht Vims eigener; `\<` `\>` werden zu Wortgrenzen. Groß/klein wird unterschieden (Vim-Voreinstellung). Treffer bleiben hervorgehoben bis `:noh` (wie nvim). Ersetzen: `\1`/`&` werden übersetzt.
- **Sicherheit/Stabilität:** Zähler höchstens 10 000; Einfügen/Wiederholen bricht über 10 MB Text ab; Makros höchstens 100 000 Tasten je Aufruf und 20 Ebenen tief (ein Makro, das sich selbst aufruft, hängt nicht).
- **Nicht in M6f:** `.vimrc`/eigene Zuordnungen, `:set`, Fenster teilen (`Ctrl+W`), Faltungen, Vims Regex-Syntax, Tag-Textobjekte (`it`/`at`), `gv`, `gJ`, `=`, globale Marken (`A`–`Z`), eigene Sprungliste (nutzt Zurück/Vor), Insert-Tasten `Ctrl+W`/`Ctrl+R`/`Ctrl+O`, Zähler bei Textobjekten.
- **Tests:** Parser (Zähler, Register, Operator + Bewegung/Textobjekt, Präfixe, ungültige Folgen), Bewegungen und Textobjekte auf Beispieltexten, Ende-zu-Ende über Tasten: Bewegen, Operatoren, Einfügen + `u` als ein Schritt, `.`, Visual (Zeichen/Zeile/Block), Register/Zwischenablage, Suche, `:s`, `:w`/`:q`, Makro, Marken, Umschalten, Block-Caret und Modusanzeige.

**Umsetzung M6f (2026-10-15):** `myde_core::vim` (Tastenfolgen-Parser, Bewegungen, Textobjekte, `:s`/Bereiche), `History::begin_join`/`end_join` (ein Vim-Befehl = ein Undo-Schritt), `crates/myde/src/vim.rs` (Modi, Operatoren, Register, `.`, Makros, Befehlszeile, Suche), Block-Caret in `myde_tui::editor`. Unabhängiges Review: keine kritischen Funde; behoben mit Test: `dw`/`yw` am Zeilenende vor eingerückter Zeile, `x` ohne Zeichen überschrieb die Zwischenablage, `ci(`/`ci"` in leeren Paaren, Mehrfachauswahl/Rename in Normal, `:s/$/;/`, Block-`c`, Rücktaste im Replace-Modus, `Ctrl+X` in Visual, AltGr-Zeichen.

## 12. Bearbeiten und Navigieren wie in JetBrains (M7, Wunsch des Nutzers 2026-10-16)

Der Nutzer will myDE auch für Übungen und privat nutzen, unabhängig davon, ob es in der Klausur erlaubt wird. Er wählte vier Bereiche: Bearbeiten & Navigieren (M7), Refactoring über clangd, Werkzeuge & Komfort, Debugger & Tests – in dieser Reihenfolge, jeder mit eigenem Entwurf. M7 wird geteilt: M7a die kleineren Funktionen, M7b das Falten (Ansatz „eine zentrale Zeilenabbildung“, vom Nutzer gewählt). **Alles in M7 gehört zum Kern** (kein Feature-Schalter) und damit auch in die Klausur-Ausgabe (Entscheidung des Nutzers); geschätzt 50–150 KB.

### 12.1 M7a – Lesezeichen, Orte, Header/Quelle, Complete Statement, Wortvervollständigung, Zwischenablage-Verlauf

**Lesezeichen** (Tasten aus der JetBrains-Belegung):
- `F11` (ToggleBookmark) setzt/entfernt ein Lesezeichen auf der Caret-Zeile. `Ctrl+F11` (ToggleBookmarkWithMnemonic) fragt in der Statuszeile nach einer Kennung `0`–`9` oder `A`–`Z` und setzt ein Lesezeichen mit dieser Kennung (eine Kennung gibt es nur einmal im Projekt; die alte Stelle verliert sie; dieselbe Kennung auf derselben Zeile entfernt es). `Ctrl+Shift+0`…`9` (ToggleBookmark0–9) direkt mit Ziffer.
- `Ctrl+0`…`9` (GotoBookmark0–9) springt zum Lesezeichen mit der Ziffer (öffnet die Datei; Zurück mit `Ctrl+Alt+←`).
- `Shift+F11` (ShowBookmarks): Liste aller Lesezeichen des Projekts (Kennung, `datei:zeile`, Zeilentext), nach Datei und Zeile; `↑/↓`, `Enter` springt, `Entf` entfernt, Tippen filtert (Kennung oder Dateiname).
- Rand: in der ersten Randspalte `✓` bzw. die Kennung (Farbe `theme.accent`). Liegt dort schon `▶` oder `●`, wird stattdessen die Zeilennummer in der Lesezeichenfarbe gezeichnet.
- Lesezeichen wandern mit Änderungen wie Haltepunkte (Zeilenmarken im `Document`, eigene Menge), fallen bei gelöschten Zeilen auf die Nachbarzeile (doppelte fallen zusammen) und bleiben über Neustarts erhalten: `<state>/bookmarks/<hash(Projekt)>.txt` (`pfad\tzeile\tkennung`), geschrieben bei jeder Änderung an Lesezeichen und beim Speichern/Schließen der Datei. Fehlt die Datei oder die Zeile, entfällt das Lesezeichen still.
- `Alt+2` bleibt der Notizbaum (Abweichung von JetBrains, wo `Alt+2` das Lesezeichen-Fenster ist).

**Orte:**
- myDE merkt sich Orte: jeden Sprung (Ziel und Herkunft, wie heute für Zurück/Vor) und jede Bearbeitungsstelle (Caret-Zeile nach einer Änderung; Änderungen im Abstand von höchstens 2 Zeilen zur letzten gelten als derselbe Ort). Höchstens 100, älteste fallen weg; eine Zeile nur einmal. Positionen wandern mit Änderungen (wie Vim-Marken) – auch die Zurück/Vor-Stapel, die heute stehen bleiben. Nicht über Neustarts.
- `Ctrl+Shift+E` (RecentLocations): Liste der Orte, neueste zuerst, mit Dateiname, Zeile und Zeilentext; Tippen filtert (Dateiname oder Text), `Enter` springt. Nochmals `Ctrl+Shift+E` schaltet „nur Änderungen“ um.
- `Ctrl+Shift+Backspace` (JumpToLastChange): zur letzten Bearbeitungsstelle; wiederholt jeweils eine weiter zurück, bis eine neue Änderung die Folge zurücksetzt.

**Header/Quelle** (`F10`, SwitchHeaderSource; C/C++): wechselt zwischen `x.h` und `x.c` (C++: `.h/.hpp/.hh/.hxx` ↔ `.cpp/.cc/.cxx/.c`). Gesucht wird zuerst im selben Ordner, dann im ganzen Projekt nach dem Dateinamen (bei mehreren der nächstgelegene). Ohne Treffer: „Kein Gegenstück zu x.c gefunden“. Ohne clangd (geht auch in der Klausur).

**Complete Statement** (`Ctrl+Shift+Enter`, EditorCompleteStatement) – ein Rückgängig-Schritt, je Caret:
- C-artige Sprachen (C, C++, Java, JavaScript/TypeScript, Rust, Go): fehlende `)` am Zeilenende ergänzen; Zeilen mit `if`/`while`/`for`/`switch`/`else if` bzw. `else`/`do` ohne `{` bekommen ` {`, eine eingerückte Leerzeile (Caret dort) und `}`; `struct`/`union`/`enum`/`class` ohne `{` ebenso, mit `};`; eine Zeile, die mit `)` endet, auf oberster Ebene (Funktionskopf) ebenfalls ` {`…`}`; jede andere Anweisung bekommt `;`, wenn sie nicht schon auf `;`, `{`, `}`, `,`, `:` endet, leer ist, mit `#` beginnt oder nur Kommentar ist. Ein Kommentar am Zeilenende bleibt hinten (das `;` kommt davor). Danach steht der Caret auf einer neuen, eingerückten Zeile darunter.
- Python: Zeilen mit `if`/`elif`/`else`/`for`/`while`/`def`/`class`/`try`/`except`/`finally`/`with` bekommen `:`, dann neue eingerückte Zeile. Ein Block in einer Zeile (`if x: return`) bleibt, wie er ist.
- Dazu `if (x) f()` als Anweisung (`;`), `try`/`catch`/`finally`, `interface`, `namespace`, `impl`, `trait`, `match`, `loop`, `type … struct`, Java-Methoden und Köpfe mit `public`/`export`/`pub` mit ` {`…`}`.
- Andere Sprachen: nur neue Zeile (wie `Shift+Enter`).

**Wortvervollständigung** (`Alt+/`, HippieCompletion; `Alt+Shift+/` rückwärts): ergänzt das Wort vor dem Caret mit Wörtern aus dem Text – zuerst rückwärts ab dem Caret, dann vorwärts, dann aus den anderen offenen Tabs; Groß/klein muss passen, jedes Wort einmal. Wiederholtes `Alt+/` ersetzt den Vorschlag durch den nächsten (`Alt+Shift+/` den vorigen); jede andere Taste beendet. Kein Treffer: „Keine Vervollständigung für „pre““. Kein Popup, ohne clangd.

**Zwischenablage-Verlauf** (`Ctrl+Shift+V`, PasteMultiple): die letzten 20 kopierten/ausgeschnittenen Texte (dazu Systemtext, der beim Einfügen anders war), je höchstens 1 MB, neueste zuerst; Liste mit erster Zeile und Zeilenzahl, `Enter` fügt ein (zeilenweise, wenn so kopiert), `Entf` entfernt. Nur im Speicher (keine Passwörter auf der Platte).

**Ersatz-Tasten ohne kitty:** `Ctrl+Shift+E` und `Ctrl+Shift+V` bekommen wie alle Ctrl+Shift+Buchstabe-Kürzel automatisch `Alt+Shift+…`; `Ctrl+0`…`9`, `Ctrl+Shift+0`…`9`, `Ctrl+Shift+Enter` und `Ctrl+Shift+Backspace` gibt es dort nicht (Liste `Shift+F11` und „Aktion suchen“ gehen).

**Umsetzung M7a (2026-10-16):** `myde_core::document` (zweite Markenmenge), `myde_core::{statement, hippie}`, `build::counterparts`, `crates/myde/src/{bookmarks, places, hippie}.rs`; Listen über das Such-Popup (Reiter Lesezeichen/Orte). Abweichungen: Lesezeichen-Liste nach Datei und Zeile, Tippen filtert; Alt+/ verweigert während einer Vorlage oder eines In-place-Renames (verknüpfte Felder); Vim-Löschungen kommen nicht in den Zwischenablage-Verlauf (nur Kopien). Unabhängiges Review: 4 wichtige Funde behoben (zwei Carets auf einer Zeile, Deklarationen/Einzeiler bei Complete Statement, Alt+/ in Vorlagen, umbenannte Dateien). Klausurprogramm +74 KB (3 515 328 Bytes).

**Tests:** Lesezeichen setzen/entfernen/Kennung umsetzen, Wandern bei Einfügen/Löschen/Undo, Speichern und Laden über Neustart, Liste und Sprung, Rand-Rendering; Orte aus Sprüngen und Änderungen (zusammengefasst), Wandern, „nur Änderungen“, `Ctrl+Shift+Backspace` wiederholt; Header/Quelle (selber Ordner, anderer Ordner, C++-Endungen, kein Gegenstück); Complete Statement für jeden Fall oben inkl. Kommentar am Ende, Python, mehrere Carets, ein Undo-Schritt; Hippie vorwärts/rückwärts/andere Tabs/Zyklus/Abbruch; Verlauf (Reihenfolge, Grenze 20, zeilenweise, Entfernen).

### 12.2 M7b – Falten

**Zentrale Zeilenabbildung:** Eine Stelle (`myde_tui::view`) bildet Dateizeilen auf Bildschirmzeilen ab und kennt Zeilenumbruch und versteckte (gefaltete) Zeilen. Zeichnen (inkl. Rand), Pfeiltasten, Bild auf/ab, Scrollen, Mausklick/-ziehen, Klick in den Rand, Zentrieren und die Vim-Befehle `H`/`M`/`L`/`Ctrl+D`/`Ctrl+U`/`zz`/`zt`/`zb` gehen nur noch über sie; die doppelte Zeilenrechnung im Renderer entfällt.

**Was sich falten lässt:** `{…}`-Blöcke über mindestens zwei Zeilen (aus der vorhandenen Klammerliste, also nicht in Strings/Kommentaren), mehrzeilige Blockkommentare und zusammenhängende `#include`-Zeilen (ab zwei). Eine Faltung versteckt die Zeilen nach der Kopfzeile bis einschließlich der Zeile mit der schließenden Klammer – außer dort steht mehr als `}` mit `;`/`,` (z. B. `} else {`); dann bleibt diese Zeile sichtbar. Die Kopfzeile zeigt nach ihrem Text einen Platzhalter `…` bzw. `…}`/`…};` (eigene Farbe, kein Text, Caret kann nicht hinein); Klick darauf klappt auf.

**Tasten (JetBrains):** `Ctrl+-` falten (CollapseRegion: innerster Block um den Caret; nochmals: der nächstäußere), `Ctrl++`/`Ctrl+=` aufklappen (ExpandRegion), `Ctrl+Alt+-`/`Ctrl+Alt++` mit allen inneren (…Recursively), `Ctrl+Shift+-`/`Ctrl+Shift++` alle (CollapseAllRegions/ExpandAllRegions), `Ctrl+*` dann `1`–`5` bzw. `Ctrl+Shift+*` dann `1`–`5` bis Ebene n aufklappen (ExpandToLevel/ExpandAllToLevel), `Ctrl+.` Auswahl falten bzw. eine solche Faltung aufklappen (CollapseSelection), `Ctrl+Shift+.` den umgebenden `{}`-Block (CollapseBlock). Vim: `zc` `zo` `za` `zM` `zR`.

**Verhalten:** Faltungen sind Positionen im Text und wandern mit Änderungen; wird ihr Bereich ungültig (Klammer gelöscht, weniger als zwei Zeilen), verschwinden sie. Landet ein Caret, eine Auswahl, ein Sprung (Suche, Go to, Fehler, Lesezeichen, Zurück) oder ein Debugger-Halt in versteckten Zeilen, klappt die Faltung auf. `↑/↓` überspringen versteckte Zeilen; Kopieren/Ausschneiden einer Auswahl über eine Faltung nimmt den versteckten Text mit. Zeilennummern springen über versteckte Zeilen. Faltungen gelten je Tab, nicht über Neustarts.

**Umsetzung M7b (2026-10-16):** `myde_tui::view` (eine Abbildung: `visible_rows`, `line_at_row`, `step_line`, `hidden`), `myde_core::folds`, `crates/myde/src/folding.rs`; Auf/Ab, Seiten, Zentrieren nutzen den Zeilenweg bei Umbruch oder Faltungen, sonst wie bisher. Abweichungen: `{` und `}` auf Nachbarzeilen falten nicht (nichts zu verstecken); Kommentar-Faltung lässt Code nach `*/` sichtbar; Ebenen: Ebene n = Bereiche mit Verschachtelung < n bleiben offen. Ohne kitty-Protokoll kommen `Ctrl+-`/`Ctrl+=` nicht an (Aktion suchen). Unabhängiges Review: 3 wichtige Funde behoben (gleiche Kopfzeile, Vim `j`/`k`, Spalte bei Seite oben/unten) und die Kosten bei Tausenden Faltungen (ein Bild 250 → 2 ms im Debug-Build). Klausurprogramm 3 544 000 Bytes (+29 KB).

**Tests:** Abbildung (ohne/mit Umbruch, mit Faltungen, Grenzen am Anfang/Ende), Bewegen und Scrollen über Faltungen, Mausklick unter einer Faltung, Faltbereiche (Block, `} else {`, `};`, Kommentar, Includes, Klammer im String), Wandern und Ungültigwerden, Aufklappen bei Sprung/Suche/Auswahl, alle Tasten, Vim, Rendering (Platzhalter, Zeilennummern), bestehende Umbruch-Tests unverändert grün.

## 13. Refactoring (M8, Entwurf 2026-10-16, vom Nutzer freigegeben: „ja fange damit an“, dazu alle drei Extras gewählt; Details autonom)

Zweiter der vier Bereiche aus §12. Vorab gegen clangd 23 geprüft, was es für C liefert: „Extract subexpression to variable“ (Code-Action), unbenutzte Includes mit Fix „remove all unused includes“, Aufrufhierarchie (eingehend; ausgehend erst ab clangd 20 – Debian stable hat 19), Hover mit `Type:`, `documentHighlight` mit Lese-/Schreibart, Inlay-Hints mit Parameternamen. **Nicht** für C: Funktion extrahieren (nur C++), Variable einbetten, Umgeben mit, Typhierarchie. Was clangd kann, holt myDE von dort; den Rest baut myDE selbst. Alles gehört zum Kern bzw. zum Feature `lsp` (beide in der Klausur-Ausgabe); geschätzt 100–150 KB. Ohne kitty-Protokoll kommen manche Tasten nicht an (`Ctrl+Alt+M` als `Alt+Enter`, `Ctrl+Alt+H` je nach Terminal als `Alt+Backspace`, `Ctrl+Shift+P` als `Ctrl+P`); Ersatz über §7.11 bzw. `Ctrl+Shift+A` und das Refactor-Menü, README nennt es.

Teile (je ein MR, gestapelt): **M8a** clangd-Werkzeuge, **M8b** Umgeben mit, Auspacken, Konstante einführen, Variable einbetten, **M8c** Funktion extrahieren, **M8d** Signatur ändern, **M8e** Parameternamen im Text. Jeder Teil bekommt hier beim Start seinen Abschnitt mit den Einzelheiten.

### 13.1 M8a – clangd-Werkzeuge (Feature `lsp`)

- **Variable extrahieren** (`Ctrl+Alt+V`, IntroduceVariable): Mit Auswahl fragt myDE clangd nach Code-Actions für genau diesen Bereich und führt die mit `tweakID` `ExtractVariable` aus. Danach steht der Caret auf der neuen Variable (clangd nennt sie `placeholder`) und das Umbenennen an Ort und Stelle beginnt sofort – Tippen ersetzt den Namen überall, `Enter` übernimmt. Ohne Auswahl: „Erst den Ausdruck markieren (Ctrl+W erweitert die Auswahl)“. Bietet clangd nichts an: „Hier lässt sich keine Variable extrahieren“.
- **Aufrufhierarchie** (`Ctrl+Alt+H`, CallHierarchy): Popup „Aufrufer von sum“ mit der Funktion am Caret als Wurzel. `→` klappt einen Eintrag auf (fragt clangd), `←` klappt zu bzw. geht zum Elternteil, `Enter` springt zur Aufrufstelle (Wurzel: zur Funktion), `Esc` schließt. Nochmals `Ctrl+Alt+H` im Popup wechselt zu „Von sum aufgerufen“. Zeile: Name, Datei:Zeile, bei mehreren Aufrufstellen `(3×)`; Rekursion bekommt `↻` und klappt nicht weiter auf. Kennt der Server ausgehende Aufrufe nicht: „Aufgerufene Funktionen braucht clangd 20 oder neuer“.
- **Typ anzeigen** (`Ctrl+Shift+P`, ExpressionTypeInfo): Hover an der Caret-Stelle; gezeigt wird die `Type:`-Zeile, bei Funktionen die Signatur (letzte Codezeile des Hovers), als kleiner Hinweis wie die Parameter-Info. Sonst „Kein Typ an dieser Stelle“.
- **Includes aufräumen** (`Ctrl+Alt+O`, OptimizeImports): Nimmt die Diagnosen `unused-includes` der Datei und wendet clangds Fix „remove all unused includes“ an (ein Undo-Schritt). Keine solche Diagnose: „Keine unbenutzten Includes“.
- **Verwendungen markieren:** Ruht der Caret 300 ms auf einem Bezeichner (nicht in Kommentar/String), fragt myDE `documentHighlight` und hinterlegt alle Stellen in der Datei, lesende und schreibende in zwei Farben. Weg, sobald der Caret den Namen verlässt oder getippt wird. `Ctrl+Shift+F7` (HighlightUsagesInFile) hält die Markierung fest, bis `Esc` oder nochmals `Ctrl+Shift+F7`. Schalter `[editor] highlight_usages = true`.
- **Sicher löschen** (`Alt+Entf`, SafeDelete): für Funktion, globale oder lokale Variable, `struct`/`typedef`/Makro am Caret. Verwendungen = Referenzen ohne Deklarationen. Keine: Definition und alle Prototypen/Deklarationen (auch in anderen Dateien) werden gelöscht – Funktion bis zur schließenden `}`, sonst bis `;`, mit direkt davor stehendem Kommentar und der dann leeren Zeile. Mit Verwendungen: Liste wie bei Find Usages und „sum wird noch 2× verwendet – Alt+Entf nochmals: trotzdem löschen“. Abgelehnt: Parameter („dafür Signatur ändern“), Deklaration mit mehreren Namen (`int a, b;`).
- **Refactor-Menü** (`Ctrl+Alt+Shift+T`, Refactorings.QuickListPopupAction): Liste der Refactorings mit Taste; mit Auswahl zuerst die auswahlbezogenen. `Enter` führt aus.

**Umsetzung M8a (2026-10-16):** `refactor.rs` (Variable extrahieren, Typ, Includes), `calls.rs`, `usages.rs`, `safedelete.rs`, `refmenu.rs`, Kern `myde_core::decl` (Deklarationsumfang, Namensstellen). Abweichungen und Ergänzungen, autonom entschieden:
- clangd formatiert die Zeilen seiner Code-Action-Änderungen im eigenen Fallback-Stil (LLVM, 2 Leerzeichen). Darum laufen alle Server-Änderungen aus Code-Actions (auch `Alt+Enter`) danach durch clang-format im Projektstil, nur auf den Zeilen mit neuem Text (`--lines`), als Zeilenblöcke im selben Undo-Schritt; ohne clang-format bleibt clangds Text.
- Sicher löschen findet den Prototyp im Header über `textDocument/declaration` (clangds Referenzen enthalten ihn ohne Index nicht) und sucht bei globalen Namen zusätzlich selbst in allen C/C++-Dateien des Projekts (≤ 1 MB, max. 5000 Dateien), weil clangd ohne `compile_commands.json` nur geöffnete Dateien kennt. Vor dem Löschen muss an jeder Stelle wirklich der Name stehen, sonst „… wurde geändert – nichts gelöscht“. Selbstaufrufe in der eigenen Definition zählen nicht als Verwendung. Zwischen zwei Leerzeilen geht eine mit. Abgelehnt mit Meldung: Parameter/Schleifenvariable, mehrere Namen (auch `struct p {…} v;`), Funktionszeiger, Labels/`case` davor, andere Präprozessorzeilen. Das zweite `Alt+Entf` gilt nur, solange Caret und Text unverändert sind.
- Typ anzeigen erscheint im kleinen Doku-Fenster (Titel „Typ“, schließt mit jeder Taste) statt als Hinweis über dem Caret.
- Aufrufhierarchie: im Popup wechselt auch `Alt+Backspace` die Richtung (so kommt `Ctrl+Alt+H` ohne kitty an).
- `Ctrl+Alt+Shift+T` steht in der mitgelieferten Keymap (JetBrains-Standard hat keine Taste).
- Unabhängiges Review: 3 kritische Funde (Absturz bei Deklaration mitten in Zeile 1; zu viel gelöscht bei `#  define`, Makro-Fortsetzungszeilen, `else`-/Block-/K&R-Rümpfen, Labels, `struct p {…} v;`; keine Prüfung des Namens an clangds Position) und 3 wichtige (Formatierung über unberührte Zeilen, Antworten der Aufrufhierarchie per Zeilennummer, verrutschtes `derive`) behoben, je mit Test. Zurückgestellt: Markierung fragt auch auf Kommentaren/Strings an (clangd liefert dort nichts); späte automatische Antwort könnte festgehaltene Markierung ersetzen; Projektsuche läuft im UI-Thread; `#ifdef` um einen Funktionskopf; Statusmeldung bei Includes vor der Server-Bestätigung; `placeholder`-Suche nimmt den aktiven Tab.

### 13.2 M8b – Umgeben mit, Auspacken, Konstante einführen, Variable einbetten

Die ersten drei gehören zum Kern (gehen ohne clangd, auch in der Klausur), nur für C/C++-Dateien; Variable einbetten braucht clangd (Feature `lsp`).

- **Umgeben mit** (`Ctrl+Alt+T`, SurroundWith): die Zeilen der Auswahl (ohne Auswahl die Caret-Zeile). Menü mit Ziffern wie in JetBrains – `1` if, `2` if/else, `3` while, `4` do/while, `5` for, `6` `{ }`, `7` `#if 0`, `8` `#ifdef`, `9` `/* */`; Ziffer oder `Enter` wählt. Der Kopf steht auf der Einrückung der ersten Zeile, der Inhalt rückt eine Stufe ein (nicht bei `#if 0`, `#ifdef`, Kommentar). Bedingung bzw. Name sind Vorlagenfelder (`Tab`/`Enter` weiter, wie Live-Vorlagen); bei if/else geht es danach in den leeren else-Zweig. Ein Undo-Schritt.
- **Auspacken** (`Ctrl+Shift+Entf`, Unwrap): Menü mit den Möglichkeiten für die `{}`-Blöcke um den Caret, innerste zuerst: „if auspacken“, „else entfernen“/„else auspacken“ (Caret im else-Zweig), „while/for/do auspacken“, „Block auspacken“. Auspacken behält den Inhalt (eine Stufe ausgerückt) und entfernt Kopf und Schluss; „else entfernen“ löscht nur den else-Zweig; „else auspacken“ behält nur den else-Inhalt. Nur Blöcke mit `{}`; `else if`-Ketten, Funktionsrümpfe und `switch` werden nicht angeboten. Nichts da: „Hier gibt es nichts auszupacken“.
- **Konstante einführen** (`Ctrl+Alt+C`, IntroduceConstant): Auswahl ist eine Zahl, ein String oder ein Zeichen (auch mit `-` davor), ohne Auswahl das Literal am Caret. Neue Zeile `#define WERT <literal>` nach der letzten Präprozessorzeile am Dateianfang (sonst ganz oben). Kommt dasselbe Literal öfter vor (außerhalb von Kommentaren), fragt ein Menü „Nur dieses ersetzen“ / „Alle n ersetzen“. Danach ist `WERT` an allen Stellen ein verknüpftes Feld: Tippen setzt den Namen überall. Ein Undo-Schritt.
- **Variable einbetten** (`Ctrl+Alt+N`, Inline): lokale Variable am Caret (Deklaration oder Verwendung). Stellen über clangds `documentHighlight` (Deklaration, lesen, schreiben). Ersetzt jede lesende Stelle durch den Startwert und löscht die Deklaration (Umfang wie beim Sicher löschen). Abgelehnt mit Meldung: schreibende Stelle („wird später geändert“), `&x`, kein Startwert, Array-/`{}`-Startwert, globale Variable, mehrere Namen in einer Deklaration. Ein Undo-Schritt. Vor dem Ändern holt myDE clangds Syntaxbaum der Funktion (`textDocument/ast`, ohne Antwort: abgelehnt) und prüft daran, was der Text nicht zeigt (Audit 2026-10-18, gefunden mit einem gcc-Vergleich von 193 Programmen vor/nach dem Einbetten):
  - *Klammern* nach dem, was der Startwert nach Makro-Expansion ist (`#define M1 1 + 2` → `(M1) * 2`), und nach der Stelle: keine, wo der Wert einen ganzen Platz füllt (Argument, Index, rechte Seite von `=`, `return`, Bedingung), sonst ja; in einem Makro-Argument immer (`SQ((a + 1))`). Steht die Stelle in einem Makro, das Text aus seinem Argument macht (`#x`), abgelehnt.
  - *Umwandlung* der Deklaration bleibt: `int v = 2.5;` → `(int)2.5`, `unsigned u = -1;` → `(unsigned)-1`; ein Literal trägt den Typ selbst, wo das genau gleich ist (`5L`, `2.0`, `'a'` für `char`). Typ, der sich nicht als Cast schreiben lässt: abgelehnt.
  - *Nebenwirkungen* im Startwert (Aufruf, Zuweisung, `++`): bei keiner oder mehreren Stellen abgelehnt; bei einer nur, wenn die nächste Anweisung ihn zuerst und genau einmal braucht (nicht in Schleife, `&&`-Rest, `?:`-Zweig, neben anderen Aufrufen oder globalen Variablen).
  - *Was sich bis zur letzten Stelle ändern kann* (bei einer Schleife um eine Stelle bis zu deren Ende, bei einer Sprungmarke bis zum Blockende): Zuweisung an einen Namen des Startwerts (auch Element `a[0] =`, Feld `s.x =`, hinter einem Makro), neue Deklaration eines solchen Namens; liest der Startwert Speicher (`*p`, `a[i]`, `p->x`), globale, `static` oder Variablen, deren Adresse genommen wird, zusätzlich jeder Aufruf und jedes Schreiben über einen Zeiger.

**Umsetzung M8b (2026-10-16):** Kern `myde_core::{surround, unwrap, constant}`, `decl::{initializer, needs_parens}`, `text::unary_operator`; App `surround.rs` (Umgeben mit, Auspacken, Konstante; Menüs prüfen die Dokumentversion), `inline.rs`. Autonom entschieden: Feldwerte `bedingung`, `int i = 0; i < n; i++`, `NAME`, Konstantenname `WERT`; negative Konstante als `#define WERT (-10)`. Unabhängiges Review: 3 kritische Funde (Auspacken löschte Code hinter `}` auf derselben Zeile; binäres Minus `a-10` galt als Vorzeichen; Einbetten ersetzte einen Makronamen) und 5 wichtige (Schreiben auf Feld/Element `p.x = 1` kommt von clangd als Art 1 – jetzt jede Nicht-Lese-Stelle abgelehnt; Array-Startwert; Name im Startwert ändert sich vor einer Verwendung, z. B. Tauschen; `#define` mitten in Makro-Fortsetzung; Präfix-Strings `L"…"`) behoben, je mit Test; dazu `&&` keine Adresse, `/* */` über `*/` abgelehnt, Ziffern nur ohne Modifikatoren, Menüs nach Textänderung wirkungslos. Zurückgestellt: `#define` landet bei `extern "C"` im `#ifdef __cplusplus` am Dateianfang innerhalb des `#ifdef`; Auspacken rückt Fortsetzungszeilen von Strings mit ein und verliert bei `do … while (g());` den Aufruf; Caret auf der Kopfzeile bietet den Block nicht an; zweites Konstante einführen ohne Umbenennen erzeugt ein zweites `WERT`; Einbetten eines unbenutzten Aufruf-Startwerts löscht den Aufruf; Hinweis „Aufruf läuft n-mal“ grob. Nebenbei: die wackeligen `--recover`-Tests warten jetzt, bis die Journal-Sperre frei ist (ein parallel gestartetes Testprogramm hielt sie bis zu seinem `exec`).

### 13.3 M8c – Funktion extrahieren (Feature `lsp`)

**Funktion extrahieren** (`Ctrl+Alt+M`, ExtractMethod): die Zeilen der Auswahl (ganze Zeilen wie bei Umgeben mit) werden zu einer neuen Funktion `static … neue_funktion(…)` direkt über der Funktion, in der sie stehen (über deren Kommentar); an ihrer Stelle steht der Aufruf. `neue_funktion` ist danach ein verknüpftes Feld in Definition und Aufruf – Tippen benennt beide. Ein Undo-Schritt. Ohne kitty kommt `Ctrl+Alt+M` als `Alt+Enter` an: über das Refactor-Menü.

- **Prüfen ohne clangd (sofort):** Die Auswahl liegt ganz im Rumpf einer Funktion, beginnt am Anfang einer Anweisung und endet nach `;` oder `}`, alle Klammern darin sind geschlossen. Abgelehnt mit Meldung: `return` oder `goto` in der Auswahl; `break`/`continue`, deren Schleife bzw. `switch` nicht mit ausgewählt ist; Auswahl außerhalb einer Funktion oder über ihre Grenzen.
- **Variablen über clangd:** Für jeden Namen in der Auswahl (ohne Aufrufe, Felder nach `.`/`->`, Schlüsselwörter) fragt myDE nacheinander `textDocument/definition` (wo deklariert?), bei lokalen Namen `documentHighlight` (wo gelesen/geschrieben?) und für Parameter `hover` (Typ). Deklariert in der Funktion vor der Auswahl oder als ihr Parameter → **Parameter** der neuen Funktion; global oder anderswo → nichts zu tun; in der Auswahl deklariert und danach noch benutzt → abgelehnt („Deklaration von x vor die Auswahl ziehen“).
- **Geänderte Variablen:** Eine Variable gilt als in der Auswahl geändert, wenn clangd dort eine Stelle meldet, die kein reines Lesen ist (auch `p.x = 1`, `s[0] = …`), oder `&x` vorkommt. Gebraucht wird sie danach, wenn sie nach der Auswahl noch vorkommt – oder davor, wenn die Auswahl in einer Schleife steht. Genau eine solche Variable (kein Array) → die neue Funktion **gibt sie zurück** (`x = neue_funktion(…, x);`, am Ende `return x;`). Mehrere → **Zeiger-Parameter** (`int *x`, im Rumpf `(*x)`, Aufruf mit `&x`). Arrays werden als Array-Parameter übergeben (Änderungen an Elementen wirken ohnehin).
- **Typen** aus clangds Hover (`Type: …`); ein Typ mit `(` (Funktionszeiger) → abgelehnt („Typ von x bitte von Hand“).
- **Rumpf:** gemeinsame Einrückung der Zeilen entfernt, eine Stufe eingerückt; Parameter in der Reihenfolge ihres ersten Vorkommens in der Auswahl; keine Parameter → `(void)`.

**Umsetzung M8c (2026-10-16):** Kern `myde_core::extract` (Prüfung, Namen mit allen Stellen, innerste Schleife auch ohne Klammern, Text der Funktion und des Aufrufs), App `extract.rs` (Kette definition → documentHighlight → hover je Name). Abweichungen nach dem unabhängigen Review, das 39 Programme mit gcc übersetzt und das Verhalten vorher/nachher verglich (vorher 17 falsch oder nicht übersetzbar, jetzt 23 gleich und 16 mit Meldung abgelehnt):
- **In einer Schleife** gilt eine geänderte Variable als weiter gebraucht, wenn sie außerhalb der innersten Schleife um die Auswahl deklariert ist (Schleifen auch ohne Klammern, Kommentar zwischen `)` und `{` egal).
- **Rumpf ohne Klammern** (nach `if (…)`, `else`, `for`, `while`, `do`): nur genau eine Anweisung, sonst würden weitere bedingt.
- **Abgelehnt** zusätzlich: `case`/`default` ohne ihr `switch`; ein Name, der in der Auswahl verschiedene Variablen meint (Verdeckung); Typen, Aufzählungswerte und `struct`-Typen, die in der Funktion definiert sind; Arrays variabler Länge; `sizeof` auf ein Array (als Parameter wäre es ein Zeiger); Funktionszeiger (auch aufgerufene Namen werden jetzt geprüft); Makros dieser Datei, deren Text Namen der Funktion enthält; `?:`-Fortsetzungszeilen; `struct`-Rümpfe gelten nicht als Funktion.
- `size_t (aka unsigned long)` → Typ `size_t`. Abbruch durch Tippen/Tabwechsel meldet „abgebrochen“.
- Zurückgestellt: nur zugewiesene Variable wird trotzdem als (uninitialisierter) Parameter übergeben (gcc warnt, Verhalten gleich); Adresse einer in der Auswahl deklarierten Variable kann nach außen gelangen; zweites Extrahieren ohne Umbenennen erzeugt ein zweites `neue_funktion`; keine Leerzeile, wenn direkt über der Funktion ein Prototyp steht.

### 13.4 M8d – Signatur ändern (Feature `lsp`)

**Signatur ändern** (`Ctrl+F6`, ChangeSignature) auf dem Namen einer Funktion (Definition, Prototyp oder Aufruf).

- **Stellen:** clangd liefert Definition (`definition`), alle Referenzen samt Deklarationen (`references`) und den Prototyp im Header (`declaration`); dazu sucht myDE wie beim Sicher löschen in allen C/C++-Dateien des Projekts nach dem Namen (clangd kennt ohne Projektdatenbank nur offene Dateien). Jede Stelle ist eine **Deklaration** (Name gefolgt von `(…)` und dann `;` oder `{`, außerhalb von Funktionen) oder ein **Aufruf** (`name(…)`). Steht der Name ohne `(` (Funktionszeiger, `&f`) oder hat die Funktion `...`, lehnt myDE ab. An jeder Stelle muss der Name wirklich stehen (sonst „geändert – nichts gemacht“).
- **Dialog** „Signatur von sum“: eine Zeile je Parameter mit seiner Deklaration als Textfeld (`int n`). `↑`/`↓` wählt, `Alt+↑`/`Alt+↓` verschiebt, `Alt+Einfg` fügt nach der gewählten Zeile einen neuen Parameter `int neu = 0` ein (Text nach dem letzten ` = ` ist der Wert für bestehende Aufrufe), `Alt+Entf` entfernt die Zeile, Tippen ändert die Deklaration (Typ und Name), `Enter` übernimmt, `Esc` bricht ab. Rückgabetyp und Funktionsname bleiben (dafür Umbenennen).
- **Übernehmen:** Alle Deklarationen bekommen die neue Liste (`void` ohne Parameter); jeder Aufruf bekommt seine Argumente in der neuen Reihenfolge, für neue Parameter den angegebenen Wert. Ein umbenannter Parameter wird im Rumpf der Definition mit umbenannt. Abgelehnt mit Meldung: ein entfernter Parameter wird im Rumpf noch benutzt; ein neuer Parameter ohne Wert, obwohl es Aufrufe gibt; ein Aufruf mit anderer Argumentzahl (Makro); ein entferntes Argument mit Nebenwirkung (Aufruf, `++`, `--`, Zuweisung) – nur mit Hinweis, es fällt weg. Jede Datei ein Undo-Schritt (wie Umbenennen).

**Umsetzung M8d (2026-10-16):** Kern `myde_core::signature`, App `signature.rs`, Formular `myde_tui::overlays::render_form`. Unabhängiges Review mit Verhaltensvergleich (40 Programme, gcc, vorher/nachher): vorher 3 kritische Fehler (Umbenennen + Umordnen bei Rekursion und verschachtelte Aufrufe `f(f(1,2),3)` verloren still Änderungen, weil sich Ersetzungen überschnitten; gleichnamige `static`-Funktionen bzw. zweites Programm im Ordner wurden mitgeändert) und 4 wichtige (`//`-Kommentar am letzten Argument kommentierte den Rest aus; Umbenennen auf einen im Rumpf benutzten Namen; Felder `p.a` mit umbenannt; nicht geöffnete Datei auf der Platte geändert). Behoben: Ersetzungen werden von innen nach außen gebaut, echte Überschneidung lehnt ab; mehrere Definitionen lehnen ab, `static` bleibt in seiner Datei, `.`/`->`-Treffer zählen nicht; offene Tabs nur nach clangd, andere Dateien zusätzlich per Projektsuche (auch wenn clangd dort etwas meldete – Aufrufe in nicht geöffneten Headern); Umbenennen/neue Namen prüfen Kollisionen im Rumpf; leere Zeile, doppelter Name abgelehnt; Prototyp in einer Funktion gilt als Deklaration; nicht geöffnete Dateien werden vor dem Ändern mit der Platte verglichen. Hinweis bei umgeordneten Argumenten mit Nebenwirkungen. Danach: 0 still falsche Fälle (nur die beiden gewarnten Nebenwirkungs-Fälle verhalten sich anders). Zurückgestellt: Aufrufe in `#define` lehnen ab; Kommentare mitten in Listen bleiben, an den Rändern gehen sie verloren; ein Undo-Schritt je Datei.

### 13.5 M8e – Parameternamen im Text (Feature `lsp`)

clangd liefert Inlay-Hints (`textDocument/inlayHint`): bei Aufrufen die Namen der Parameter (`sum(n: 10)`, `printf(format: "…")`). myDE zeigt sie gedimmt (Randfarbe auf Dialog-Hintergrund) vor dem Argument; sie gehören nicht zum Text: Kopieren, Suchen, Speichern sehen sie nicht, der Caret steht hinter einem Hinweis, ein Klick auf einen Hinweis setzt den Caret vor das Argument. Zeilenumbruch, waagrechtes Scrollen, Mausklicks und Zeichnen rechnen sie über die eine Abbildung in `myde_tui::view` mit (Spec 12.2), die Spaltennummer in der Statuszeile nicht.

- **Anfrage:** für die ganze Datei, wenn sich die Version geändert hat und 300 ms nichts getippt wurde (wie Semantic Tokens); bis die Antwort kommt, wandern die alten Hinweise mit dem Text, Hinweise in geänderten Bereichen verschwinden sofort.
- **Nur Parameter-Hinweise** (Art 2); Typ-Hinweise (C++ `auto`) nicht.
- **Schalter:** `[editor] inlay_hints = true`; die Aktion „Show Parameter Name Hints“ (über Aktion suchen, `Ctrl+Shift+A`) schaltet für die Sitzung um.

**Umsetzung M8e (2026-10-16):** `myde_tui::view` (`inlays`, `display_col`, `rows_differ`, `line_rows`; Umbruch und Klick rechnen Hinweise mit), Editor zeichnet sie, App `inlays.rs`. Angefragt wird nur, wenn der Server `inlayHintProvider` anbietet (clangd 14 hat nur seine alte Erweiterung). Unabhängiges Review: 1 kritischer Fund (mit Umbruch sprang die Ansicht im Leerlauf eine Zeile zurück, weil die oberste Zeile ohne Hinweise begrenzt wurde) und 5 wichtige (gelöschte Hinweise blieben gestapelt stehen; Klick auf den Faltungs-Platzhalter nach Hinweisen; ↑/↓ hielt je nach Faltungen Text- oder Bildschirmspalte – jetzt immer die Bildschirmspalte, sobald Hinweise da sind; Hinweise zwischen Tastendruck und nächstem Bild veraltet; fehlschlagender Server bei jedem Tick neu gefragt) behoben, je mit Test. Zurückgestellt: Hinweis-Breite zählt Zeichen statt Spalten (nur bei breiten Zeichen im Parameternamen falsch); Auswahl/Suchtreffer färben Hinweiszellen nicht; nur der aktive Tab wird gefragt.

## 14. Werkzeuge & Komfort (M9, Entwurf 2026-10-17, vom Nutzer freigegeben: „mach da weiter“, Umfang M9a–M9e; als Extra „Zuletzt bearbeitet“ gewählt – das gibt es seit M7a, daher nur die fehlenden Teile als M9f; Details autonom)

Dritter der vier Bereiche aus §12. Wiederverwendet werden Diff-Ansicht (Git, Local History), Run-Fenster, Problems-Fenster, Such-Popup und Formulare (Signatur ändern). Alles kommt auch in die Klausur-Ausgabe; Run-Konfigurationen hängen am Feature `run` (dort enthalten), der Rest gehört zum Kern. Schätzung zusammen +150–250 KB.

| Teil | Inhalt | Taste |
|---|---|---|
| M9a | Run-Konfigurationen: Argumente, Eingabedatei, Umgebung, Arbeitsordner | `Alt+Shift+F10` |
| M9b | Einstellungsdialog, `config.toml` wirkt sofort | `Ctrl+Alt+S` |
| M9c | Notizdateien (Scratch-Dateien) | `Ctrl+Alt+Shift+Einfg` |
| M9d | Vergleichen: zwei Dateien, mit Zwischenablage; Diff nebeneinander | `Ctrl+D` im Projektbaum |
| M9e | TODO-Fenster, TODO-Kommentare hervorgehoben | Aktion „TODO“ |
| M9f | Orte (`Ctrl+Shift+E`) mit Code-Ausschnitt und über Neustarts | – |

Nicht hier: Ausgabe gegen eine erwartete Ausgabe prüfen (Bereich 4, „Tests“).

### 14.1 M9a – Run-Konfigurationen (Feature `run`)

**Speicherort** (autonom entschieden): `.myde/run.toml` in der Projektwurzel, damit die Konfiguration beim Projekt bleibt und von Hand lesbar ist (wie `.idea/runConfigurations`). Fehlerhafte Datei: Meldung in der Statusleiste, myDE startet wie ohne Konfiguration.
```toml
[[config]]
name = "aufgabe1 mit Testdaten"
file = "aufgabe1.c"          # Hauptdatei, relativ zur Projektwurzel
args = ["10", "daten.txt"]
input = "eingabe.txt"        # stdin aus Datei (relativ zum Arbeitsordner); fehlt: Tastatur
env = ["LANG=C"]
cwd = ""                     # leer: wie bisher (Ordner der Hauptdatei bzw. Projektwurzel)
```
- **`Alt+Shift+F10`** (ChooseRunConfiguration): Liste aller Konfigurationen des Projekts (gewählte zuerst), darunter „Aktuelle Datei (ohne Konfiguration)“ und „Neue Konfiguration für <datei>…“. `Enter` startet und macht den Eintrag zur gewählten Konfiguration seiner Datei, `F4` bearbeitet, `Entf` löscht (mit Rückfrage), Tippen filtert.
- **Formular** (wie Signatur ändern): Name, Datei, Argumente (eine Zeile, Trennung wie in der Shell: Leerzeichen, `"…"`, `'…'`, `\`), Eingabedatei, Umgebung (`NAME=wert`, durch Leerzeichen getrennt), Arbeitsordner. `Enter` speichert, `Esc` verwirft. Prüfung beim Speichern: Name nicht leer und eindeutig, Datei existiert, Anführungszeichen geschlossen, Umgebung nur `NAME=…`.
- **`Shift+F10`** in einer Datei mit gewählter Konfiguration startet diese; sonst wie bisher. `Ctrl+F5` wiederholt den letzten Start mit seiner Konfiguration. Die Wahl gilt für die Sitzung; ohne Wahl die erste Konfiguration der Datei. Neu angelegte Konfigurationen sind sofort gewählt.
- **Start:** Argumente hängen an Programm bzw. Befehl (Python, `cargo run -- …`, `go run … -- …` usw.). Die Kopfzeile zeigt `$ build/aufgabe1 10 daten.txt < eingabe.txt`. Mit Eingabedatei liest das Programm stdin aus der Datei, Ausgabe weiter am Pseudo-Terminal; fehlt die Datei: rote Meldung, kein Start. Umgebung ergänzt die von myDE.
- **Debugger** (`Shift+F9`): übernimmt Argumente und Eingabedatei (gdb startet das Programm über seine Shell, dort wirkt `< datei`).
- make/CMake: Programmwahl wie bisher; Argumente und Eingabe gelten für das gewählte Programm.

**Umsetzung M9a (2026-10-17):** `myde_core::shellwords` (Zerlegen/Zusammensetzen wie die Shell), `myde_term::proc::Spec.stdin` (stdin aus Datei, steuerndes Terminal über fd 1), App `runconfig.rs` (Modell, Liste, Formular), `run.rs` (`plan_configured`, `run_planned`, Argumente/Eingabe/Umgebung in `launch_argv`), `debug.rs` (Argumente als eine Zeichenkette in `launch.args` – gdb gibt sie unverändert an seine Shell, dort wirkt `< datei`; Umgebung über `-iex "set environment …"`). Abweichungen: Die Liste filtert nicht beim Tippen (wie alle Auswahllisten; Listen sind kurz) und steht auf der Konfiguration, die `Shift+F10` nehmen würde, statt sie nach oben zu sortieren. `run.toml` schreibt myDE selbst neu (eigene Kommentare darin gehen beim Speichern aus dem Formular verloren).
Nach dem Review: Fehlerhafte `run.toml` oder zwei Konfigurationen mit einem Namen werden nie überschrieben („erst reparieren“); `file` wird normalisiert (`./`, absolute Pfade im Projekt); make/CMake behalten die Konfiguration des letzten Starts auch aus anderen Dateien; „ohne Konfiguration“ gilt auch aus einer Hilfsdatei; `Ctrl+F5` nach Umbenennen nimmt die gewählte Konfiguration der Datei; `cargo run` und `go run .` behalten ihren Ordner (Arbeitsordner gilt dort nicht); gdb startet mit `SHELL=/bin/sh` (fish/zsh hätten Argumente verändert), das Programm sieht weiter die eigene Shell; der Debugger prüft die Eingabedatei vorher.

### 14.2 M9b – Einstellungsdialog (Kern)

- **`Ctrl+Alt+S`** (ShowSettings): Liste mit Gruppen (Editor, Bauen, Formatieren, Terminal, Sprachserver, Local History, Notizen, Funktionen), je Zeile Name, Wert und kurzer Hinweis. `↑/↓` wählt, Tippen filtert (Name oder Gruppe), `Enter`/`Leertaste` schaltet Ja/Nein um bzw. öffnet das Eingabefeld für Zahl oder Text (Listen wie `cflags` als eine Zeile, Trennung wie bei den Argumenten in 14.1), `Entf` setzt auf die Voreinstellung zurück, `Esc` schließt. Letzter Eintrag: „config.toml direkt bearbeiten“.
- **Wirkung:** Jede Änderung wird sofort gespeichert und angewandt. Funktionen (`[features]`) und der Sprachserver-Befehl gelten nach Neustart (Hinweis in der Zeile); alles andere sofort (Tab-Breite und Einrückung für alle Tabs, Autosave, Hervorhebungen, Parameter-Hinweise, Bauen, Formatieren, Terminal-Shell beim nächsten Start der Shell).
- **Schreiben** (autonom entschieden, ohne neue Abhängigkeit): zeilenweise im vorhandenen `config.toml` – in der richtigen Tabelle wird die Zeile `schlüssel = …` oder auskommentiert `# schlüssel = …` ersetzt, sonst nach der Tabellenzeile eingefügt, fehlt die Tabelle, wird sie angehängt. Kommentare und Reihenfolge bleiben. Danach wird die Datei geprüft (Parser); nur wenn das Ergebnis den neuen Wert ergibt, wird atomar gespeichert. Geschrieben wird dorthin, wo `config.toml` gelesen wurde (Ordner `config/` neben dem Programm oder `~/.config/myde`); fehlt die Datei, wird sie angelegt.
- **Speichern von `config.toml` im Editor** lädt die Einstellungen ebenfalls neu (Fehler: Meldung, alte Werte bleiben).

**Umsetzung M9b (2026-10-18):** App `settings.rs` (Zeilen-Schreiber `set_line`/`reset_line`, Liste `all()`, Dialog, `apply_config`, `reload_config`), `GotoView.title`, `LocalHistory::set_limits`, `App.config_dir`. Abweichungen: Zurücksetzen mit `Alt+Entf` statt `Entf` (`Entf` löscht im Filterfeld); `Leertaste` schaltet nicht um (Leerzeichen gehören in den Filter), `Enter` reicht. „nach Neustart“ steht vor dem Wert (lange Werte werden rechts abgeschnitten). Ein Wert, der in `config.toml` über mehrere Zeilen steht oder anders geschrieben ist (Inline-Tabelle, gepunkteter Schlüssel), wird nicht angefasst: Meldung „bitte direkt ändern“ – geprüft, indem die geänderte Datei vor dem Speichern gelesen und der Wert verglichen wird.
Nach dem Review: Ein Kommentar hinter dem Wert bleibt; geprüft wird jetzt die ganze Datei (außer dem einen Schlüssel muss alles gleich bleiben – sonst „anderen Form“); Funktionen und Sprachserver-Befehl wirken wirklich erst nach dem Neustart (`App.saved_config` hält den Dateistand für die Anzeige, `config` den gestarteten); Zahlen mit Bereich (Tab-Breite und Einrückung 1–16, sonst bis i64::MAX).

### 14.3 M9c – Notizdateien (Kern; Ausführen mit Feature `run`)

- **`Ctrl+Alt+Shift+Einfg`** (NewScratchFile): Auswahl der Sprache (C zuerst, dann die gebauten Sprachen und „Text“), neue Datei `scratches/scratch_<n>.<endung>` im Konfigurationsordner, sofort im Tab. C und C++ beginnen mit `#include <stdio.h>` und `int main(void) { | return 0; }`, andere Sprachen leer (Python/Shell mit passender erster Zeile).
- **Ausführen:** `Shift+F10` baut wie beim automatischen Bau, aber nur die Notizdatei; Ausgabe nach `scratches/build/`, Arbeitsordner `scratches/`.
- **Liste:** Aktion „Scratch Files“ (über `Ctrl+Shift+A`): alle Notizdateien, neueste zuerst; `Enter` öffnet, `Entf` löscht (Rückfrage). Notizdateien zählen nicht zum Projekt (Suche, TODO, Projektbaum).

**Umsetzung M9c (2026-10-18):** App `scratch.rs` (`kinds`, Vorlagen, `new_scratch`, `show_scratches`, `build_root`); `run.rs`/`debug.rs` bauen eine Scratch-Datei mit ihrem Ordner als Wurzel (nie make/CMake, keine compile_flags.txt-Frage). Abweichungen: In der Oberfläche heißen sie „Scratch-Dateien“ (wie bei JetBrains), damit sie nicht mit den Notizen (M5c) verwechselt werden; die Aktion heißt „Show Scratch Files“; `Entf` verschiebt in den Papierkorb von myDE (`Ctrl+Z` im Projektbaum holt zurück).

### 14.4 M9d – Vergleichen (Kern)

- **Projektbaum `Ctrl+D`** (CompareTwoFiles; im Editor bleibt `Ctrl+D` Zeile duplizieren): Dateiauswahl wie `Ctrl+Shift+N`, danach Vergleich markierte Datei ↔ gewählte Datei.
- **Aktionen** über `Ctrl+Shift+A`: „Compare with Clipboard“ (Auswahl, sonst ganze Datei ↔ Zwischenablage) und „Compare File with…“ (aktueller Tab ↔ gewählte Datei; geöffnete Dateien mit ihrem ungespeicherten Text).
- **Ansicht** (für alle Vergleiche, auch Git und Local History): ab 120 Spalten nebeneinander (links alt, rechts neu, Zeilennummern, Änderungen farbig, Zeilen gleicher Stelle auf einer Höhe), schmaler untereinander wie bisher. `F7`/`Shift+F7` nächste/vorige Änderung, `Enter` öffnet die rechte Datei an dieser Zeile, `Esc` schließt. Binärdateien oder Dateien über 2 MB: Meldung statt Vergleich.

**Umsetzung M9d (2026-10-18):** `myde_tui::vcs::{side_rows, SIDE_BY_SIDE}` (nebeneinander), `overlay::DiffState` jetzt im Kern (mit `right`, `back` nur mit `git`), App `compare.rs` (`compare_two_files`, `compare_files`, `compare_with_clipboard`, `diff_key` aus `git.rs` hierher), `GotoState.compare`. Abweichungen: Die Local History behält ihre eigene Ansicht (Liste + Diff untereinander); `Enter` springt zur ersten Änderung ab der obersten sichtbaren Zeile; Vergleich der Zwischenablage mit einer Auswahl öffnet bei `Enter` nichts (die Zeilen gehören zur Auswahl). Der linke Teil ist der Tab (bzw. die markierte Datei im Baum) mit ungespeichertem Text, rechts die gewählte Datei.

### 14.5 M9e – TODO-Fenster (Kern)

- **Aktion „TODO“** (ActivateTODOToolWindow, über `Ctrl+Shift+A`; JetBrains hat keine Standardtaste) im unteren Bereich wie Problems: alle `TODO` und `FIXME` (ganzes Wort, Großbuchstaben) in Kommentaren aller Projektdateien (Lexer der jeweiligen Sprache; offene Tabs mit ihrem aktuellen Text), nach Datei gruppiert, mit Zeile und Kommentartext. `↑/↓`, `Enter`/Klick springt, `Esc` → Editor. Aktualisiert beim Öffnen und nach jedem Speichern. Gleiche Grenzen wie Find in Path (Dateigröße, versteckte Ordner, `build/`).
- **Editor:** `TODO`/`FIXME`-Kommentare bekommen eine eigene Farbe (`theme.todo`).

**Umsetzung M9e (2026-10-18):** `myde_core::todo` (`word_at`, `find` über den Lexer), Such-Popup-Reiter `GotoTab::Todo` (App `goto.rs::todo_items`), Editor färbt Kommentar-Spans mit dem Wort in `theme.todo` (Darcula-Grün #A8C023). Abweichung (autonom): kein eigenes Fenster im unteren Bereich, sondern eine Liste im Such-Popup wie Lesezeichen und Orte (M7a) – Tippen filtert, `Enter` springt; das untere Fenster hätte die ganze Werkzeugfenster-Logik (Fokus, Maus, Größe, Alt+Ziffern) ein fünftes Mal gebraucht. Die Liste wird bei jedem Öffnen neu erstellt (also immer aktuell, auch nach dem Speichern).
Nach dem Review: Alle Treffer werden gezeigt (bis 5000, statt 200 wie im Such-Popup), mit `/` in der Eingabe filtert der Pfad; Dateien ohne „TODO“/„FIXME“ werden nicht lexiert. Offen (bewusst): Das Einlesen läuft im Vordergrund – in einem Übungsprojekt Millisekunden, in sehr großen Bäumen (20 000 Dateien) Sekunden.

### 14.6 M9f – Orte mit Ausschnitt und über Neustarts (Kern)

- `Ctrl+Shift+E` zeigt unter der Liste einen Ausschnitt des gewählten Orts (die Zeile mit je einer Zeile davor und danach, Hervorhebung wie im Editor).
- Orte werden beim Beenden je Projekt im Zustandsordner gespeichert (Pfad relativ, Zeile, Spalte, Art) und beim Start geladen; verschwundene Dateien fallen weg, Zeilen hinter dem Dateiende werden aufs Ende gesetzt.

**Umsetzung M9f (2026-10-18):** `PlacesState::load`/`save_places` (Datei `places/<projekt>.txt` im Zustandsordner, Zeilen `e|j Zeile Spalte Pfad`), `location_items` liest geschlossene Dateien von der Platte, `GotoView.preview` (drei Zeilen unter der Liste, die Ortszeile mit `›`). Abweichungen: Pfade werden absolut gespeichert (die Datei gehört ohnehin zu genau einem Projekt); gespeichert wird beim Beenden und nach jedem Speichern einer Datei (so übersteht es auch einen Absturz weitgehend); der Ausschnitt ist ohne Syntaxfarben.
Nach dem Review (M9c–M9f gemeinsam): Ausschnitt nur, wenn mindestens drei Listenzeilen bleiben; Nebeneinander-Ansicht blättert Zeile für Zeile (`side_step`); im Vergleichs-Dateiwähler wechselt `Tab` keinen Reiter mehr; Scratch-Erkennung mit bereinigtem Pfad. Offen (Kleinigkeiten): Latin-1-Dateien verlieren ihre Orte über den Neustart und werden beim Vergleich geschlossen verlustbehaftet gelesen; der Ausschnitt liest pro Bild den ganzen Text; `Enter` im Vergleich springt zur nächsten Änderung auch unterhalb des Sichtbaren; `Ctrl+D` im Baum ist fest verdrahtet; der Fokus geht nach dem Vergleich in den Editor; `tests/scratch.rs` baut ohne Feature `run` nicht (wie schon `check.rs`/`runconfig.rs`).

## 15. Nach der Analyse vom 2026-10-19 (M14–M16, vom Nutzer freigegeben: „ja, mache so weiter“; Details autonom)

Analyse (Funktionslücken, Klausurtauglichkeit, Code und Performance) ergab: Am Uni-Rechner fehlen clangd und clang-format (der Nutzer klärt das persönlich), ohne clangd ist myDE beim C-Schreiben fast nur ein Texteditor; GNOME Terminal (VTE) nimmt einige Tasten selbst. Reihenfolge: M14 kleines Klausur-Paket → M15 C ohne clangd → M16 langsame Stellen; danach Entwurf für Bereich 4 (Ausgabe prüfen, Debugger-Ausbau) mit Rückfrage.

### 15.1 M14 – Klausur-Paket

- `--check` prüft die Zwischenablage: in einer Desktop-Sitzung muss `wl-copy`, `xclip` oder `xsel` da sein, sonst ⚠ (VTE kann kein OSC 52). README-apt-Zeile um `xclip` ergänzt.
- `Ctrl+F5` (Rerun) startet die aktuelle Datei, wenn noch nichts lief – Ersatz, wo das Terminal `Shift+F10` nimmt (GNOME Terminal: Kontextmenü).
- README: Abschnitt „GNOME Terminal einrichten“ (Tabelle der abgefangenen Tasten mit Ersatz, Tastenkürzel abschalten), Hinweis zu FAT-Sticks/`noexec` beim Ausführungsrecht.
- `release.sh` legt die README als Notiz `notes/myDE-Anleitung.md` ins Archiv: im Programm lesbar, wo kein Browser hilft.

### 15.2 M15 – C ohne clangd (Feature `lsp`, autonom entschieden – Review ausstehend)

Greift, wenn für eine C-Datei kein Server läuft (`[lsp] command = []`, clangd nicht installiert oder nach Abstürzen aufgegeben; `LspPool::lacks_server`):

- **Fehleranzeige:** in jeder Tipppause (500 ms) `gcc -fsyntax-only -x c -` auf dem ungespeicherten Text (stdin), mit den `cflags` aus `[build]`, `-iquote <Ordner der Datei>`, Byte-Spalten, `-fmax-errors=50`. Fehler/Warnungen aus `<stdin>` werden zu den üblichen Diagnosen (Unterstreichung, F2, Probleme); Meldungen aus eingebundenen Headern und `note:` entfallen. Ein Lauf zur Zeit; veraltete Ergebnisse (Version geändert) werden verworfen; kommt clangd doch, gewinnen seine. Statusleiste: „ohne clangd: Fehler von gcc“.
- **Ctrl+B / Ctrl+Klick** (auch wenn clangd nichts findet): `#include "x.h"` öffnet die Datei (Ordner der Datei, dann Projekt); Projekt-Symbol des Scanners → Definition (diese Datei zuerst, Definition vor Prototyp); sonst erstes Vorkommen des Namens in der umgebenden Funktion (Code, nicht Strings/Kommentare) – bei lokalen Variablen und Parametern die Deklaration.
- **Completion** (nur Wörter, nicht nach `.`/`->`): Projekt-Symbole, `myde_core::libc` (≈120 Funktionen mit Header und Prototyp), Schlüsselwörter/Typen, Wörter (≥ 3 Zeichen) aus offenen C-Dateien; Funktionen fügen `name()` mit Caret dazwischen ein. Vorlagen gewinnen bei gleichem Namen; in Vorlagenfeldern nichts.
- **Parameter-Info:** innerster offener Aufruf vor dem Caret (`libc::open_call`, überspringt Strings/Kommentare, `if`/`while`/`sizeof` zählen nicht), Prototyp aus dem Scanner (eigene Funktionen) oder der Tabelle; aktueller Parameter markiert, nach dem letzten nur bei `...`.

Bewusst nicht: Felder von structs, Umbenennen/Find Usages nach Wörtern (Fehlgriffe bei gleichen Namen in verschiedenen Funktionen), eigenes Einrücken statt clang-format (Ctrl+Alt+L) – offen für später.

### 15.3 M16 – Langsame Stellen (autonom entschieden – Review ausstehend; eigener Branch `m16-tempo`)

- Git-Änderungsrand (`myde_core::diff::hunks`): gleicher Anfang/gleiches Ende byteweise, nur die Mitte zeilenweise; zu große Mitte → Myers (bis 1000 Änderungen) statt „alles geändert“.
- Suchleiste: Klartext ohne Regex (`search::find_query`, `str::find`, ASCII-Kleinschreibung; Regex bei Nicht-ASCII und den zwei Zeichen, die auf ASCII falten).
- Testprofil: Abhängigkeiten mit `opt-level = 2`.
- Offen: Regex-Modus/Vim-`/` in sehr großen Dateien (`perf-dfa` +65 KB oder Entprellen).
