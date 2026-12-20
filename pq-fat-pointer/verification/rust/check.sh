#!/usr/bin/env bash
# Re-extract from the exact source, then rebuild and replay the local proof
# closure in an empty official Lean workspace. Keep it for downstream
# composition checks only when --work-dir is requested.
set -euo pipefail
cd "$(dirname "$0")"
root=$PWD
work=
fresh=false
while (( $# )); do
  case "$1" in
    --work-dir) work=${2:?missing --work-dir argument}; shift 2 ;;
    --replay-imports) fresh=true; shift ;;
    *) echo "usage: $0 [--work-dir NEW_ABSOLUTE_PATH] [--replay-imports]" >&2; exit 2 ;;
  esac
done
if [[ -n "$work" ]]; then
  case "$work" in /*) ;; *) echo 'work directory must be absolute' >&2; exit 2 ;; esac
  mkdir -- "$work"
else
  work=$(mktemp -d)
  trap 'rm -rf -- "$work"' EXIT
fi

./extract.sh --check

cd "$root/proofs"
unset LEAN_PATH LEAN_SRC_PATH LEAN_SYSROOT LEAN LEAN_CC LAKE LEAP_HOME
export ELAN_TOOLCHAIN
ELAN_TOOLCHAIN=$(<lean-toolchain)
bin=$(dirname "$(elan which lean)")
export PATH="$bin:$PATH" CI=true
export LEAN_NUM_THREADS=${LEAN_NUM_THREADS:-4}
export LAKE_ARTIFACT_CACHE=false LAKE_CACHE_DIR="$work/cache"
"$bin/lean" --version

# Resolve upstream dependencies once. No local .olean or Leap artifact
# enters the fresh workspace, even when proofs/.lake/build exists.
if [[ ! -d .lake/packages/aeneas || ! -d .lake/packages/mathlib ]]; then
  "$bin/lake" build Aeneas
fi
python3 - <<'PY'
import json
from pathlib import Path
from subprocess import check_output, run
import tomllib

expected = "5a392f4b80a4d0d05abc240eb2a7fa70622a9a35"
config = tomllib.loads(Path("lakefile.toml").read_text())
if [d["rev"] for d in config["require"] if d["name"] == "aeneas"] != [expected]:
    raise SystemExit("The Lean backend must match the Aeneas extraction release.")
packages = json.loads(Path("lake-manifest.json").read_text())["packages"]
if [p["rev"] for p in packages if p["name"] == "aeneas"] != [expected]:
    raise SystemExit("Unexpected Aeneas revision in lake-manifest.json")
for package in packages:
    folder = Path(".lake/packages") / package["name"]
    if check_output(["git", "rev-parse", "HEAD"], cwd=folder, text=True).strip() != package["rev"]:
        raise SystemExit(f"Wrong Lean dependency revision in {folder}")
    if run(["git", "diff", "--quiet", "HEAD", "--"], cwd=folder).returncode:
        raise SystemExit(f"Modified Lean dependency in {folder}")
PY
cp lean-toolchain lake-manifest.json lakefile.toml ./*.lean "$work/"
mkdir -p "$work/Pilot" "$work/.lake"
cp Pilot/*.lean "$work/Pilot/"
ln -s "$root/proofs/.lake/packages" "$work/.lake/packages"
cd "$work"
"$bin/lake" build --no-cache
"$bin/lake" env printenv LEAN_PATH > lean.path
out=.lake/build/lib/lean
"$bin/lake" env "$bin/lean" -t0 -o "$out/RustAudit.olean" RustAudit.lean | tee audit.log

# Detect an unregistered source, a skipped library or a module missing
# from replay. Restrict the set to this project, excluding dependencies.
python3 - "$root/proofs" "$out" <<'PY'
from pathlib import Path
import os
import sys

files = set()
for folder, dirs, names in os.walk(sys.argv[1]):
    dirs[:] = [d for d in dirs if d != ".lake"]
    for name in names:
        if name.endswith(".lean"):
            path = (Path(folder) / name).relative_to(sys.argv[1])
            files.add(".".join(path.with_suffix("").parts))
out = Path(sys.argv[2])
built = {".".join(p.relative_to(out).with_suffix("").parts)
         for p in out.rglob("*.olean")}
audit = [line.split()[2:] for line in Path("audit.log").read_text().splitlines()
         if line.startswith("Audited modules ")]
if files != built:
    sys.exit(f"Roster source/build mismatch: {sorted(files ^ built)}")
if len(audit) != 1 or sorted(audit[0]) != sorted(files - {"RustAudit"}):
    sys.exit("Roster audit and local modules disagree")
Path("replay.modules").write_text("\n".join(sorted(built)) + "\n")
PY
mapfile -t modules < replay.modules
"$bin/lake" env "$bin/leanchecker" -v "${modules[@]}" 2>&1 | tee replay.log
for module in "${modules[@]}"; do grep -Fxq "replaying $module" replay.log; done
if "$fresh"; then
  "$bin/lake" env "$bin/leanchecker" --fresh -v RustAudit 2>&1 | tee imports.log
  grep -Fxq 'replaying RustAudit with --fresh' imports.log
fi
echo "Passed the Rust roster extraction, official Lean build, axiom audit and replay."
