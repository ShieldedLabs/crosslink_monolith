# Active call selector

Use the bundle output on LEAN_PATH. The proof uses RustField.EqTable
and RustXmm.Bridge, together with their imports.

```sh
bash check.sh /absolute/path/to/engine /new/scratch/directory
```

The script copies the active_weight body verbatim from src/flat/mod.rs,
checks its hash together with the extraction wrapper, and checks the
pinned field files. The native test compares the indexed loop with the
iterator implementation and a direct sum of equality weights for every
prefix in four families of points of lengths zero through eleven. Charon
and Aeneas generate the Types and Funs modules, which must match the
checked files byte for byte.

RustActive.active_correct proves successful execution for every
represented point of length below the platform word width and every
count up to and including the full cube. The result is the exact
sum of atIndex values used by FlatProtocol.Algebra.compression.
RustActive.loop_ok proves each actual index, shift, parity branch,
increment and recursive call. The extracted addition is checked directly.
The external multiplication calls the previously checked XMM product.

ScalarBridge.scan_eq specializes the boundary scan from HashSelector to
machine elements without requiring an abstract field premise. The invariant
is a prefix of ones followed by the accumulated boundary coefficient and
then zeros. ScalarBridge.prefix_pairs cancels complete pairs and
ScalarBridge.prefix_full handles the all-active shortcut.

The result assumes the supplied point and count. It leaves their derivation
from the transcript and statement to the caller. The translation and XMM
hardware assumptions from the prerequisite package still apply.
