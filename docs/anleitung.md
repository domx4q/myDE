# myDE – Anleitung

Leichtgewichtige IDE fürs Terminal mit JetBrains-Bedienung (CLion/IntelliJ-Tasten), gebaut für C.
Ein Programm (~5 MB), keine eigenen Abhängigkeiten; Completion, Fehleranzeige und Navigation kommen von clangd
(ohne clangd einfacher: siehe [C ohne clangd](#c-ohne-clangd)).
Installieren und selbst bauen: [docs/bauen.md](bauen.md) bzw. die README im Hauptordner.

Inhalt: [Klausurrechner](#checkliste-für-den-klausurrechner) · [Probelauf](#probelauf-z-b-im-praktikum-am-klausurrechner) ·
[Starten](#starten) · [Terminal ohne kitty](#terminal-ohne-kitty) · [C ohne clangd](#c-ohne-clangd) ·
[Notizen](#notizen) · [Wichtige Tasten](#wichtige-tasten) · [Debugger](#debugger-c-und-c) ·
[Glossar](#glossar) · [Live Templates](#live-templates) · [Andere Sprachen](#andere-sprachen-alltags-ausgabe) ·
[myde-gui](#eigenes-fenster-myde-gui-alltags-ausgabe) · [Git](#git-alltags-ausgabe) ·
[Vim-Modus](#vim-modus-alltags-ausgabe) · [Funktionen ein- und ausschalten](#funktionen-ein--und-ausschalten)

## Checkliste für den Klausurrechner

Der Rechner in der Klausur ist offline – was fehlt, lässt sich dort nicht nachinstallieren.
Diese Pakete vorher installieren lassen:

    sudo apt install gcc gcc-multilib gdb make cmake clangd clang-format man-db manpages-dev kitty poppler-utils xdg-utils xclip shellcheck shfmt sqlite3 sqlformat

`myde --check` prüft alles, was die eingebauten Funktionen brauchen (auch Formatierer und
Sprachserver anderer Sprachen), und nennt am Ende alle fehlenden Pakete in **einer**
`sudo apt install …`-Zeile – die lässt sich so weitergeben.

| Paket | bringt | ohne es |
|---|---|---|
| gcc | Bauen und Ausführen (Shift+F10), Speicherprüfung | kein Bauen |
| gcc-multilib | `-m32`: 32-Bit-Programme (Speicherformate, `sizeof` wie in alten Klausuren) | nur 64 Bit |
| gdb | Debugger (Shift+F9, ab Version 14) | kein Debugger; Bauen und Starten gehen |
| clangd | Completion, Fehleranzeige, Navigation, Umbenennen | einfacher Ersatz ([C ohne clangd](#c-ohne-clangd)) |
| clang-format | Formatieren (Ctrl+Alt+L) | kein Formatieren |
| man-db, manpages-dev | Handbuchseiten für C (printf, read …) und Befehle (sed, ip, iptables) über Ctrl+Q; `man` ist auf Desktop-Debian meist schon da | Ctrl+Q nur mit clangd-Infos |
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

Nicht für myDE, aber für typische Aufgaben (Glossar-Einträge zu diesen Befehlen; ihre
Handbuchseiten kommen mit den Paketen):

    sudo apt install mmv libjpeg-turbo-progs imagemagick netpbm xxd bsdextrautils netcat-traditional sipcalc recode postgresql-client gnupg lsof

Abgabe als Archiv mit Prüfsumme: den Block `[tools.abgabe]` aus [Eigene Aktionen](#eigene-aktionen)
vorher in die `config.toml` kopieren und einmal ausprobieren.

### Klausur-Checkliste

Vorher (im Praktikum oder Probelauf am selben Rechnertyp):

- `myde --check` ohne ✗; fehlende Pakete mit der Zeile, die es am Ende nennt, nachinstallieren lassen.
- Eigenes Material als Notizen ablegen: `~/.config/myde/notes/` (oder `notes/` neben dem Programm),
  Unterordner je Thema; eigene Glossar-Einträge in `glossary.toml`, eigene Vorlagen in
  `templates.toml` im Einstellungsordner (siehe [Glossar](#glossar), [Live Templates](#live-templates)).
  `Shift+F1` mit einem Stichwort ausprobieren.
- `-m32` prüfen: eine C-Datei mit `-m32` in den Compiler-Optionen (Ctrl+Shift+A „Compiler-Optionen“)
  bauen – geht es nicht, fehlt `gcc-multilib` (`myde --check` sagt es auch).
- Abgabe: `[tools.abgabe]` einrichten und einmal ein Probe-Archiv erzeugen.
- Klausurende in die `config.toml`: `[editor] exam_end = "11:30"` zeigt die Restzeit in der Statusleiste.

In der Klausur:

- Die Ausgabe soll genau wie in der Aufgabe sein (ohne Speicherprüfung, mit den Optionen der
  Aufgabe): Ctrl+Shift+A „Ausführen wie in der Aufgabe“.
- Stören Leck-Meldungen der Speicherprüfung (die Aufgabe gibt Speicher absichtlich nicht frei):
  in der `config.toml` `[run] env = { ASAN_OPTIONS = "detect_leaks=0" }` (siehe
  [Ausführen und Debuggen](#ausführen-und-debuggen)); andere Speicherfehler meldet sie weiter.
- Zwischendurch speichert myDE von selbst; nach einem Absturz bietet der nächste Start die
  Wiederherstellung an.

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

`myde --version` (ebenso `myde-gui --version`) nennt Version, Lizenz und die Adresse des
Repositorys – dort gibt es den Quellcode und lassen sich Fehler melden.

## Starten

    ./myde-kitty datei.c     # eigenes kitty-Fenster, alle Tasten (fehlt kitty: aktuelles Terminal)
    ./myde datei.c           # im aktuellen Terminal
    ./myde datei.c:12:5      # an Zeile 12, Spalte 5 (wie in Compiler-Meldungen; Spalte darf fehlen)
    ./myde -- -v             # nach `--` sind alles Dateien, auch Namen mit `-` am Anfang

Gibt es eine Datei, die wirklich `datei.c:12` heißt, öffnet myDE diese. Ein fehlender Ordner (`myde
gibtsnicht/`) ist ein Fehler, statt eine neue Datei anzulegen.

Das Projekt (Baum, Suchen, Sprachserver) ist der nächste Ordner über der Datei mit `.git`, `Makefile`,
`CMakeLists.txt` oder `compile_commands.json`. Gibt es keinen, zählen auch `Cargo.toml`, `go.mod`,
`package.json` und `pyproject.toml` (nicht im Home-Ordner selbst); bei einem Cargo-Workspace ist es der
Workspace. Ohne all das ist es der Ordner der Datei.

Einstellungen liegen in `config/` neben dem Programm (`config.toml`, `keymap.xml` im JetBrains-Format,
`templates.toml` für eigene Live Templates). Fehlt der Ordner, liest myDE `~/.config/myde`.
`config/` gilt nur, wenn außer dir niemand darin etwas ändern kann: weder der Ordner noch eine Datei
darin noch ein Ordner darüber darf für Gruppe oder andere beschreibbar sein, und Symlinks sind nicht
erlaubt. Debian legt neue Ordner und Dateien oft gruppenbeschreibbar an (umask 002). Dann meldet myDE
„wird ignoriert“ und liest `~/.config/myde`. Beheben: `chmod -R go-w` auf den Ordner des Programms,
bei einem selbst angelegten Ordner darüber (etwa `~/dl`) auch `chmod go-w ~/dl`.
`keymap.xml` ergänzt JetBrains' Standard-Keymap. Baut sie auf einer anderen auf (`parent="Eclipse"`, Emacs …),
gelten nur die Tasten, die in der Datei selbst stehen; myDE meldet das beim Start, ebenso unbekannte Tasten.
Vertippte Namen und unbrauchbare Werte in `config.toml` nennt die Statusleiste beim Start, ebenso
`./myde --check`; alle anderen Einstellungen gelten trotzdem. Lässt sich die Datei gar nicht lesen,
gelten die Standardwerte, und die Meldung nennt die Zeile.
Sicherungen (Absturz-Journal, Local History, Papierkorb) liegen in `~/.local/state/myde`;
ist der Ordner nicht beschreibbar, in `state/` neben dem Programm.
Dateien in UTF-8 oder Latin-1 (ISO-8859-1, z. B. alte Windows-Dateien mit Umlauten) bleiben beim
Speichern in ihrer Kodierung; die Statusleiste zeigt sie an (`UTF-8 BOM`: mit der Markierung am
Dateianfang, die der Windows-Editor schreibt; sie bleibt erhalten).
Ändert ein anderes Programm eine offene Datei, lädt myDE sie neu; mit ungespeicherten Änderungen fragt
es vorher. Schließt man diese Frage mit Esc, speichert myDE die Datei nicht mehr automatisch, bis
Ctrl+S entschieden hat; so lange zeigt die Statusleiste z. B. „⚠ a.c: Konflikt – Ctrl+S“ (bei
mehreren Dateien die erste und „+2“). Löscht oder verschiebt ein anderes Programm sie, bleibt der Text im Tab, die Statusleiste
meldet es, und Ctrl+S legt die Datei neu an.
Nach einem Absturz: myDE neu starten, es bietet die Wiederherstellung an (oder `./myde --recover`).
Ein interner Fehler in einem Teil von myDE (Terminal, Run-Fenster, Debugger, Sprachserver, Git,
Projektbaum, Notizen, eigene Aktionen, Suchen in Dateien) beendet nichts: der Teil startet neu, die
Statusleiste nennt ihn („Terminal: interner Fehler – neu gestartet, Details in …crash.log“). Ein Fehler
bei einer Taste oder einem Klick im Run-Fenster oder Debugger setzt nur dessen Ansicht zurück (die Tasten
gehen an den Editor), das laufende Programm bleibt. Nach drei
Fehlern in einer Minute (oder wenn schon der Neustart scheitert) bleibt er aus: sein Fenster schließt, die Statusleiste zeigt z. B. „⚠ Terminal aus“,
Editor, Speichern, Journal und Beenden laufen weiter. Wieder einschalten: Ctrl+Shift+A „Komponenten neu
starten“. Kann myDE den Bildschirm gar nicht mehr zeichnen, schließt es Dialog und Fenster; hilft das nicht,
steht nur noch ein Notbildschirm da – Ctrl+S speichert, Ctrl+Shift+Q beendet auch dann, selbst wenn
ein (dort unsichtbarer) Dialog offen ist; der Notbildschirm nennt ihn, Esc schließt ihn.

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

`Ctrl+/` (Kommentar) und Backspace gehen auch dort; auf deutscher Tastatur `Ctrl+7` (`Ctrl+#` tippt dort nur `#`).
urxvt fängt `Ctrl+Shift` für eine eigene Zeicheneingabe ab: `URxvt.iso14755: false` in `~/.Xresources`.
Einfügen im Terminal/Run-Fenster: `Shift+Einfg`.
Vorsicht: `Ctrl+Shift+Z` kommt dort als `Ctrl+Z` an (Rückgängig) – für Redo `Alt+Shift+Z`.
In xterm muss Alt ein Esc senden (`xterm -xrm 'XTerm*metaSendsEscape: true'`); in tmux `set -g escape-time 10`,
sonst wird Esc + Großbuchstabe zu Alt+Shift. `Ctrl+Backspace` löscht dort nur ein Zeichen.
xterm, urxvt und GNU screen kennen keine farbige Unterstreichung: Fehlerstellen sind dort selbst rot (Warnungen gelb).
Für bessere Farben in screen vorher `export TERM=xterm-256color` setzen.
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
| F11 | Vollbild | Lesezeichen setzen über `Alt+Shift+A` „Toggle Bookmark“, Liste: `Shift+F11` |
| Ctrl+Shift+N / T / W / Q | neues Fenster / Tab / Tab schließen / beenden | `Alt+Shift+N`, `Alt+Shift+W`, `Alt+Shift+Q` |
| Ctrl+Shift+C / V | kopieren / einfügen im Terminal | `Alt+Shift+C`; Einfügen in myDE: `Ctrl+V` |
| Ctrl+- / Ctrl++ / Ctrl+0 | Schrift kleiner / größer / normal | Falten über `Alt+Shift+A` „Collapse Region“ |

Besser: in GNOME Terminal unter *Einstellungen → Allgemein* „Menü-Tastenkürzel aktivieren (F10)“
ausschalten und unter *Tastenkürzel* „Tastenkürzel aktivieren“ abschalten. Dann kommen F10, F11 und
`Ctrl+-/+/0` bei myDE an; `Ctrl+Shift+Buchstabe` bleibt beim Ersatz `Alt+Shift+…` (siehe oben), und ob
`Shift+F10` durchkommt, zeigt der Probelauf. Die Einstellung gilt nur für das eigene Konto.

Diese Anleitung liegt im Archiv auch als Notiz `myDE-Anleitung.md` (`Alt+2`, doppeltes Shift bzw.
`Alt+Shift+S` und „Anleitung“ tippen). Ist myDE für alle Benutzer installiert (`install-system.sh`):
`myde /usr/local/share/doc/myde/myDE-Anleitung.md`.

## C ohne clangd

Fehlt clangd (z. B. am Uni-Rechner), hilft sich myDE bei C-Dateien selbst; die Statusleiste zeigt
„ohne clangd: Fehler von gcc“:

- **Fehler und Warnungen:** in jeder Tipppause prüft `gcc -fsyntax-only` den ungespeicherten Text (mit
  den `cflags` aus `[build]`). Markierung im Code, `F2`/`Shift+F2` und Probleme (`Alt+6`) wie mit clangd.
- **Ctrl+B / Ctrl+Klick:** auf `#include "x.h"` öffnet die Datei; auf Funktionen, Typen, Makros und
  globalen Variablen des Projekts springt es zur Definition; auf lokalen Variablen und Parametern zur
  Deklaration (erstes Vorkommen in der Funktion).
- **Completion:** Projekt-Symbole, rund 120 Funktionen der C-Bibliothek (mit Header und Prototyp),
  Schlüsselwörter und Wörter aus offenen Dateien.
- **Parameter-Info** (`Ctrl+P`, auch nach `(` und `,`): Prototyp der Bibliotheks- oder eigenen Funktion,
  der aktuelle Parameter hervorgehoben.

Nicht ohne clangd: Felder nach `.`/`->`, Umbenennen (`Shift+F6`), Find Usages, Refactorings.

## Notizen

Eigene Notizen (Markdown `.md`, C-Beispiele `.c`/`.h`, Text, PDFs, Bilder) kommen aus diesen Quellen,
Unterordner sind erlaubt. Gibt es eine Notiz in mehreren Quellen, gilt die weiter oben:

1. `notes/` im geöffneten Projekt (neben deinen C-Dateien),
2. `notes/` neben dem Programm, sonst `notes/` im Einstellungsordner (`~/.config/myde/notes/`, mit
   `MYDE_CONFIG_DIR` dort),
3. die ins Programm eingebetteten Notizen (`scripts/release.sh --embed-notes`).

- Links teilen sich Projektbaum (`Alt+1`, oben) und Notizbaum (`Alt+2`, unten) die Spalte; ist nur einer
  offen, bekommt er die ganze Höhe.
- Eine Notiz öffnet sich rechts im **Notizbereich** neben dem Code, mit eigenen Tabs. `Alt+3` springt
  hinein, noch einmal `Alt+3` blendet ihn aus (die Notizen bleiben offen), `Esc` springt zurück zum Code,
  `Shift+Esc` blendet aus. Breite: Rand mit der Maus ziehen oder `Ctrl+Alt+Shift+←/→`.
- Probleme (`Alt+6`), Run-Fenster (`Alt+4`) und Terminal (`Alt+F12`) liegen unten, rechts neben den
  Bäumen, unter Code und Notizbereich.
- Kopieren mit `Ctrl+C`: in den Problemen der gewählte Eintrag (`datei.c:3:5: Fehler: …`), im Run-Fenster
  die ganze Ausgabe (läuft ein Programm: `Ctrl+Shift+C`), in Doku- und Meldungsfenstern der ganze Text.
  Die Ausgabe des Run-Fensters ist ein vollständiges Protokoll: Baubefehl mit allen Flags, Startbefehl,
  Ausgabe und Exit-Code – zum Abgeben, oder damit jemand sieht, woher eine Warnung kommt. Am
  Fensterrand umgebrochene Zeilen kommen ungeteilt in die Zwischenablage.
- Terminal (`Alt+F12`): mit der Maus ziehen, Doppelklick (Wort) oder Dreifachklick (Zeile) markiert;
  `Ctrl+Shift+C` (ohne kitty `Alt+Shift+C`) kopiert die Markierung, ohne Markierung das ganze Terminal;
  umbrochene lange Zeilen kommen als eine Zeile an. Zurückblättern: Mausrad oder `Shift+PgUp`/`Shift+PgDn`
  (in `less`, `vim` usw. bewegt das Mausrad den Text).
- Maus in Listen (Completion, Menüs, Suchen-Popup): ein Klick wählt den Eintrag. Im Editor markiert
  Doppelklick und Ziehen ganze Wörter, Dreifachklick und Ziehen ganze Zeilen.
- Nur einen Teil kopieren (Doku `Ctrl+Q`, Fehlerbeschreibung `Ctrl+F1`, Run-Fenster): mit der Maus ziehen,
  Doppelklick markiert ein Wort, Dreifachklick die Zeile; `Ctrl+A` markiert alles. Mit der Tastatur:
  im Doku-Fenster `Shift+Pfeile`/`Shift+Pos1/Ende`, im Run-Fenster `Shift+↑/↓` (ganze Zeilen ab dem
  gewählten Fehler). `Ctrl+C` kopiert dann nur die Markierung, das erste `Esc` hebt sie auf.
  Im Run-Fenster öffnet ein einfacher Klick einen Fehler erst beim Loslassen, Ziehen öffnet nichts.
- Fehlerstellen im Run-Fenster (Compiler, Sanitizer, Python, Node, Shell, SQL …) sind unterstrichen:
  `↑/↓` wählt eine, `Enter`, `F4` oder ein Klick öffnet sie.
- Läuft ein Programm im Run-Fenster, bekommt es alle Tasten außer `Esc`, den Fenstertasten (`Alt+1` bis
  `Alt+6`, `Alt+F12`) und Run/Stop. Zurückblättern: Mausrad oder `Shift+PgUp`/`Shift+PgDn` (in `less`,
  `vim` usw. bewegt das Mausrad den Text, `Shift+PgUp` bekommt das Programm).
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

### Bilder (PBM, PGM, PPM, XBM)

PBM/PGM/PPM (`P1` bis `P6`) und XBM zeigt myDE selbst als Blockgrafik, in jedem Terminal und in
`myde-gui` (ein Zeichen `▀` = zwei Pixel übereinander; schwarz auf weiß wie auf Papier):

- Im Notizbereich erscheint eine solche Notiz als Bild unter der Infozeile (Größe, Maßstab).
  Bei XBM und der Textform `P1` bis `P3` zeigt `F4` statt des Bildes den Quelltext (wie jede
  Notiz schreibgeschützt; Ctrl+Shift+A „Bildvorschau“ zeigt das Bild daneben).
- Ctrl+Shift+A „Bildvorschau“ zeigt das Bild der aktiven Datei – im Projektbaum (`Alt+1`) der gewählten –
  rechts neben dem Code; die Tasten bleiben im Editor. Eine `.pbm`/`.pgm`/`.ppm` wird von der Platte
  gelesen und neu gezeigt, sobald sie sich ändert: Fenster offen lassen, `Shift+F10` – das Programm
  schreibt `test.pbm` neu, das Bild folgt. Gibt es die Datei noch nicht, wartet das Fenster auf sie.
  In einer `.c`-, `.h`- oder `.xbm`-Datei im Editor zeigt es das erste XBM-Array
  (`#define name_width`, `name_height`, `name_bits[] = { … }`) aus dem Text im Editor, auch
  ungespeichert, und folgt beim Tippen. Hat eine C-Datei kein eigenes XBM-Array, aber
  `#include "bild.xbm"`, zeigt es diese Datei (nur das erste `#include "….xbm"`, nur ein Name ohne
  Ordner im Ordner der C-Datei, nur wenn es sie gibt und sie auch hinter einem symbolischen Link
  in diesem Ordner liegt; die Statuszeile sagt „#include in …“). Gezählt wird die Zeile, wie sie
  dasteht: auch eine `#include`-Zeile mitten in einem `/* … */`-Kommentar oder unter `#if 0`
  (eine Zeile, die mit `//` beginnt, nicht).
  Schreibt ein Programm (`Shift+F10`) in seinem Arbeitsordner eine `.pbm`/`.pgm`/`.ppm`, nennt das
  Run-Fenster nach dem Ende „bild.pbm geschrieben – Bildvorschau: Ctrl+Shift+A „Bildvorschau““
  (aus mit `[media] preview = false`). Ebenso eine im Editor offene Textform `P1` bis `P3`; die
  Binärformate `P4` bis `P6` und Tabs in der Hex-Ansicht zeigen die Datei auf der Platte. Ein
  Mausklick auf das Fenster bleibt dort (schließt es nicht); steht die Einfügemarke unter dem Fenster,
  zeigt das Terminal dort keinen Cursor – `Esc` schließt das Fenster.
- Kleine Bilder werden vergrößert („vergrößert 4:1“), große verkleinert („verkleinert 1:2“; dünne
  schwarze Linien bleiben sichtbar). Fehlen Daten, zeigt es den vorhandenen Teil und „Datei
  unvollständig (… von … Pixeln)“; ein überzähliges Byte, ein Wert, der keine Zahl ist, oder eine
  Höhe wie `(printf ("…"), 12)` werden genannt.
- `Esc` (wenn im Editor sonst nichts zu schließen ist) oder dieselbe Aktion noch einmal schließt das
  Fenster. Abschalten und Grenzen: `[media]` in `config.toml` (siehe „Bilder (Blockgrafik)“ unter
  „Nachträglich anpassen“).

## Wichtige Tasten

| Taste | Funktion |
|---|---|
| Ctrl+Space | Completion (C: `p.` auf einem Zeiger wird beim Übernehmen zu `p->`) |
| Ctrl+P | Parameter-Info (folgt dem Caret von Argument zu Argument) |
| Ctrl+Q | Doku (`Ctrl+C` im Fenster kopiert sie): auf einer Zahl, einem Zeichen, einer IP-Adresse oder einer Markierung erst Bits und Bytes, sonst Hover des Sprachservers und Handbuchseite (`man`, Abschnitt je Sprache) – siehe [Zahlen, Bytes und Handbuch](#zahlen-bytes-und-handbuch-ctrlq) |
| Ctrl+F1 | ganze Fehlermeldung am Caret (`Ctrl+C` kopiert sie) |
| Ctrl+B / Ctrl+Klick | zur Definition |
| Ctrl+Shift+B | zur Typdeklaration (des Typs der Variablen am Caret; braucht den Sprachserver) |
| Alt+F7 | Verwendungen |
| Shift+F6 | Umbenennen (C: auch Makros und geschlossene Dateien des Projekts) |
| Alt+Enter | Schnellkorrektur |
| Ctrl+Alt+V | Variable extrahieren (Ausdruck markieren, dann Namen tippen) |
| Ctrl+Alt+M | Funktion extrahieren (Zeilen markieren, dann Namen tippen) |
| Ctrl+Alt+H | Aufrufhierarchie (→ auf, ← zu, nochmals: aufgerufene Funktionen, in C erst ab clangd 20; Debian 13 hat 19) |
| Ctrl+Shift+P | Typ anzeigen |
| Ctrl+Alt+O | unbenutzte Includes entfernen |
| Ctrl+Shift+F7 | Verwendungen markiert lassen (`Esc`: weg) |
| Ctrl+F6 | Signatur ändern (Alt+↑↓ verschieben, Alt+Einfg neu, Alt+Entf weg) |
| Alt+Entf | Sicher löschen (mit Verwendungen: erst Liste, nochmals – auch in der Liste: trotzdem) |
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
| Ctrl+Alt+S | Einstellungen (landen in `config.toml`, wirken sofort; Sprachserver und Funktionen nach Neustart) |
| Ctrl+D im Projektbaum | Datei mit einer anderen vergleichen (im Editor: Ctrl+Shift+A „Compare Two Files“, „Compare Clipboard With Selection“); ab 120 Spalten nebeneinander |
| Ctrl+Shift+A „TODO“ | alle `TODO`/`FIXME`-Kommentare des Projekts, Tippen filtert, Enter springt |
| Ctrl+Shift+A „Bildvorschau“ | PBM/PGM/PPM-Bild (oder XBM-Array im Quelltext) rechts als Blockgrafik, folgt der Datei bzw. dem Text; `Esc` schließt (siehe „Bilder (PBM, PGM, PPM, XBM)“) |
| Ctrl+Alt+S › Editor › Klausurende | Restzeit neben der Uhr unten rechts (`11:30` → „noch 1:25“, rot unter 15 min) |
| Shift+F1 | Glossar: Befehle und Syntax von Bash, Netz, Krypto, SQL, C, Hardware, Make, gdb suchen (siehe „Glossar“) |
| Ctrl+Alt+Shift+Einfg | neue Scratch-Datei zum Ausprobieren (`Shift+F10` startet sie); Liste: Ctrl+Shift+A „Show Scratch Files“ |
| Ctrl+F / Ctrl+R | Suchen / Ersetzen; `Alt+C` Groß/Klein, `Alt+W` ganze Wörter, `Alt+X` Regex (im Ersatz dann `$1` Gruppe, `\n` Zeilenumbruch, `\t` Tab, `\\` und `\$` die Zeichen selbst) |
| Ctrl+Shift+F / Ctrl+Shift+R | in Dateien suchen / ersetzen (geschlossene Dateien über 1 MB bleiben außen vor, die Fußzeile nennt ihre Zahl) |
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
| Ctrl+Shift+A „Hex-Ansicht“ | Datei als Hex-Dump wie `hexdump -C` (so wie gespeichert, schreibgeschützt), nochmals: zurück; siehe „Hex-Ansicht“ |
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

Mit mehreren Schreibmarken bekommt jede den eingefügten Text (oder je eine Zeile davon, wenn es
gleich viele sind), ebenso bei Completion und `Alt+/`; mehr als 10 MB auf einmal lehnt myDE ab
(„Zu viel Text zum Einfügen (über 10 MB)“, wie Vims `1000p`).

GNOME Terminal nimmt einige Tasten selbst – siehe [GNOME Terminal einrichten](#gnome-terminal-einrichten).

## Hex-Ansicht

Eine Binärdatei (ein Null-Byte in den ersten 8 KB: JPEG, `a.out`, mit `fwrite` geschriebene Zahlen;
außerdem jede Datei mit der Endung `.pbm`/`.pgm`/`.ppm`/`.pnm`, die mit `P4`/`P5`/`P6` beginnt, auch ein
abgeschnittenes Bild; eine `.txt`, `.md`, `.c` … mit „P4 2024 Projektplan“ bleibt Text) öffnet als Hex-Dump im
Format von `hexdump -C`; der Tab heißt dann z. B. `test.pbm [hex]`, die Statusleiste sagt
„Hex-Ansicht (schreibgeschützt)“:

```
00000000  50 34 0a 31 34 20 31 34  0a 00 00 3f f0 40 08 80  |P4.14 14...?.@..|
00000010  ff d9                                             |..|
00000012
```

Links der Offset (hex), dann 16 Bytes in zwei Achtergruppen, rechts die Zeichen (`.` für alles
außer ASCII 32–126); die letzte Zeile ist die Länge. Anders als `hexdump -C` fasst myDE gleiche Zeilen
nicht zu `*` zusammen (wie `hexdump -Cv`): jedes Byte steht an seinem Platz.

Ctrl+Shift+A „Hex-Ansicht“ schaltet jeden Tab um – auch eine Textdatei (`ü` sind die Bytes `c3 bc`,
ein Windows-Zeilenende `0d 0a`). Gezeigt wird immer die Datei auf der Platte; Ungespeichertes
speichert myDE vorher (wie Autosave es gleich täte). Nochmals Ctrl+Shift+A „Hex-Ansicht“: zurück in den
Editor mit Caret und Undo; eine Binärdatei zeigt dann den alten unlesbaren Text.

- Lesen, Markieren, `Ctrl+C`, Blättern und Suchen gehen wie überall. `Ctrl+F` mit Bytes
  (`ff d9`, mindestens zwei, durch Leerzeichen getrennt) findet sie auch über die Lücke zwischen
  den Achtergruppen und über Zeilenenden; anderes (`ffd9`, ein Wort, ein Regex) sucht im Text des
  Dumps, also auch in der Zeichenspalte rechts.
- `Ctrl+G` nimmt neben einer Zeile auch einen Offset: `0x1f0`.
- Schreibgeschützt: nichts aus dem Dump landet je in der Datei, im Journal, in der Local History
  oder beim Sprachserver; Formatieren, Lesezeichen, Haltepunkte und die Sprachserver-Aktionen
  sagen „Hex-Ansicht: nicht für den Dump“.
- Schreibt ein Programm die Datei neu, lädt die Ansicht ohne Rückfrage neu.
- Größere Dateien als 16 MiB zeigt sie nur bis dahin (die Statusleiste sagt „nur die ersten … von
  … Bytes“; `[editor] hex_view_max_mib`).
- Eine Zeile ist 78 Zeichen breit; ist das Fenster schmaler, schneidet der Editor rechts ab wie bei jeder
  langen Zeile (`Alt+Z` bricht um).
- Ohne Hex-Ansicht öffnen Binärdateien wie früher: `[editor] hex_view_binary = false`.

## Debugger (C und C++)

`Ctrl+F8` (oder ein Klick in den linken Rand) setzt einen Haltepunkt (rotes `●`). `Shift+F9` baut ohne
Optimierung (`-O0 -g`) und startet das Programm unter gdb. Ein- und Ausgabe des Programms laufen im
Debug-Fenster („Konsole“) – dort auch `scanf`-Eingaben tippen. Hält das Programm an, springt der Editor
zur Zeile (blau, `▶`); das Debug-Fenster zeigt Aufrufstapel und Variablen (`→`/Enter klappt structs und
Arrays auf, `←` zu). `Tab` wechselt zwischen Aufrufen, Variablen und Konsole. Mit der Maus: Klick wählt
Aufruf oder Variable, Klick auf `▸` oder Doppelklick klappt auf, das Mausrad blättert.

- `Alt+F8` wertet einen Ausdruck aus; structs, Arrays und `std::vector` erscheinen mit Inhalt (`{7, 8, 9}`).
- `Ctrl+C` kopiert den Aufrufstapel, die gewählte Variable (`zahl = 4`) oder die Konsole. Solange das
  Programm läuft, geht `Ctrl+C` an das Programm; dann kopiert `Ctrl+Shift+C` (ohne kitty `Alt+Shift+C`),
  und `Shift+PgUp`/`Shift+PgDn` blättern.
- „Haltepunkt ohne Wirkung“: In der Zeile (und danach) steht kein Programmcode, oder das Makefile baut
  ohne `-g`.
- Stürzt das Programm ab, hält es an der Stelle an und die Statuszeile nennt das Signal, z. B.
  `Signal 11 (Segmentation fault)`.
- Findet die Speicherprüfung (AddressSanitizer, `-fsanitize=address`) einen Fehler, hält das Programm
  ebenfalls an: Der Aufrufstapel zeigt die Zeile in `main`, die Statuszeile die Zusammenfassung, z. B.
  `Sanitizer-Fehler – AddressSanitizer: heap-buffer-overflow main.c:4 in main`, den ganzen Bericht die
  Konsole. Wer `ASAN_OPTIONS` selbst setzt (Umgebung, `[run] env` oder Run-Konfiguration), behält seine
  Einstellung.
- Hinter dem Ende von `main` gibt es keinen Quelltext mehr: `F8` läuft dann bis zum Programmende.

Braucht gdb ab Version 14 (Debian 13: 16; Debian 12 hat nur 13 – dann meldet `myde --check` das).
Ein anderes gdb oder eigene gdb-Optionen: `[debugger] command`, siehe
[Ausführen und Debuggen](#ausführen-und-debuggen).

## Zahlen, Bytes und Handbuch (Ctrl+Q)

`Ctrl+Q` auf einer Zahl – in C, Markdown, Shell, Text, mit und ohne clangd – zeigt eine Tabelle:
dezimal, hex, oktal, binär, die Deutung als unsigned und signed (Zweierkomplement) für 8, 16, 32
und 64 Bit und die Bytes in little- und big-endian samt ASCII. Mit clangd steht dessen Hover
darunter. Beispiele:

| Caret auf / markiert | zeigt u. a. |
|---|---|
| `1852403533` | `0x6E696F4D`, Bytes little-endian `4D 6F 69 6E` „Moin“ |
| `-1`, `255` | `0xFF`; als `int8_t` −1 |
| `0x2A`, `0b101010`, `052`, `'*'`, `42u`, `1'000'000` | jede C-Schreibweise, auch Zeichen wie `'\n'` |
| `42₁₆`, `17₈`, `0010 0000₂` (markiert) | Zahlen mit tiefgestellter Basis wie in den Aufgaben |
| `0.1f`, `1e-3`, `0x1p3` | float und double: Vorzeichen, Exponent (mit Bias), Mantisse, gespeicherter Wert `0.100000001490116119384765625` |
| `10.20.30.0/25` | Netzmaske, Netz, Broadcast, erster/letzter Host, Anzahl |
| `255.255.240.0` | `/20` (oder „keine gültige Netzmaske“) |
| `010.1.1.1`, `0.0.0.0` | Warnung: `ping` (inet_aton) liest `010` oktal = 8; `0.0.0.0` als Maske = `/0` |
| `477574656e204d6f7267656e` (auch `47 75 74 65`, `\x47\x75`) | die Bytes als Text „Guten Morgen“ |
| `28493, 28265, 33` (markiert) | die Werte eines Felds als Bytes und Text („Moin!“) |
| `cafe1234` (Caret) | Hex-Text, der mit einem Buchstaben beginnt: ab 8 Zeichen und mit mindestens einer Ziffer; `deadbeef` ist ein Wort – dafür markieren und „Wert untersuchen“ |
| `72 65 76 76` (markiert) | hex gelesen „revv“ und darunter dezimal gelesen „HALL“ (ASCII-Tabelle) |
| `'\xff'`, `'\377'`, `'\u00e4'` | Wert in C mit gcc (x86, `char` signed): −1; `'\u00e4'` wie `'ä'`: U+00E4 und Mehrzeichen-Konstante 50084 |
| anderer markierter Text | in Markdown- und Textdateien seine Bytes wie `xxd`; in Quelltext (C, Shell …) die Doku wie ohne Markierung – die Bytes dort mit „Wert untersuchen“ |
| `⎋`, `⍰` (Caret darauf oder dahinter) | ein Steuerzeichen in der Datei: „U+001B ESC (Escape)“, dezimal/hex/oktal, C-Schreibweise `'\e'`, `'\x1b'`, `'\033'`, `cat -v`-Form `^[` |

Steuerzeichen in der Datei (ein echtes ESC-Byte, BEL, DEL …) zeigt der Editor abgeblendet als `⎋`
(ESC) bzw. `⍰` (alle anderen), damit sie nicht wie ein `?` aussehen; Text, Cursor und Kopieren
bleiben unverändert (ein Zeichen, eine Spalte).

Ein markiertes Wort (z. B. mit `Ctrl+W` auf `printf`) zeigt weiter seine Doku. `Ctrl+Shift+A` →
„Wert untersuchen“ zeigt die Tabelle immer, auch wenn `Ctrl+Q` Zahlen nicht untersucht
(`[doc] inspect_numbers = false`, siehe [Doku und Handbuch](#doku-und-handbuch)).

In der Hex-Ansicht lesen `Ctrl+Q` und „Wert untersuchen“ die Bytes der Datei, nicht den Text der
Anzeige: das Paar (oder ASCII-Zeichen) unter dem Caret, den Offset (hex) in der ersten Spalte,
markierte Bytes auch über Offset- und ASCII-Spalte hinweg. Sprachserver und `man` fragt `Ctrl+Q`
dort nicht.

Handbuchseiten: In C/C++ sucht `Ctrl+Q` zuerst in Abschnitt 3 (Bibliothek), dann 2 (Systemaufrufe:
`open`, `read`, `fork`); in Shell-Skripten, Markdown, Text und allen anderen Dateien zuerst in 1 und
8 (`sed`, `ssh`, `tcpdump`, `iptables`), dann überall. Namen wie `iptables-save`, `mount.cifs` oder
`g++` gehen auch; Optionen (`-la`) und Pfade nie. Die Überschrift nennt den Abschnitt: `── man 8
iptables ──`. `Ctrl+Shift+A` → „Handbuch öffnen…“ fragt nach einer Seite (`iptables`, `8 iptables`,
`iptables(8)`) – auch ohne offene Datei; gibt es keine, steht dort die Liste von `man -k` („ähnliche
Seiten“). Fehlt eine Seite ganz: Pakete `manpages` und `manpages-dev` (Abschnitte 2 und 3) bzw. das
Paket des Programms.

## Glossar

`Shift+F1` (oder `Ctrl+Shift+A` → „Glossar“) sucht in rund 260 Einträgen zu Bash, SQL (SQLite und
PostgreSQL), C (auch Objekte mit Funktionszeigern und union, Stack, Ringpuffer, Listen, Bäume, Bit-Array, allgemeine Sortierfunktion, GTK 4/3, Seiteneffekte), Make und gdb – auch mit ungefährer Beschreibung: „zeilen zählen“ findet `wc -l`,
„speicher reservieren“ `malloc`, „linke tabelle alle“ `LEFT JOIN`. Für die Klausuren kommen dazu
**Netz** (`ip`, Netzmasken, Ports, `ssh -L/-R`, `tcpdump`, `iptables`, HTTP/SMTP von Hand, `lsof -i`, `ssh -X`/`DISPLAY`, XSS),
**Krypto** (RSA, Diffie-Hellman, Hash/Signatur, Salt, `sha256sum`, `openssl`, `gpg`, Cäsar/Substitution brechen, Stromchiffre mit wiederverwendetem IV, Gruppen, Web of Trust, Paketquellen) und **Hardware**
(Endianness, struct-Padding mit `-m32`/`-m64`, Zweierkomplement, IEEE 754, Portregister, AVR-Grundgerüst mit `_delay_ms`, Landau,
PBM/XBM, gcc-Warnungen, Zeiger in `int` unter `-m32`/`-m64`), in Bash auch ANSI-Escape-Sequenzen: „netzmaske“ findet die CIDR-Tabelle, „datei minus löschen“ `rm --`,
„port weiterleiten“ `ssh -L / -R`. Unten steht eine Vorschau, `Enter`
zeigt den ganzen Eintrag, `Ctrl+C` kopiert ihn (oder einen markierten Teil). Eigene Einträge:
`glossary.toml` im Einstellungsordner, Format wie in `crates/myde/glossary.toml`; gleiches `topic`
und `name` ersetzen einen eingebauten Eintrag, mit `disabled = true` statt `text` verschwindet er.

## Live Templates

Kürzel tippen, dann `Tab` (oder `Ctrl+J` für die Liste); `Tab` springt von Feld zu Feld (ist die
Vorschlagsliste offen, übernimmt das erste `Tab` den Vorschlag), gleiche Felder ändern sich gemeinsam,
`Esc` beendet. Welche Vorlagen es gibt, hängt von der Datei ab:

| Sprache | Kürzel |
|---|---|
| C | `main` `maina` `prog` `fn` · `fori` `forr` `while` `do` `if` `ife` `sw` · `pf` `sf` `fpf` `inc` `incl` `def` `guard` · `st` `en` `node` `forl` (Liste durchlaufen) · `mal` `fop` `fgl` (Zeile lesen) `gc` (Zeichen bis EOF) `args` · `pa` (Array ausgeben) `swap` `cmp` `qs` (qsort) · Bits: `bset` `bclr` `btog` `btst` `pbin` (binär ausgeben) `bitarr` (Bit-Array: `bit_array_init`, `_set`, `_flip`, `_get`, `_resize`, `_done`) `phex` (`print_hex` ohne `%x`, 8 Ziffern) · Bilder: `pbm` (PBM-Datei schreiben: `pbm_open`, `pbm_line`, `pbm_close`) `pxbm` (XBM-Array als Text ausgeben) `pbmx` (XBM in PBM-Datei umwandeln) · Datenstrukturen: `push` `pop` (Stack: `stack`, `stack_pointer`) `sins` (Stack: `show`, `insert`, `insert_sorted`) `fifo` (Ringpuffer: `fifo_write_pointer`, `fifo_read_pointer`) `list` (Liste: `node`, `output_list`, `insert_into_list`) `ldel` (`delete_from_list`) `ldelv` (`delete_by_content`, nach Wert) `lrev` (`reverse_list`) `dlist` (doppelt verkettet) `tins` (Binärbaum: `insert(&root, …)`) `tpr` (Baum sortiert ausgeben: `output`) `tern` (ternärer Baum) `darr` (dynamisches Array, `realloc`) `bsort` (Bubblesort) · Objekte: `obj` (union `t_object`, Methode `print`, `new_integer`) `objt` (mit Typfeld) `vmt` (Tabelle virtueller Methoden) · Funktionszeiger: `gsort` (`sort` mit `void **`, `compare_strings`, `compare_numbers`) `foreach` · Strings und Bibliotheken: `strins` (`insert_into_string`, `_sorted`) `tgraf` (Text-Grafik: `clear`, `put_point`, `display`) `date` (Datum: `date_set`, `date_next`) · Mikrocontroller: `avr` (Ports, `_delay_ms`) `isr` (Interrupt) · GTK: `gtk` (GTK 4: Zeichenfläche, `draw`, Timer) `gtkb` (Knopf) `gtk3` (GTK 3) |
| C++ | `main` (iostream) `cout` `cin` `fore` `vec` `cls` `uns`, dazu alle von C |
| Python | `main` `def` `cls` `fori` `for` `ife` `try` `with` `inp` `pf` (f-String) `lc` |
| Java | `main` `psvm` `sout` `souf` `fori` `fore` `if` `try` `sc` (Scanner) `cls` |
| Go | `main` `fn` `fori` `forr` (range) `err` `pl` `pf` `st` |
| Rust | `main` `fn` `fori` `for` `match` `st` `impl` `test` `pl` |
| JavaScript, TypeScript | `fn` `af` (Pfeilfunktion) `cl` `fori` `forof` `if` `try` `cls` |
| Shell | `sh` `if` `ife` `for` `fori` `while` `case` `fn` `args` |
| SQL | `sel` `selj` `selg` `ins` `upd` `del` `ct` `fk` `view` `tx` (BEGIN … COMMIT) `trig` (Trigger mit Protokolltabelle, SQLite) · PostgreSQL: `pg` `ctpg` `insr` `ups` `fnpg` (PL/pgSQL-Funktion) `proc` (Prozedur, z. B. `transfer`) `trigpg` (Trigger `log_change` mit Protokolltabelle) |
| Makefile | `make` (Gerüst für ein C-Programm) `rule` · allgemeine Makefiles, jede `.c`-Datei mit `main()` ein eigenes Programm (mehrere Aufgaben in einem Ordner): `genc` (C) `gengtk` (GTK 4, sonst 3) `gengtk3` `gengtk4` |
| Markdown | `code` `tbl` · Klausur: `kl` (Antwortdatei mit Name, Matrikelnummer, Aufgabe 1) `aufg` (weitere Aufgabe) |

Eigene Vorlagen in `templates.toml` im Einstellungsordner (Format und Beispiele: die eingebauten in
`crates/myde/templates.toml`); gleiches Kürzel und gleiche Sprache ersetzen eine eingebaute, und
`disabled = true` schaltet eine ab (ohne `lang` die von C; `lang = "cpp"` nur für C++). In myDE
gespeichert gilt die Datei sofort.

## Andere Sprachen (Alltags-Ausgabe)

Neben C kennt myDE C++, Rust, Python, Shell, Go, JavaScript/TypeScript, Java und SQL (Farben,
`Ctrl+/`, Einrückung, `Ctrl+F12`, `Shift+F10`); Markdown, TOML, JSON, YAML, Makefile und CMake nur
farbig (dazu `Ctrl+/`, außer in Markdown). JSON kennt keine Kommentare: in `.json` setzt `Ctrl+/` keine
`//`; `.jsonc`, `.json5`, `tsconfig*.json`, `jsconfig*.json` und `.vscode/*.json` bekommen sie.
Die Voreinstellung `klausur` enthält nur C.

**Shell:** `Shift+F10` startet das Skript mit der Shell aus der `#!`-Zeile (sonst bash). Fehler zeigt
myDE schon beim Tippen, ohne das Skript auszuführen: mit shellcheck samt Hinweisen (z. B. fehlende
Anführungszeichen), sonst die Syntaxfehler von `bash -n`. Live Templates: `sh` (Skriptkopf mit
`set -euo pipefail`), `if`, `ife`, `for`, `fori`, `while` (Datei zeilenweise), `case`, `fn`, `args`.

**SQL:** Schlüsselwörter in jeder Schreibweise (`select` wie `SELECT`), `--` und `/* */` als
Kommentar, `Ctrl+F12` listet Tabellen, Views, Funktionen. `Shift+F10` führt die Datei mit sqlite3 aus:
gegen `<name>.db` neben der Datei, sonst gegen die einzige Datenbank (`.db`, `.sqlite`, `.sqlite3`) im Ordner,
sonst in einer frischen Datenbank im Speicher – eine Übung mit `CREATE TABLE`, `INSERT` und `SELECT`
in einer Datei läuft also einfach so. **PostgreSQL:** eine Zeile `-- postgres: <datenbank>` oben in
der Datei (Template `pg`) oder `[sql] engine = "postgres"` (Ctrl+Alt+S › SQL) – dann läuft
`psql -X -v ON_ERROR_STOP=1 -P pager=off -d <datenbank> -f datei.sql` (stoppt beim ersten Fehler, ohne Pager).
Scheitert sqlite3 an PostgreSQL-Syntax (`CREATE FUNCTION`, `LANGUAGE plpgsql`, `\restrict` aus
`pg_dump` …), sagt das Run-Fenster, dass die Zeile `-- postgres: <datenbank>` fehlt (Wörter:
`[sql] postgres_words`). Die SERIAL-Falle erkennt es nicht: dort gibt es keinen Fehler, nur NULL-IDs.
Kein Server, unbekannter Benutzer oder fehlende Datenbank: das Run-Fenster nennt den Befehl, der
hilft (`createuser`, `createdb`, `systemctl start postgresql`). `-- sqlite: daten.db` wählt eine
SQLite-Datei. Live Templates: `sel`, `selj` (JOIN), `selg` (GROUP BY), `ins`, `upd`, `del`, `ct`
(CREATE TABLE), `fk`, `view`, `tx` (Transaktion), `trig` (Trigger mit Protokolltabelle, SQLite); PostgreSQL:
`pg`, `ctpg` (SERIAL), `insr` (RETURNING), `ups` (ON CONFLICT), `fnpg` (PL/pgSQL-Funktion), `proc`
(Prozedur, Aufruf mit `CALL`).
Das Glossar (`Shift+F1`) erklärt dazu Normalformen, Funktionen, Prozeduren und Trigger (PostgreSQL
und SQLite), Transaktionen, SQL-Injection, `pg_dump`, `GRANT`, materialisierte Sichten und Graphen
in Tabellen; die SERIAL-Falle in SQLite steht bei „Autoincrement / SERIAL“.

**Einrückung:** Enter rückt nach `{`, `[`, in Python und YAML nach `:`, in Shell-Skripten nach `then`,
`do`, `else` und `case … in` eine Stufe ein, außer in C und C++ auch nach `(`; ein Kommentar dahinter
stört nicht. Shell-Wörter wie `then`, `fi` oder `done` zählen nur dort, wo ein Befehl beginnt (am
Zeilenanfang, nach `;`, `&&`, `|` …); als Argument (`echo then`) sind sie gewöhnliche Wörter, ohne
Farbe und ohne Einrückung. Python: nach `"""` steht das Ende `"""` schon da.

**`.editorconfig`:** Hat das Projekt eine `.editorconfig` (vom Ordner der Datei aufwärts bis
`root = true`), gelten ihre `indent_style`, `indent_size` und `tab_width` des passenden Abschnitts
(`[*]`, `[*.py]`, `[*.{js,ts}]`, `[src/**.js]` …) für Tab, Enter und das Formatieren – vor
`[editor]` in der `config.toml`, wie in JetBrains-IDEs. `indent_size = tab` heißt Tabs (wie bei
prettier); Breiten über 16 zählen als 16. Vorrang hat die Datei selbst: Ist sie schon mit Tabs
eingerückt (die erste eingerückte Zeile zählt), bleibt myDE dort bei Tabs, ist sie mit Leerzeichen
eingerückt, bei Leerzeichen – gemischt bricht Python ab (`TabError`). myDE liest die `.editorconfig`
beim Öffnen und Neuladen einer Datei und wenn man eine `.editorconfig` in myDE speichert; außerhalb
geändert wirkt sie ab dem nächsten Öffnen. `insert_final_newline = true` hängt beim Speichern (auch
dem automatischen) einen Zeilenumbruch an, wenn die letzte Zeile keinen hat – auch im Editor: der
Cursor bleibt stehen, `Ctrl+Z` nimmt ihn mit der letzten Änderung zurück. Leere und schreibgeschützte
Dateien bleiben, wie sie sind; `false` entfernt keinen Zeilenumbruch. `max_line_length` ist die
Zeilenlänge beim Formatieren (s. u.). Diese beiden Schlüssel liest myDE bei jedem Speichern bzw.
Formatieren neu. Andere Schlüssel (`end_of_line`, `charset`, `trim_trailing_whitespace` …) liest
myDE nicht.

**Makefile und Go:** Einrückung immer mit Tabs, egal was `use_tabs` oder eine `.editorconfig` sagt
(gofmt setzt ohnehin Tabs; ihre Breite gilt) – make führt nur
Befehlszeilen aus, die mit einem Tab beginnen. Enter nach `ziel: abhängigkeiten` setzt den Tab
selbst; beginnt eine Befehlszeile doch mit Leerzeichen (eingefügt oder aus einem anderen Editor),
nennt myDE beim Speichern die Zeile.

Completion, Go-to, Usages, Rename und Fehleranzeige kommen vom Sprachserver der Sprache. clangd (C,
C++) startet von selbst; alle anderen erst, wenn sie in `config/config.toml` stehen, weil sie Code des
geöffneten Projekts ausführen können (z. B. rust-analyzer `build.rs`, typescript-language-server
`node_modules`):

    [lsp.rust]
    command = ["rust-analyzer"]

Vorgaben und Pakete: `rust-analyzer` (apt: rust-analyzer rust-src, oder `rustup component add
rust-analyzer rust-src` – ohne rust-src sieht er nichts in `println!` & Co., Umbenennen bliebe
unvollständig), `pylsp` (apt: python3-pylsp python3-pyflakes – ohne pyflakes keine Fehleranzeige),
`gopls` (apt: gopls), `typescript-language-server --stdio` (npm), `bash-language-server start` (npm), `jdtls`,
`sqls`. Mehrere Server laufen gleichzeitig; die Statuszeile zeigt den der aktiven Datei. „Server aus“
nennt den Eintrag, der ihn einschaltet; „fehlt“ heißt nicht installiert (bei rustup oft nur der
Platzhalter ohne Komponente); „gibt es nicht“ und „ist nicht ausführbar“ meinen den Pfad in `command`;
„abgestürzt“ nennt die letzte Fehlermeldung des Servers; nach fünf Abstürzen in Folge bleibt er aus, bis
`Ctrl+Shift+A` → „Sprachserver neu starten“ ihn für die Sprache der aktiven Datei wieder startet (auch
nach dem Nachinstallieren eines fehlenden Servers). rust-analyzer lädt auch einzelne `.rs`-Dateien
ohne `Cargo.toml` und Projekte in tieferen Unterordnern (er startet dafür einmal neu). Er prüft mit
`cargo check` beim Speichern: Compilerfehler erscheinen erst dann. Ohne Server bietet `Ctrl+Space` die
Wörter offener Dateien der Sprache und ihre Schlüsselwörter an, `Ctrl+B` findet Funktionen und Typen
der Sprache im Projekt; C++ prüft dann g++ wie gcc C. Nach `Shift+F6` darf
man sofort tippen: bis der Server antwortet, wartet das Getippte („warte auf den Sprachserver“, `Esc`
bricht ab) und landet dann in der Umbenennung. Steht der Name in einer Kurzform (Rust `P { x }`,
TypeScript `{ x }`), fragt ein Dialog nach dem neuen Namen, und der Server schreibt dort `x: neu`.
Ändert sich, während der Server rechnet, eine betroffene Datei (geöffnet und bearbeitet oder auf der
Platte geändert), bricht die Umbenennung ganz ab („Umbenennen abgebrochen: b.c wurde inzwischen
geändert – bitte erneut“); ebenso, wenn die Antwort des Servers fehlerhafte Änderungen enthält.

`Ctrl+Alt+L` formatiert C/C++ mit clang-format, sonst mit rustfmt, black, gofmt, prettier (ohne
Projekt-Konfiguration), shfmt oder sqlformat – ersetzbar mit `[format.<sprache>] command = [...]`.
Außerhalb von C/C++ immer die ganze Datei, auch bei einer Auswahl. rustfmt bekommt die `edition` aus
der `Cargo.toml` der Datei. shfmt und prettier rücken ein wie der Editor (Breite, Tabs oder
Leerzeichen, mit der `.editorconfig`, s. o.), außer das Projekt hat eine eigene Einstellung. shfmt
liest die `.editorconfig` selbst, wenn sie für die Datei die Einrückung oder einen shfmt-Schlüssel
festlegt – außer die Datei ist anders eingerückt, als sie sagt: dann bleibt es wie im Editor. Bei
`.prettierrc*` oder `prettier.config.*` bekommt prettier keine
Vorgabe und rückt mit seinen eigenen 2 Leerzeichen ein (diese Dateien liest es nicht, s. o.).
`max_line_length` der `.editorconfig` bekommen clang-format (`ColumnLimit`, sonst 120), prettier
(`--print-width`), black (`-l`) und rustfmt (`max_width`); `off` heißt die eigene Vorgabe des
Formatierers, Werte über 1000 zählen als 1000. Hat das Projekt eine eigene Einstellung, gilt diese:
`.clang-format`, `[format] style`, `.prettierrc*`, eine `pyproject.toml` mit `[tool.black]`,
`rustfmt.toml` oder `.rustfmt.toml`. shfmt und gofmt kennen keine Zeilenlänge; ein Befehl aus
`[format.<sprache>] command` bekommt nichts dazu. Im Editor selbst ändert sie nichts.

**Unterprojekte:** Liegen in einem Repository mehrere Projekte in Unterordnern, gehört jede Datei
zum nächsten Ordner über ihr mit `Makefile`, `CMakeLists.txt`, `compile_flags.txt`,
`compile_commands.json` oder `.myde/` (sonst zum Projekt selbst). Dort ruft `Shift+F10` `make` bzw.
CMake auf, dort landen `build/` und `.myde/run.toml`. Die Frage „compile_flags.txt anlegen?“ legt die
Datei neben die gestartete Datei – der Ordner wird damit zum eigenen Unterprojekt. Ohne clangd liest
die Fehleranzeige (`gcc -fsyntax-only`) dessen `compile_flags.txt` mit (nur `-I`, `-isystem`,
`-iquote`, `-D`, `-U`, `-std=`, `-W…`, `-pthread`, `-m32`, `-m64`, `-ansi`, `-pedantic`).

**Bibliotheken wie GTK** brauchen Flags von `pkg-config`, die der automatische Bau nicht kennt: ein
Makefile im Projektordner verwenden: in einer leeren Datei `Makefile` die Vorlage `gengtk` (`gengtk4`,
`gengtk3`) + `Tab` – jede `.c`-Datei mit `main()` wird ein eigenes Programm, `compile_flags.txt`
schreibt sie mit. Beispielprojekt: [`docs/beispiele/gtk/`](beispiele/gtk/) (Makefile
und `main.c`, apt: `make gcc pkg-config libgtk-4-dev`). Das Makefile schreibt auch
`compile_flags.txt`, damit clangd und die Fehleranzeige `<gtk/gtk.h>` finden. Ändert ein Bau
(`Shift+F10`, `Ctrl+F9`, auch ein fehlgeschlagener) `compile_flags.txt` oder `compile_commands.json`
im Projektordner, startet clangd neu und die offenen C-Dateien werden mit den neuen Flags geprüft;
ebenso beim Speichern von `compile_flags.txt` in myDE. Ein `make` im Terminal (`Alt+F12`) bemerkt
myDE nicht: dann einmal ein Zeichen tippen und löschen. Nach `make` startet
myDE das Programm, das wie die geöffnete Datei heißt (`main.c` → `main`), sonst das neueste.
Ein Programm, das myDEs automatischer Bau (oder „Ausführen wie in der Aufgabe“) geschrieben hat,
zählt dabei nicht, solange es unverändert ist: myDE merkt sich Pfad, Zeitstempel und Größe jedes
selbst gebauten Programms (pro Projekt im Zustandsordner, `~/.local/state/myde/autobuilds/`).
Schreibt make dieselbe Datei neu, ist es wieder das Programm von make. Nach CMake zählen in `build/`
nur Ziele von CMake (`build/CMakeFiles/<name>.dir`); Programme anderswo (z. B.
`CMAKE_RUNTIME_OUTPUT_DIRECTORY`) zählen weiter. Ist der Zustandsordner nicht beschreibbar, merkt
myDE sich nichts – dann kann ein altes `build/<name>` wie früher wieder zur Wahl stehen.

**Makefile, das die Datei nicht baut:** `make` läuft für eine C-/C++-Datei nur, wenn das Makefile
sie plausibel baut. myDE liest es dafür nur (es führt nichts daraus aus): Das Standardziel (das
erste Ziel, kein Muster wie `%.o`, nichts mit Punkt vorn wie `.PHONY`) muss für diesen Rechner
übersetzen – `gcc`, `cc`, `clang`, `$(CC)`, `make`, `cmake` im Befehl, auch über Vorbedingungen und
eingebaute Regeln wie `prog: prog.c` – oder `all` bzw. wie die Datei heißen. Hat die Datei ein
eigenes `main()`, muss das Makefile sie außerdem nennen (`aufgabe.c`, `aufgabe.o`, Ziel `aufgabe`,
`$(wildcard …)`; Listen wie `$(SRC:%.c=%.o)`, `$(patsubst …)`, `$(addprefix …)` rechnet myDE aus). Erreicht das Standardziel die Datei nicht, ein Ziel gleichen Namens baut sie aber
(nennt `aufgabe.c`/`aufgabe.o` oder `-o aufgabe`), startet `make aufgabe`. Ebenso bei einer
Musterregel, die ein Programm aus seiner Quelle baut (`%: %.c`, so in den Vorlagen `genc`/`gengtk`),
für eine Datei mit eigenem `main()` im Ordner des Makefiles: Andere Aufgaben im Ordner, die (noch)
nicht übersetzen, stören dann nicht. Gehört die Datei zu einem anderen Programm (`prog: main.o`),
bleibt es bei `make`. Kommt irgendwo in der
Kette ein Compiler für einen anderen Prozessor vor, gilt das ganze Makefile als fremd. Ein Makefile
ohne eigene Ziele, nur mit `include`, nimmt weiter make. Sonst – Standardziel wie `flash`, `upload`, `clean`, nur ein Compiler für
einen anderen Prozessor (`avr-gcc`, `arm-none-eabi-gcc`, `-mmcu=`) oder ein Makefile nur für andere
Programme – baut myDE automatisch wie ohne Makefile (mit `CMakeLists.txt` daneben: CMake), und die
erste Zeile im Run-Fenster sagt warum, z. B. „Makefile baut zaehler nicht (Standardziel
„flash“) – automatischer Bau“. Das gilt für `Shift+F10`, `Ctrl+F9` und `Shift+F9`; in der Datei
`Makefile` selbst startet `Shift+F10` immer `make`. Ebenso bei CMake: Hat die Datei ein eigenes
`main()` und nennt die `CMakeLists.txt` sie nirgends mit ihrem Pfad relativ zu sich (`zaehler.c`,
`./zaehler.c`, `${CMAKE_CURRENT_SOURCE_DIR}/zaehler.c`; eine Datei in `src/` als
`src/zaehler.c` – ein `sub/zaehler.c` ist eine andere Datei, ein Pfad mit einer anderen
Variablen wie `${SRC_DIR}/zaehler.c` zählt nicht) und holt keine
Dateien per `file(GLOB …)`/`aux_source_directory`, baut myDE sie automatisch („CMakeLists.txt baut
zaehler nicht – automatischer Bau“). Unterordner mit eigener `CMakeLists.txt`
(`add_subdirectory`) liest myDE nicht. Einstellbar mit `[build] makefile` (siehe
[Ausführen und Debuggen](#ausführen-und-debuggen)).

**Run-Konfigurationen** (`Alt+Shift+F10`): Argumente, Eingabedatei für stdin (`< eingabe.txt`),
Umgebung (`NAME=wert`) und Arbeitsordner je Hauptdatei, gespeichert in `.myde/run.toml` im
(Unter-)Projekt der aktiven Datei.
In der Liste startet `Enter` und merkt die Wahl für `Shift+F10`, `F4` bearbeitet, `Entf` löscht.
Argumente schreibt man wie in der Shell (`10 "zwei Wörter"`). `Shift+F9` (Debugger) nutzt sie auch.
Java: `CLASSPATH=…` gilt auch für Programme aus mehreren Dateien (myDE hängt es an seinen eigenen
Klassenpfad an, für `javac` wie für `java`).

**Compiler-Optionen eines Projekts** (`Alt+Shift+F10` → „Compiler-Optionen …“, oder Ctrl+Shift+A
„Compiler-Optionen“): zusätzliche Optionen (`-m32`, `-std=c99`, `-O0`, `-DN=10`), weggelassene
(`-O3`; `-fsanitize` nimmt jedes `-fsanitize=…`) und zusätzliche Linker-Optionen für den
automatischen Bau, den Debugger und die Fehleranzeige ohne clangd (clangd liest nur
`compile_flags.txt`: `-DN=10` dort ebenfalls eintragen). Das Formular zeigt den fertigen gcc-Befehl,
gespeichert wird in `.myde/build.toml` des (Unter-)Projekts; alle Felder leer löscht die Datei. Die
globalen Optionen bleiben unter Ctrl+Alt+S › Bauen. `-m32` braucht `sudo apt install gcc-multilib`
(fehlt es, sagt das Run-Fenster das). Mit Makefile/CMake gelten deren eigene Flags.

**Ausführen wie in der Aufgabe** (Ctrl+Shift+A „Ausführen wie in der Aufgabe“, ohne eigene Taste):
Klausurprogramme enthalten absichtlich undefiniertes Verhalten (Pufferüberlauf, `printf("%s", &s)`),
und die Aufgabe fragt nach der Ausgabe mit `gcc -Wall datei.c`. Der normale Bau (`Shift+F10`) bricht
dort mit AddressSanitizer ab. Diese Aktion baut dieselben Dateien nur mit `[build] plain_cflags`
(Vorgabe `-Wall`) plus den Optionen aus `cflags` und „Compiler-Optionen …“, die das Programm ändern
(`-m32`, `-m64`, `-std=…`, `--std=…`, `-ansi`, `-D…`, `-U…`, `-I…`, `-isystem …`,
`-fno-stack-protector`, `-no-pie`, `-fno-pie`, `-static`, `-z …`, `-Wl,-z,…`), den
Optimierungsstufen, die „Compiler-Optionen …“ ausdrücklich nennen (`-O`, `-O0` bis `-O3`, `-Os`,
`-Og`; für eine Aufgabe mit `gcc -Wall -O2 -m32` dort `-O2` und `-m32` eintragen), und den
Linker-Optionen (`-lm`), also ohne
`-fsanitize` und das `-O3` aus `cflags`, nach `build/.plain/<name>` (getrennt vom normalen Bau; der Ordner ist versteckt, damit er nicht mit
dem Programm einer Aufgabe `plain.c` zusammenstößt) und startet es im
Run-Fenster wie `Shift+F10`. Die erste Zeile sagt „Wie in der Aufgabe: ohne Sanitizer …“, darunter
steht der ganze gcc-Befehl. `Ctrl+F5` wiederholt diese Variante, `Ctrl+F2` hält an, `Shift+F10`
baut wieder normal. Meldet ein Sanitizer im normalen Bau etwas (AddressSanitizer, Speicherleck,
UBSan „runtime error“), steht nach dem Programmende die Zeile „Ohne Sanitizer wie in der Aufgabe:
Ctrl+Shift+A „Ausführen wie in der Aufgabe““ (nicht bei Makefile/CMake; abschalten mit
`[run] sanitizer_hint = false`). Mit Makefile/CMake baut sie wie `Shift+F10` (die Flags stehen im Makefile);
für andere Sprachen gibt es sie nicht.

`Shift+F10` startet je nach Datei:

| Datei | Befehl | apt |
|---|---|---|
| `.cpp` | `g++` wie der automatische C-Bau (folgt `"x.hpp"` zu `x.cpp`) | `g++` |
| `.rs` im Cargo-Projekt | `cargo build`, dann `cargo run`; mehrere Programme (`src/bin/`, `examples/`): das der Datei | `cargo` |
| einzelne `.rs` | `rustc --edition 2021` nach `build/` | `rustc` |
| `.py` | `python3 datei.py` | `python3` |
| `.sh` | Shell aus der `#!`-Zeile mit ihren Optionen (`#!/bin/bash -e`), sonst `bash` | – |
| `.go` | `go run .` (mit `go.mod`); ohne `go.mod` oder mit mehreren `main()` im Ordner: `go run datei.go` samt den Dateien ohne `main()`, die sie braucht | `golang-go` |
| `.js`, `.ts` | `node datei`; TypeScript vor Node 22.6 erst mit `tsc` nach `build/ts/` | `nodejs`, für `.ts` `node-typescript` |
| `.java` | `java Datei.java`; benutzt sie andere `.java` des Projekts: `javac` nach `build/java/`, dann `java` | `default-jdk` |

Baut ein Makefile/CMake mehrere Programme, fragt eine Liste, welches starten soll; endet der Bau,
während ein anderer Dialog offen ist, bleibt der Dialog und die Statuszeile nennt `Shift+F10` für die Liste.

`Ctrl+F9` baut nur; bei Dateien ohne Bauschritt (Python, Shell, Go, JavaScript, SQL) sagt die Statuszeile das.
Einen anderen Befehl je Sprache und Umgebungsvariablen für alle Programme stellt `config.toml` ein, siehe
[Ausführen und Debuggen](#ausführen-und-debuggen).

Eigene Vorlagen je Sprache in `templates.toml` mit `lang`, z. B. `lang = "rust"` (ohne Angabe: C).

## Eigenes Fenster (myde-gui, Alltags-Ausgabe)

`myde-gui [DATEI…]` zeigt dieselbe Oberfläche in einem eigenen Fenster (X11 oder Wayland) – mit
allen Tasten ohne kitty: `Ctrl+Shift+…`, Doppel-Shift, AltGr-Zeichen. Dateien nimmt es wie `myde`: nach
`--` sind alles Dateien, ein fehlender Ordner (`gibtsnicht/`) ist ein Fehler. Bauen:

    cargo build --release -p myde-gui     # target/release/myde-gui (glibc), Alltags-Funktionen
    cargo build --release -p myde-gui --no-default-features --features myde/klausur   # Klausur-Funktionen

Schrift: `fc-match monospace`, sonst DejaVu/Noto/Liberation Mono; eigene mit
`MYDE_GUI_FONT=/pfad/schrift.ttf`, Größe `MYDE_GUI_SIZE=18` (Pixel bei 100 % Bildschirm-Skalierung; HiDPI vergrößert passend)
oder dauerhaft in `config.toml` unter `[gui]` (siehe „Farben und Schrift“). Fenster schließen = Beenden wie
`Ctrl+Shift+Q`. PNG-Bilder in Notizen zeigt nur kitty (PBM/PGM/PPM/XBM als Blockgrafik auch hier).

Das startende Terminal bleibt belegt, solange das Fenster offen ist; meist reicht das eingebaute
Terminal (`Alt+F12`). Wer es frei haben will, startet abgelöst: `setsid -f myde-gui datei.c`
(das Terminal darf danach auch zu). Startfehler (keine grafische Sitzung, Schrift) erscheinen dann
im Terminal nur ohne Umleitung; `>/dev/null 2>&1` verschluckt sie. Nicht `nohup`: myde-gui speichert
und beendet sich bei SIGHUP trotzdem, und nohup legt `nohup.out` im aktuellen Ordner an.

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
über das Git-Menü oder `Ctrl+Shift+A` („Annotate“, „Show Diff“). Schlägt ein Commit oder Push fehl, steht
der Grund in der Statuszeile; alles, was git und seine Hooks gemeldet haben, zeigt dann die letzte Zeile des
Git-Menüs („Ausgabe des letzten Fehlers“). Ein laufender Commit oder Push hält das Beenden einmal auf.

Ein Merge wird nach dem Auflösen der Konflikte wie jeder Commit mit Ctrl+K abgeschlossen. Braucht das
Programm `git`; Passwörter fragt myDE nicht ab – für Push einen SSH-Agenten oder Credential-Helper
einrichten, für signierte Commits das GPG-Passwort vorher einmal im Terminal eingeben (`echo | gpg -s`).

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
  `'<,'>`, `3,7`; leeres Muster = letzte Suche, `\r` im neuen Text = Zeilenumbruch). `:q` schließt den Tab.
  **`:q!` verwirft nichts** – myDE speichert immer.
  Warnt `:qa`, dass nicht gespeichert werden konnte, beendet erst ein gleich folgendes `:qa!` trotzdem.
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

## Nachträglich anpassen (ohne neues Programm)

Ist myDE einmal installiert, lässt sich fast alles über Dateien im Einstellungsordner ändern – ohne neu
zu bauen oder zu installieren. Der Ordner ist `MYDE_CONFIG_DIR`, sonst `config/` neben dem Programm,
sonst `~/.config/myde`; `myde --check` zeigt, welcher gilt, und meldet Fehler in allen Dateien darin.
`config/` neben dem Programm gilt nur, wenn niemand außer dir darin schreiben kann (siehe „Starten“).
Kaputte Dateien ändern nichts: myDE nimmt dann die eingebauten Werte und sagt, was nicht stimmt.

| Datei | Was |
|---|---|
| `config.toml` | Einstellungen (Vorlage mit allen Standardwerten: `dist/config.toml`); in myDE gespeichert gilt sie sofort, nur `[features]`, `[lsp]`, `[files]` und `[gui]` erst nach Neustart (die Statusleiste sagt es) |
| `keymap.xml` | Tasten, JetBrains-Format; ersetzt einzelne Belegungen, `<action id="…"/>` ohne Taste nimmt einer Aktion alle Tasten (auch myDEs eigene und die Ersatztasten ohne kitty); gilt nach Neustart, beim Speichern in myDE wird sie geprüft |
| `templates.toml` | Live Templates; gleiches Kürzel und gleiche Sprache ersetzen ein eingebautes, `disabled = true` schaltet es ab; in myDE gespeichert gilt sie sofort |
| `glossary.toml` | Glossar; gleiches `topic` und gleicher `name` ersetzen einen eingebauten Eintrag, `disabled = true` entfernt ihn |
| `notes/` | Notizen (gilt `notes/` neben dem Programm nicht, dann die im Einstellungsordner) |

Außerhalb des Einstellungsordners: `.myde/build.toml` (Compiler-Optionen) und `.myde/run.toml`
(Run-Konfigurationen) gelten je (Unter-)Projekt, eine `.editorconfig` im Projekt geht bei der Einrückung
vor. Sicherungen (Journal, Local History, Papierkorb) liegen in `MYDE_STATE_DIR`, sonst
`~/.local/state/myde`, sonst `state/` neben dem Programm.

### Ausführen und Debuggen

In `config.toml`:

```toml
[run]
env = { PYTHONUTF8 = "1", ASAN_OPTIONS = "detect_leaks=0" }

[run.python]
command = ["python3", "-X", "dev", "{file}"]

[debugger]
command = ["gdb", "-nx"]
```

**`[run] env`** setzt Umgebungsvariablen für jedes Programm, das `Shift+F10`/`Ctrl+F5` startet, für
das Programm unter dem Debugger (`Shift+F9`) und für die Bauschritte (gcc, make, cargo …). Sie kommen
zur geerbten Umgebung dazu; eine Run-Konfiguration (`Alt+Shift+F10`) mit derselben Variable gewinnt.
Setzt `env` die Variable `ASAN_OPTIONS`, gilt dieser Wert auch beim Debuggen statt der Vorgabe von
myDE (`detect_leaks=0:abort_on_error=1`, damit gdb bei Speicherfehlern anhält) – dann hält gdb nur
an, wenn der eigene Wert `abort_on_error=1` enthält. Die Bauschritte behalten englische Meldungen
(`LC_ALL`/`LC_MESSAGES` aus `env` gelten dort nicht), sonst fände myDE die Fehlerstellen nicht.
Namen wie in der Shell (`A_1`, nicht `1A`); Werte ohne Zeilenumbruch. Was nicht passt, meldet die
Statuszeile bzw. `myde --check` und es bleibt weg.

**`[run] sanitizer_hint`** (Vorgabe `true`): nach einer Sanitizer-Meldung (`SUMMARY: …Sanitizer`,
UBSan `datei.c:Z:S: runtime error`) im automatischen Bau einer C-/C++-Datei die Zeile „Ohne
Sanitizer wie in der Aufgabe: Ctrl+Shift+A „Ausführen wie in der Aufgabe““ im Run-Fenster; `false`
lässt sie weg.

**`[run.<sprache>] command`** ersetzt den automatischen Befehl von `Shift+F10` für eine Sprache
(`python`, `javascript`, `typescript`, `shellscript`, `go`, `rust`, `java`, `sql`, `c`, `cpp`). Er läuft
ohne Bauschritt im Ordner der Datei und ohne Shell: jedes Listenelement ist genau ein Argument,
`$VAR`, `*` und `>` bleiben, wie sie sind. Platzhalter in jedem Element:

| Platzhalter | Wert |
|---|---|
| `{file}` | die Datei mit ganzem Pfad |
| `{dir}` | ihr Ordner |
| `{stem}` | ihr Name ohne Endung (`aufgabe1.c` → `aufgabe1`) |
| `{root}` | das (Unter-)Projekt, in dem `build/` und `.myde/` liegen |

Andere geschweifte Klammern bleiben stehen (`{}`, `{print $1}`, auch Tippfehler wie `{fiel}` – dann
sieht man sie in der Befehlszeile des Run-Fensters). Wer eine Shell braucht, schreibt sie selbst hin:
`["bash", "-c", "python3 \"$0\" < eingabe.txt", "{file}"]`.

Was gewinnt, von oben nach unten:

1. eine Run-Konfiguration der Datei (`Alt+Shift+F10`) – mit ihr startet der automatische Befehl samt
   ihren Argumenten;
2. die Bauweise des Projekts: `Makefile` (wenn es die Datei baut, `[build] makefile`)/`CMakeLists.txt`
   bei C und C++, `Cargo.toml` bei Rust
   (`cargo run`), ein Kommentar `-- postgres: …`/`-- sqlite: …` in einer SQL-Datei;
3. `[run.<sprache>] command`;
4. der automatische Befehl (Tabelle oben).

`command = []` (oder gar kein Eintrag) heißt: automatisch. Bei C und C++ gilt der eigene Befehl nur für
eine Quelldatei mit `main()`; aus einer Hilfsdatei startet `Shift+F10` wie immer das letzte Programm.
`Ctrl+F9` (nur bauen) und `Shift+F9` (Debugger) bauen immer wie gewohnt – ein eigener Befehl liefe
nicht unter gdb. Run-Fenster, Fehlerstellen, `Ctrl+F5` und `Ctrl+F2` funktionieren wie sonst; fehlt das
Programm, sagt das Run-Fenster „… nicht gefunden“.

**`[build] makefile`** (auch Ctrl+Alt+S › Bauen): `"auto"` (Vorgabe) nimmt ein Makefile nur, wenn es
die Datei baut (siehe „Makefile, das die Datei nicht baut“ unter [Andere Sprachen](#andere-sprachen-alltags-ausgabe)),
`"always"` immer (wie bis myDE 0.3), `"never"` nie – dann bauen `Shift+F10`, `Ctrl+F9` und `Shift+F9`
jede C-/C++-Datei automatisch (eine `CMakeLists.txt` gilt weiter, dann für jede Datei; mit
`"always"` ebenso). Einen anderen Wert meldet die
Statuszeile bzw. `myde --check`, und `"auto"` gilt.

**`[build] plain_cflags`** (Vorgabe `["-Wall"]`, auch Ctrl+Alt+S › Bauen): die Compiler-Optionen von
„Ausführen wie in der Aufgabe“ statt `cflags`, z. B. `["-Wall", "-std=c99"]`; `[]` baut ganz ohne.

**`[build] plain_optimization`** (Vorgabe `true`, auch Ctrl+Alt+S › Bauen): „Ausführen wie in der
Aufgabe“ übernimmt `-O`, `-O0` bis `-O3`, `-Os` und `-Og` aus „Compiler-Optionen …“
(`.myde/build.toml`); `false` lässt jedes `-O…` weg.

**`[build] upload_tools`** (auch Ctrl+Alt+S › Bauen): Programme, die nur ein fertiges Programm auf
eine Platine laden. Ein Standardziel `all:` (oder wie die Datei), dessen Befehl eines davon aufruft,
baut nichts – `Shift+F10` baut die Datei dann automatisch („Makefile-Ziel „all“ lädt nur hoch
(avrdude) – automatischer Bau“). Vorgabe `["avrdude", "dfu-util", "st-flash", "openocd", "esptool",
"esptool.py", "picotool", "download.sh", "flash.sh", "upload.sh"]`; myDE vergleicht den Dateinamen
jedes Worts im Befehl, auch in einem Shell-Kommentar, und führt nichts davon aus.

**`[sql] postgres_words`** (Vorgabe `["CREATE FUNCTION", "CREATE PROCEDURE", "CREATE OR REPLACE",
"LANGUAGE plpgsql", "RETURNS trigger", "EXECUTE FUNCTION", "EXECUTE PROCEDURE", "SET statement_timeout",
"SET search_path", "\\"]`): Bricht sqlite3 eine `.sql`-Datei mit einem Syntaxfehler ab und steht
eines dieser Wörter in der Anweisung, die sqlite3 unter dem Fehler zeigt (ganze Wörter außerhalb
von Strings und Kommentaren, Groß/klein egal; `"\\"`: die Anweisung beginnt mit einem psql-Befehl wie `\restrict`), schreibt das Run-Fenster
„PostgreSQL-Syntax – für psql „-- postgres: <datenbank>“ in die ersten Zeilen schreiben“. Eigene
Wörter dazuschreiben (z. B. `"ILIKE"`), `[]` schaltet den Hinweis ab; ein Eintrag ohne Buchstaben
meldet `myde --check`.

**`[debugger] command`** ist das gdb für `Shift+F9` und `myde --check`, z. B. `["gdb-multiarch"]` oder
`["/opt/gdb/bin/gdb", "-ex", "set print pretty on"]`. myDE hängt seine Optionen (`-q -nx … -i dap`)
hinter die aus `command` an. `command = []` heißt `gdb`. Fehlt das Programm, nennt die Statuszeile es
(„gdb-multiarch fehlt – Debuggen braucht gdb ≥ 14“); auch das andere gdb muss ab Version 14 sein.

### Prüfung ohne Sprachserver

Ohne laufenden Sprachserver prüft myDE C mit `gcc -fsyntax-only`, C++ mit `g++` und Shell-Skripte mit
shellcheck (sonst `bash -n`) – siehe [C ohne clangd](#c-ohne-clangd). `[lint.<id>]` in `config.toml`
ersetzt diese Prüfung oder gibt einer anderen Sprache eine:

```toml
[lint.python]
command = ["python3", "-m", "pyflakes"]

[lint.c]
command = []          # eingebaute gcc-Prüfung aus
```

- Das Programm bekommt den ungespeicherten Text über **stdin** und läuft im Ordner der Datei.
  Platzhalter in jedem Argument: `{file}` (Pfad), `{dir}` (Ordner), `{root}` (Projekt), `{stem}`
  (Name ohne Endung).
- Gelesen wird stdout und stderr, Zeilen der Form `Name:Zeile:Spalte: error: Text` oder
  `Name:Zeile: Text` (wie gcc). Art: `error`, `warning`, `note`, `info`; ohne Art gilt die Zeile als
  Fehler. Spalten zählen ab 1; Zeilen, die mit einem Leerzeichen beginnen, zählen nicht.
- Geprüft wird nur, solange für die Datei kein Sprachserver läuft (wie die eingebaute Prüfung), in
  jeder Tipppause; nach 10 Sekunden wird das Programm beendet.
- Fehlt das Programm oder hängt es, sagt die Statusleiste das einmal; `myde --check` zeigt jedes
  `[lint.<id>]` mit seinem Programm.
- `command = []` schaltet die eingebaute Prüfung der Sprache ab. Sprachkennungen: `c`, `cpp`, `rust`,
  `python`, `shellscript`, `go`, `javascript`, `typescript`, `java`, `sql`.

### Dateitypen und Zwischenablage

Welche Sprache eine Datei hat (Farben, Kommentare, Ausführen, Sprachserver, Formatieren, Prüfen),
erkennt myDE an Name, Endung und `#!`-Zeile. `[files] associations` geht allem vor:

```toml
[files]
associations = { "*.inc" = "c", "Jenkinsfile" = "shellscript", "*.test.inc" = "cpp" }
```

- Links steht ein Dateiname oder ein Muster für den Namen (`*` beliebig viele Zeichen, `?` genau
  eines; ohne Ordner, Groß-/Kleinschreibung zählt), rechts die Sprachkennung.
- Ein genauer Name geht vor jedem Muster, ein längeres Muster vor einem kürzeren (`*.test.inc` vor
  `*.inc`).
- Unbekannte Sprachen und Muster mit `/` meldet myDE (Statusleiste, `myde --check`) und lässt sie weg.
- Gilt nach einem **Neustart** von myDE; in myDE gespeichert sagt die Statusleiste das.

Die Zwischenablage des Systems erreicht myDE über wl-copy, xclip oder xsel, sonst OSC 52. Eigene
Programme gehen vor:

```toml
[clipboard]
copy = ["xclip", "-selection", "clipboard"]          # liest den Text über stdin
paste = ["xclip", "-selection", "clipboard", "-o"]   # schreibt ihn auf stdout
```

Scheitert das eigene Programm (fehlt, Fehler, länger als eine halbe Sekunde), versucht myDE die
eingebauten wie bisher. Gilt sofort nach dem Speichern.

### Farben und Schrift

`[theme]` ersetzt einzelne Farben des eingebauten Darcula-Schemas; alle anderen bleiben:

    [theme]
    bg = "#1E1F22"
    keyword = "#CC7832"
    error = "red"

Eine Farbe ist `#rrggbb` oder kurz `#rgb` (Groß-/Kleinschreibung egal), einer der 16 Terminal-Namen
`black`, `red`, `green`, `yellow`, `blue`, `magenta`, `cyan`, `gray`, `darkgray`, `lightred`,
`lightgreen`, `lightyellow`, `lightblue`, `lightmagenta`, `lightcyan`, `white` oder `default` (die Farbe
des Terminals; in myde-gui die von `bg`/`fg`). Ein unbekannter Name oder eine ungültige Farbe ändert nichts
und steht in der Statuszeile und bei `myde --check`. In myDE gespeichert gilt `[theme]` sofort, auch in
myde-gui (dort färben `bg`/`fg` auch den Fensterrand und die Schreibmarke).

| Name | Farbe von |
|---|---|
| `bg`, `fg` | Editor: Hintergrund, Text |
| `gutter_fg`, `gutter_bg` | Zeilennummern-Leiste: Text, Hintergrund |
| `current_line` | Zeile der Schreibmarke |
| `selection` | Markierung |
| `secondary_caret` | weitere Schreibmarken (Mehrfach-Cursor) |
| `search_match`, `search_current` | Suchtreffer, aktueller Treffer |
| `usage_read`, `usage_write` | Vorkommen des Namens an der Schreibmarke: gelesen, geschrieben |
| `brace` | passende Klammer |
| `keyword`, `function`, `number`, `string`, `comment`, `preproc` | Syntax: Schlüsselwort (auch `int` usw.), Funktion, Zahl, Text, Kommentar, `#include`/`#define` |
| `todo` | Kommentare mit TODO/FIXME |
| `field`, `type_name`, `macro_name` | vom Sprachserver: Struct-Felder und Enum-Konstanten, eigene Typen, Makros |
| `tab_bg`, `tab_active_bg`, `tab_fg` | Tabs: Hintergrund, aktiver Tab, Text |
| `status_bg`, `status_fg` | Statuszeile |
| `error`, `warning` | Fehler, Warnungen (Unterstreichung, Problems) |
| `dialog_bg`, `dialog_border` | Dialoge und Popups: Hintergrund, Rahmen |
| `diff_insert`, `diff_delete` | Vergleich/Local History: hinzugefügt, entfernt |
| `exec_line` | Zeile, an der der Debugger steht |
| `accent` | myde-gui: Linie unter dem aktiven Tab, Eingabefelder |
| `vcs_added`, `vcs_modified`, `vcs_deleted`, `vcs_untracked`, `vcs_conflict` | Git: Zeichen am Rand und Dateinamen |

Die Ausgabe von Programmen (Run-Fenster, Terminal) behält ihre eigenen Farben.

`[gui]` gilt nur für myde-gui und wird beim Start gelesen:

    [gui]
    font = "fonts/JetBrainsMono-Regular.ttf"   # neben config.toml; auch /pfad/… oder ~/…
    size = 18                                  # Pixel bei 100 % Skalierung, 0: eingebaut (16)

`size` außerhalb von 6 bis 96 wird auf die Grenze gesetzt und gemeldet. Eine fehlende Schriftdatei steht
bei `myde --check`; ist die Datei keine lesbare Schrift, nimmt myde-gui die Standardschrift und sagt es in
der Statuszeile. `MYDE_GUI_FONT` und `MYDE_GUI_SIZE` gehen `[gui]` vor.

### Eigene Aktionen

Jeder Block `[tools.<name>]` in `config.toml` wird eine Aktion (wie „External Tools“ in JetBrains):
`Ctrl+Shift+A` findet sie als „Tool: <name>“, `key` gibt ihr eine Taste, und in `keymap.xml` heißt sie
`myDE.Tool.<name>`. Gespeichert in myDE gilt eine Änderung sofort, auch die Taste.

```toml
# Markierte Zeilen sortieren (ohne Markierung: die ganze Datei); Ctrl+Z nimmt es zurück.
[tools.sortieren]
command = ["sort"]
input = "selection"
output = "replace"
key = "control alt K"

# Datum an der Schreibmarke einfügen.
[tools.datum]
command = ["date", "+%d.%m.%Y"]
output = "insert"
save = false

# Die Datei ohne Sanitizer bauen und unter valgrind starten, im Run-Fenster (Ctrl+F2 stoppt,
# Ctrl+F5 wiederholt; valgrind verträgt kein -fsanitize, mit dem Shift+F10 baut).
[tools.valgrind]
command = ["sh", "-c", "mkdir -p build && gcc -g -O0 -o build/valgrind \"$1\" -lm && valgrind --leak-check=full ./build/valgrind", "sh", "{file}"]
key = "control alt G"
```

| Schlüssel | Bedeutung (Standard) |
|---|---|
| `command` | Programm und Argumente, **ohne Shell**: Pipes, `>` und `*` nur mit `["sh", "-c", "…"]` |
| `key` | Taste wie in `keymap.xml` (`"control alt W"`, `"shift F12"`); leer: nur `Ctrl+Shift+A` |
| `input` | was das Programm auf stdin bekommt: `none` (nichts), `selection` (Markierung, ohne: ganze Datei), `file` (ganze Datei, wie im Editor) |
| `output` | `run` (Run-Fenster, Standard), `replace` (ersetzt Markierung, ohne: ganze Datei), `insert` (an der Schreibmarke), `message` (Statuszeile; mehrere Zeilen in einem Fenster), `none` |
| `save` | vorher alle Dateien speichern (`true`) |
| `timeout` | Sekunden, nach denen ein Tool außerhalb des Run-Fensters gestoppt wird (`10`, höchstens 3600) |

Platzhalter in den Argumenten: `{file}` (Pfad der aktiven Datei), `{dir}` (ihr Ordner), `{root}`
(Projektordner), `{stem}` (Dateiname ohne Endung), `{line}` und `{column}` (Schreibmarke, ab 1),
`{selection}` (markierter Text), `{word}` (Wort an der Schreibmarke). Jeder wird zu genau einem
Argument, auch mit Leerzeichen; andere `{…}` bleiben stehen. Das Programm läuft im Projektordner.

- myDE wartet nie auf ein Tool: es läuft im Hintergrund, die Statuszeile zeigt „läuft …“; ein zweites
  startet erst, wenn das erste fertig ist. Mehr als 10 MB Ausgabe oder `timeout` überschritten:
  gestoppt, nichts geändert.
- `replace`/`insert` ändern die Datei, in der das Tool gestartet wurde – als **ein** Rückgängig-Schritt,
  auch wenn inzwischen ein anderer Tab vorne ist. Wurde die Datei inzwischen bearbeitet oder
  geschlossen, ändert myDE nichts und sagt es. In schreibgeschützten Dateien und Notizen starten sie
  gar nicht.
- Ein Zeilenumbruch am Ende der Ausgabe, den der ersetzte Text nicht hat, fällt weg (`date`, `sort`
  über eine Markierung ohne Zeilenende). Leere Ausgabe ersetzt nie Text. Ausgabe, die kein UTF-8 ist,
  wird wie eine Datei als ISO-8859-1 gelesen; Binärdaten werden abgelehnt.
- Endet das Programm mit einem Fehler (Code ≠ 0), bleibt der Text, wie er war; die Statuszeile zeigt
  die erste Zeile seiner Fehlerausgabe.
- Mehrere Schreibmarken: es zählt nur die Hauptmarke (Markierung, `{line}`, Einfügestelle).
- Tasten: Nennt `keymap.xml` die Aktion `myDE.Tool.<name>` (auch ohne Taste), gilt nur das, `key` wird
  ignoriert. Sonst gewinnt `key` gegen jede andere Belegung derselben Taste (wie die neueste Zuordnung
  in JetBrains) – `key = "control D"` nimmt also „Duplicate Line“ die Taste. Zwei Tools mit derselben
  Taste: das im Alphabet spätere.
- Fehler im Block (leeres `command`, unbekanntes `input`/`output`, eine Taste, die es nicht gibt,
  Name mit anderen Zeichen als Buchstaben, Ziffern, `_` und `-`): das Tool fehlt in `Ctrl+Shift+A`,
  die Statuszeile und `myde --check` nennen den Grund.
- `output = "run"` ohne Run-Fenster (Funktion `run` abgeschaltet oder nicht eingebaut): eine Meldung,
  dann `output = "message"` nehmen.

**Beispiel: Abgabe-Archiv für die Klausur.** Hochgeladen wird **eine** Archivdatei (tar.gz, tar.bz2,
tar.xz, zip oder 7z), ihre Prüfsumme gehört auf das Klausurblatt – welches Verfahren, steht dort
nicht, darum zeigt das Tool SHA-256 und MD5. Der Block speichert alle Dateien, packt den
Projektordner (`{root}`) nach `~/abgabe-<ordner>-<JJJJMMTT-HHMM>.tar.gz` und zeigt Archiv, Inhalt und
Prüfsummen in einem Fenster (`Ctrl+C` kopiert). Ins Archiv kommen Quelltexte, Antworten (`.md`,
`.txt`) und Skripte, nicht aber `build/`, `.myde/`, `.git/`, `*.o`, fertige Programme (ELF-Dateien
wie `a.out`) und frühere Abgaben. Ordnernamen mit Leerzeichen und Dateien wie `-r *` sind kein
Problem; ist der Projektordner das Home-Verzeichnis selbst, bricht es ab. Verknüpfungen (Symlinks)
kommen nur als Verweis mit – Dateien von außerhalb des Projekts hineinkopieren. Aufruf: `Ctrl+Shift+A` →
„Tool: abgabe“ (für eine Taste `key = "…"` ergänzen). Nach einer Änderung neu packen: die Prüfsumme
gilt nur für genau diese Datei.

```toml
[tools.abgabe]
command = ["bash", "-c", '''
set -eu
ordner=$(cd -- "$1" && pwd -P)
if [ "$ordner" = / ] || [ "$ordner" = "$(cd -- "$HOME" && pwd -P)" ]; then
  echo "Abbruch: $ordner ist kein Projektordner (Datei aus dem Projekt öffnen)"; exit 1
fi
name=$(basename -- "$ordner")
archiv="$HOME/abgabe-$name-$(date +%Y%m%d-%H%M).tar.gz"
liste=$(mktemp)
trap 'rm -f -- "$liste"' EXIT
cd -- "$ordner/.."
# ohne build/ .myde/ .git/, Objektdateien, fertige Programme (ELF) und alte Abgaben
find "./$name" -type d \( -name build -o -name .myde -o -name .git \) -prune -o \
  \( -type f -o -type l \) ! -name '*.o' ! -name 'abgabe-*.tar.gz' -print0 |
  while IFS= read -r -d '' f; do
    [ "$(head -c 4 -- "$f" 2>/dev/null | od -An -tx1 | tr -d ' \n')" = 7f454c46 ] || printf '%s\0' "$f"
  done >"$liste"
tar -czf "$archiv" --no-recursion --null --verbatim-files-from -T "$liste"
echo "Archiv: $archiv"
echo "Inhalt:"
tar -tzf "$archiv" | sed 's/^/  /'
[ -s "$liste" ] || echo "  (leer – keine Datei gefunden)"
echo
sha256sum -- "$archiv" | cut -d' ' -f1 | sed 's/^/sha256: /'
md5sum -- "$archiv" | cut -d' ' -f1 | sed 's/^/md5:    /'
''', "abgabe", "{root}"]
output = "message"
save = true
timeout = 60
```

### Doku und Handbuch

In `[doc]` der `config.toml`; ohne Eintrag gilt der Standard:

| Schalter | Standard | Was |
|---|---|---|
| `inspect_numbers` | `true` | `Ctrl+Q` auf einer Zahl, einem Zeichen, einer IP-Adresse oder Markierung zeigt Bits und Bytes (`false`: Hover und `man` wie früher; „Wert untersuchen“ bleibt) |
| `man_command` | `["man"]` | Programm und erste Argumente, dahinter `-P cat <Abschnitt> <Wort>` bzw. `-k <Wort>`; `[]` schaltet Handbuchseiten ab, z. B. `["man", "-L", "de"]` |
| `[doc.man_sections]` | c, cpp: `["3", "2"]`, sonst `["1", "8"]` | Abschnitte, die zuerst gesucht werden, je Sprache (Namen wie bei `[lsp.<id>]`, `plaintext` für Text, `default` = alle ohne eigenen Eintrag); danach sucht `man` überall; `[]` = keine Handbuchseite für diese Sprache |

Beispiel: `[doc.man_sections]` mit `shellscript = ["8", "1"]` und `c = ["3", "3p", "2"]`. Ein Abschnitt
ist ein kurzer Name aus Buchstaben und Ziffern (`1`, `8`, `3p`); andere Werte meldet die Statusleiste,
dann gilt für diese Sprache der Standard. Die Breite der Seite folgt dem Doku-Fenster (`MANWIDTH`).

### Interne Fehler einer Komponente

In `[robust]` der `config.toml`; ohne Eintrag gilt der Standard (siehe „Starten“):

| Schalter | Standard | Was |
|---|---|---|
| `isolate` | `true` | ein Teil mit internem Fehler startet neu und bleibt nach zu vielen Fehlern aus (`false`: nur die Meldung in der Statusleiste, wie früher; abgeschaltete Teile laufen dann sofort wieder) |
| `max_failures` | `3` | so viele Fehler eines Teils schalten ihn ab (1 bis 100) |
| `window_secs` | `60` | in so vielen Sekunden (1 bis 86400) |

Andere Werte meldet die Statusleiste; dann gilt der Standard.

### Bilder (Blockgrafik)

In `[media]` der `config.toml` (PBM/PGM/PPM/XBM, siehe „Bilder (PBM, PGM, PPM, XBM)“); ohne Eintrag gilt
der Standard:

| Schalter | Standard | Was |
|---|---|---|
| `preview` | `true` | `false`: keine Bildvorschau, PBM/XBM-Notizen wieder als Text wie früher |
| `max_mb` | `32` | größere Dateien werden nicht gezeigt (1 bis 1024) |
| `max_megapixels` | `16` | größere Bilder (Millionen Pixel) lehnt myDE ab, bevor es Speicher dafür nimmt (1 bis 64) |
| `refresh_ms` | `500` | so oft (Millisekunden) schaut das Bildvorschau-Fenster nach einer geänderten Datei (50 bis 60000) |

Andere Werte meldet die Statusleiste; dann gilt der Standard. Die Aktion `myDE.ImagePreview` hat keine
Taste; eine eigene in `keymap.xml`, z. B. `<action id="myDE.ImagePreview"><keyboard-shortcut
first-keystroke="control shift Y"/></action>`.

### Verhalten des Editors

Schalter in `[editor]` der `config.toml` (auch unter Ctrl+Alt+S › Editor); ohne Eintrag gilt, was in der
Spalte „Standard“ steht – genau wie bisher:

| Schalter | Standard | Was |
|---|---|---|
| `auto_pair_brackets` | `true` | zu `(` `[` `{` gleich die schließende Klammer; getippt wird über sie hinweg, Backspace in `()` löscht beide |
| `auto_pair_quotes` | `true` | dasselbe für `"` und `'` |
| `surround_selection` | `true` | Klammer oder Anführungszeichen über einer Auswahl umschließt sie |
| `smart_home` | `true` | Pos1 springt erst zum ersten Zeichen der Zeile, noch einmal an den Anfang (`false`: immer an den Anfang) |
| `completion_auto_popup` | `true` | Vorschlagsliste öffnet sich beim Tippen (`false`: nur mit `Ctrl+Leertaste`; eine offene Liste filtert weiter) |
| `highlight_usages` | `true` | Stellen des Namens am Cursor hinterlegen |
| `inlay_hints` | `true` | Parameternamen vor Argumenten (umschalten auch mit Ctrl+Shift+A) |
| `tab_width`, `indent_size`, `use_tabs` | `4`, `4`, `false` | Einrückung, wenn Datei und `.editorconfig` nichts vorgeben (1 bis 16; andere Werte meldet die Statusleiste und nimmt die nächste Grenze) |
| `autosave_idle_ms` | `2000` | Speichern nach so vielen ms ohne Tastendruck, 1 bis 60000 (andere Werte: Standard und Hinweis; abschalten geht nicht: das Speichern schützt die Klausur) |
| `clock`, `exam_end` | `true`, `""` | Uhr und Restzeit in der Statusleiste |
| `vim` | `false` | Vim-Modus beim Start |
| `hex_view_binary` | `true` | Binärdateien öffnen in der Hex-Ansicht (`false`: wie früher als unlesbarer Text, schreibgeschützt) |
| `hex_view_max_mib` | `16` | die Hex-Ansicht zeigt höchstens so viele MiB vom Anfang einer Datei, 1 bis 64 (andere Werte: Standard und Hinweis) |
| `control_chars` | `true` | Steuerzeichen im Text (ESC, BEL, DEL …) abgeblendet als `⎋` (ESC) bzw. `⍰` (`false`: als `?` wie früher, z. B. wenn die Schrift diese Zeichen nicht hat; `myde-gui` zeigt `?` von selbst, wenn seiner Schrift `⎋`/`⍰` fehlen) |

Tasten: jede Aktion lässt sich in `keymap.xml` neu belegen oder ohne Taste eintragen – z. B. nimmt
`<action id="SearchEverywhere"/>` auch das doppelte Shift und `Alt+Shift+S` weg. Die Namen der Aktionen
stehen in `docs/reference/jetbrains-keymaps/$default.xml` und für myDEs eigene in
`crates/myde-keymap/keymaps/myde.xml`.

Fest eingebaut (nicht einstellbar): die Einrückung nach Enter und das Ausrücken beim Tippen von `}`
(folgen der Einrückung oben), Backspace in Einrückung löscht eine Stufe, Soft Wrap startet aus
(`Alt+Z` je Tab), die aktuelle Zeile ist hinterlegt, Zeilennummern sind immer da, Leerzeichen werden nicht
sichtbar gemacht. Die Projektwurzel bestimmen `.git`,
`Makefile`, `CMakeLists.txt` und `compile_commands.json` (siehe „Starten“).
