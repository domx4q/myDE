#!/bin/sh
# Installs the programs of this folder (made by scripts/system-build.sh) for all users:
# myde, myde-gui and myde-kitty to PREFIX/bin, the kitty config to PREFIX/share/myde, licenses,
# checksums and source to PREFIX/share/doc/myde, a start menu entry for myde-gui.
#   sudo ./install-system.sh            PREFIX /usr/local
#   sudo ./install-system.sh /opt/myde
# Settings and notes stay per user (~/.config/myde); nothing there is touched.
set -eu
here=$(dirname "$(readlink -f "$0")")
prefix=${1:-/usr/local}
[ -f "$here/myde" ] || {
    echo "FEHLER: $here/myde fehlt – install-system.sh gehört in den Ordner von scripts/system-build.sh" >&2
    exit 1
}
umask 022
install -d "$prefix/bin" "$prefix/share/myde" "$prefix/share/doc/myde"
# install replaces the file instead of writing into it, so a running myde is no obstacle.
install -m 755 "$here/myde" "$here/myde-kitty" "$prefix/bin/"
echo "installiert: $prefix/bin/myde, $prefix/bin/myde-kitty"
install -m 644 "$here/kitty.conf" "$prefix/share/myde/kitty.conf"
for f in LICENSE README.md myDE-Anleitung.md PRUEFSUMME.txt THIRD-PARTY-LICENSES.txt THIRD-PARTY-LICENSES-gui.txt \
    myde-quellcode.tar.gz; do
    if [ -f "$here/$f" ]; then
        install -m 644 "$here/$f" "$prefix/share/doc/myde/$f"
    fi
done
echo "installiert: $prefix/share/myde/kitty.conf, $prefix/share/doc/myde/ (Lizenzen, Quellcode)"
if [ -f "$here/myde-gui" ]; then
    install -m 755 "$here/myde-gui" "$prefix/bin/"
    install -d "$prefix/share/applications"
    cat >"$prefix/share/applications/myde.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=myDE
Comment=IDE mit JetBrains-Tasten
Exec="$prefix/bin/myde-gui" %F
Terminal=false
Categories=Development;IDE;TextEditor;
MimeType=text/x-csrc;text/x-chdr;text/x-c++src;text/x-c++hdr;
EOF
    chmod 644 "$prefix/share/applications/myde.desktop"
    echo "installiert: $prefix/bin/myde-gui, $prefix/share/applications/myde.desktop (Startmenü)"
fi
echo "Prüfen: $prefix/bin/myde --check"
