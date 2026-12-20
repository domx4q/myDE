#!/bin/sh
# Installs myDE for the current user: programs to ~/.local/bin, settings to ~/.config/myde.
# Existing settings are never overwritten.
set -eu
here=$(dirname "$(readlink -f "$0")")
if [ ! -f "$here/myde" ]; then
    # Started as dist/install.sh in the source folder: build first.
    if [ -f "$here/../install.sh" ] && [ -f "$here/../Cargo.toml" ]; then
        exec sh "$here/../install.sh" "$@"
    fi
    echo "FEHLER: $here/myde fehlt – install.sh gehört in den entpackten Ordner myde/" >&2
    exit 1
fi
bin=$HOME/.local/bin
cfg=${XDG_CONFIG_HOME:-$HOME/.config}/myde
mkdir -p "$bin" "$cfg"
# install replaces the file instead of writing into it, so a running myde is no obstacle.
install -m 755 "$here/myde" "$here/myde-kitty" "$bin/"
echo "installiert: $bin/myde, $bin/myde-kitty"
if [ -f "$here/myde-gui" ]; then
    install -m 755 "$here/myde-gui" "$bin/"
    echo "installiert: $bin/myde-gui"
    # Start menu entry; absolute path because ~/.local/bin is often not in the desktop's PATH.
    apps=${XDG_DATA_HOME:-$HOME/.local/share}/applications
    mkdir -p "$apps"
    cat >"$apps/myde.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=myDE
Comment=IDE mit JetBrains-Tasten
Exec="$bin/myde-gui" %F
Terminal=false
Categories=Development;IDE;TextEditor;
MimeType=text/x-csrc;text/x-chdr;text/x-c++src;text/x-c++hdr;
EOF
    echo "installiert: $apps/myde.desktop (Startmenü)"
elif [ -e "$bin/myde-gui" ]; then
    # Without a note the start menu would keep launching the older window program.
    apps=${XDG_DATA_HOME:-$HOME/.local/share}/applications
    echo "Hinweis: $bin/myde-gui bleibt von einer früheren Installation (dieser Ordner enthält keins)."
    echo "  Entfernen: rm '$bin/myde-gui' '$apps/myde.desktop'"
fi
keep() {
    if [ -e "$2" ]; then
        echo "übersprungen: $2 existiert schon"
    else
        cp -- "$1" "$2"
        echo "angelegt: $2"
    fi
}
keep "$here/kitty.conf" "$cfg/kitty.conf"
for f in "$here"/config/*; do
    if [ -f "$f" ]; then
        keep "$f" "$cfg/${f##*/}"
    fi
done
# Notes: every file that is not there yet (folders are created). Names are passed as arguments,
# never as lines, so any file name works.
if [ -d "$here/notes" ]; then
    # .text/ (PDF text made by release.sh) is not installed: myDE reads PDFs with pdftotext here.
    mkdir -p "$cfg/notes"
    (cd "$here/notes" && find . -path ./.text -prune -o -type f -exec sh -c '
        set -e
        dest=$1
        shift
        for f; do
            rel=${f#./}
            case $rel in */*) mkdir -p -- "$dest/${rel%/*}" ;; esac
            if [ -e "$dest/$rel" ]; then
                printf "%s\n" "übersprungen: $dest/$rel existiert schon"
            else
                cp -- "$f" "$dest/$rel"
                printf "%s\n" "angelegt: $dest/$rel"
            fi
        done' sh "$cfg/notes" {} +)
fi
case ":$PATH:" in
*":$bin:"*) ;;
*)
    # dash does not set SHELL itself; unset under `set -u` it would end the script with an error.
    case ${SHELL:-} in
    */fish | fish) echo "Hinweis: $bin ist nicht im PATH. Einmal ausführen: fish_add_path ~/.local/bin" ;;
    *) echo "Hinweis: $bin ist nicht im PATH. In ~/.profile ergänzen: export PATH=\"\$HOME/.local/bin:\$PATH\"" ;;
    esac
    ;;
esac
