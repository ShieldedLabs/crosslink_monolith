# Full parent implementation review

This list links three implementation details to the agreed [recursive requirements](../REVIEW.md). All three technical reviews are pending. The owner has agreed on the requirements. No declaration has received audit sign-off.

| Requirement | Question for review | Evidence |
| --- | --- | --- |
| [REC-12](declarations.txt#L5) | Does direct placement preserve the two children's separate regions and every committed word, including fallback and padding? | [Storage and layout model](FullStaging.lean) and [Rust packer](../../../engine/src/flat/full/proof.rs) |
| [REC-11](declarations.txt#L130) | Does each arithmetic gate contribute the same coefficients to the same locations when the selector is split into factors? | [Weight model](FullTensor.lean) and [Rust arithmetic](../../../engine/src/flat/full/arith.rs) |
| [REC-10](declarations.txt#L219) | Does the packed Apple transform visit every row and feed the same bytes into each Merkle leaf as the padded representation? | [Packed rows](FullPacked.lean) and [Rust implementation](../../../engine/apple-whir.patch) |

## REC-12 and the committed stack

The two children have separate indices, even when their input values are equal. `Storage` requires disjoint padded intervals, adequate row counts and consecutive columns for each child. `Placed` adds the hash, arithmetic and commitment bounds. The [addressing lemmas](declarations.txt#L47) show unique destinations, exact clipped copy lengths and independence from sorting the regions. For a complete copy, every live source word can be recovered. A wider row is retained in full. The [fallback theorem](declarations.txt#L67) covers reuse and rebuilding, including different copy outcomes for the two children.

The [zero-padding lemmas](declarations.txt#L91) include incomplete columns, inactive rows, gaps, unused hash slots and the six unused words in a compression row. The kernel reduces two concrete inputs to the placement algorithm, the initial estimate and the [actual full pair](declarations.txt#L110). Each group has 1,024 rows and 19,564 columns. The commitment contains 51,380,224 64-bit words. The fixture calculation allows 32 steps per child to generate bands and fails explicitly on exhaustion. This is a bound on the Lean calculation for these fixtures.

The model assumes successful placement checks and takes the computed row words as inputs. It does not prove the Rust allocator, lifetimes, slicing, parallel schedule, initialization on failures, arithmetic bounds on machine integers, row generation or BLAKE3 computation. A Rust fixture checks the positions used in the model.

## REC-11 and arithmetic weights

For a gate index, E is the equality weight for the gate point and R is the selector. The contribution has coefficients `mix × E × (R, beta, R × beta²)`. The [index lemmas](declarations.txt#L179) cover every live gate, including a partial final block. The [table theorem](declarations.txt#L210) proves the four small lookups succeed and give precisely the dense result when the point lengths match and the gates fit. Repeated destinations, zero gates, wide auxiliaries and three occurrences of the same destination all preserve the state. The same continuation therefore receives the same inputs. The argument works for arbitrary coefficient values, including zero.

The point case requires one selector per gate. A signer dot product shares one selector across its terms and still follows the dense path. The formal result assumes the modeled field operations and the decoded gate identities. It leaves the Rust implementation, the reverse linear pass and cryptographic soundness open.

## REC-10 and the packed Apple implementation

[FullPacked](FullPacked.lean) models the CPU gather and drain in the [Apple transform](../../../engine/apple-whir.patch). For positive dimensions with a batch width dividing the step, each source, scratch and output address has an explicit inverse. Contiguous reads reverse the lane order. Every live input word arrives at the same location as in a direct transpose. Drain offsets give row-major order for any first block and number of blocks, and separate tasks have disjoint destinations. Assigning tasks to different workers preserves coverage when each task runs once.

The two full-pair examples have 49 lanes, 2²⁰ message rows and two output blocks. Gathering five or six layers in batches of eight residues needs 98 or 196 KiB per stage respectively. A second stage can hold a transformed copy. The retained codeword is 102,760,448 words or 784 MiB. Omitting seven zero words per encoded row saves 112 MiB of storage for this buffer. Peak resident memory is measured separately.

A 512-byte leaf begins with 120 zero bytes. The common hasher processes a shared 64-byte block. The remaining 448 bytes consist of a 56-byte zero prefix and 392 bytes of encoded data. Reusing the staging slot preserves this prefix. For a common encoded payload with zero padding in the wider layout, both inputs agree byte for byte, hence so does the output of any common hasher.

The drain lemmas take transformed words as given. Equivalence of the butterfly and deep transforms, the dispatch guard, actual worker scheduling and memory safety, including bounds on machine integers, remain separate obligations.

## Replay

From `verification/recursion`, use a new absolute directory for each command. The development build uses Leap. The official build recompiles the local sources with stock Lean, checks permitted axioms, runs `leanchecker --fresh` on [FullAudit](FullAudit.lean) and replays the four local modules individually.

```bash
bash kernel.sh /absolute/new-leap-dir leap full
bash kernel.sh /absolute/new-kernel-dir stock full
cmp full/declarations.txt /absolute/new-kernel-dir/audit.log
python3 -B evidence.py
```

The [source manifest](../source.sha256) covers the three Lean models, the audit and the checked declarations. The [input manifest](../inputs.sha256) covers the pinned project imports and engine sources. The main [recursion replay](../check.sh) runs this stock check alongside its other checks. The pinned toolchain, dependencies, compiler, OS, hardware and available memory remain separate trust assumptions.
