#!/usr/bin/env bash
# Mutation tests with cargo-mutants: changes the code in small ways (a `<` becomes `<=`, a function
# returns a default) and checks that some test fails each time. A mutant that survives ("missed")
# marks behaviour no test pins down. A developer tool: building myDE does not need it.
#
#   scripts/mutants.sh --diff [BASE]   only mutants in lines changed since the fork point of BASE
#                                      (default origin/master), uncommitted changes included;
#                                      exits 1 if a mutant survives
#   scripts/mutants.sh --file F...     every mutant in these files (crates/<crate>/src/…)
#   scripts/mutants.sh --crate C...    every mutant of these crates (myde alone: hours)
#
# Options (before the mode or after its arguments):
#   -j N         parallel builds (default: CPUs / 4, 1 to 3; each build uses several cores)
#   --all-tests  myde: every test; default skips the tests of the slowest files (SLOW below),
#                which can report a mutant as missed that only they catch: rerun it with --all-tests
#   --out DIR    results (default target/mutants): DIR/<crate>/mutants.out/{caught,missed,…}.txt
#   --list       only list the mutants
#   --max N      more than N mutants in all: only say so and end successfully (CI: a change that
#                big is left to a local run instead of hours on a runner)
#   -- ARGS      passed to cargo mutants, e.g. -- --re 'save_doc' or -- --shard 1/4; a second
#                `--` in ARGS starts your own cargo test selection (myde: instead of the default)
#
# Equivalent mutants that no test can kill are excluded in .cargo/mutants.toml, each with a reason.
# A mutant can turn a bounded loop into an endless allocation: where systemd user scopes work,
# the run is capped at MYDE_MUTANTS_MEM (default 8G, no swap), so only that test dies.
# Install: cargo install --locked cargo-mutants@27.1.0
set -euo pipefail
# All of it in one group: bash reads it whole before running, so editing this file during a
# run of hours cannot make the running copy read changed lines.
{

# Runner for the test programs (set up below): restores the executable bit of the files listed in
# MYDE_MUTANTS_EXEC in the tree copy the test runs in, then starts the test.
if [ "${1:-}" = --run-test ]; then
    shift
    root=$PWD # cargo starts tests in the package folder of the copy
    until [ -f "$root/Cargo.lock" ] || [ "$root" = / ]; do root=$(dirname "$root"); done
    for f in ${MYDE_MUTANTS_EXEC:-}; do
        if [ -f "$root/$f" ]; then chmod +x "$root/$f"; fi
    done
    exec "$@"
fi

repo=$(cd "$(dirname "$0")/.." && pwd)
cd "$repo"

# myde test targets left out by default: every action on every file kind, random input and
# accident stress. Together they take longer than all other myde tests (measured on a busy
# 28-core machine, debug: qa_editing 373 s, qa_fuzz_cov 35 s, fuzz_ui 22 s, stress 16 s; all the
# others together about 7 min) and they run again for every mutant.
SLOW=(qa_editing qa_fuzz_cov fuzz_ui stress)

usage() {
    sed -n '/^#   scripts/,/^# Install/p' "$0" | sed 's/^# \{0,1\}//' >&2
    exit 2
}

mode='' base='' jobs='' all_tests=false out=target/mutants list=false max=''
args=() extra=()
while [ $# -gt 0 ]; do
    case $1 in
        --diff)
            mode='diff'
            if [ $# -gt 1 ] && [ "${2#-}" = "$2" ]; then base=$2 && shift; fi
            ;;
        --file | --crate) mode=${1#--} ;;
        -j) jobs=${2:?-j braucht eine Zahl} && shift ;;
        -j*) jobs=${1#-j} ;;
        --all-tests) all_tests=true ;;
        --out) out=${2:?--out braucht einen Ordner} && shift ;;
        --list) list=true ;;
        --max) max=${2:?--max braucht eine Zahl} && shift ;;
        --) shift && extra=("$@") && break ;;
        -h | --help) usage ;;
        -*) echo "unbekannte Option: $1" >&2 && usage ;;
        *) args+=("$1") ;;
    esac
    shift
