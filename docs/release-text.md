## Installieren

Archiv für den eigenen Rechner wählen: **x86_64** für übliche PCs und Laptops (Intel/AMD),
**aarch64** für ARM (Raspberry Pi 4/5 mit 64-Bit-System, ARM-Laptops). `uname -m` zeigt, welches.

    tar -xzf myde-{{VERSION}}-linux-x86_64.tar.gz
    cd myde
    ./myde --check     # was auf diesem Rechner geht und welche Pakete fehlen
    ./install.sh       # nach ~/.local/bin, Einstellungen nach ~/.config/myde (kein sudo)

Danach `myde datei.c` (im Terminal), `myde-kitty datei.c` (kitty-Fenster, alle Tasten) oder
`myde-gui datei.c` (eigenes Fenster). Ohne Installation geht es auch direkt im Ordner: `./myde datei.c`.
Entpackt ein grafischer Entpacker ohne Ausführungsrecht („Keine Berechtigung“):
`chmod +x myde myde-gui myde-kitty install.sh`.

Empfohlene Pakete (Debian/Ubuntu); `myde --check` nennt genau die fehlenden:

    sudo apt install gcc gcc-multilib gdb make cmake clangd clang-format man-db manpages-dev kitty poppler-utils xdg-utils xclip shellcheck shfmt sqlite3 sqlformat

- `myde` ist statisch gebaut und läuft auf jedem Linux der Architektur.
- `myde-gui` braucht ein Linux ab Debian 12 bzw. Ubuntu 22.04 (glibc ab 2.34).
- Die Anleitung liegt im Archiv als Notiz (`notes/myDE-Anleitung.md`, in myDE: `Alt+2`) und unter
  [docs/anleitung.md](https://github.com/domx4q/myDE/blob/{{VERSION}}/docs/anleitung.md).

## Prüfen

`SHA256SUMS.txt` enthält die Prüfsummen der Archive (`sha256sum -c SHA256SUMS.txt --ignore-missing`).
`myde` lässt sich aus dem Quellcode Byte für Byte nachbauen; die Prüfsumme steht im Archiv in
`PRUEFSUMME.txt` (Anleitung: [docs/bauen.md](https://github.com/domx4q/myDE/blob/{{VERSION}}/docs/bauen.md#nachbauen-und-prüfsumme)).
