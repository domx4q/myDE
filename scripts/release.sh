#!/usr/bin/env bash
# Builds the release archive (Spec 7.4, 7.5): myde.zip and myde.tar.gz with the same content.
# Notes from <settings>/notes go into myde/notes/, or with --embed-notes into the program.
# MYDE_BIN: use this binary instead of building; MYDE_PKG_OUT: output folder;
# MYDE_PKG_LIMIT: largest unpacked size in bytes (default 50 MB).
# MYDE_GUI_BIN: also pack this myde-gui (the release CI does; built with the same MYDE_FEATURES).
# MYDE_FEATURES: functions built in (Spec 11.1), default all (the preset "alltag");
# e.g. MYDE_FEATURES=klausur or MYDE_FEATURES="lsp run notes". "myde --features" shows the result.
set -euo pipefail
# Packed modes come from the umask: a group-writable config/ would be ignored on the exam PC.
umask 022
repo=$(cd "$(dirname "$0")/.." && pwd)
. "$repo/scripts/pkg-out.sh"
out=$(pkg_out "$repo/target/release-pkg" myde.tar.gz)
user_cfg=${XDG_CONFIG_HOME:-$HOME/.config}/myde
embed=0
for arg in "$@"; do
    case $arg in
    --embed-notes) embed=1 ;;
    *)
        echo "Aufruf: scripts/release.sh [--embed-notes]" >&2
        exit 2
        ;;
    esac
done
bin=${MYDE_BIN:-}
# Missing tools would otherwise show up as a wall of cargo errors after the notes are staged.
command -v zip >/dev/null 2>&1 || {
    echo "FEHLER: zip fehlt (apt: zip)" >&2
    exit 1
}
command -v python3 >/dev/null 2>&1 || {
    echo "FEHLER: python3 fehlt (für die Lizenzliste)" >&2
    exit 1
}
if [ -z "$bin" ] && ! command -v rustup >/dev/null 2>&1; then
    echo "FEHLER: rustup fehlt – das Archiv wird mit einer festen Rust-Version gebaut (scripts/repro.sh)" >&2
    echo "  (nur für den eigenen Rechner reicht ./install.sh im Hauptordner)" >&2
    echo "  (für alle Benutzer mit dem Rust des Systems, z. B. Debian 13: scripts/system-build.sh)" >&2
    exit 1
fi
if [ "$embed" = 1 ] && [ -n "$bin" ]; then
    echo "FEHLER: --embed-notes baut selbst; MYDE_BIN passt nicht dazu" >&2
    exit 2
fi
if [ "$embed" = 1 ] && [ ! -d "$user_cfg/notes" ]; then
    echo "FEHLER: kein Notizordner $user_cfg/notes" >&2
    exit 1
fi
# Notes are staged in a temporary copy: PDFs get prepared text in .text/ (Spec 7.6) without
# touching the user's notes folder.
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
if [ -d "$user_cfg/notes" ]; then
    cp -R "$user_cfg/notes/." "$stage/"
    # Text is always made fresh here; an old .text/ could belong to replaced PDFs.
    rm -rf "$stage/.text"
