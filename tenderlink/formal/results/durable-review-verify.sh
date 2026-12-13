#!/bin/sh
# Run from the reviewer worktree root, under the shared memory/performance lock.
# Writes only NEW local build directories. No author oleans or tool installation.
set -eu
ulimit -v 4194304
WORK="$PWD/tenderlink/formal/results/durable-review-work"
L=/var/tmp/d28-unbounded-20261129/tenderlink/formal/results/unbounded-toolchain/lean-4.19.0-linux
FINAL="$WORK/lean-verified"
mkdir "$FINAL"
cp "$WORK/lean/durability_unbounded.lean" "$FINAL/durability_unbounded.lean"
export LEAN_PATH="$FINAL"
unset LEAN_SRC_PATH
date -u +%FT%TZ
"$L/bin/lean" --version
sha256sum "$L/bin/lean" "$L/lib/lean/libleanshared.so" \
  "$L/lib/lean/Std.olean" "$L/lib/lean/Init.olean" "$L/lib/lean/Lean.olean" \
  "$FINAL/durability_unbounded.lean" tenderlink/formal/durable_review.lean
if grep -nE '(^|[^[:alnum:]_])(axiom|sorry|admit|unsafe|native_decide|implemented_by|extern)([^[:alnum:]_]|$)' \
  "$FINAL/durability_unbounded.lean" tenderlink/formal/durable_review.lean; then
  echo PROOF_BYPASS_TOKEN_FOUND
  exit 1
fi
echo NO_PROOF_BYPASS_TOKEN_FOUND
set -x
"$L/bin/lean" -t0 -j2 --root="$FINAL" -o "$FINAL/durability_unbounded.olean" \
  "$FINAL/durability_unbounded.lean"
"$L/bin/lean" -t0 -j2 tenderlink/formal/durable_review.lean
set +x
echo COHERENT_FRESH_SOURCE_LEAN_PASS
python3 - <<'PY'
import hashlib
import json
from pathlib import Path
import subprocess
root = Path.cwd()
records = json.loads((root / 'tenderlink/formal/results/durable-review-input-pins.json').read_text())
authors = {
    '931602e32da9e4738a47bbf8e5b6e8c50c4f62d2': Path('/var/tmp/d28-durability2-20261129'),
    '8e1e0f584ec7e2368f1087977e8b3b3566e5acf9': Path('/var/tmp/d28-rust-arithmetic-20261129'),
}
for record in records:
    commit, name, expected = (record[k] for k in ('commit', 'path', 'sha256'))
    frozen = subprocess.check_output(['git', 'show', f'{commit}:{name}'])
    assert hashlib.sha256(frozen).hexdigest() == expected
    assert (authors[commit] / name).read_bytes() == frozen, name
    print('INPUT_STILL_IDENTICAL', expected, name)
print('INPUT_STABILITY_PASS', len(records))
PY
date -u +%FT%TZ
