#!/bin/sh
# Compares every tracked file of the current commit with the SCANOSS open-source knowledge base
# (https://www.scanoss.com, free API at osskb.org) to find code copied from elsewhere. Only
# fingerprints (hashes of the files and of short line windows) are sent, never the code.
# Needs scanoss-py: pip install scanoss
#   scripts/oss-scan.sh   writes docs/oss-scan/results-<commit>.json and prints the matches
set -eu
repo=$(cd "$(dirname "$0")/.." && pwd)
command -v scanoss-py >/dev/null 2>&1 || {
    echo "FEHLER: scanoss-py fehlt (pip install scanoss)" >&2
    exit 1
}
commit=$(git -C "$repo" rev-parse --short HEAD)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
# Exactly what is committed, nothing from the working tree (build output, private notes).
git -C "$repo" archive HEAD | tar -x -C "$tmp"
out=$repo/docs/oss-scan/results-$commit.json
mkdir -p "$(dirname "$out")"
(cd "$tmp" && scanoss-py scan --all-extensions -o "$out" .)
python3 -I - "$out" <<'EOF'
import json, sys
results = json.load(open(sys.argv[1]))
hits = [(f, m) for f, ms in sorted(results.items()) for m in ms if m.get("id") != "none"]
print(f"{len(results)} Dateien, {len(hits)} mit Treffer")
for f, m in hits:
    lic = ", ".join(l["name"] for l in m.get("licenses", [])[:3]) or "?"
    print(f"  {f}: {m['id']} {m['matched']} – {m.get('url')} ({m.get('file')}, {lic})")
EOF
