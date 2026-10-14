#!/usr/bin/env bash
# Builds the release archive (Spec 7.4): myde.zip and myde.tar.gz with the same content.
# MYDE_BIN: use this binary instead of building; MYDE_PKG_OUT: output folder.
set -euo pipefail
repo=$(cd "$(dirname "$0")/.." && pwd)
out=${MYDE_PKG_OUT:-$repo/target/release-pkg}
bin=${MYDE_BIN:-}
if [ -z "$bin" ]; then
    cargo build --release --target x86_64-unknown-linux-musl -p myde -q --manifest-path "$repo/Cargo.toml"
    bin=$repo/target/x86_64-unknown-linux-musl/release/myde
fi
user_cfg=${XDG_CONFIG_HOME:-$HOME/.config}/myde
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
