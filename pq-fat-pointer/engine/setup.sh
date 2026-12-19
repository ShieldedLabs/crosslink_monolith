#!/usr/bin/env bash
# Build against a pinned checkout without changing Cargo's shared git cache.
set -euo pipefail
cd "$(dirname "$0")"
rev=029b584a0d74aa62dd1868b7aabda2a5ed406f16
if [[ ! -d upstream/.git ]]; then
    if [[ -e upstream ]]; then
        echo "Existing upstream directory is not a leanVM checkout" >&2
        exit 1
    fi
    git init --quiet upstream
    git -C upstream fetch --depth=1 "${LEANVM_SOURCE:-https://github.com/leanEthereum/leanVM.git}" "$rev"
    git -C upstream checkout --quiet --detach FETCH_HEAD
fi
if [[ $(git -C upstream rev-parse HEAD) != "$rev" ]]; then
    echo "Unexpected leanVM revision in engine/upstream" >&2
    exit 1
fi
# flat.patch touches context lines in leanvm.patch. Check it first.
if ! git -C upstream apply --reverse --check ../flat.patch 2>/dev/null; then
    if ! git -C upstream apply --reverse --check ../leanvm.patch 2>/dev/null; then
        git -C upstream apply --check ../leanvm.patch
        git -C upstream apply ../leanvm.patch
    fi
    git -C upstream apply --check ../flat.patch
    git -C upstream apply ../flat.patch
fi
if ! git -C upstream apply --reverse --check ../recursion.patch 2>/dev/null; then
    git -C upstream apply --check ../recursion.patch
    git -C upstream apply ../recursion.patch
fi
if ! git -C upstream apply --reverse --check ../whir.patch 2>/dev/null; then
    git -C upstream apply --check ../whir.patch
    git -C upstream apply ../whir.patch
fi
