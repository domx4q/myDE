#!/usr/bin/env bash
# Builds the release archives of one architecture (the machine's own) for the release CI
# (.github/workflows/release.yml). Runs inside the official image with the pinned Rust:
#   docker run --rm -v "$PWD:/src" -w /src rust:1.85.1-bookworm scripts/ci-release.sh v0.2.0
# myde: static musl build through repro.sh (byte for byte reproducible); myde-gui: glibc build,
# built on Debian 12 (glibc 2.36; it needs symbols up to 2.34): Debian 12, Ubuntu 22.04 and newer.
# Output: target/ci-out/dist/myde-<version>-linux-<arch>.tar.gz and .zip.
# MYDE_FEATURES: as in release.sh (default all functions, the preset "alltag").
set -euo pipefail
umask 022
repo=$(cd "$(dirname "$0")/.." && pwd)
version=${1:?"Aufruf: scripts/ci-release.sh <version, z. B. v0.2.0>"}
case $version in
*/* | *' '*)
    echo "FEHLER: ungültige Version $version" >&2
    exit 2
    ;;
esac
arch=$(uname -m)
case $arch in
x86_64 | aarch64) ;;
*)
    echo "FEHLER: Architektur $arch wird nicht gebaut" >&2
    exit 1
    ;;
esac
export MYDE_TARGET=$arch-unknown-linux-musl
features=${MYDE_FEATURES:-alltag}
features=${features//,/ }

# The source is mounted from the host: owned by another user, which git refuses by default.
git config --global --add safe.directory "$repo"
if ! command -v zip >/dev/null 2>&1; then
    apt-get update -qq && apt-get install -y -qq zip >/dev/null
fi
rustup target add "$MYDE_TARGET" >/dev/null

echo "== myde ($MYDE_TARGET, $features)"
myde_bin=$(MYDE_FEATURES="$features" "$repo/scripts/repro.sh" | tail -1)

echo "== myde-gui ($(rustc -vV | sed -n 's/^host: //p'))"
gui_features=
for f in $features; do gui_features="$gui_features myde/$f"; done
# No local paths in the program (as in system-build.sh).
export CARGO_TARGET_DIR=$repo/target/ci-gui
sep=$(printf '\037')
CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/cargo$sep--remap-path-prefix=$repo=/src\
$sep--remap-path-prefix=$CARGO_TARGET_DIR=/target" SOURCE_DATE_EPOCH=0 \
    cargo build --release --locked -q --manifest-path "$repo/Cargo.toml" -p myde-gui \
    --no-default-features --features "${gui_features# }"
gui_bin=$CARGO_TARGET_DIR/release/myde-gui

echo "== Archiv"
out=$repo/target/ci-out
dist=$out/dist
mkdir -p "$dist"
# Left by an earlier run; release.sh only replaces a folder whose archive is still beside it.
rm -rf "${out:?}/$arch"
# An empty settings folder: release.sh would otherwise pack the builder's own settings and notes.
empty=$(mktemp -d)
trap 'rm -rf "$empty"' EXIT
MYDE_BIN=$myde_bin MYDE_GUI_BIN=$gui_bin MYDE_FEATURES=$features MYDE_PKG_OUT=$out/$arch \
    XDG_CONFIG_HOME=$empty "$repo/scripts/release.sh"
name=myde-$version-linux-$arch
mv "$out/$arch/myde.tar.gz" "$dist/$name.tar.gz"
mv "$out/$arch/myde.zip" "$dist/$name.zip"
cat "$out/$arch/myde/PRUEFSUMME.txt"
# Started as root in a container: hand the files back to the owner of the source folder.
if [ "$(id -u)" = 0 ]; then
    chown -R "$(stat -c %u:%g "$repo")" "$repo/target/repro" "$CARGO_TARGET_DIR" "$out"
fi
ls -l "$dist"
