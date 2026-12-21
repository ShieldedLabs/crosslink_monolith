#!/usr/bin/env bash
# Make a disposable copy with the pinned leanVM patches. The driver lives
# inside the private tree module in this copy only.
set -euo pipefail
here=$(realpath "$(dirname "$0")")
root=$(realpath "$here/../..")
if [[ $# != 1 || $1 != /* || $1 == *:* ]]; then
  echo "usage: bash prepare.sh NEW_ABSOLUTE_DIRECTORY" >&2
  exit 2
fi
mkdir -- "$1"
work=$(realpath "$1")
mkdir -p "$work/src" "$work/crosslink_zkp_epoch/src"
cp "$root/../crosslink_zkp_epoch/src/blincs.rs" "$work/crosslink_zkp_epoch/src/"
cd "$root"
git ls-files -z -- engine blincs lean native-blake3 statement formal |
    tar -cf - --null -T - | tar -xf - -C "$work/src"
cd "$work/src/engine"
if [[ -d "$root/engine/upstream/.git" ]]; then
  export LEANVM_SOURCE="$root/engine/upstream"
fi
bash setup.sh
(cd upstream && sha256sum -c "$here/upstream.sha256")
# Record exactly what the production seed function hashes. No control flow
# or data returned to the caller changes on a successful test invocation.
python3 -B - <<'PY'
from pathlib import Path
path = Path("src/flat/recursion.rs")
src = path.read_text()
line = "    Ok(Digest(proof_hash::hash(&proof_hash::MERGE, &bytes)))"
if src.count(line) != 1:
    raise ValueError("Unexpected merge seed call")
hook = """    #[cfg(test)]
    if let Some(path) = std::env::var_os("REC_SEED") {
        std::fs::write(path, &bytes)?;
    }
"""
path.write_text(src.replace(line, hook + line))
PY
cp "$here/cases.rs" src/flat/recursion/cases.rs
printf '\n#[cfg(test)]\n#[path = "cases.rs"]\nmod recursion_agreement;\n' >> src/flat/recursion/tree.rs
