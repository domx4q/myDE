#!/usr/bin/env bash
# Single quality gate: format, lint, tests, release build, size limit.
set -euo pipefail
cd "$(dirname "$0")/.."
# Tests leave their temp folders behind (copies of the debug binary included): kept in one folder
# that each run empties, so /tmp (often a small tmpfs) never fills up. Not inside the repository:
# tests look for project roots upwards. One folder per checkout: a run in another worktree must
# not empty the folder under tests that are still running.
export TMPDIR=${XDG_CACHE_HOME:-$HOME/.cache}/myde-tests/$(pwd | cksum | cut -d' ' -f1)
rm -rf "$TMPDIR"
mkdir -p "$TMPDIR"
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace -q
# Every feature can be left out (Spec 11.1): without any, and with each one alone.
for f in "" lsp format templates run terminal find-in-path notes media debugger git vim \
    lang-cpp lang-rust lang-python lang-shell lang-go lang-js lang-java lang-data; do
    cargo clippy -p myde --lib --bins --no-default-features --features "$f" -q -- -D warnings
done
cargo test -p myde -q --no-default-features --test features
# The exam program: the preset release.sh builds.
cargo build --release --target x86_64-unknown-linux-musl -p myde -q --no-default-features --features klausur
bin=target/x86_64-unknown-linux-musl/release/myde
size=$(stat -c %s "$bin")
limit=$((5 * 1024 * 1024))
echo "myde binary: $size bytes (limit $limit)"
if [ "$size" -gt "$limit" ]; then echo "FEHLER: Binary zu groß" >&2; exit 1; fi
