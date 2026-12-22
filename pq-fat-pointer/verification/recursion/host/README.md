# Rust arithmetic used by the recursive circuit

[Human questions REC-10, REC-11 and REC-14](../REVIEW.md) · [Printed statements](declarations.txt) · [Lean proof](HostProof.lean)

The [projection](project.py) copies the full [BLAKE3 flags function](../../../engine/proof-hash/src/lib.rs) and selects expressions from [the recursive tree](../../../engine/src/flat/recursion/tree.rs). Read the small [projected Rust file](geometry.rs) against those two sources. The projection treats lengths, indices and struct fields as explicit parameters.

| Rust operation | Aeneas result |
| --- | --- |
| `flags` | For every pair of boolean inputs, the complete translated function returns exactly the keyed single-chunk control word. |
| `build`, `shape` | At widths 48 or 64 and any positive row length through that width, the omitted blocks, retained blocks and leading zero count agree with [the common layout](../RecLayout.lean). |
| `control`, `witness` | The constraint writer and the witness builder return the same flag for the same retained leaf block, including at a nonzero offset following omitted blocks. Every internal node receives both terminal and start flags. |
| `sibling`, `projection` | A digest half uses the intended columns. Each retained row word targets the specified row and column within the stated limits. |

The theorems establish successful execution of the translated expressions under the stated input bounds, including checked arithmetic. The field representation and compression gates require separate proofs. The projection omits the enclosing loops, vector accesses, allocations, pointer identity, choice of inputs to each call site and application of constraints. Source selection, rustc, Charon, Aeneas and their interpretation of machine operations are trust boundaries. A compiler or execution correspondence theorem is still needed for a deployed binary.

## Replay

Prepare the pinned tools and dependencies described in the [Rust verification guide](../../rust/README.md). From this directory use new absolute paths.

```sh
python3 -B project.py /tmp/recursive-projection
bash ../kernel.sh /tmp/recursive-host-dev leap host
bash ../kernel.sh /tmp/recursive-host-official stock host
cmp declarations.txt /tmp/recursive-host-official/audit.log
```

The first command checks the tools and Lean backend, regenerates the Rust file, runs Charon and Aeneas, and compares the generated [Lean model](Geometry.lean) and [evidence](projection.json) byte for byte. The Leap command is optional. The official command independently builds and replays the checked translation, shared definitions and proofs.
