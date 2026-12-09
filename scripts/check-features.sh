#!/usr/bin/env bash
# Every function can be left out (Spec 11.1): clippy without any and with each one alone, the
# feature test, and myde-gui with the exam functions and with none (myde/<feature> passes them on).
# Called by scripts/check.sh and the CI. Extra clippy flags (e.g. the allows for Rust 1.85's
# clippy) in MYDE_CLIPPY_EXTRA; cargo arguments before them in MYDE_CARGO_ARGS (e.g. --locked).
set -euo pipefail
cd "$(dirname "$0")/.."
# Word splitting wanted: both hold lists of arguments.
# shellcheck disable=SC2206
extra=(${MYDE_CLIPPY_EXTRA:-})
# shellcheck disable=SC2206
args=(${MYDE_CARGO_ARGS:-})
for f in "" lsp format templates run terminal find-in-path notes media debugger git vim \
    lang-cpp lang-rust lang-python lang-shell lang-go lang-js lang-java lang-data lang-sql; do
    echo "== myde, Funktionen: ${f:-(keine)}"
    cargo clippy "${args[@]}" -p myde --lib --bins --no-default-features --features "$f" -q -- -D warnings "${extra[@]}"
done
cargo test "${args[@]}" -p myde -q --no-default-features --test features
for f in "" myde/klausur; do
    echo "== myde-gui, Funktionen: ${f:-(keine)}"
    cargo clippy "${args[@]}" -p myde-gui --all-targets --no-default-features --features "$f" -q -- -D warnings "${extra[@]}"
done
