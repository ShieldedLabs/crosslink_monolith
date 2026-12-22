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
patch_applied() {
    git -C upstream apply --reverse --check "../$1" 2>/dev/null
}

apply_once() {
    if ! patch_applied "$1"; then
        git -C upstream apply --check "../$1"
        git -C upstream apply "../$1"
    fi
}

# In each pair the second patch changes context in the first. Check
# the second first so both fresh and previously patched trees work.
if ! patch_applied host-clmul.patch && ! patch_applied blake3-whir.patch; then
    if ! patch_applied flat.patch; then
        apply_once leanvm.patch
        apply_once flat.patch
    fi
    apply_once recursion.patch
fi
if ! patch_applied x86-whir.patch && ! patch_applied arm-whir.patch; then
    apply_once whir.patch
    apply_once arm-whir.patch
fi
# The GPU patch adds words.rs and changes the earlier codeword patches.
# The zeroed stack patch extends that file, so check it first on a rerun.
if ! patch_applied stack-zeroed.patch && ! patch_applied gpu-merkle.patch; then
    apply_once whir-prefault.patch
    apply_once whir-lanes.patch
fi
for patch in x86-whir.patch vm-pages.patch arm-bitfold.patch arm-keccak.patch; do
    apply_once "$patch"
done
# Also accepts an existing checkout with the mixed-hash patches.
if ! patch_applied host-clmul.patch; then
    apply_once blake3-whir.patch
    apply_once host-clmul.patch
fi
# The GPU hasher reads the kept codeword, so it goes after the BLAKE3 patch.
if ! patch_applied stack-zeroed.patch; then
    apply_once gpu-merkle.patch
    apply_once stack-zeroed.patch
fi
# Apply the Apple CPU paths after the stack and Merkle interfaces above.
# The projector extends the same files. Its reverse check identifies a
# tree that already has both patches.
if ! patch_applied apple-projection.patch; then
    apply_once apple-whir.patch
    apply_once apple-projection.patch
fi
# Each transcript patch changes its predecessor's method context. Check
# the newest first to accept fresh, cursor-only and scalar-only trees.
if ! patch_applied tape-portable-hash.patch; then
    if ! patch_applied tape-opening.patch && ! patch_applied tape-climb.patch; then
        if ! patch_applied tape-paths.patch; then
            if ! patch_applied tape-leaves.patch && ! patch_applied tape-merkle.patch && ! patch_applied tape-digest.patch; then
                if ! patch_applied tape-scalar.patch; then
                    apply_once tape-cursor.patch
                    apply_once tape-scalar.patch
                fi
                apply_once tape-digest.patch
            fi

            # The level helper replaces the inner loop modified by tape-digest.patch.
            apply_once tape-bulk.patch
            if ! patch_applied tape-leaves.patch; then
                apply_once tape-merkle.patch
            fi
            apply_once tape-samples.patch
            apply_once tape-leaves.patch
            apply_once tape-paths.patch
        fi
        apply_once tape-climb.patch
    fi
    apply_once tape-opening.patch
    apply_once tape-portable-hash.patch
fi

# Checked standalone v5 equation controller.
if ! patch_applied checked-claims.patch; then
    if ! patch_applied checked-vectors.patch; then
        if ! patch_applied checked-domain.patch; then
            if ! patch_applied checked-reads.patch; then
                if ! patch_applied checked-final.patch; then
                    if ! patch_applied checked-fold.patch; then
                        apply_once checked-whir.patch
                        apply_once checked-fold.patch
                    fi
                    apply_once checked-final.patch
                fi
                apply_once checked-reads.patch
            fi
            apply_once checked-domain.patch
        fi
        apply_once checked-vectors.patch
    fi
    apply_once checked-claims.patch
fi

# Keep 48 full lanes and one extra lane for large tier-zero Intel parents.
apply_once intel-parent-lanes.patch

# Retry only from the immutable message or retained codeword.
apply_once metal-recovery.patch

# Keep the standalone ring switch loops directly extractable.
apply_once ring-verified-loops.patch
