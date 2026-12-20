# myDE

Leichtgewichtige IDE fürs Terminal mit JetBrains-Bedienung (CLion/IntelliJ-Tasten), gebaut für C.
Ein Programm von ~5 MB ohne eigene Abhängigkeiten. Completion, Fehleranzeige und Navigation kommen
von clangd; fehlt clangd, springt gcc ein.

*English: a small terminal IDE for C (and more) with JetBrains key bindings, written in Rust.
It was built for programming exams on offline Debian PCs. The UI and docs are in German.*

![myDE (myde-gui): Projekt- und Notizbaum, C-Code mit Parameter-Hinweisen von clangd, eine Notiz in der Leseansicht und das Run-Fenster](docs/screenshot.png)

## Was es kann

- **JetBrains-Tasten**: Belegung aus IntelliJ (`$default.xml`), eigene `keymap.xml` möglich;
  Completion, Go to Definition, Find Usages, Umbenennen, Refactorings (Extrahieren, Signatur ändern …)
- **Bauen, Starten, Debuggen**: `Shift+F10` baut mit gcc/make/CMake und startet, `Shift+F9` startet
  gdb mit Haltepunkten, Variablen und Aufrufstapel
- **Klausurtauglich**: Notizen (Markdown, PDF, Bilder) direkt in der IDE, Glossar zu C, Bash, SQL,
  Make, gdb, Netz, Krypto und Hardware (Bits, Speicher, Mikrocontroller), Live Templates, Absturz-Journal und Local History, `myde --check` prüft den Rechner
- **Alltags-Ausgabe**: Git (Änderungen am Rand, Commit, Push, Annotate), Vim-Modus,
  weitere Sprachen (C++, Rust, Python, Shell, Go, JS/TS, Java, SQL) über deren Sprachserver
- **`myde-gui`**: dieselbe Oberfläche im eigenen Fenster (X11/Wayland), dort kommen alle Tasten an

Läuft unter Linux (x86_64 und aarch64). Windows und macOS werden nicht unterstützt.

## Installieren

**Fertig gebaut:** Archiv von der [Release-Seite](https://github.com/domx4q/myDE/releases) laden, dann

    tar -xzf myde-*-linux-x86_64.tar.gz && cd myde
    ./myde --check     # zeigt, was geht und welche Pakete fehlen
    ./install.sh       # nach ~/.local/bin, ohne sudo

**Aus dem Quellcode** (Rust ab 1.85 und ein C-Compiler):

    git clone https://github.com/domx4q/myDE.git && cd myDE
    ./install.sh

Empfohlene Pakete (Debian/Ubuntu) für C, Shell und SQL; was für die übrigen Sprachen fehlt, nennt
`myde --check` in einer Zeile:

    sudo apt install gcc gcc-multilib gdb make cmake clangd clang-format man-db manpages-dev kitty poppler-utils xdg-utils xclip shellcheck shfmt sqlite3 sqlformat

Weitere Wege (Klausur-PCs mit Debian-Rust, reproduzierbarer Bau, Prüfsummen): [docs/bauen.md](docs/bauen.md).

## Stand der Klausur-PCs: Version 1.0.0

Auf den Klausur-PCs ist **Version 1.0.0** installiert, Tag
[`v1.0.0`](https://github.com/domx4q/myDE/tree/v1.0.0)
([Release mit fertigen Archiven](https://github.com/domx4q/myDE/releases/tag/v1.0.0)). Dieser Stand
bleibt fest. `master` kann sich danach weiter ändern (neue Funktionen für den Alltag), die Klausur-PCs
bekommen diese Änderungen aber nicht. Wer zum Üben genau das Programm der Klausur-PCs haben will, nimmt
den Tag und nicht `master`:

    git clone --branch v1.0.0 https://github.com/domx4q/myDE.git myDE-1.0.0 && cd myDE-1.0.0
    ./install.sh             # oder das Archiv myde-v1.0.0-linux-x86_64.tar.gz vom Release

`myde --version` zeigt dann `myde 1.0.0`. In einem vorhandenen Klon wechselt
`git switch --detach v1.0.0` auf diesen Stand, `git switch master` wieder zurück. Mit demselben
Debian-Rust gebaut ergibt der Tag dieselben Dateien wie auf den Klausur-PCs; wie man das prüft,
steht in [docs/bauen.md](docs/bauen.md#klausur-pcs-mit-debian-rust).

## Starten

    myde datei.c          # im aktuellen Terminal
    myde-kitty datei.c    # eigenes kitty-Fenster, dort kommen alle Tasten an
    myde-gui datei.c      # eigenes Fenster ohne Terminal

Die ersten Tasten: `Shift Shift` sucht überall, `Ctrl+Shift+A` findet jede Aktion (auch nach Taste),
`Shift+F10` baut und startet, `Ctrl+Space` vervollständigt, `Alt+Enter` schlägt Korrekturen vor.
Einstellungen: `Ctrl+Alt+S`.

## Dokumentation

- [Anleitung](docs/anleitung.md): alle Tasten, Notizen, Debugger, Sprachen, Git, Vim-Modus,
  Terminals ohne kitty, Checkliste für den Klausurrechner
- [Installieren, Bauen, Releases](docs/bauen.md)
- [Funktionen und Programmgröße](docs/features.md)
- [Spezifikation](docs/spezifikation.md): Entwurf und Entscheidungen (im Code als „Spec x.y“ zitiert)
- [Mitmachen](CONTRIBUTING.md) · [Verhaltenskodex](CODE_OF_CONDUCT.md) · [Sicherheitslücken melden](SECURITY.md)

## Lizenz

GPL-3.0-or-later, siehe [LICENSE](LICENSE). Copyright (C) 2026 Dominik Fuchs.
Eingebaute Fremdbausteine stehen unter freizügigen Lizenzen (MIT, Apache-2.0 u. a.); die
Tastenbelegungen stammen unverändert aus IntelliJ IDEA Community (Apache-2.0). Details:
[docs/bauen.md](docs/bauen.md#lizenzen-und-herkunft).

myDE ist ein unabhängiges Projekt und steht in keiner Verbindung zu JetBrains s.r.o. JetBrains,
IntelliJ, CLion, PyCharm und RustRover sind Marken der JetBrains s.r.o.; sie werden hier nur genannt,
um die Bedienung zu beschreiben.