done
[ -n "$mode" ] || usage
[ "$mode" = diff ] || [ ${#args[@]} -gt 0 ] || usage
case $max in
    *[!0-9]*) echo "--max: eine Zahl" >&2 && exit 2 ;;
esac
case $jobs in
    '') jobs=$(($(nproc) / 4)) && jobs=$((jobs < 1 ? 1 : jobs > 3 ? 3 : jobs)) ;;
    *[!0-9]* | 0) echo "-j: eine Zahl ab 1" >&2 && exit 2 ;;
esac

if ! cargo mutants --version >/dev/null 2>&1; then
    echo "cargo-mutants fehlt: cargo install --locked cargo-mutants@27.1.0" >&2
    exit 2
fi

# Every mutant is built in a copy of the tree below TMPDIR. A shared CARGO_TARGET_DIR would let
# the copies overwrite each other's binaries (tests start target/debug/myde); a build dir outside
# the copy (as in a user's ~/.cargo/config.toml) would leave gigabytes behind per copy.
unset CARGO_TARGET_DIR
export CARGO_BUILD_BUILD_DIR='{workspace-root}/target/build'
# /tmp is often a small tmpfs; one copy with its build needs a few GB.
export TMPDIR=${TMPDIR:-${XDG_CACHE_HOME:-$HOME/.cache}/myde-mutants}
mkdir -p "$TMPDIR" "$out"
# Where the file system can (btrfs, XFS), cargo-mutants 27.1 copies the tree with reflinks, and
# those copies lose the executable bit: tests that start scripts/*.sh would fail with "Permission
# denied" before any mutant. The runner above gives it back before each test program starts.
MYDE_MUTANTS_EXEC=$(git ls-files -s 2>/dev/null | awk '$1 == "100755" { print $4 }' | tr '\n' ' ') || true
export MYDE_MUTANTS_EXEC
host=$(rustc -vV | sed -n 's/^host: //p')
export "CARGO_TARGET_$(tr 'a-z.-' 'A-Z__' <<<"$host")_RUNNER=$repo/scripts/mutants.sh --run-test"
# One mutant once grew to 34 GB and took the whole machine down. Without a user systemd (CI
# runners, containers) the run is not capped: there the job's own limits apply.
cap=()
if systemd-run --user --scope -q -p MemoryMax=64M true 2>/dev/null; then
    # OOMPolicy=continue: the kernel kills only the greedy test; the default (stop) would end
    # the whole scope and with it cargo mutants.
    cap=(systemd-run --user --scope -q -p "MemoryMax=${MYDE_MUTANTS_MEM:-8G}" -p MemorySwapMax=0
        -p OOMPolicy=continue)
else
    echo "Hinweis: kein systemd-run --user – Speicher der Mutanten nicht begrenzt" >&2
fi

