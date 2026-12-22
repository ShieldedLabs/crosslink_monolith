# x86 and Apple GKR arithmetic

The [machine adapter](GkrMachine/Adapter.lean) supplies the translated
arithmetic for the gate weights and the final weighted sum to the
standalone v5 controller. The checked equality-table calls and layout
proofs come from [GkrWiring](WIRING.md).

* [The packed product](GkrMachine/Packed.lean) pairs each equality
  entry with its reduction weight and beta, in order. The x86 model
  calls the YMM and XMM operations. The Apple model calls the NEON
  operations. Both agree with the finite zip used by the transpose.
* [The block proof](GkrMachine/Word.lean) applies
  `FlatTranspose.x86_block` or `FlatTranspose.apple_block` to 64
  unreduced products. It assembles the six accumulator words into
  three ordered pairs and invokes the translated reducer once.
* [The weighted-sum proof](GkrMachine/Weighted.lean) visits all 256
  blocks in order, multiplies each result by its checked weight and
  accumulates with the translated field addition. The geometry proof
  establishes all indexing bounds, including the last coefficient.
* [The composition proof](GkrMachine/Run.lean) establishes agreement
  with compression on the complete physical schedule for either
  backend. `RustGkrControl.Machine.same` proves equality of the two
  modeled controller effects, including returned state and errors.
  The controller only uses these arithmetic models on the supported
  dimensions established by the proof.

The source-level models cover the iterator traversal, flattened XOR
accumulation, transpose and memory update. The arithmetic operations
use the pinned Aeneas definitions. External instruction semantics,
little-endian register layout, allocation, the source projection,
compiler and hardware remain trusted boundaries. The Apple arithmetic
profile uses the Apple M1 target. The proof makes no claim about GPU
shaders, runtime dispatch, machine-code equivalence or performance.

## Replay

Check GkrWiring and the `FlatTranspose.Packed` and `FlatTranspose.Blocks`
modules first, including the pinned architecture-specific translations.
Put the resulting stock outputs on `LEAN_PATH`, then run the following.

```sh
bash check_machine.sh /absolute/path/to/pq-fat-pointer /new/machine-output
```
