#!/usr/bin/env bash
# Builds myde and myde-gui with the Rust of the system – no rustup, no musl – for machines that
# keep their distribution's Rust (the exam PCs: Debian 13, rustc 1.85 from apt). The output folder
# holds the programs, their checksums, the licenses and the source; its install-system.sh puts
# them into /usr/local for all users. Building needs crates.io once; the programs need nothing.
#   scripts/system-build.sh            myde and myde-gui
#   scripts/system-build.sh --no-gui   only myde
# MYDE_FEATURES: functions built in (default: all, the preset "alltag"), the same for both;
# e.g. MYDE_FEATURES=klausur for C only without Git and Vim.
# MYDE_EMBED_NOTES: notes folder compressed into the programs. MYDE_PKG_OUT: output folder.
# Same source, same Rust package, same features and notes give the same files on any machine
# (paths are mapped to fixed names), so one PC's build can be checked on another.
set -euo pipefail
# Packed modes come from the umask (Debian gives users 002).
umask 022
repo=$(cd "$(dirname "$0")/.." && pwd)
. "$repo/scripts/pkg-out.sh"
gui=1
for arg in "$@"; do
    case $arg in
    --no-gui) gui=0 ;;
    *)
        echo "Aufruf: scripts/system-build.sh [--no-gui]" >&2
        exit 2
        ;;
    esac
done
fail() {
    printf 'FEHLER: %s\n' "$1" >&2
    shift
    for line; do printf '  %s\n' "$line" >&2; done
    exit 1
}
for tool in cargo rustc cc git python3; do
    command -v "$tool" >/dev/null 2>&1 ||
        fail "$tool fehlt." "Debian: sudo apt install rustc cargo build-essential git python3"
done
need=$(sed -n 's/^rust-version = "\([0-9]*\.[0-9]*\).*/\1/p' "$repo/Cargo.toml")
have=$(rustc --version | sed -n 's/^rustc \([0-9]*\.[0-9]*\).*/\1/p')
older() { # older A B: A < B for major.minor versions
    [ "${1%%.*}" -lt "${2%%.*}" ] || { [ "${1%%.*}" -eq "${2%%.*}" ] && [ "${1#*.}" -lt "${2#*.}" ]; }
}
if [ -z "$have" ] || older "$have" "$need"; then
    fail "Rust $have ist zu alt, myDE braucht $need (Debian 13 bringt 1.85 mit)."
fi

# Before the long build: a folder in the way ends the script.
out=$(pkg_out "$repo/target/system-pkg" myde-system.tar.gz)
features=${MYDE_FEATURES:-alltag}
features=${features//,/ }
label=$features
if [ -n "${MYDE_EMBED_NOTES:-}" ]; then
    [ -d "$MYDE_EMBED_NOTES" ] || fail "kein Notizordner $MYDE_EMBED_NOTES"
    MYDE_EMBED_NOTES=$(cd "$MYDE_EMBED_NOTES" && pwd)
    export MYDE_EMBED_NOTES
    features="$features embedded-notes"
    label="$label embedded-notes"
fi
gui_features=
for f in $features; do gui_features="$gui_features myde/$f"; done

# Nothing machine-specific may reach the files: local paths map to fixed names (as in repro.sh).
cargo_home=${CARGO_HOME:-$HOME/.cargo}
export CARGO_TARGET_DIR=$repo/target/system
export SOURCE_DATE_EPOCH=0
sep=$(printf '\037')
unset RUSTFLAGS
export CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$cargo_home=/cargo$sep--remap-path-prefix=$repo=/src\
$sep--remap-path-prefix=$CARGO_TARGET_DIR=/target"
build() {
    cargo build --release --locked --manifest-path "$repo/Cargo.toml" "$@"
}
echo "Baue myde ($label) mit $(rustc --version) …"
build -p myde --no-default-features --features "$features" || fail "Bauen von myde fehlgeschlagen (Meldungen oben)."
if [ "$gui" = 1 ]; then
    echo "Baue myde-gui ($label) …"
    build -p myde-gui --no-default-features --features "$gui_features" ||
        fail "Bauen von myde-gui fehlgeschlagen (Meldungen oben)." "ohne Fenster-Version: --no-gui"
fi

pkg=$out/myde
# Only what this script made (pkg_out checked it): $out may be a folder with other files.
rm -rf "$pkg" "$out/myde-system.tar.gz"
mkdir -p "$pkg"
progs=(myde)
[ "$gui" = 1 ] && progs+=(myde-gui)
for p in "${progs[@]}"; do
    install -m 755 "$CARGO_TARGET_DIR/release/$p" "$pkg/$p"
done
install -m 755 "$repo/dist/myde-kitty" "$repo/dist/install-system.sh" "$pkg/"
install -m 644 "$repo/dist/kitty/myde.conf" "$pkg/kitty.conf"
install -m 644 "$repo/README.md" "$repo/LICENSE" "$pkg/"
install -m 644 "$repo/docs/anleitung.md" "$pkg/myDE-Anleitung.md"
# GPL: the source travels with the programs – the committed state they were built from.
# Fixed names, times and owners in the packed files: the same input gives the same archive.
pack() { # pack DIR NAME: tar.gz of DIR's content below NAME/ on stdout, without target/ and .git
    tar -C "$1" --exclude=./target --exclude=./.git --sort=name --mtime=@0 --owner=0 --group=0 --numeric-owner \
        --transform "s,^\\.,$2," -cf - . | gzip -n
}
if [ "$(git -C "$repo" rev-parse --show-toplevel 2>/dev/null)" = "$(cd "$repo" && pwd -P)" ]; then
    if [ -n "$(git -C "$repo" status --porcelain --untracked-files=no 2>/dev/null)" ]; then
        echo "Hinweis: ungespeicherte Änderungen – das Quellcode-Archiv enthält den letzten Commit"
    fi
    git -C "$repo" archive --prefix=myde-quellcode/ -o "$pkg/myde-quellcode.tar.gz" HEAD
else
    # Built from an unpacked myde-quellcode.tar.gz (checking a checksum): no git history there.
    echo "Hinweis: kein Git-Repository – das Quellcode-Archiv enthält diesen Ordner (ohne target/)"
    pack "$repo" myde-quellcode >"$pkg/myde-quellcode.tar.gz"
fi
host=$(rustc -vV | sed -n 's/^host: //p')
python3 -I "$repo/scripts/third-party.py" "$pkg/THIRD-PARTY-LICENSES.txt" --features "$features" --target "$host"
if [ "$gui" = 1 ]; then
    python3 -I "$repo/scripts/third-party.py" "$pkg/THIRD-PARTY-LICENSES-gui.txt" -p myde-gui \
        --features "${gui_features# }" --target "$host"
fi
{
    echo "myde $(git -C "$repo" describe --always --dirty 2>/dev/null || echo "(kein git)"), Funktionen: $label"
    echo "gebaut mit $(rustc --version), $(cargo --version)"
    (cd "$pkg" && sha256sum "${progs[@]}")
    echo "Nachbauen: scripts/system-build.sh im selben Stand mit demselben Rust-Paket (docs/bauen.md, Abschnitt"
    echo "Klausur-PCs mit Debian-Rust)"
} >"$pkg/PRUEFSUMME.txt"
pack "$pkg" myde >"$out/myde-system.tar.gz"
cat "$pkg/PRUEFSUMME.txt"
echo "$pkg/"
echo "$out/myde-system.tar.gz"
echo "Installieren (für alle Benutzer): sudo $pkg/install-system.sh"
