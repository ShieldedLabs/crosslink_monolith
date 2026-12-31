#!/usr/bin/env bash
# LEAN_PATH must contain RustField.EqTable and FlatProtocol for the chosen profile.
set -euo pipefail
src=$(dirname "$(realpath "$0")")
root=$(realpath "$1")
mkdir -- "$2"
cd "$2"
cp -R "$src/FlatLink" .
cp "$src/probe.rs" .
python3 "$src/project.py" "$root"
sha256sum -c "$src/source.sha256"
rustc --edition=2024 -D warnings -C overflow-checks=yes probe.rs
./probe
export LEAN_PATH="$PWD:$LEAN_PATH"
mods=(Table Events Controller Audit)
if [[ "${3:-}" == --compact-v5 ]]; then mods+=(PathBridge PathAudit); fi
for mod in "${mods[@]}";do
  lean -t0 -DautoImplicit=false -DrelaxedAutoImplicit=false -o FlatLink/$mod.olean FlatLink/$mod.lean
done
leanchecker -v "${mods[@]/#/FlatLink.}"
leanchecker --fresh -v FlatLink.Audit
