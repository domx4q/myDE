# myDE

Leichtgewichtige IDE fürs Terminal mit JetBrains-Bedienung (CLion/IntelliJ-Tasten), gebaut für C.
Ein Programm (~4 MB), keine eigenen Abhängigkeiten; Completion, Fehleranzeige und Navigation kommen von clangd
(ohne clangd einfacher: siehe [C ohne clangd](#c-ohne-clangd)).

## Checkliste für den Klausurrechner

Der Rechner in der Klausur ist offline – was fehlt, lässt sich dort nicht nachinstallieren.
Diese Pakete vorher installieren lassen:

    sudo apt install gcc gdb make cmake clangd clang-format man-db manpages-dev kitty poppler-utils xdg-utils xclip shellcheck shfmt sqlite3 sqlformat

`myde --check` prüft alles, was die eingebauten Funktionen brauchen (auch Formatierer und
Sprachserver anderer Sprachen), und nennt am Ende alle fehlenden Pakete in **einer**
`sudo apt install …`-Zeile – die lässt sich so weitergeben.

| Paket | bringt | ohne es |
|---|---|---|
| gcc | Bauen und Ausführen (Shift+F10), Speicherprüfung | kein Bauen |
| gdb | Debugger (Shift+F9, ab Version 14) | kein Debugger; Bauen und Starten gehen |
| clangd | Completion, Fehleranzeige, Navigation, Umbenennen | einfacher Ersatz ([C ohne clangd](#c-ohne-clangd)) |
| clang-format | Formatieren (Ctrl+Alt+L) | kein Formatieren |
| man-db, manpages-dev | Doku zu printf & Co. (Ctrl+Q; `man` ist auf Desktop-Debian meist schon da) | Ctrl+Q nur mit clangd-Infos |
| make, cmake | Projekte mit Makefile / CMakeLists.txt | nur automatischer Bau |
| kitty | Terminal, das alle Tasten meldet (Ctrl+Shift+…, doppeltes Shift); zeigt Bilder in den Notizen | myDE läuft im vorhandenen Terminal, manche Tasten fehlen |
| poppler-utils | Text aus PDFs in den Notizen (`pdftotext`) | nur PDFs, für die `scripts/release.sh` den Text vorbereitet hat |
| xdg-utils | F4 öffnet PDFs und Bilder im Betrachter (`xdg-open`) | Originale nicht zu öffnen |
| xclip | Kopieren aus myDE in andere Programme (Browser, Abgabe) und zurück | Ctrl+C/Ctrl+V nur innerhalb von myDE (unter Wayland reicht auch `wl-clipboard`) |
| shellcheck | Fehler und Hinweise in Shell-Skripten, während man tippt | nur grobe Syntaxfehler über `bash -n` |
| shfmt | Shell-Skripte formatieren (Ctrl+Alt+L) | kein Formatieren für Shell |
| sqlite3 | SQL-Dateien ausführen (Shift+F10) | SQL nur bearbeiten |
| sqlformat | SQL formatieren (Ctrl+Alt+L) | kein Formatieren für SQL |

Fehlt kitty und meldet das vorhandene Terminal nicht alle Tasten, ist `myde-gui` (eigenes Fenster)
die bessere Wahl – `myde --check` sagt es dann dazu.

Sind clangd oder clang-format nur mit Versionsnummer installiert (`clangd-19`,
`/usr/lib/llvm-19/bin/clangd`), nimmt myDE die neueste davon.

## Probelauf (z. B. im Praktikum am Klausurrechner)

1. Archiv im Terminal entpacken: `tar -xzf myde.tar.gz` oder `unzip myde.zip`. Grafische Entpacker
   und Browser verlieren mitunter das Ausführungsrecht („Keine Berechtigung“) – dann im Ordner
   `myde`: `chmod +x myde myde-kitty install.sh`. Auf einem USB-Stick (FAT) oder in Ordnern, die
   nichts ausführen dürfen, hilft das nicht: Archiv erst in den eigenen Ordner (`~`) kopieren und dort
   entpacken.
2. Im Ordner `myde`: `./myde --check | tee check.txt`
3. Jede Zeile zeigt ✓ (geht), ⚠ (geht eingeschränkt) oder ✗ (geht nicht) und was fehlt.
   `check.txt` mitnehmen oder fotografieren – besonders die Zeilen „Terminal“ und „Fenster (GUI)“
   (sagt, ob `myde-gui` dort laufen könnte: glibc-Version, Desktop-Sitzung, Bibliotheken, Schrift).

## Starten

    ./myde-kitty datei.c     # eigenes kitty-Fenster, alle Tasten (fehlt kitty: aktuelles Terminal)
    ./myde datei.c           # im aktuellen Terminal

Einstellungen liegen in `config/` neben dem Programm (`config.toml`, `keymap.xml` im JetBrains-Format,
`templates.toml` für eigene Live Templates). Fehlt der Ordner, liest myDE `~/.config/myde`.
Sicherungen (Absturz-Journal, Local History, Papierkorb) liegen in `~/.local/state/myde`;
ist der Ordner nicht beschreibbar, in `state/` neben dem Programm.
Dateien in UTF-8 oder Latin-1 (ISO-8859-1, z. B. alte Windows-Dateien mit Umlauten) bleiben beim
Speichern in ihrer Kodierung; die Statusleiste zeigt sie an.
Nach einem Absturz: myDE neu starten, es bietet die Wiederherstellung an (oder `./myde --recover`).

## Terminal ohne kitty

Viele Terminals (GNOME Terminal, xterm, Konsole …) melden `Ctrl+Shift+Buchstabe` wie `Ctrl+Buchstabe`
und einzelne Shift-Tasten gar nicht. myDE merkt das beim Start und nimmt dann zusätzlich diese Tasten
(die Statuszeile nennt die wichtigsten):

| Ersatz | sonst | Aktion |
|---|---|---|
| Alt+Shift+S | Shift, Shift | Überall suchen |
| Alt+Shift+N | Ctrl+Shift+N | Datei öffnen |
| Alt+Shift+F | Ctrl+Shift+F | In Dateien suchen |
| Alt+Shift+R | Ctrl+Shift+R | In Dateien ersetzen |
| Alt+Shift+A | Ctrl+Shift+A | Aktion suchen |
| Alt+Shift+Z | Ctrl+Shift+Z | Wiederherstellen (Redo) |
| Alt+Shift+Q | Ctrl+Shift+Q | Beenden |
| Alt+Shift+B | Ctrl+Shift+B | Zur Typdeklaration |
| Alt+Shift+M | Ctrl+Shift+M | Zur passenden Klammer |
| Alt+Shift+U | Ctrl+Shift+U | Groß/klein umschalten |
| Alt+Shift+W | Ctrl+Shift+W | Auswahl verkleinern |
| Alt+Shift+C | Ctrl+Shift+C | Pfad kopieren |
| Alt+Shift+K | Ctrl+Shift+K | Push (Git, Alltags-Ausgabe) |
| Alt+Shift+E | Ctrl+Shift+E | Zuletzt besuchte Orte |
| Alt+Shift+P | Ctrl+Shift+P | Typ anzeigen |

`Ctrl+/` (Kommentar) und Backspace gehen auch dort. Einfügen im Terminal/Run-Fenster: `Shift+Einfg`.
Vorsicht: `Ctrl+Shift+Z` kommt dort als `Ctrl+Z` an (Rückgängig) – für Redo `Alt+Shift+Z`.
In xterm muss Alt ein Esc senden (`xterm -xrm 'XTerm*metaSendsEscape: true'`); in tmux `set -g escape-time 10`,
sonst wird Esc + Großbuchstabe zu Alt+Shift. `Ctrl+Backspace` löscht dort nur ein Zeichen.
Ohne Ersatz bleiben u. a. `Shift+Enter`, `Ctrl+Enter`, `Ctrl+Tab`, `Shift+Esc`, `Ctrl+Shift+J`,
`Ctrl+Shift+Space`, `Ctrl+Shift+Enter`, `Ctrl+Shift+Backspace`, `Ctrl+0…9`, `Ctrl+Shift+0…9`,
`Ctrl+Alt+Shift+T` (kommt als `Ctrl+Alt+T`: Umgeben mit), `Ctrl+Alt+M` (kommt als `Alt+Enter`), `Ctrl+Alt+H` (in manchen Terminals als `Alt+Backspace`) und die
Falt-Tasten (`Ctrl+-` kommt dort als `Ctrl+/` an: Kommentar) – über
`Alt+Shift+A` (Aktion suchen) gehen sie trotzdem; Tabs wechseln mit `Ctrl+E`, Lesezeichen über `Shift+F11`.

### GNOME Terminal einrichten

Auf Debian-Rechnern (auch an der Uni: `--check` meldet „VTE“) läuft myDE meist in GNOME Terminal. Das
behält einige Tasten für sich, bevor myDE sie sieht (im Probelauf prüfen):

| Taste | GNOME Terminal macht | in myDE stattdessen |
|---|---|---|
| Shift+F10 | Kontextmenü | `Ctrl+F5` (startet beim ersten Mal die aktuelle Datei) |
| F10 | Menüleiste | Header ↔ Quelle über `Alt+Shift+A` „Switch Header Source“ |
| F11 | Vollbild | Lesezeichen über `Shift+F11` |
| Ctrl+Shift+N / T / W / Q | neues Fenster / Tab / Tab schließen / beenden | `Alt+Shift+N`, `Alt+Shift+W`, `Alt+Shift+Q` |
| Ctrl+Shift+C / V | kopieren / einfügen im Terminal | `Alt+Shift+C`; Einfügen in myDE: `Ctrl+V` |
| Ctrl+- / Ctrl++ / Ctrl+0 | Schrift kleiner / größer / normal | Falten über `Alt+Shift+A` „Collapse Region“ |

Besser: in GNOME Terminal unter *Einstellungen → Allgemein* „Menü-Tastenkürzel aktivieren (F10)“
ausschalten und unter *Tastenkürzel* „Tastenkürzel aktivieren“ abschalten. Dann kommen F10, F11 und
`Ctrl+-/+/0` bei myDE an; `Ctrl+Shift+Buchstabe` bleibt beim Ersatz `Alt+Shift+…` (siehe oben), und ob
`Shift+F10` durchkommt, zeigt der Probelauf. Die Einstellung gilt nur für das eigene Konto.

Diese Anleitung liegt im Archiv auch als Notiz `myDE-Anleitung.md` (`Alt+2`, doppeltes Shift bzw.
`Alt+Shift+S` und „Anleitung“ tippen).

## C ohne clangd

Fehlt clangd (z. B. am Uni-Rechner), hilft sich myDE bei C-Dateien selbst; die Statusleiste zeigt
„clangd fehlt, Fehler von gcc“:

- **Fehler und Warnungen:** in jeder Tipppause prüft `gcc -fsyntax-only` den ungespeicherten Text (mit
  den `cflags` aus `[build]`). Markierung im Code, `F2`/`Shift+F2` und Probleme (`Alt+6`) wie mit clangd.
- **Ctrl+B / Ctrl+Klick:** auf `#include "x.h"` öffnet die Datei; auf Funktionen, Typen, Makros und
  globalen Variablen des Projekts springt es zur Definition; auf lokalen Variablen und Parametern zur
  Deklaration (erstes Vorkommen in der Funktion).
- **Completion:** Projekt-Symbole, gut 130 Funktionen der C-Bibliothek (mit Header und Prototyp),
  Schlüsselwörter und Wörter aus offenen Dateien.
- **Parameter-Info** (`Ctrl+P`, auch nach `(` und `,`): Prototyp der Bibliotheks- oder eigenen Funktion,
  der aktuelle Parameter hervorgehoben.

Nicht ohne clangd: Felder nach `.`/`->`, Umbenennen (`Shift+F6`), Find Usages, Refactorings.

## Notizen

Eigene Notizen (Markdown `.md`, C-Beispiele `.c`/`.h`, Text, PDFs, Bilder) kommen aus diesen Quellen,
Unterordner sind erlaubt. Gibt es eine Notiz in mehreren Quellen, gilt die weiter oben:

1. `notes/` im geöffneten Projekt (neben deinen C-Dateien),
2. `notes/` neben dem Programm, sonst `~/.config/myde/notes/`,
3. die ins Programm eingebetteten Notizen (`scripts/release.sh --embed-notes`).

- Links teilen sich Projektbaum (`Alt+1`, oben) und Notizbaum (`Alt+2`, unten) die Spalte; ist nur einer
  offen, bekommt er die ganze Höhe.
- Eine Notiz öffnet sich rechts im **Notizbereich** neben dem Code, mit eigenen Tabs. `Alt+3` springt
  hinein, noch einmal `Alt+3` blendet ihn aus (die Notizen bleiben offen), `Esc` springt zurück zum Code,
  `Shift+Esc` blendet aus. Breite: Rand mit der Maus ziehen oder `Ctrl+Alt+Shift+←/→`.
- Probleme (`Alt+6`), Run-Fenster (`Alt+4`) und Terminal (`Alt+F12`) liegen unten über die ganze Breite,
  unter Code und Notizbereich.
- Kopieren mit `Ctrl+C`: in den Problemen der gewählte Eintrag (`datei.c:3:5: Fehler: …`), im Run-Fenster
  die ganze Ausgabe (läuft ein Programm: `Ctrl+Shift+C`), in Doku- und Meldungsfenstern der ganze Text.
  Die Ausgabe des Run-Fensters ist ein vollständiges Protokoll: Baubefehl mit allen Flags, Startbefehl,
  Ausgabe und Exit-Code – zum Abgeben, oder damit jemand sieht, woher eine Warnung kommt.
- Terminal (`Alt+F12`): mit der Maus ziehen, Doppelklick (Wort) oder Dreifachklick (Zeile) markiert;
  `Ctrl+Shift+C` (ohne kitty `Alt+Shift+C`) kopiert die Markierung, ohne Markierung das ganze Terminal.
- Nur einen Teil kopieren (Doku `Ctrl+Q`, Fehlerbeschreibung `Ctrl+F1`, Run-Fenster): mit der Maus ziehen,
  Doppelklick markiert ein Wort, Dreifachklick die Zeile; `Ctrl+A` markiert alles. Mit der Tastatur:
  im Doku-Fenster `Shift+Pfeile`/`Shift+Pos1/Ende`, im Run-Fenster `Shift+↑/↓` (ganze Zeilen ab dem
  gewählten Fehler). `Ctrl+C` kopiert dann nur die Markierung, das erste `Esc` hebt sie auf.
  Im Run-Fenster öffnet ein einfacher Klick einen Fehler erst beim Loslassen, Ziehen öffnet nichts.
- `.md`-Notizen erscheinen als Leseansicht: Überschriften, Listen, Tabellen und Codeblöcke formatiert.
  `Ctrl+C` in einem Codeblock kopiert den ganzen Block; `Shift+↑/↓` markiert Zeilen;
  `Ctrl+F` sucht, `Ctrl+F12` springt zu Überschriften.
- Notizen sind schreibgeschützt. `F4` gibt eine Notiz zum Bearbeiten frei, `F4` im Markdown-Text
  zeigt wieder die Leseansicht.
- `Ctrl+Shift+N` und doppeltes Shift finden auch Notizen. `Ctrl+Shift+F` aus dem Notizfenster sucht in
  den Notizen; `Alt+N` wechselt zwischen Projekt und Notizen.
- PDFs erscheinen als Text (Seiten mit `── Seite N ──` getrennt) und sind durchsuchbar;
  `scripts/release.sh` legt den Text schon beim Bauen an, dann braucht der Klausurrechner kein `pdftotext`.
- Bilder: in kitty wird ein PNG direkt angezeigt, sonst eine Infozeile. `F4` öffnet PDFs und Bilder im
  Betrachter (`xdg-open`).
- Verknüpfungen (Symlinks) im Notizordner werden übergangen – Dateien bitte hineinkopieren.

## Wichtige Tasten

| Taste | Funktion |
|---|---|
| Ctrl+Space | Completion |
| Ctrl+P | Parameter-Info |
| Ctrl+Q | Doku (`Ctrl+C` im Fenster kopiert sie) |
| Ctrl+F1 | ganze Fehlermeldung am Caret (`Ctrl+C` kopiert sie) |
| Ctrl+B / Ctrl+Klick | zur Definition |
| Alt+F7 | Verwendungen |
| Shift+F6 | Umbenennen |
| Alt+Enter | Schnellkorrektur |
| Ctrl+Alt+V | Variable extrahieren (Ausdruck markieren, dann Namen tippen) |
| Ctrl+Alt+M | Funktion extrahieren (Zeilen markieren, dann Namen tippen) |
| Ctrl+Alt+H | Aufrufhierarchie (→ auf, ← zu, nochmals: aufgerufene Funktionen) |
| Ctrl+Shift+P | Typ anzeigen |
| Ctrl+Alt+O | unbenutzte Includes entfernen |
| Ctrl+Shift+F7 | Verwendungen markiert lassen (`Esc`: weg) |
| Ctrl+F6 | Signatur ändern (Alt+↑↓ verschieben, Alt+Einfg neu, Alt+Entf weg) |
| Alt+Entf | Sicher löschen (mit Verwendungen: erst Liste, nochmals: trotzdem) |
| Ctrl+Alt+Shift+T | Refactor-Menü |
| Ctrl+Alt+T | Umgeben mit (if, Schleife, Block, `#if 0` …; Ziffer wählt) |
| Ctrl+Shift+Entf | Auspacken (if/else, Schleife, Block entfernen) |
| Ctrl+Alt+C | Konstante einführen (`#define`, Name gleich tippen) |
| Ctrl+Alt+N | Variable einbetten |
| Ctrl+Shift+A → „Show Parameter Name Hints“ | Parameternamen vor Argumenten ein/aus (`[editor] inlay_hints`) |
| F2 / Shift+F2 | nächster / vorheriger Fehler |
| Ctrl+Alt+L | Formatieren |
| Shift Shift | Überall suchen |
| Ctrl+Shift+N | Datei öffnen |
| Ctrl+E | zuletzt geöffnete Dateien |
| Ctrl+F12 | Struktur der Datei |
| Ctrl+Shift+A | Aktion suchen, auch nach Taste („ctrl d“) |
| Ctrl+Alt+S | Einstellungen (wirken sofort, landen in `config.toml`) |
| Ctrl+D im Projektbaum | Datei mit einer anderen vergleichen (im Editor: Ctrl+Shift+A „Compare Two Files“, „Compare Clipboard With Selection“); ab 120 Spalten nebeneinander |
| Ctrl+Shift+A „TODO“ | alle `TODO`/`FIXME`-Kommentare des Projekts, Tippen filtert, Enter springt |
| Ctrl+Alt+S › Editor › Klausurende | Restzeit neben der Uhr unten rechts (`11:30` → „noch 1:25“, rot ab 15 min) |
| Shift+F1 | Glossar: Befehle und Syntax von Bash, SQL, C, Make, gdb suchen (siehe „Glossar“) |
| Ctrl+Alt+Shift+Einfg | neue Scratch-Datei zum Ausprobieren (`Shift+F10` startet sie); Liste: Ctrl+Shift+A „Show Scratch Files“ |
| Ctrl+F / Ctrl+R | Suchen / Ersetzen |
| Ctrl+Shift+F / Ctrl+Shift+R | in Dateien suchen / ersetzen |
| Alt+1 | Projektbaum |
| Alt+2 | Notizbaum |
| Alt+3 | Notizbereich rechts |
| F4 | Notiz bearbeiten / Leseansicht |
| Alt+6 | Probleme |
| Shift+F10 | Bauen und Starten |
| Ctrl+F9 | Bauen |
| Ctrl+F5 | Erneut starten (noch nichts gestartet: aktuelle Datei wie Shift+F10) |
| Alt+Shift+F10 | Run-Konfiguration wählen (Argumente, Eingabedatei) |
| Ctrl+F2 | Stoppen |
| Alt+4 | Run-Fenster |
| Shift+F9 | Debuggen (gdb ≥ 14) |
| Ctrl+F8 / Klick in den Rand | Haltepunkt setzen / entfernen |
| F8 / F7 / Shift+F8 | Schritt / hinein / heraus |
| F9 | weiter bis zum nächsten Haltepunkt |
| Alt+F9 | weiter bis zum Caret |
| Alt+F8 | Ausdruck auswerten |
| Alt+5 | Debug-Fenster |
| Alt+F12 | Terminal |
| Ctrl+D / Ctrl+Y | Zeile duplizieren / löschen |
| Ctrl+/ | Kommentar umschalten |
| Ctrl+W | Auswahl erweitern |
| Ctrl+G | Gehe zu Zeile |
| Alt+Z | Zeilenumbruch (Soft-Wrap) im aktiven Tab an/aus |
| Ctrl+Shift+Enter | Anweisung vervollständigen (`)`, `;`, `{ }`, Python `:`) |
| Alt+/ (Alt+Shift+/) | Wort aus dem Text vervollständigen, nochmals: nächster (voriger) Vorschlag |
| Ctrl+Shift+V | Aus dem Zwischenablage-Verlauf einfügen (letzte 20) |
| F11 / Ctrl+F11 | Lesezeichen setzen / mit Kennung `0`–`9`, `A`–`Z` |
| Ctrl+Shift+0…9 / Ctrl+0…9 | Lesezeichen mit Ziffer setzen / dorthin springen |
| Shift+F11 | alle Lesezeichen (Entf entfernt) |
| Ctrl+Shift+E | zuletzt besuchte Orte (nochmals: nur Änderungen) |
| Ctrl+Shift+Backspace | zur letzten Änderung (wiederholt: weiter zurück) |
| Ctrl+Alt+← / → | zurück / vor |
| F10 | Header ↔ Quelldatei (`x.h` ↔ `x.c`) |
| Ctrl+- / Ctrl+= | Block falten (nochmals: den äußeren) / aufklappen |
| Ctrl+Shift+- / Ctrl+Shift+= | alles falten / alles aufklappen |
| Ctrl+Shift+* dann 1…5 | alles bis Ebene n aufklappen (1: Funktionen offen, innere Blöcke zu) |
| Ctrl+. | Auswahl falten / so eine Faltung aufklappen |

GNOME Terminal nimmt einige Tasten selbst – siehe [GNOME Terminal einrichten](#gnome-terminal-einrichten).

## Debugger (C und C++)

`Ctrl+F8` (oder ein Klick in den linken Rand) setzt einen Haltepunkt (rotes `●`). `Shift+F9` baut ohne
Optimierung (`-O0 -g`) und startet das Programm unter gdb. Ein- und Ausgabe des Programms laufen im
Debug-Fenster („Konsole“) – dort auch `scanf`-Eingaben tippen. Hält das Programm an, springt der Editor
zur Zeile (blau, `▶`); das Debug-Fenster zeigt Aufrufstapel und Variablen (`→`/Enter klappt structs und
Arrays auf, `←` zu). `Tab` wechselt zwischen Aufrufen, Variablen und Konsole.

Braucht gdb ab Version 14 (Debian 13: 16; Debian 12 hat nur 13 – dann meldet `myde --check` das).

## Für den eigenen Rechner

Aus dem Quellcode (Alltags-Ausgabe mit Git, Vim-Modus, allen Sprachen und `myde-gui`):

    git clone ssh://git@git.cloudster.online:2424/domx4q/myDE.git && cd myDE
    ./install.sh             # baut und installiert; ./install.sh --no-gui ohne Fenster-Version

Braucht Rust ab 1.85 (Debian 13 reicht, siehe auch [Klausur-PCs mit Debian-Rust](#klausur-pcs-mit-debian-rust)) und einen C-Compiler, kein sudo. Ist das Rust-Paket der
Distribution älter (Ubuntu 24.04: 1.75), Rust per rustup holen:
`curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh`; C-Compiler:
`sudo apt install build-essential`. `install.sh` prüft beides vorher und sagt, was fehlt.

Aus dem Archiv (ohne Rust): im entpackten Ordner `myde` ebenfalls `./install.sh`.

Beide legen die Programme nach `~/.local/bin`, Einstellungen und Notizen nach `~/.config/myde`
(vorhandene werden nie überschrieben), `myde-gui` zusätzlich ins Startmenü. Erneut ausführen
aktualisiert die Programme. Entfernen: `rm ~/.local/bin/myde ~/.local/bin/myde-kitty
~/.local/bin/myde-gui ~/.local/share/applications/myde.desktop` (Einstellungen in `~/.config/myde`).

Archiv selbst bauen (rustup, `zip`, `python3`):

    scripts/release.sh       # target/release-pkg/myde.zip und myde.tar.gz, übernimmt ~/.config/myde
                             # (Einstellungen und Notizen)
    scripts/release.sh --embed-notes   # Notizen komprimiert ins Programm statt in notes/
    scripts/rehearsal.sh     # Generalprobe in Docker (debian:stable)

Das Archiv enthält `PRUEFSUMME.txt` (SHA-256 von `myde`, Version, Funktionen), `LICENSE`,
`myde-quellcode.tar.gz` (Quellcode des letzten Commits) und
`THIRD-PARTY-LICENSES.txt` (Lizenzen aller eingebauten Fremdbausteine).

## Nachbauen und Prüfsumme

Das Programm im Archiv lässt sich aus dem Quellcode Byte für Byte nachbauen: Wer den Quellcode
derselben Version baut, bekommt dieselbe Datei und dieselbe SHA-256-Prüfsumme – auf jedem
x86-64-Linux, unabhängig von Ordner, Benutzer und System. So lässt sich prüfen, dass `myde` genau aus
diesem Quellcode stammt.

    scripts/repro.sh --docker   # nur Docker nötig (Image rust:1.85.1-bookworm), ~3 Minuten
    scripts/repro.sh            # mit rustup; installiert Rust 1.85.1, falls es fehlt

Beide geben die Prüfsumme aus; sie muss mit `PRUEFSUMME.txt` übereinstimmen. Gleich wird sie nur bei
gleicher Version, gleichen Funktionen (`MYDE_FEATURES`, Vorgabe `alltag`) und ohne eingebettete
Notizen (bzw. mit denselben Notizen über `MYDE_EMBED_NOTES`). `scripts/release.sh` baut das
Archiv-Programm genauso. Rust 1.85.1 ist dieselbe Version wie im Debian-13-Paket.

## Klausur-PCs mit Debian-Rust

Wo nur das Rust der Distribution erlaubt ist (Debian 13: `rustc` 1.85.1 aus apt, kein rustup), baut
`scripts/system-build.sh` die Programme auf dem Rechner selbst – `myde` und `myde-gui` mit allen
Funktionen:

    sudo apt install rustc cargo build-essential git python3   # falls nicht schon da
    scripts/system-build.sh            # target/system-pkg/myde/ und myde-system.tar.gz
    scripts/system-build.sh --no-gui   # nur myde
    sudo target/system-pkg/myde/install-system.sh   # nach /usr/local (anderes Ziel als Argument)

Bauen braucht einmal Internet (crates.io), die fertigen Programme nicht mehr. Den Ordner
`target/system-pkg/myde/` (oder das tar.gz) auf die anderen Rechner kopieren und dort
`sudo ./install-system.sh` ausführen: `myde`, `myde-gui`, `myde-kitty` landen in `/usr/local/bin`, die
kitty-Einstellung in `/usr/local/share/myde`, Lizenzen, Prüfsummen und Quellcode in
`/usr/local/share/doc/myde`, dazu ein Startmenü-Eintrag. Einstellungen und Notizen bleiben je Benutzer
in `~/.config/myde`; Notizen für alle mit `MYDE_EMBED_NOTES=/pfad/notizen scripts/system-build.sh`
ins Programm einbauen – dann hat sie jeder, der das Programm startet. Weniger Funktionen:
`MYDE_FEATURES=klausur` (nur C, ohne Git und Vim) oder eine eigene Liste, siehe
[Funktionen ein- und ausschalten](#funktionen-ein-und-ausschalten).

Die Programme sind an das glibc des Bau-Rechners gebunden, laufen also auf Rechnern mit demselben
oder neuerem System (Debian 13). `PRUEFSUMME.txt` nennt Rust-Version und SHA-256: Derselbe Stand mit
demselben Rust-Paket gebaut ergibt auf jedem Debian 13 dieselben Dateien.

## Glossar

`Shift+F1` (oder `Ctrl+Shift+A` → „Glossar“) sucht in rund 140 Einträgen zu Bash, SQL (SQLite und
PostgreSQL), C, Make und gdb – auch mit ungefährer Beschreibung: „zeilen zählen“ findet `wc -l`,
„speicher reservieren“ `malloc`, „linke tabelle alle“ `LEFT JOIN`. Unten steht eine Vorschau, `Enter`
zeigt den ganzen Eintrag, `Ctrl+C` kopiert ihn (oder einen markierten Teil). Eigene Einträge:
`glossary.toml` im Einstellungsordner, Format wie in `crates/myde/glossary.toml`; gleiches `topic`
und `name` ersetzen einen eingebauten Eintrag.

## Live Templates

Kürzel tippen, dann `Tab` (oder `Ctrl+J` für die Liste); `Tab` springt von Feld zu Feld, gleiche
Felder ändern sich gemeinsam, `Esc` beendet. Welche Vorlagen es gibt, hängt von der Datei ab:

| Sprache | Kürzel |
|---|---|
| C | `main` `maina` `prog` `fn` · `fori` `forr` `while` `do` `if` `ife` `sw` · `pf` `sf` `fpf` `inc` `incl` `def` `guard` · `st` `en` `node` `forl` (Liste durchlaufen) · `mal` `fop` `fgl` (Zeile lesen) `gc` (Zeichen bis EOF) `args` · `pa` (Array ausgeben) `swap` `cmp` `qs` (qsort) · Bits: `bset` `bclr` `btog` `btst` `pbin` (binär ausgeben) |
| C++ | `main` (iostream) `cout` `cin` `fore` `vec` `cls` `uns`, dazu alle von C |
| Python | `main` `def` `cls` `fori` `for` `ife` `try` `with` `inp` `pf` (f-String) `lc` |
| Java | `main` `psvm` `sout` `souf` `fori` `fore` `if` `try` `sc` (Scanner) `cls` |
| Go | `main` `fn` `fori` `forr` (range) `err` `pl` `pf` `st` |
| Rust | `main` `fn` `fori` `for` `match` `st` `impl` `test` `pl` |
| JavaScript, TypeScript | `fn` `af` (Pfeilfunktion) `cl` `fori` `forof` `if` `try` `cls` |
| Shell | `sh` `if` `ife` `for` `fori` `while` `case` `fn` `args` |
| SQL | `sel` `selj` `selg` `ins` `upd` `del` `ct` `fk` `view` |
| Makefile | `make` (Gerüst für ein C-Programm) `rule` |
| Markdown | `code` `tbl` |

Eigene Vorlagen in `templates.toml` im Einstellungsordner (Format und Beispiele: die eingebauten in
`crates/myde/templates.toml`); gleiches Kürzel und gleiche Sprache ersetzen eine eingebaute.

## Lizenzen

    myDE – JetBrains-ähnliche Terminal-IDE für C
    Copyright (C) 2026  Dominik Fuchs

    This program is free software: you can redistribute it and/or modify
    it under the terms of the GNU General Public License as published by
    the Free Software Foundation, either version 3 of the License, or
    (at your option) any later version.

    This program is distributed in the hope that it will be useful,
    but WITHOUT ANY WARRANTY; without even the implied warranty of
    MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
    GNU General Public License for more details.

    You should have received a copy of the GNU General Public License
    along with this program.  If not, see <https://www.gnu.org/licenses/>.

Kurz: myDE ist freie Software unter der **GNU General Public License, Version 3 oder neuer**
(GPL-3.0-or-later, Text in `LICENSE`): Jeder darf es nutzen, untersuchen, ändern und weitergeben –
wer es weitergibt, auch in veränderter Form, muss den Quellcode unter derselben Lizenz mitgeben.
Ohne jede Gewähr. Das Archiv enthält deshalb `LICENSE` und den Quellcode (`myde-quellcode.tar.gz`,
derselbe Stand, aus dem `scripts/repro.sh` das Programm nachbaut).

Die Fremdbausteine (crates.io) stehen unter MIT, Apache-2.0, Zlib, ISC, BSL-1.0 oder Unicode-3.0 –
keine Copyleft-Lizenz (GPL/LGPL/MPL). Eingebaut sind außerdem die Rust-Standardbibliothek
(MIT/Apache-2.0), musl (MIT) und die JetBrains-Tastenbelegungen aus IntelliJ IDEA Community
(Apache-2.0, unverändert; Herkunft in `docs/reference/jetbrains-keymaps/README.md`). Die vollständigen
Texte erzeugt `scripts/third-party.py` als `THIRD-PARTY-LICENSES.txt`.

Herkunft des eigenen Codes: Abgleich mit der Open-Source-Datenbank SCANOSS, Protokoll und Rohdaten in
`docs/oss-scan/` (`scripts/oss-scan.sh` wiederholt ihn).

## Andere Sprachen (Alltags-Ausgabe)

Neben C kennt myDE C++, Rust, Python, Shell, Go, JavaScript/TypeScript, Java und SQL (Farben,
`Ctrl+/`, Einrückung, `Ctrl+F12`, `Shift+F10`); Markdown, TOML, JSON, YAML, Makefile und CMake nur
farbig. Die Voreinstellung `klausur` enthält nur C.

**Shell:** `Shift+F10` startet das Skript mit der Shell aus der `#!`-Zeile (sonst bash). Fehler zeigt
myDE schon beim Tippen, ohne das Skript auszuführen: mit shellcheck samt Hinweisen (z. B. fehlende
Anführungszeichen), sonst die Syntaxfehler von `bash -n`. Live Templates: `sh` (Skriptkopf mit
`set -euo pipefail`), `if`, `ife`, `for`, `fori`, `while` (Datei zeilenweise), `case`, `fn`, `args`.

**SQL:** Schlüsselwörter in jeder Schreibweise (`select` wie `SELECT`), `--` und `/* */` als
Kommentar, `Ctrl+F12` listet Tabellen, Views, Funktionen. `Shift+F10` führt die Datei mit sqlite3 aus:
gegen `<name>.db` neben der Datei, sonst gegen die einzige Datenbank (`.db`, `.sqlite`) im Ordner,
sonst in einer frischen Datenbank im Speicher – eine Übung mit `CREATE TABLE`, `INSERT` und `SELECT`
in einer Datei läuft also einfach so. **PostgreSQL:** eine Zeile `-- postgres: <datenbank>` oben in
der Datei (Template `pg`) oder `[sql] engine = "postgres"` (Ctrl+Alt+S › SQL) – dann läuft
`psql -X -v ON_ERROR_STOP=1 -d <datenbank> -f datei.sql` (stoppt beim ersten Fehler, ohne Pager).
Kein Server, unbekannter Benutzer oder fehlende Datenbank: das Run-Fenster nennt den Befehl, der
hilft (`createuser`, `createdb`, `systemctl start postgresql`). `-- sqlite: daten.db` wählt eine
SQLite-Datei. Live Templates: `sel`, `selj` (JOIN), `selg` (GROUP BY), `ins`, `upd`, `del`, `ct`
(CREATE TABLE), `fk`, `view`; PostgreSQL: `pg`, `ctpg` (SERIAL), `insr` (RETURNING), `ups`
(ON CONFLICT).

**Makefile und Go:** Einrückung immer mit Tabs, egal was `use_tabs` sagt – make führt nur
Befehlszeilen aus, die mit einem Tab beginnen. Enter nach `ziel: abhängigkeiten` setzt den Tab
selbst; beginnt eine Befehlszeile doch mit Leerzeichen (eingefügt oder aus einem anderen Editor),
nennt myDE beim Speichern die Zeile.

Completion, Go-to, Usages, Rename und Fehleranzeige kommen vom Sprachserver der Sprache. clangd (C,
C++) startet von selbst; alle anderen erst, wenn sie in `config/config.toml` stehen, weil sie Code des
geöffneten Projekts ausführen können (z. B. rust-analyzer `build.rs`, typescript-language-server
`node_modules`):

    [lsp.rust]
    command = ["rust-analyzer"]

Vorgaben und Pakete: `rust-analyzer` (rustup), `pylsp` (apt: python3-pylsp), `gopls` (apt: gopls),
`typescript-language-server --stdio` (npm), `bash-language-server start` (npm), `jdtls`, `sqls`.
Mehrere Server laufen gleichzeitig; die Statuszeile zeigt den der aktiven Datei.

`Ctrl+Alt+L` formatiert C/C++ mit clang-format, sonst mit rustfmt, black, gofmt, prettier (ohne
Projekt-Konfiguration), shfmt oder sqlformat – ersetzbar mit `[format.<sprache>] command = [...]`.

**Unterprojekte:** Liegen in einem Repository mehrere Projekte in Unterordnern, gehört jede Datei
zum nächsten Ordner über ihr mit `Makefile`, `CMakeLists.txt`, `compile_flags.txt`,
`compile_commands.json` oder `.myde/` (sonst zum Projekt selbst). Dort ruft `Shift+F10` `make` bzw.
CMake auf, dort landen `build/` und `.myde/run.toml`. Die Frage „compile_flags.txt anlegen?“ legt die
Datei neben die gestartete Datei – der Ordner wird damit zum eigenen Unterprojekt. Ohne clangd liest
die Fehleranzeige (`gcc -fsyntax-only`) dessen `compile_flags.txt` mit (nur `-I`, `-isystem`,
`-iquote`, `-D`, `-U`, `-std=`, `-W…`, `-pthread`).

**Bibliotheken wie GTK** brauchen Flags von `pkg-config`, die der automatische Bau nicht kennt: ein
Makefile im Projektordner verwenden. Vorlage: [`docs/beispiele/gtk/`](docs/beispiele/gtk/) (Makefile
und `main.c`, apt: `make gcc pkg-config libgtk-4-dev`). Das Makefile schreibt auch
`compile_flags.txt`, damit clangd und die Fehleranzeige `<gtk/gtk.h>` finden. Nach `make` startet
myDE das Programm, das wie die geöffnete Datei heißt (`main.c` → `main`), sonst das neueste.

**Run-Konfigurationen** (`Alt+Shift+F10`): Argumente, Eingabedatei für stdin (`< eingabe.txt`),
Umgebung (`NAME=wert`) und Arbeitsordner je Hauptdatei, gespeichert in `.myde/run.toml` im
(Unter-)Projekt der aktiven Datei.
In der Liste startet `Enter` und merkt die Wahl für `Shift+F10`, `F4` bearbeitet, `Entf` löscht.
Argumente schreibt man wie in der Shell (`10 "zwei Wörter"`). `Shift+F9` (Debugger) nutzt sie auch.

**Compiler-Optionen eines Projekts** (`Alt+Shift+F10` → „Compiler-Optionen …“, oder Ctrl+Shift+A
„Compiler-Optionen“): zusätzliche Optionen (`-m32`, `-std=c99`, `-O0`, `-DN=10`), weggelassene
(`-O3`; `-fsanitize` nimmt jedes `-fsanitize=…`) und zusätzliche Linker-Optionen für den
automatischen Bau, den Debugger und die Fehleranzeige. Das Formular zeigt den fertigen gcc-Befehl,
gespeichert wird in `.myde/build.toml` des (Unter-)Projekts; alle Felder leer löscht die Datei. Die
globalen Optionen bleiben unter Ctrl+Alt+S › Bauen. `-m32` braucht `sudo apt install gcc-multilib`
(fehlt es, sagt das Run-Fenster das). Mit Makefile/CMake gelten deren eigene Flags.

`Shift+F10` startet je nach Datei:

| Datei | Befehl | apt |
|---|---|---|
| `.cpp` | `g++` wie der automatische C-Bau (folgt `"x.hpp"` zu `x.cpp`) | `g++` |
| `.rs` im Cargo-Projekt | `cargo build`, dann `cargo run` | `cargo` |
| einzelne `.rs` | `rustc` nach `build/` | `rustc` |
| `.py` | `python3 datei.py` | `python3` |
| `.sh` | Shell aus der `#!`-Zeile, sonst `bash` | – |
| `.go` | `go run .` (mit `go.mod`) bzw. `go run datei.go` | `golang-go` |
| `.js`, `.ts` | `node datei` (TypeScript ab Node 23.6) | `nodejs` |
| `.java` | `java Datei.java` | `default-jdk` |

Eigene Vorlagen je Sprache in `templates.toml` mit `lang`, z. B. `lang = "rust"` (ohne Angabe: C).

## Eigenes Fenster (myde-gui, Alltags-Ausgabe)

`myde-gui [DATEI…]` zeigt dieselbe Oberfläche in einem eigenen Fenster (X11 oder Wayland) – mit
allen Tasten ohne kitty: `Ctrl+Shift+…`, Doppel-Shift, AltGr-Zeichen. Bauen:

    cargo build --release -p myde-gui     # target/release/myde-gui (glibc), Alltags-Funktionen
    cargo build --release -p myde-gui --no-default-features --features myde/klausur   # Klausur-Funktionen

Schrift: `fc-match monospace`, sonst DejaVu/Noto/Liberation Mono; eigene mit
`MYDE_GUI_FONT=/pfad/schrift.ttf`, Größe `MYDE_GUI_SIZE=18` (Pixel bei 100 % Bildschirm-Skalierung; HiDPI vergrößert passend). Fenster schließen = Beenden wie
`Ctrl+Shift+Q`. Bilder in Notizen zeigt nur kitty.

Im Fenster sehen Dialoge, Popups, Tabs und Eingabefelder wie Fensterelemente aus: Schatten, runde
Ecken, Kopfleiste, durchgehende Linien, blaue Linie unter dem aktiven Tab. Der Text bleibt im
festen Raster der Monospace-Schrift.

## Git (Alltags-Ausgabe)

Im Git-Repository zeigt der rechte Rand der Zeilennummern, was sich gegenüber dem letzten Commit
geändert hat: `▍` grün neu, `▍` blau geändert, `▁` grau gelöscht. Projektbaum und Tabs färben
geänderte (blau), neue (grün) und unversionierte Dateien (rotbraun); die Statusleiste zeigt den Zweig.

| Taste | Funktion |
|---|---|
| Ctrl+K (oder Alt+0) | Commit-Dialog: Nachricht tippen, `Tab` zur Dateiliste, `Space` an/aus, `Enter` committen |
| Ctrl+Alt+K (im Dialog) | Commit und Push |
| Alt+M (im Dialog) | Amend (letzten Commit ersetzen) |
| Ctrl+D (im Dialog) | Diff der Datei im Vollbild (`F7`/`Shift+F7` nächste/vorige Änderung) |
| Ctrl+Shift+K | Push (ohne Upstream: `git push -u origin HEAD`) |
| Ctrl+Alt+Shift+↓ / ↑ | nächste / vorige Änderung |
| Ctrl+Alt+Z | Änderung an der Caret-Zeile zurücknehmen (`Ctrl+Z` holt sie wieder) |
| Alt+` | Git-Menü (Commit, Push, Diff, Annotate, Zurücknehmen) |

Annotate (Autor und Datum je Zeile, Klick zeigt den Commit) und den Diff der aktuellen Datei gibt es
über das Git-Menü oder `Ctrl+Shift+A` („Annotate“, „Show Diff“). Braucht das Programm `git`; Passwörter
fragt myDE nicht ab – für Push einen SSH-Agenten oder Credential-Helper einrichten.

## Vim-Modus (Alltags-Ausgabe)

Wie IdeaVim in JetBrains: Vim-Bedienung im Editor, die IDE-Tasten bleiben. Aus beim Start; einschalten
mit `Ctrl+Shift+A` „Vim Emulator“ (gilt bis zum Beenden) oder dauerhaft in `config.toml`:
`[editor]` `vim = true`. Die Statusleiste zeigt rechts den Modus (`NORMAL`, `INSERT`, `VISUAL`, …);
in Normal und Visual ist der Caret ein Block.

- **Insert-Modus** ist der gewohnte myDE-Editor (Completion, Live Templates, Klammerpaare, alle
  Ctrl-Tasten); `Esc` (oder `Ctrl+[`) geht nach Normal.
- **Normal/Visual:** Vim bekommt alle Tasten ohne Ctrl/Alt und `Ctrl+R` `Ctrl+D` `Ctrl+U` `Ctrl+O`
  `Ctrl+I` `Ctrl+V` `Ctrl+A` `Ctrl+X` (in Visual sind `Ctrl+A`/`Ctrl+X` Alles auswählen/Ausschneiden);
  alles andere (`Ctrl+S`, `Ctrl+Shift+A`, `Ctrl+B`, `Ctrl+E`, `Alt+…`, `F…`, Doppel-Shift) bleibt IDE.
  Mehrere Auswahlen (`Alt+J`), Live Templates und Umbenennen schalten auf Insert: Tippen ersetzt.
- Bewegungen, Operatoren (`d c y > < gu gU g~ gc`) mit Textobjekten (`iw`, `i(`, `a"`, `ip` …), Zähler,
  `.`, Register (`"a`…; das unbenannte Register ist die Zwischenablage), Makros `qa`…`q` / `@a`,
  Marken `ma` / `` `a ``, Suche `/` `?` `n` `N` `*` `#` (Muster in Regex-Syntax wie bei `Ctrl+F`,
  `\<` `\>` gehen), Visual `v` `V` `Ctrl+V` (Block: `I`/`A` schreiben auf allen Zeilen).
- Wie nvim: `Y` = `y$`, `gcc`/`gc` kommentieren, `gd` Deklaration, `K` Doku, `grn` umbenennen, `grr`
  Verwendungen, `gra` Alt+Enter, `gO` Struktur, `[d` `]d` Fehler, `gt` `gT` Tabs, `Ctrl+O`/`Ctrl+I`.
- `:w` `:q` `:wq` `:x` `:wa` `:qa` `:12` `:e datei` `:bn` `:bp` `:noh` `:s/alt/neu/g` (mit `%`,
  `'<,'>`, `3,7`). `:q` schließt den Tab. **`:q!` verwirft nichts** – myDE speichert immer.
- Ein Vim-Befehl samt getipptem Text ist ein Schritt für `u` (und `Ctrl+Z`).

## Funktionen ein- und ausschalten

`./myde --features` zeigt, welche Funktionen im Programm stecken und welche eingeschaltet sind.

Ausschalten, ohne neu zu bauen, in `config/config.toml`:

    [features]
    terminal = false         # Alt+F12 meldet dann „Terminal ist abgeschaltet“
    notes = false            # Notizordner wird zum normalen Ordner

Schalter: `lsp` (Completion, Go-to, Fehler), `format`, `templates`, `run`, `terminal`, `find_in_path`,
`notes`, `media` (PDFs und Bilder), `embedded_notes`, `debugger`, `git`, `vim`.

Weglassen beim Bauen macht das Programm kleiner; was jede Funktion kostet, steht in `docs/features.md`
(neu messen mit `scripts/feature-sizes.sh`):

    MYDE_FEATURES="lsp run terminal notes" scripts/release.sh
    cargo build --release --no-default-features --features "lsp run"

Ohne Angabe bauen `install.sh`, `release.sh`, `repro.sh` und `system-build.sh` alle Funktionen
(Voreinstellung `alltag`, nur eingebettete Notizen nicht); `MYDE_FEATURES=klausur` lässt Git, Vim und die
Sprachen außer C weg (`lang-cpp`, `lang-rust`, …).
Editor, Tabs, Suchen in der Datei, Projektbaum, Goto, Speichern, Journal und Local History sind immer
dabei.
