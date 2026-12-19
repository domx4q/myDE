#!/bin/sh
# Builds myDE from this source folder and installs it for the current user (daily edition with
# Git, Vim mode, all languages and the window front end): myde, myde-gui and myde-kitty to
# ~/.local/bin, settings to ~/.config/myde (never overwritten). No sudo.
# The exam archive is made by scripts/release.sh instead; its own install.sh needs no Rust.
#   ./install.sh            everything
#   ./install.sh --no-gui   without myde-gui
# MYDE_FEATURES: functions built in (default: alltag), e.g. MYDE_FEATURES=klausur.
set -eu
repo=$(dirname "$(readlink -f "$0")")
gui=1
for arg in "$@"; do
    case $arg in
    --no-gui) gui=0 ;;
    *)
        echo "Aufruf: ./install.sh [--no-gui]" >&2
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
rustup_hint="Rust ohne sudo installieren: curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh"

# Rust: the version from Cargo.toml or newer. Distribution packages can be older
# (Ubuntu 24.04: 1.75) – rustup is the way out.
need=$(sed -n 's/^rust-version = "\([0-9]*\.[0-9]*\).*/\1/p' "$repo/Cargo.toml")
if ! command -v cargo >/dev/null 2>&1 || ! command -v rustc >/dev/null 2>&1; then
    fail "Rust (cargo) nicht gefunden." "$rustup_hint" "danach ein neues Terminal öffnen (oder: . \"\$HOME/.cargo/env\")"
fi
have=$(rustc --version | sed -n 's/^rustc \([0-9]*\.[0-9]*\).*/\1/p')
older() { # older A B: A < B for major.minor versions
    [ "${1%%.*}" -lt "${2%%.*}" ] || { [ "${1%%.*}" -eq "${2%%.*}" ] && [ "${1#*.}" -lt "${2#*.}" ]; }
}
if [ -z "$have" ] || older "$have" "$need"; then
    if command -v rustup >/dev/null 2>&1; then
        fail "Rust $have ist zu alt, myDE braucht $need." "aktualisieren: rustup update stable"
    fi
    fail "Rust $have ist zu alt, myDE braucht $need (das Paket der Distribution reicht nicht)." \
        "$rustup_hint" "danach ein neues Terminal öffnen"
fi
# Rust links through the system C compiler; myde-gui also compiles a little C.
if ! command -v cc >/dev/null 2>&1; then
    fail "kein C-Compiler (cc) gefunden." "Debian/Ubuntu: sudo apt install build-essential" \
        "Fedora: sudo dnf install gcc   Arch: sudo pacman -S base-devel"
fi

features=$(printf '%s' "${MYDE_FEATURES:-alltag}" | tr ',' ' ')
echo "Baue myde ($features) – das dauert beim ersten Mal einige Minuten …"
cargo build --release --locked --manifest-path "$repo/Cargo.toml" -p myde \
    --no-default-features --features "$features" ||
    fail "Bauen von myde fehlgeschlagen (Meldungen oben)."
target=$(cd "$repo" && cargo metadata --format-version 1 --no-deps |
    sed -n 's/.*"target_directory":"\([^"]*\)".*/\1/p')
[ -n "$target" ] || target=$repo/target
# A build target set in cargo's own settings (build.target, CARGO_BUILD_TARGET) puts the programs
# under target/<triple>/release instead; looked for there only when release/ has no myde.
out=$target/release
if [ ! -f "$out/myde" ]; then
    for d in "$target"/*/release; do
        if [ -f "$d/myde" ]; then
            out=$d
            break
        fi
    done
fi
[ -f "$out/myde" ] || fail "das gebaute Programm fehlt unter $target/release/myde." \
    "Ist in cargos Einstellungen ein Bauziel gesetzt (build.target, CARGO_BUILD_TARGET)?"

# Same layout as the release archive, so dist/install.sh does the copying (and never overwrites
# settings).
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
mkdir -p "$stage/config"
cp "$out/myde" "$stage/myde"
cp "$repo/dist/myde-kitty" "$repo/dist/install.sh" "$stage/"
cp "$repo/dist/kitty/myde.conf" "$stage/kitty.conf"
cp "$repo/dist/config.toml" "$stage/config/config.toml"
if [ "$gui" = 1 ]; then
    echo "Baue myde-gui …"
    # The same functions as myde: myde-gui passes them on as myde/<feature>.
    gui_features=
    for f in $features; do gui_features="$gui_features myde/$f"; done
    if cargo build --release --locked --manifest-path "$repo/Cargo.toml" -p myde-gui \
        --no-default-features --features "$gui_features"; then
        if [ -f "$out/myde-gui" ]; then
            cp "$out/myde-gui" "$stage/myde-gui"
        else
            echo "Hinweis: myde-gui fehlt unter $out – installiere ohne Fenster-Version." >&2
        fi
    else
        echo "Hinweis: myde-gui ließ sich nicht bauen (Meldungen oben) – installiere ohne Fenster-Version." >&2
    fi
fi
sh "$stage/install.sh"
