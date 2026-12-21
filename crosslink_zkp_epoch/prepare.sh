#!/usr/bin/env bash
# Checks out Epoch and the BLINCS reference beside this repository, at the revisions this crate
# was written against, and applies epoch_local.patch to Epoch. Safe to run again.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
dest="$here/../../epoch_measure"
mkdir -p "$dest"

checkout() {
    local name="$1" rev="$2"
    if [ ! -d "$dest/$name/.git" ]; then
        git clone "https://github.com/ShieldedLabs/$name" "$dest/$name"
    fi
    if [ "$(git -C "$dest/$name" rev-parse HEAD)" != "$rev" ]; then
        git -C "$dest/$name" checkout --detach "$rev"
    fi
}

checkout epoch-joinsplit dc0f1961937b4b32773eff8c93fa55faf8b69b10
checkout blincs-paper 9823330ce6b0c512a507ab623e3b73f7960134cb

if git -C "$dest/epoch-joinsplit" apply --check --reverse "$here/epoch_local.patch" 2>/dev/null; then
    echo "epoch_local.patch is already applied."
else
    git -C "$dest/epoch-joinsplit" apply "$here/epoch_local.patch"
    echo "Applied epoch_local.patch."
fi
