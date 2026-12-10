#!/usr/bin/env bash
# Measures what each feature adds to the exam program (Spec 11.1) and writes docs/features.md.
# Builds the release binary once with all features of the preset "klausur", once without any and
# once without each feature (a feature that needs it goes too). Takes a few minutes.
set -euo pipefail
cd "$(dirname "$0")/.."
target=x86_64-unknown-linux-musl
dir=target/feature-sizes
all=(lsp format templates run terminal find-in-path notes media debugger)
langs=(lang-cpp lang-rust lang-python lang-shell lang-go lang-js lang-java lang-data lang-sql)
# Everyday functions outside the exam preset.
extras=(git vim)
# Features that need another one (Cargo would add it back).
needs_of() {
    case $1 in
    media) echo notes ;;
    debugger) echo run ;;
    *) echo "" ;;
    esac
}
build() {
    CARGO_TARGET_DIR=$dir cargo build --release --target $target -p myde -q --no-default-features --features "$*"
    stat -c %s "$dir/$target/release/myde"
}
full=$(build "${all[*]}")
overview=$("$dir/$target/release/myde" --features)
none=$(build "")
rows=()
for f in "${all[@]}"; do
    rest=()
    for g in "${all[@]}"; do
        if [ "$g" != "$f" ] && [ "$(needs_of "$g")" != "$f" ]; then
            rest+=("$g")
        fi
    done
    size=$(build "${rest[*]}")
    label=$(printf '%s\n' "$overview" | awk -v f="$f" '$1 == f { $1 = $2 = $3 = ""; sub(/^ +/, ""); print; exit }')
    gone=$f
    for g in "${all[@]}"; do
        if [ "$(needs_of "$g")" = "$f" ]; then gone="$gone + $g"; fi
    done
    # The file grows in 4 KB steps (segment alignment): smaller differences do not show.
    saved=$(((full - size + 512) / 1024))
    if [ "$saved" -lt 4 ]; then saved="unter 4"; fi
    rows+=("| \`$gone\` | ${label%%:*} | $saved KB |")
    echo "ohne $gone: $size Bytes"
done
langrows=()
for l in "${langs[@]}"; do
    size=$(build "${all[*]} $l")
    name=$(printf '%s\n' "$overview" | awk -v f="$l" '$1 == f { $1 = $2 = ""; sub(/^ +/, ""); print; exit }')
    added=$(((size - full + 512) / 1024))
    if [ "$added" -lt 4 ]; then added="unter 4"; fi
    langrows+=("| \`$l\` | $name | $added KB |")
    echo "mit $l: $size Bytes"
done
extrarows=()
for e in "${extras[@]}"; do
    size=$(build "${all[*]} $e")
    label=$(printf '%s\n' "$overview" | awk -v f="$e" '$1 == f { $1 = $2 = $3 = ""; sub(/^ +/, ""); print; exit }')
    added=$(((size - full + 512) / 1024))
    if [ "$added" -lt 4 ]; then added="unter 4"; fi
    extrarows+=("| \`$e\` | ${label%%:*} | $added KB |")
    echo "mit $e: $size Bytes"
done
all_langs=$(build "${all[*]} ${langs[*]} ${extras[*]}")
{
    echo "# Funktionen und Programmgröße"
    echo
    echo "Gemessen mit \`scripts/feature-sizes.sh\` am $(date +%F) (Release, musl, \`opt-level = \"z\"\`, LTO)."
    echo "Neu messen nach größeren Änderungen. Was eingebaut und eingeschaltet ist, zeigt \`myde --features\`."
    echo
    echo "| | Bytes |"
    echo "|---|---|"
    echo "| Voreinstellung \`klausur\` (alle Funktionen) | $full |"
    echo "| ohne alle Funktionen (nur der Kern) | $none |"
    echo
    echo "| Weggelassen | Funktion | Programm kleiner um |"
    echo "|---|---|---|"
    printf '%s\n' "${rows[@]}"
    echo
    echo "Sprachen außer C (Voreinstellung \`alltag\`), jeweils zusätzlich zu \`klausur\`:"
    echo
    echo "| Sprache | Umfang | Programm größer um |"
    echo "|---|---|---|"
    printf '%s\n' "${langrows[@]}"
    echo
    echo "Weitere Funktionen nur in \`alltag\`, jeweils zusätzlich zu \`klausur\`:"
    echo
    echo "| Feature | Funktion | Programm größer um |"
    echo "|---|---|---|"
    printf '%s\n' "${extrarows[@]}"
    echo "| alles zusammen (\`alltag\`) | | $(((all_langs - full + 512) / 1024)) KB |"
    echo
    echo "Die Summe der Zeilen ist kleiner als der Unterschied zwischen beiden Programmen: Code, den"
    echo "mehrere Funktionen gemeinsam nutzen (z. B. Terminal und Run das Konsolenfenster), fällt erst weg,"
    echo "wenn keine ihn mehr braucht. Die Datei wächst in Schritten von 4 KB."
    echo
    echo "Bauen ohne einzelne Funktionen:"
    echo
    echo '```sh'
    echo 'MYDE_FEATURES="lsp run terminal notes" scripts/release.sh   # Archiv'
    echo 'cargo build --release --no-default-features --features "lsp run"   # nur das Programm'
    echo '```'
    echo
    echo "Abschalten ohne neu zu bauen: \`config.toml\`, Abschnitt \`[features]\` (z. B. \`terminal = false\`)."
} > docs/features.md
echo "docs/features.md geschrieben (alle: $full Bytes, ohne alle: $none Bytes)"
