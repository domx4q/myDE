#!/bin/sh
# Installs myDE for the current user: programs to ~/.local/bin, settings to ~/.config/myde.
# Existing settings are never overwritten.
set -eu
here=$(dirname "$(readlink -f "$0")")
bin=$HOME/.local/bin
cfg=${XDG_CONFIG_HOME:-$HOME/.config}/myde
mkdir -p "$bin" "$cfg"
install -m 755 "$here/myde" "$here/myde-kitty" "$bin/"
echo "installiert: $bin/myde, $bin/myde-kitty"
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
                printf '%s\n' "übersprungen: $dest/$rel existiert schon"
            else
                cp -- "$f" "$dest/$rel"
                printf '%s\n' "angelegt: $dest/$rel"
            fi
        done' sh "$cfg/notes" {} +)
fi
case ":$PATH:" in
*":$bin:"*) ;;
*) echo "Hinweis: $bin ist nicht im PATH. In ~/.profile ergänzen: export PATH=\"\$HOME/.local/bin:\$PATH\"" ;;
esac
