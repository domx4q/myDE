#!/usr/bin/env bash
# One part of the test suite, so the CI runs the parts on separate machines at the same time.
# Together the parts "rest", "editing-a" and "editing-b" are exactly `cargo test --workspace`:
#   editing-a  the slowest test (every action on every edge-case document, ~4 min alone)
#   editing-b  the rest of tests/qa_editing.rs
#   rest       every other test target, unit tests and doc tests
#   docs       only the tests that read repository texts and pack the release (for doc changes)
# The test targets come from cargo metadata, so a new test file is never left out.
# Extra cargo arguments (e.g. --locked) in MYDE_CARGO_ARGS.
set -euo pipefail
cd "$(dirname "$0")/.."
umask 022
# shellcheck disable=SC2206
args=(${MYDE_CARGO_ARGS:-})
slow=every_action_undoes_exactly_on_edge_case_documents

case "${1:-}" in
    editing-a | editing-b | rest | docs)
        # LSP tests start target/debug/examples/fake_lsp; only a plain `cargo test` builds it,
        # not one with chosen targets.
        cargo build "${args[@]}" --workspace --examples
        ;;
esac
case "${1:-}" in
    editing-a)
        cargo test "${args[@]}" -p myde --test qa_editing -- --exact "$slow"
        ;;
    editing-b)
        cargo test "${args[@]}" -p myde --test qa_editing -- --skip "$slow"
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
    *)
        echo "Aufruf: scripts/ci-tests.sh rest|editing-a|editing-b|docs" >&2
        exit 2
        ;;
esac
