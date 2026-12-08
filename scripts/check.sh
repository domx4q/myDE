#!/usr/bin/env bash
# Single quality gate: format, lint, tests, release build, size limit.
set -euo pipefail
cd "$(dirname "$0")/.."
# Debian gives users umask 002: tests that unpack a "release" would make group-writable folders,
# which myDE rightly refuses as config/ beside the program.
umask 022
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
    lang-cpp lang-rust lang-python lang-shell lang-go lang-js lang-java lang-data lang-sql; do
    cargo clippy -p myde --lib --bins --no-default-features --features "$f" -q -- -D warnings
done
cargo test -p myde -q --no-default-features --test features
# The window program with the exam functions and with none (myde/<feature> passes them on).
for f in "" myde/klausur; do
    cargo clippy -p myde-gui --all-targets --no-default-features --features "$f" -q -- -D warnings
done
# The oldest Rust in Cargo.toml (Debian 13's, which the exam PCs build with) must build everything
# and pass the tests, not just the newest. Clippy of that version knew two style lints in a form
# later versions dropped; they are left to the current clippy above.
msrv=$(sed -n 's/^rust-version = "\(.*\)"/\1/p' Cargo.toml)
command -v rustup >/dev/null || {
    echo "FEHLER: rustup fehlt (Prüfung mit Rust $msrv)" >&2
    exit 1
}
rustup toolchain install "$msrv" --profile minimal -c clippy >/dev/null 2>&1 ||
    rustup toolchain install "$msrv" --profile minimal -c clippy
cargo "+$msrv" clippy --locked --workspace --all-targets --target-dir target/msrv -q -- -D warnings \
    -A clippy::nonminimal_bool -A clippy::format_collect
cargo "+$msrv" clippy --locked -p myde-gui --no-default-features --features myde/klausur --target-dir target/msrv \
    -q -- -D warnings -A clippy::nonminimal_bool -A clippy::format_collect
cargo "+$msrv" test --locked --workspace -q --target-dir target/msrv
# The archive program: what release.sh builds by default (all functions).
cargo build --release --target x86_64-unknown-linux-musl -p myde -q
bin=target/x86_64-unknown-linux-musl/release/myde
size=$(stat -c %s "$bin")
# A guard against accidental growth (e.g. a lost opt-level), not a budget any more.
limit=$((20 * 1024 * 1024))
echo "myde binary: $size bytes (limit $limit)"
if [ "$size" -gt "$limit" ]; then echo "FEHLER: Binary zu groß" >&2; exit 1; fi
