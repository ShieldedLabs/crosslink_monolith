#!/usr/bin/env bash
# Prepare the source revision used by the archived flat protocol studies.
set -euo pipefail
here=$(realpath "$(dirname "$0")")
root=$(realpath "$here/../../../..")
dest=$1
rev=bb8f306835d56ab703918028e5f28f6af8fca9dc
git -C "$root" archive "$rev" -- \
    pq-fat-pointer/{engine,statement,lean,blincs,native-blake3} crosslink_zkp_epoch/src/blincs.rs |
    tar -xf - -C "$dest"
cd "$dest/pq-fat-pointer/engine"
bash setup.sh
sha256sum --quiet -c "$here/../engine.sha256"
