# myDE installieren, bauen und veröffentlichen

Bedienung: [anleitung.md](anleitung.md). Hier geht es um Installieren, selbst Bauen, Nachbauen und
Releases.

## Fertige Programme (Releases)

Zu jeder Version gibt es auf der Release-Seite des Repositorys fertige Archive für Linux:

| Datei | für |
|---|---|
| `myde-<version>-linux-x86_64.tar.gz` / `.zip` | übliche PCs und Laptops (Intel/AMD) |
| `myde-<version>-linux-aarch64.tar.gz` / `.zip` | ARM-Rechner (Raspberry Pi 4/5 mit 64-Bit-System, ARM-Laptops) |
| `SHA256SUMS.txt` | Prüfsummen aller Archive |

`myde` darin ist statisch gebaut (musl) und läuft auf jedem Linux dieser Architektur. `myde-gui`
braucht ein Linux ab Debian 12 bzw. Ubuntu 22.04 (glibc ab 2.34). Windows und macOS werden nicht
unterstützt: myDE nutzt Linux-Schnittstellen (Pseudo-Terminals, Prozessgruppen, `prctl`).

    tar -xzf myde-<version>-linux-x86_64.tar.gz
    cd myde
    ./myde --check     # was auf diesem Rechner geht und welche Pakete fehlen
    ./install.sh       # nach ~/.local/bin, Einstellungen nach ~/.config/myde (kein sudo)

Ohne Installation geht es auch direkt aus dem Ordner (`./myde datei.c`, `./myde-kitty datei.c`).

## Für den eigenen Rechner aus dem Quellcode

Alltags-Ausgabe mit Git, Vim-Modus, allen Sprachen und `myde-gui`:

    git clone https://github.com/domx4q/myDE.git && cd myDE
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
Linux derselben Architektur, unabhängig von Ordner, Benutzer und System. So lässt sich prüfen, dass
`myde` genau aus diesem Quellcode stammt.

    scripts/repro.sh --docker   # nur Docker nötig (Image rust:1.85.1-bookworm), ~3 Minuten
    scripts/repro.sh            # mit rustup; installiert Rust 1.85.1, falls es fehlt

Beide geben die Prüfsumme aus; sie muss mit `PRUEFSUMME.txt` übereinstimmen. Gleich wird sie nur bei
gleicher Version, gleichen Funktionen (`MYDE_FEATURES`, Vorgabe `alltag`) und ohne eingebettete
Notizen (bzw. mit denselben Notizen über `MYDE_EMBED_NOTES`). `scripts/release.sh` baut das
Archiv-Programm genauso. Rust 1.85.1 ist dieselbe Version wie im Debian-13-Paket.
Für ARM: `MYDE_TARGET=aarch64-unknown-linux-musl scripts/repro.sh` auf einem ARM-Rechner.

## Klausur-PCs mit Debian-Rust

Wo nur das Rust der Distribution erlaubt ist (Debian 13: `rustc` 1.85.1 aus apt, kein rustup), baut
`scripts/system-build.sh` die Programme auf dem Rechner selbst – `myde` und `myde-gui` mit allen
Funktionen:

    sudo apt install rustc cargo build-essential git python3   # falls nicht schon da
    git clone --branch v1.0.0 https://github.com/domx4q/myDE.git && cd myDE   # Stand der Klausur-PCs
    scripts/system-build.sh            # target/system-pkg/myde/ und myde-system.tar.gz
    scripts/system-build.sh --no-gui   # nur myde
    sudo target/system-pkg/myde/install-system.sh   # nach /usr/local (anderes Ziel als Argument)

