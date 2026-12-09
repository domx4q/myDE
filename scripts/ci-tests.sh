#!/usr/bin/env bash
# One part of the test suite, so the CI runs the parts on separate machines at the same time.
# Together "rest" and "editing K N" for K = 1..N are exactly `cargo test --workspace`:
#   rest          every test target except tests/qa_editing.rs, unit tests and doc tests
#   editing K N   tests/qa_editing.rs: the tests that try every editor action (minutes even on
#                 their own) take the K-th of N slices of the actions (QA_SHARD); part 1 also
#                 runs the other, quick tests of the file
#   docs          only the tests that read repository texts and pack the release (doc changes)
# The test targets come from cargo metadata, so a new test file is never left out.
# Extra cargo arguments (e.g. --locked) in MYDE_CARGO_ARGS.
set -euo pipefail
cd "$(dirname "$0")/.."
umask 022
# shellcheck disable=SC2206
args=(${MYDE_CARGO_ARGS:-})
usage() {
    echo "Aufruf: scripts/ci-tests.sh rest | editing K N | docs" >&2
    exit 2
}

case "${1:-}" in
    rest | editing | docs) ;;
    *) usage ;;
esac
# LSP tests start target/debug/examples/fake_lsp; only a plain `cargo test` builds it, not one
# with chosen targets.
cargo build "${args[@]}" --workspace --examples

case "$1" in
    editing)
        k=${2:-}
        n=${3:-}
        [[ "$k" =~ ^[0-9]+$ && "$n" =~ ^[0-9]+$ ]] && [ "$k" -ge 1 ] && [ "$k" -le "$n" ] || usage
        if [ "$k" = 1 ]; then
            filter=()
        else
            # Only the tests that go through every action (they read QA_SHARD).
            filter=(every_action_undoes_exactly no_action_changes)
        fi
        QA_SHARD="$k/$n" cargo test "${args[@]}" -p myde --test qa_editing -- "${filter[@]}"
        ;;
    rest)
        mapfile -t targets < <(cargo metadata "${args[@]}" --no-deps --format-version 1 | python3 -I -c '
import json, sys
names = {t["name"] for p in json.load(sys.stdin)["packages"] for t in p["targets"] if "test" in t["kind"]}
names.discard("qa_editing")
print("\n".join(sorted(names)))')
        sel=(--lib --bins)
        for t in "${targets[@]}"; do sel+=(--test "$t"); done
        cargo test "${args[@]}" --workspace "${sel[@]}" --no-fail-fast
        cargo test "${args[@]}" --workspace --doc
        ;;
    docs)
        cargo test "${args[@]}" -p myde --test legacy --test qa_cleancode --test dist --test qa_files_config --no-fail-fast
        ;;
esac
