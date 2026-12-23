#!/usr/bin/env bash
# NativeWire.Checked must be on LEAN_PATH.
set -euo pipefail
src=$(dirname "$(realpath "$0")")
root=$(realpath "$1")
mkdir -- "$2"
cd "$2"
cp -R "$src/WordDigits" .
python3 "$src/project.py" "$root"
sha256sum -c <<'END'
c62fbb24dfabc732b4b1077f709b41073e8de34674a2bd01ae618b95256f6f8e  src.rs
END
charon rustc --sysroot default --preset=aeneas --start-from crate::pair --dest-file word_digits.llbc -- --crate-type lib --crate-name word_digits --edition 2024 --target x86_64-unknown-linux-gnu -C opt-level=3 -C overflow-checks=yes src.rs
aeneas -backend lean -namespace WordDigits -loops-to-rec -warnings-as-errors -abort-on-error -no-progress-bar -split-files -dest . word_digits.llbc
cmp Types.lean WordDigits/Types.lean
cmp Funs.lean WordDigits/Funs.lean
if [[ ${V5_PROJECTION_ONLY:-0} == 1 ]]; then exit 0; fi
export LEAN_PATH="$PWD:$LEAN_PATH"
for f in Types FunsExternal Funs Pascal Binomial Slot Scan Stages Digits Pair Plan Native Audit; do
  lean -t0 -DautoImplicit=false -DrelaxedAutoImplicit=false -o "WordDigits/$f.olean" "WordDigits/$f.lean"
done
leanchecker -v WordDigits
leanchecker --fresh -v WordDigits.Audit
