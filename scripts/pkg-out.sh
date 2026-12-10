# Sourced by release.sh and system-build.sh, which both make the folder myde/ in their output folder.
# pkg_out DEFAULT ARCHIVE: prints the absolute output folder (MYDE_PKG_OUT, else DEFAULT). Fails when
# myde/ there is not simply what the script's last run left: MYDE_PKG_OUT may be the desktop, and the
# folder the user's own work or an unpacked archive with changed settings and notes.
pkg_out() {
    local out=${MYDE_PKG_OUT:-}
    if [ -z "$out" ]; then
        printf '%s\n' "$1"
        return
    fi
    case $out in
    /*) ;;
    *) out=$PWD/$out ;;
    esac
    # The archive is written last: whatever changed in myde/ after it did not come from the script.
    if [ -e "$out/myde" ] || [ -L "$out/myde" ]; then
        if [ ! -f "$out/myde/PRUEFSUMME.txt" ] || [ ! -f "$out/$2" ] ||
            [ -n "$(find "$out/myde" -cnewer "$out/$2" -print -quit)" ]; then
            {
                echo "FEHLER: $out/myde gibt es schon, mit eigenen oder geänderten Dateien – wird nicht überschrieben."
                echo "  Ordner umbenennen oder löschen, oder MYDE_PKG_OUT auf einen anderen Ordner setzen."
            } >&2
            return 1
        fi
    fi
    printf '%s\n' "$out"
}
