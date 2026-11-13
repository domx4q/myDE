#!/usr/bin/env python3
"""Writes THIRD-PARTY-LICENSES.txt for one build of a myDE program: every crate linked into it
with its license files (identical texts printed once), then dist/licenses/*.txt for what cargo
does not list (Rust std, musl for musl targets, keymaps).

  scripts/third-party.py OUT [-p myde] [--features klausur] [--target x86_64-unknown-linux-musl]
"""
import argparse
import json
import pathlib
import re
import subprocess

repo = pathlib.Path(__file__).resolve().parent.parent
ap = argparse.ArgumentParser()
ap.add_argument("out")
ap.add_argument("-p", "--package", default="myde")
ap.add_argument("--features", default="klausur")
ap.add_argument("--target", default="x86_64-unknown-linux-musl")
args = ap.parse_args()

cargo = ["cargo", "--quiet", "--locked"]
manifest = ["--manifest-path", str(repo / "Cargo.toml")]
# Normal edges only: build scripts and proc macros run at compile time and are not in the program.
tree = subprocess.run(
    cargo[:1] + ["tree", *cargo[1:], *manifest, "-p", args.package, "--no-default-features",
                 "--features", args.features, "--target", args.target, "-e", "normal",
                 "--prefix", "none", "-f", "{p}"],
    check=True, capture_output=True, encoding="utf-8").stdout
linked = set()
for line in tree.splitlines():
    m = re.match(r"(\S+) v(\S+)( \(proc-macro\))?", line)
    if m and not m.group(3):
        linked.add((m.group(1), m.group(2)))
meta = json.loads(subprocess.run(
    cargo[:1] + ["metadata", *cargo[1:], *manifest, "--format-version", "1",
                 "--filter-platform", args.target],
    check=True, capture_output=True, encoding="utf-8").stdout)
own = set(meta["workspace_members"])

LICENSE_FILE = re.compile(r"^(licen[cs]e|copying|copyright|notice|unlicense)", re.I)
groups = {}  # license text -> crates using it
count = 0
for pkg in sorted(meta["packages"], key=lambda p: (p["name"], p["version"])):
    if (pkg["name"], pkg["version"]) not in linked or pkg["id"] in own:
        continue
    head = f'{pkg["name"]} {pkg["version"]} – {pkg.get("license") or "?"}'
    if pkg.get("repository"):
        head += f'  {pkg["repository"]}'
    root = pathlib.Path(pkg["manifest_path"]).parent
    files = sorted(f for f in root.iterdir() if f.is_file() and LICENSE_FILE.match(f.name))
    if not files:
        raise SystemExit(f"keine Lizenzdatei in {root}")
    count += 1
    for f in files:
        groups.setdefault(f.read_text(encoding="utf-8", errors="replace").strip(), []).append(head)

# UTF-8 whatever the locale: cargo, the license files and the output all are.
with open(args.out, "w", encoding="utf-8") as out:
    out.write(f"Third-party software in {args.package} (features: {args.features}, "
              f"target: {args.target})\n\n")
    extra = sorted((repo / "dist" / "licenses").glob("*.txt"))
    if "musl" not in args.target:  # glibc is linked dynamically, from the system
        extra = [f for f in extra if f.name != "musl.txt"]
    out.write(f"{count} crates from crates.io, then: "
              + ", ".join(f.read_text(encoding="utf-8").split(" (")[0] for f in extra) + ".\n")
    for text, crates in groups.items():
        out.write("\n" + "=" * 78 + "\n" + "\n".join(dict.fromkeys(crates)) + "\n" + "-" * 78 + "\n")
        out.write(text + "\n")
    for f in extra:
        out.write("\n" + "=" * 78 + "\n" + f.read_text(encoding="utf-8").strip() + "\n")