crate_of() { # crates/<crate>/src/… -> <crate>
    case $1 in
        crates/*/src/*.rs) local c=${1#crates/} && echo "${c%%/*}" ;;
        *) return 1 ;;
    esac
}

# Crate -> its files (or nothing: the whole crate).
declare -A files=()
crates=()
add() {
    [ -n "${files[$1]+x}" ] || crates+=("$1")
    files[$1]="${files[$1]:-}${2:+ $2}"
}
case $mode in
    diff)
        base=${base:-origin/master}
        fork=$(git merge-base "$base" HEAD) || { echo "kein gemeinsamer Stand mit $base" >&2 && exit 2; }
        while IFS= read -r f; do
            c=$(crate_of "$f") && [ -f "$f" ] && add "$c" "$f"
        done < <(git diff --name-only "$fork" -- 'crates/*/src/*.rs')
        ;;
    file)
        for f in "${args[@]}"; do
            f=${f#./}
            c=$(crate_of "$f") || { echo "$f: keine Datei unter crates/<crate>/src" >&2 && exit 2; }
            [ -f "$f" ] || { echo "$f: gibt es nicht" >&2 && exit 2; }
            add "$c" "$f"
        done
        ;;
    crate)
        for c in "${args[@]}"; do
            [ -f "crates/$c/Cargo.toml" ] || { echo "$c: kein Crate unter crates/" >&2 && exit 2; }
            add "$c" ""
        done
        ;;
esac
if [ ${#crates[@]} -eq 0 ]; then
    echo "Keine Rust-Änderung unter crates/*/src seit $base – nichts zu prüfen."
    exit 0
fi

# myde-core has no default features: without its lang-* features the language definitions are not
# even compiled, and every mutant in them "survives" (55 in lang.rs alone). Named one by one
# rather than --all-features, so a feature added later is not switched on unseen.
core_features=$(sed -n '/^\[features\]/,/^\[/s/^\(lang-[a-z]*\) *=.*/\1/p' crates/myde-core/Cargo.toml | paste -sd, -)

# What selects the mutants of crate $1 (shared by --max counting and the run).
select_args() {
    sel=(-p "$1")
    if [ "$1" = myde-core ] && [ -n "$core_features" ]; then sel+=(--features "$core_features"); fi
    # shellcheck disable=SC2086 # file names under crates/ have no spaces
    for f in ${files[$1]}; do sel+=(--file "$f"); done
    if [ "$mode" = diff ]; then
        # Only this crate's part of the diff: the other crates run with their own tests.
        git diff "$fork" -- "crates/$1/src" >"$out/$1.diff"
        sel+=(--in-diff "$out/$1.diff")
    fi
}

if [ -n "$max" ]; then
    total=0
    for c in "${crates[@]}"; do
        select_args "$c"
        n=$(cargo mutants "${sel[@]}" --list | grep -c .) || true
        total=$((total + n))
    done
    if [ "$total" -gt "$max" ]; then
        msg="$total Mutanten (mehr als $max) – zu viele für diesen Lauf; lokal prüfen: scripts/mutants.sh --${mode}"
        if [ -n "${GITHUB_ACTIONS:-}" ]; then echo "::notice title=Mutationstests::$msg"; else echo "$msg"; fi
        exit 0
    fi
fi

missed_any=false failed=false
for c in "${crates[@]}"; do
    select_args "$c"
    cmd=("${cap[@]}" nice cargo mutants "${sel[@]}" -j "$jobs" -o "$out/$c")
    $list && cmd+=(--list)
    cmd+=("${extra[@]}")
    if [ "$c" = myde ] && ! $all_tests && ! $list && [[ " ${extra[*]} " != *" -- "* ]]; then
        # Skipped by test name, not by leaving out targets: `cargo test --test …` would not build
        # target/debug/examples/fake_lsp, which the LSP tests start. The names are unique today;
        # a test elsewhere whose name contains one of them would be skipped as well.
        tests=(-- --)
        for t in "${SLOW[@]}"; do
            while IFS= read -r name; do tests+=(--skip "$name"); done < <(
                awk '/#\[test\]/ { t = 1; next } t && match($0, /fn [a-z0-9_]+/) { print substr($0, RSTART + 3, RLENGTH - 3); t = 0 }' \
                    "crates/myde/tests/$t.rs"
            )
        done
        cmd+=("${tests[@]}")
    fi
    echo "== $c: ${files[$c]:-ganzes Crate}"
    status=0
    "${cmd[@]}" || status=$?
    $list && continue
    # Exit codes of cargo-mutants: 2 missed mutants, 3 only timeouts, 4 the unmutated tree fails.
    case $status in
        0) ;;
        2) missed_any=true ;;
        3) echo "Hinweis: Zeitüberschreitungen (meist eine Endlosschleife, die ein Test bemerkt) – siehe $out/$c/mutants.out/timeout.txt" ;;
        *) failed=true ;;
    esac
    for kind in caught missed timeout unviable; do
        n=$(cat "$out/$c/mutants.out/$kind.txt" 2>/dev/null | grep -c .) || true
        printf '  %-9s %s\n' "$kind" "$n"
    done
    m=$out/$c/mutants.out/missed.txt
    if [ -s "$m" ]; then
        echo "  Überlebt (kein Test bemerkt die Änderung):"
        sed 's/^/    /' "$m"
    fi
done
$list && exit 0
if $failed; then
    echo "FEHLER: cargo mutants ist abgebrochen (z. B. Tests schon ohne Mutation rot) – Logs in $out/<crate>/mutants.out/log" >&2
    exit 1
fi
if $missed_any; then
    if [ "$mode" = diff ]; then
        echo "Überlebende Mutanten in geänderten Zeilen: Test ergänzen oder, falls gleichwertig, mit Begründung in .cargo/mutants.toml ausschließen." >&2
        exit 1
    fi
    echo "Überlebende Mutanten: siehe oben."
fi
exit 0
}
