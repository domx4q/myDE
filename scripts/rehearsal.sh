#!/usr/bin/env bash
# Dress rehearsal (Spec 7.4): fresh debian:stable, apt line from docs/anleitung.md, archive unpacked by a
# normal user, then `myde --check`: first run without ✗, second run without clangd shows ✗ clangd.
# Needs Docker and network. Not part of scripts/check.sh (too slow).
set -euo pipefail
repo=$(cd "$(dirname "$0")/.." && pwd)
"$repo/scripts/release.sh"
apt_line=$(grep -m1 '^ *sudo apt install ' "$repo/docs/anleitung.md" | sed 's/^ *sudo apt install //')
docker run --rm -i --cap-add SYS_PTRACE -e APT_LINE="$apt_line" \
    -v "$repo/target/release-pkg:/pkg:ro" debian:stable bash -s <<'EOF'
set -euo pipefail
export DEBIAN_FRONTEND=noninteractive
apt-get update -qq
# shellcheck disable=SC2086
apt-get install -y -qq $APT_LINE unzip >/dev/null
useradd -m student
su student -c 'cd ~ && unzip -q /pkg/myde.zip && ./myde/myde --version'
check() { su student -c 'cd ~/myde && ./myde --check' >/tmp/check.txt 2>&1 && code=0 || code=$?; cat /tmp/check.txt; }
check
[ "$code" = 0 ] || { echo "FEHLER: erster Lauf endet mit $code" >&2; exit 1; }
if grep -q '^✗' /tmp/check.txt; then echo "FEHLER: ✗ im ersten Lauf" >&2; exit 1; fi
grep -q 'nicht geprüft (kein Terminal)' /tmp/check.txt || { echo "FEHLER: Terminal-Punkt" >&2; exit 1; }
grep -q '^✓ man-Seiten' /tmp/check.txt || { echo "FEHLER: man-Seiten fehlen" >&2; exit 1; }
grep -q '^⚠ Fenster (GUI) *glibc [0-9]' /tmp/check.txt || { echo "FEHLER: Fenster-Punkt ohne glibc" >&2; exit 1; }
# The clangd package only points at clangd-19, which myDE finds on its own: remove both.
apt-get remove -y -qq clangd 'clangd-[0-9]*' >/dev/null
check
[ "$code" = 1 ] || { echo "FEHLER: ohne clangd endet --check mit $code" >&2; exit 1; }
grep -q '^✗ clangd' /tmp/check.txt || { echo "FEHLER: keine ✗-Zeile für clangd" >&2; exit 1; }
echo "Generalprobe bestanden."
EOF
