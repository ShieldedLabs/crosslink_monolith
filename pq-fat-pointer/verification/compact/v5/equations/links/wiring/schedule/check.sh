#!/usr/bin/env bash
# Run with the compiled FlatProtocol module on LEAN_PATH.
set -euo pipefail
src=$(dirname "$(realpath "$0")")
root=$(realpath "$1")
mkdir -- "$2"
cd "$2"
mkdir src
cp "$src"/{Cargo.toml,Cargo.lock,Schedule.lean} .
cp "$src/src/main.rs" src/
python3 "$src/project.py" "$root"
sha256sum -c "$src/source.sha256"
python3 "$src/cases.py"
lean --run Schedule.lean > model.txt
RAYON_NUM_THREADS=2 cargo run --offline --locked -j2 > rust.txt
cmp model.txt rust.txt
awk 'NF==2 { if ($1!=561)exit 1; calls+=$1; cases++; rules+=$2 }
     END { print cases " cases, " calls " calls, " rules " ordered assignments" }' model.txt
