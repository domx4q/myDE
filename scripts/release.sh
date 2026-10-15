#!/usr/bin/env bash
# Builds the release archive (Spec 7.4, 7.5): myde.zip and myde.tar.gz with the same content.
# Notes from <settings>/notes go into myde/notes/, or with --embed-notes into the program.
# MYDE_BIN: use this binary instead of building; MYDE_PKG_OUT: output folder.
# MYDE_FEATURES: functions built in (Spec 11.1), default the exam preset "klausur";
# e.g. MYDE_FEATURES="lsp run notes". "myde --features" shows the result.
set -euo pipefail
# Packed modes come from the umask: a group-writable config/ would be ignored on the exam PC.
umask 022
repo=$(cd "$(dirname "$0")/.." && pwd)
out=${MYDE_PKG_OUT:-$repo/target/release-pkg}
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
if [ -z "$bin" ] && command -v rustup >/dev/null 2>&1 &&
    ! rustup target list --installed | grep -x x86_64-unknown-linux-musl >/dev/null; then
    echo "FEHLER: Rust-Target für das Archiv fehlt: rustup target add x86_64-unknown-linux-musl" >&2
    echo "  (nur für den eigenen Rechner reicht ./install.sh im Hauptordner)" >&2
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
if [ -z "$bin" ]; then
    features=${MYDE_FEATURES:-klausur}
    if [ "$embed" = 1 ]; then
        features="$features embedded-notes"
    fi
    echo "Funktionen: $features"
    MYDE_EMBED_NOTES="$stage" cargo build --release --target x86_64-unknown-linux-musl -p myde -q \
        --no-default-features --features "$features" --manifest-path "$repo/Cargo.toml"
    bin=$repo/target/x86_64-unknown-linux-musl/release/myde
fi
pkg=$out/myde
rm -rf "$out"
mkdir -p "$pkg/config" "$pkg/notes"
install -m 755 "$bin" "$pkg/myde"
install -m 755 "$repo/dist/myde-kitty" "$pkg/myde-kitty"
install -m 755 "$repo/dist/install.sh" "$pkg/install.sh"
install -m 644 "$repo/dist/kitty/myde.conf" "$pkg/kitty.conf"
install -m 644 "$repo/README.md" "$pkg/README.md"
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
if [ ! -f "$pkg/config/config.toml" ]; then
    install -m 644 "$repo/dist/config.toml" "$pkg/config/config.toml"
fi
size=$(find "$pkg" -type f -printf '%s\n' | awk '{ s += $1 } END { print s + 0 }')
limit=10000000
echo "entpackt: $size Bytes (Grenze $limit)"
if [ "$size" -gt "$limit" ]; then
    echo "FEHLER: Archiv entpackt zu groß" >&2
    exit 1
fi
(cd "$out" && zip -qr myde.zip myde && tar -czf myde.tar.gz myde)
echo "$out/myde.zip"
echo "$out/myde.tar.gz"
