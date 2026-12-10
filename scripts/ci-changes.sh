#!/usr/bin/env bash
# Decides how much of the CI a change needs. Reads the changed paths (one per line) on stdin and
# prints GitHub step outputs:
#   scope=full   Rust code, build scripts, workflows or anything unknown: every job
#   scope=docs   only texts and images: the tests that read repository files (README apt line,
#                manual tables, packaging), no clippy, no feature builds, no exam PC build
#   scope=none   only GitHub metadata (issue forms, PR template, dependabot): no tests at all
#   workflows=true when a workflow changed (actionlint runs)
# Unknown paths count as full: a forgotten rule costs time, never coverage.
set -euo pipefail

rank=0 # 0 none, 1 docs, 2 full
workflows=false
seen=0
while IFS= read -r f; do
    [ -n "$f" ] || continue
    seen=1
    r=2
    case "$f" in
        .github/workflows/*) workflows=true ;;
        .github/ISSUE_TEMPLATE/* | .github/PULL_REQUEST_TEMPLATE/* | .github/pull_request_template.md | \
            .github/dependabot.yml | .github/FUNDING.yml | .github/CODEOWNERS) r=0 ;;
        # Read by the build (include_str!) or opened by tests as projects.
        docs/reference/* | docs/beispiele/*) ;;
        crates/* | vendor/* | scripts/* | dist/*) ;;
        # Texts the tests read (README, anleitung.md, release-text.md) and files release.sh packs.
        README.md | LICENSE | CONTRIBUTING.md | SECURITY.md | CODE_OF_CONDUCT.md | docs/*) r=1 ;;
    esac
    [ "$r" -gt "$rank" ] && rank=$r
done
# No list at all (unknown base): everything.
[ "$seen" = 1 ] || rank=2

case $rank in
    0) echo "scope=none" ;;
    1) echo "scope=docs" ;;
    *) echo "scope=full" ;;
esac
echo "workflows=$workflows"