fi
pdfs=0
while IFS= read -r -d '' f; do
    pdfs=$((pdfs + 1))
    rel=${f#"$stage"/}
    if command -v pdftotext >/dev/null 2>&1; then
        mkdir -p "$stage/.text/$(dirname "$rel")"
        pdftotext -layout "$f" "$stage/.text/$rel.txt" 2>/dev/null || echo "Hinweis: kein Text aus $rel"
    fi
done < <(find "$stage" -name '.*' -prune -o -type f -iname '*.pdf' -print0)
if [ "$pdfs" -gt 0 ] && ! command -v pdftotext >/dev/null 2>&1; then
    echo "Hinweis: pdftotext fehlt – PDFs ohne vorbereiteten Text (apt: poppler-utils)"
fi
features=${MYDE_FEATURES:-alltag}
features=${features//,/ }
label=$features
embed_dir=
if [ "$embed" = 1 ]; then
    label="$features embedded-notes"
    embed_dir=$stage
fi
if [ -z "$bin" ]; then
    echo "Funktionen: $label"
    # Reproducible (scripts/repro.sh): anyone can rebuild this file from source and compare.
    bin=$(MYDE_FEATURES="$features" MYDE_EMBED_NOTES="$embed_dir" "$repo/scripts/repro.sh" | tail -1)
fi
pkg=$out/myde
# Only what this script made (pkg_out checked it): $out may be a folder with other files.
rm -rf "$pkg" "$out/myde.zip" "$out/myde.tar.gz"
mkdir -p "$pkg/config" "$pkg/notes"
install -m 755 "$bin" "$pkg/myde"
if [ -n "${MYDE_GUI_BIN:-}" ]; then
    install -m 755 "$MYDE_GUI_BIN" "$pkg/myde-gui"
fi
install -m 755 "$repo/dist/myde-kitty" "$pkg/myde-kitty"
install -m 755 "$repo/dist/install.sh" "$pkg/install.sh"
install -m 644 "$repo/dist/kitty/myde.conf" "$pkg/kitty.conf"
install -m 644 "$repo/README.md" "$pkg/README.md"
install -m 644 "$repo/LICENSE" "$pkg/LICENSE"
# GPL: the source travels with the program – the committed state, from which repro.sh rebuilds it.
if [ -n "$(git -C "$repo" status --porcelain --untracked-files=no 2>/dev/null)" ]; then
    echo "Hinweis: ungespeicherte Änderungen – das Quellcode-Archiv enthält den letzten Commit"
fi
git -C "$repo" archive --prefix=myde-quellcode/ -o "$pkg/myde-quellcode.tar.gz" HEAD
python3 -I "$repo/scripts/third-party.py" "$pkg/THIRD-PARTY-LICENSES.txt" --features "$features" \
    --target "${MYDE_TARGET:-x86_64-unknown-linux-musl}"
if [ -n "${MYDE_GUI_BIN:-}" ]; then
    gui_features=
    for f in $features; do gui_features="$gui_features myde/$f"; done
    python3 -I "$repo/scripts/third-party.py" "$pkg/THIRD-PARTY-LICENSES-gui.txt" -p myde-gui \
        --features "${gui_features# }" --target "$(rustc -vV | sed -n 's/^host: //p')"
fi
{
    echo "myde $(git -C "$repo" describe --always --dirty 2>/dev/null || echo "(kein git)"), Funktionen: $label"
    (cd "$pkg" && sha256sum myde ${MYDE_GUI_BIN:+myde-gui})
    echo "Nachbauen: scripts/repro.sh --docker (siehe docs/bauen.md, Abschnitt Nachbauen)"
} >"$pkg/PRUEFSUMME.txt"
for f in config.toml keymap.xml templates.toml; do
    if [ -f "$user_cfg/$f" ]; then
        install -m 644 "$user_cfg/$f" "$pkg/config/$f"
        echo "Einstellung übernommen: $user_cfg/$f"
    fi
done
if [ "$embed" = 0 ] && [ -d "$user_cfg/notes" ]; then
    cp -R "$stage/." "$pkg/notes/"
    echo "Notizen übernommen: $user_cfg/notes ($pdfs PDFs)"
fi
# The manual as a note: readable inside myDE (Alt+2, double Shift) where no browser is at hand.
[ -e "$pkg/notes/myDE-Anleitung.md" ] || install -m 644 "$repo/docs/anleitung.md" "$pkg/notes/myDE-Anleitung.md"
if [ ! -f "$pkg/config/config.toml" ]; then
    install -m 644 "$repo/dist/config.toml" "$pkg/config/config.toml"
fi
size=$(find "$pkg" -type f -printf '%s\n' | awk '{ s += $1 } END { print s + 0 }')
# A guard against accidents (a huge notes folder, a debug build), no longer the exam carry budget:
# the programs are installed for everyone. MYDE_PKG_LIMIT: other limit in bytes.
limit=${MYDE_PKG_LIMIT:-50000000}
echo "entpackt: $size Bytes (Grenze $limit)"
if [ "$size" -gt "$limit" ]; then
    echo "FEHLER: Archiv entpackt zu groß" >&2
    exit 1
fi
(cd "$out" && zip -qr myde.zip myde && tar -czf myde.tar.gz myde)
echo "$out/myde.zip"
echo "$out/myde.tar.gz"
