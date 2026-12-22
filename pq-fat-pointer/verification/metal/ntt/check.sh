#!/bin/sh
# Elaborate the NTT kernel model with the stock Lean toolchain in a new directory,
# replay it with leanchecker, and compare the model's runs with the Rust reference.
# Portable sh: macOS and Linux. No Lake, no Mathlib, no network.
set -eu
here=$(cd "$(dirname "$0")" && pwd -P)
root=$(cd "$here/../../.." && pwd -P)
if [ $# -ne 1 ]; then
    echo "usage: sh check.sh NEW_ABSOLUTE_DIRECTORY" >&2
    exit 2
fi
case $1 in /*) ;; *) echo "expected an absolute path" >&2; exit 2 ;; esac
mkdir "$1"
work=$(cd "$1" && pwd -P)
if command -v sha256sum >/dev/null 2>&1; then sum="sha256sum"; else sum="shasum -a 256"; fi
(cd "$root" && $sum -c "$here/source.sha256" >/dev/null)
unset LEAN_PATH LEAN_SRC_PATH LEAN_SYSROOT LEAN LEAN_CC LAKE LEAP_HOME
ELAN_TOOLCHAIN=$(cat "$here/lean-toolchain")
export ELAN_TOOLCHAIN
bin=$(dirname "$(elan which lean)")
"$bin/lean" --version | tee "$work/version.log"
mkdir "$work/lean"
cp "$here"/*.lean "$work/lean/"
cd "$work/lean"
export LEAN_PATH="$work/lean"
for name in NttField NttComm NttSchedule NttPass NttGrid NttTwiddle NttTranspose NttCompose SumcheckIndex; do
    "$bin/lean" -o "$name.olean" "$name.lean" > "$work/$name.log" 2>&1 || { cat "$work/$name.log"; exit 1; }
    if [ -s "$work/$name.log" ]; then cat "$work/$name.log"; echo "unexpected output from $name" >&2; exit 1; fi
done
"$bin/lean" -o NttAudit.olean NttAudit.lean > "$work/audit.log"
if grep -q "sorryAx" "$work/audit.log"; then echo "sorry found" >&2; exit 1; fi
cmp "$here/declarations.txt" "$work/audit.log"
"$bin/leanchecker" --fresh -v NttAudit > "$work/replay.log" 2>&1 || { cat "$work/replay.log"; exit 1; }
grep -Fxq "replaying NttAudit with --fresh" "$work/replay.log"
"$bin/lean" --run NttCases.lean > "$work/lean.txt"
cmp "$here/cases.txt" "$work/lean.txt"
for f in "$here"/*.lean; do cmp "$f" "$work/lean/$(basename "$f")"; done
if [ "$(uname -s)" = Darwin ] && command -v cargo >/dev/null 2>&1; then
    mkdir "$work/rust"
    cp "$here/Cargo.toml" "$here/Cargo.lock" "$here/cases.rs" "$work/rust/"
    sed "s|\.\./\.\./\.\./engine/metal|$root/engine/metal|" "$here/Cargo.toml" > "$work/rust/Cargo.toml"
    (cd "$work/rust" && CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$work/target}" cargo run --release --quiet --locked --bin cases > "$work/rust.txt")
    cmp "$work/lean.txt" "$work/rust.txt"
    rust="The Rust scalar reference printed the same 8 lines."
else
    rust="The Rust reference was NOT run here (it needs macOS and cargo); cases.txt was compared with Lean only."
fi
(cd "$root" && $sum -c "$here/source.sha256" >/dev/null)
echo "NTT kernel model checked: declarations match, leanchecker --fresh passed, 8 Lean cases match cases.txt. $rust No GPU ran."
