#!/usr/bin/env bash
# WordDigits.Native must be on LEAN_PATH.
set -euo pipefail
src=$(dirname "$(realpath "$0")")
root=$(realpath "$1")
mkdir -- "$2"
cd "$2"
cp -R "$src/DigestWindow" .
python3 "$src/project.py" "$root"
sha256sum -c <<'END'
df01ad5c34505c51c83746a4ef1ecc398533e5f0c59f52b6333999b9b0598b4e  src.rs
END
charon rustc --sysroot default --preset=aeneas --start-from crate::tree --start-from crate::leaf --dest-file digest_window.llbc -- --crate-type lib --crate-name digest_window --edition 2024 --target x86_64-unknown-linux-gnu -C opt-level=3 -C overflow-checks=yes src.rs
aeneas -backend lean -namespace DigestWindow -loops-to-rec -warnings-as-errors -abort-on-error -no-progress-bar -split-files -dest . digest_window.llbc
cmp Types.lean DigestWindow/Types.lean
cmp Funs.lean DigestWindow/Funs.lean
if [[ ${V5_PROJECTION_ONLY:-0} == 1 ]]; then exit 0; fi
export LEAN_PATH="$PWD:$LEAN_PATH"
for f in Types Funs Words Tree Window Leaf Forest Fixed Signature Native Audit; do
  lean -t0 -DautoImplicit=false -DrelaxedAutoImplicit=false -o "DigestWindow/$f.olean" "DigestWindow/$f.lean"
done
leanchecker -v DigestWindow
leanchecker --fresh -v DigestWindow.Audit
