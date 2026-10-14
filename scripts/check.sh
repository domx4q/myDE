#!/usr/bin/env bash
# Single quality gate: format, lint, tests, release build, size limit.
set -euo pipefail
cd "$(dirname "$0")/.."
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace -q
cargo build --release --target x86_64-unknown-linux-musl -p myde -q
bin=target/x86_64-unknown-linux-musl/release/myde
size=$(stat -c %s "$bin")
limit=$((5 * 1024 * 1024))
echo "myde binary: $size bytes (limit $limit)"
if [ "$size" -gt "$limit" ]; then echo "FEHLER: Binary zu groß" >&2; exit 1; fi
