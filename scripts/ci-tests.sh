#!/usr/bin/env bash
# One part of the test suite, so the CI runs the parts on separate machines at the same time.
# Together "rest K N" and "editing K N" for K = 1..N are exactly `cargo test --workspace`:
#   rest K N      every K-th of N test targets except tests/qa_editing.rs (sorted by name);
#                 part 1 also runs the unit tests and doc tests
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
    echo "Aufruf: scripts/ci-tests.sh rest K N | editing K N | docs" >&2
    exit 2
}

case "${1:-}" in
    rest | editing | docs) ;;
    *) usage ;;
esac
# LSP tests start target/debug/examples/fake_lsp; only a plain `cargo test` builds it, not one
# with chosen targets.
cargo build "${args[@]}" --workspace --examples

k=${2:-}
n=${3:-}
if [ "$1" != docs ]; then
    [[ "$k" =~ ^[0-9]+$ && "$n" =~ ^[0-9]+$ ]] && [ "$k" -ge 1 ] && [ "$k" -le "$n" ] || usage
fi
case "$1" in
    editing)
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
        sel=()
        if [ "$k" = 1 ]; then sel=(--lib --bins); fi
        for i in "${!targets[@]}"; do
            if [ $((i % n)) = $((k - 1)) ]; then sel+=(--test "${targets[$i]}"); fi
        done
        cargo test "${args[@]}" --workspace "${sel[@]}" --no-fail-fast
        if [ "$k" = 1 ]; then cargo test "${args[@]}" --workspace --doc; fi
        ;;
    docs)
        cargo test "${args[@]}" -p myde --test legacy --test qa_cleancode --test dist --test qa2_deploy --test qa_files_config --no-fail-fast
        ;;
esac