Bauen braucht einmal Internet (crates.io), die fertigen Programme nicht mehr. Den Ordner
`target/system-pkg/myde/` (oder das tar.gz) auf die anderen Rechner kopieren und dort
`sudo ./install-system.sh` ausführen: `myde`, `myde-gui`, `myde-kitty` landen in `/usr/local/bin`, die
kitty-Einstellung in `/usr/local/share/myde`, die Anleitung (`myDE-Anleitung.md`), Lizenzen, Prüfsummen
und Quellcode in `/usr/local/share/doc/myde`, dazu ein Startmenü-Eintrag. Einstellungen und Notizen bleiben je Benutzer
in `~/.config/myde`; Notizen für alle mit `MYDE_EMBED_NOTES=/pfad/notizen scripts/system-build.sh`
ins Programm einbauen – dann hat sie jeder, der das Programm startet. Weniger Funktionen:
`MYDE_FEATURES=klausur` (nur C, ohne Git und Vim) oder eine eigene Liste, siehe
[Funktionen ein- und ausschalten](anleitung.md#funktionen-ein--und-ausschalten).

Erneut ausführen ersetzt die Programme durch die neuen. Entfernen: `myde`, `myde-gui` und `myde-kitty` in
`/usr/local/bin`, die Ordner `/usr/local/share/myde` und `/usr/local/share/doc/myde` und
`/usr/local/share/applications/myde.desktop` löschen.

Anderer Ausgabeordner: `MYDE_PKG_OUT=/pfad scripts/system-build.sh` (ebenso `release.sh`). Andere Dateien
dort bleiben liegen; gibt es dort schon einen Ordner `myde` mit eigenen oder geänderten Dateien, bricht
das Skript vor dem Bauen ab.

Die Programme sind an das glibc des Bau-Rechners gebunden, laufen also auf Rechnern mit demselben
oder neuerem System (Debian 13). `PRUEFSUMME.txt` nennt Rust-Version und SHA-256: Derselbe Stand mit
demselben Rust-Paket gebaut ergibt auf jedem Debian 13 dieselben Dateien. Für `v1.0.0`, den Stand
der Klausur-PCs, mit `rustc 1.85.1` aus Debian 13:

    7b16531a66fbdae00244a86ae3c6adffd9a78a3392dc2f403646052151d6de23  myde
    333e87dae9443d62131bed7e85269feae9cde942a6ad7f70bf06ce38c8e971d2  myde-gui

Auf jedem Rechner prüfen: `sha256sum /usr/local/bin/myde /usr/local/bin/myde-gui`, und
`myde --version` zeigt `myde 1.0.0`.

### Einstellungen und Notizen für alle Benutzer

`install-system.sh` legt keine Einstellungen an; ohne weiteres nimmt jeder Benutzer sein
`~/.config/myde`. Sollen alle Benutzer dieselben Einstellungen und Notizen haben, kommt ein Ordner
`config/` neben das Programm, also `/usr/local/bin/config/` (bei anderem Ziel `PREFIX/bin/config/`).
Er gilt dann für jeden, der myDE startet, und geht vor `~/.config/myde`:

    config/config.toml       Einstellungen (Vorlage: dist/config.toml)
    config/keymap.xml        Tasten
    config/templates.toml    eigene Live Templates
    config/glossary.toml     eigene Glossar-Einträge
    config/notes/            Notizen (Markdown, C-Dateien, PDFs, Bilder)

Alle Dateien sind optional. myDE nimmt den Ordner nur, wenn kein anderer Benutzer darin etwas ändern
kann: root gehört er, weder er noch eine Datei darin ist für Gruppe oder andere beschreibbar, keine
Symlinks. Ein `cp -a` aus dem eigenen Home übernimmt oft die Rechte `664` (Debian-umask 002); dann
meldet `myde --check` „wird ignoriert“ und es gilt wieder `~/.config/myde`. Deshalb so kopieren
(als root; einen schon vorhandenen `/usr/local/bin/config` vorher entfernen, sonst landet die Kopie
darin):

    cp -r config /usr/local/bin/config
    chown -R root:root /usr/local/bin/config
    chmod -R u=rwX,go=rX /usr/local/bin/config
    myde --check      # als normaler Benutzer: „Einstellungen /usr/local/bin/config“, „Notizen … in /usr/local/bin/config/notes“

Ändern kann den Ordner dann nur root; Änderungen gelten beim nächsten Start von myDE, ein neues
Programm braucht es dafür nicht.

## Eine Version veröffentlichen

Releases baut die CI (`.github/workflows/release.yml`), sobald ein Tag `v*` gepusht wird, der auf
`master` liegt:

    git switch master && git pull
    # Cargo.toml: version = "0.2.0" unter [workspace.package], dann Cargo.lock auffrischen:
    cargo check --workspace && git commit -am "Version 0.2.0" && git push
    git tag -a v0.2.0 -m "Kurz, was neu ist"     # Text erscheint in der Release-Beschreibung
    git push origin v0.2.0

Die CI prüft, dass der Tag-Commit in `master` enthalten ist und dass die Version zu `Cargo.toml`
passt (`version` unter `[workspace.package]`, vorher anheben). Dann baut sie für x86_64 und aarch64
je ein Archiv mit `scripts/ci-release.sh` (in `rust:1.85.1-bookworm`, dieselbe Rust-Version wie
`repro.sh`), legt `SHA256SUMS.txt` dazu und erstellt das Release mit der Installationsanleitung aus
[`docs/release-text.md`](release-text.md) und der Tag-Nachricht. Tags mit Bindestrich
(`v0.2.0-rc1`) werden als Vorabversion markiert.

Lokal dasselbe ausprobieren (nur Docker nötig, ARM über qemu langsam):

    docker run --rm -v "$PWD:/src" -w /src rust:1.85.1-bookworm scripts/ci-release.sh v0.0.0-test

## Lizenzen und Herkunft

Die Fremdbausteine (crates.io) stehen unter MIT, Apache-2.0, Zlib, ISC, BSL-1.0 oder Unicode-3.0 –
keine Copyleft-Lizenz (GPL/LGPL/MPL). Eingebaut sind außerdem die Rust-Standardbibliothek
(MIT/Apache-2.0), musl (MIT) und die JetBrains-Tastenbelegungen aus IntelliJ IDEA Community
(Apache-2.0, unverändert; Herkunft in `docs/reference/jetbrains-keymaps/README.md`). Die vollständigen
Texte erzeugt `scripts/third-party.py` als `THIRD-PARTY-LICENSES.txt`.

Herkunft des eigenen Codes: Abgleich mit der Open-Source-Datenbank SCANOSS, Protokoll und Rohdaten in
`docs/oss-scan/` (`scripts/oss-scan.sh` wiederholt ihn).
