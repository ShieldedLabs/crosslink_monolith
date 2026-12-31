# Full parent implementation review

This list links twelve implementation details to the agreed [recursive requirements](../REVIEW.md). All twelve technical reviews are pending. The owner has agreed on the requirements. No declaration has received audit sign-off.

| Requirement | Question for review | Evidence |
| --- | --- | --- |
| [REC-12](declarations.txt#L13) | Does direct placement preserve the two children's separate regions and every committed word, including fallback and padding? | [Storage and layout model](FullStaging.lean) and [Rust packer](../../../engine/src/flat/full/proof.rs) |
| [REC-11](declarations.txt#L138) | Does each arithmetic gate contribute the same coefficients to the same locations when the selector is split into factors? | [Weight model](FullTensor.lean) and [Rust arithmetic](../../../engine/src/flat/full/arith.rs) |
| [REC-10](declarations.txt#L227) | Does the packed Apple transform visit every row and feed the same bytes into each Merkle leaf as the padded representation? | [Packed rows](FullPacked.lean) and [Rust implementation](../../../engine/upstream/crates/prover/pcs/src/ntt/encode.rs) |
| [REC-12](declarations.txt#L352) | For each slice of signer ports, does the correlation preserve every low weight and route any predecessor separately before scaling? | [Correlation](FullCorrelation.lean) and [Rust factors](../../../engine/src/flat/full/factors.rs) |
| [REC-11](declarations.txt#L427) | When does one packed operation preserve the witness, column evaluation, gate order and reverse weights of the original linear operations? | [Packing](FullPackOp.lean) and [Rust tape](../../../engine/src/flat/full/arith.rs) |
| [REC-11](declarations.txt#L530) | Does decoding the Apple matrix counts give exactly the direct projection at every interleaved word? | [Projection](FullProjection.lean) and [Rust projector](../../../engine/src/flat/full/proof/early.rs) |
| [REC-11](declarations.txt#L589) | When can one child share signer operands and carry only their low bits through the intermediate folds? | [Translation](FullTranslation.lean), [Rust signer assignment](../../../engine/src/flat/full/signature.rs) and [rows](../../../engine/src/flat/full/rows.rs) |
| [REC-11](declarations.txt#L803) | Do the packed alignment map and parallel slice sums preserve the 64 transcript entries and every ordered pair of word weights? | [Alignment model](FullAlign.lean) and [Rust alignment](../../../engine/src/flat/full/align.rs) |
| [REC-11](declarations.txt#L874) | Does the split selector weight every top-level row exactly as the dense table, including padding and checked equalities? | [Top weights](FullTopWeights.lean), [Rust selector](../../../engine/src/flat/full/proof.rs) and [gate storage](../../../engine/src/flat/full/arith.rs) |
| [REC-10](declarations.txt#L932) | Does the Intel layout preserve each 56-word leaf, all seven leading zeros and the exact order of repeated openings when 49 lanes are stored separately? | [Split lanes](FullSplit.lean), [CPU transform](../../../engine/upstream/crates/prover/pcs/src/ntt/encode.rs) |
| [REC-10](declarations.txt#L1157) | Does each group of eight values use the same input indices, factors and final butterflies as the scalar transform on the last lane? | [Final lane](FullSplit.lean#L626), [CPU transform](../../../engine/upstream/crates/prover/pcs/src/ntt/encode.rs) |
| [REC-11](declarations.txt#L1304) | Does direct storage preserve both arrays for every valid interleaving, including repeated values, skipped operands, low bits and odd padding? | [Direct placement](FullEmission.lean), [Rust emission](../../../engine/src/flat/full/rows/emission.rs) |

## REC-12 and the committed stack

The two children have separate indices, even when their input values are equal. `Storage` requires disjoint padded intervals, adequate row counts and consecutive columns for each child. `Placed` adds the hash, arithmetic and commitment bounds. The [addressing lemmas](declarations.txt#L55) show unique destinations, exact clipped copy lengths and independence from sorting the regions. For a complete copy, every live source word can be recovered. A wider row is retained in full. The [fallback theorem](declarations.txt#L75) covers reuse and rebuilding, including different copy outcomes for the two children.

The [zero-padding lemmas](declarations.txt#L99) include incomplete columns, inactive rows, gaps, unused hash slots and the six unused words in a compression row. The kernel reduces two concrete inputs to the placement algorithm, the initial estimate and the [actual full pair](declarations.txt#L118). Each group has 1,024 rows and 19,564 columns. The commitment contains 51,380,224 64-bit words. The fixture calculation allows 32 steps per child to generate bands and fails explicitly on exhaustion. This is a bound on the Lean calculation for these fixtures.

The model assumes successful placement checks and takes the computed row words as inputs. It does not prove the Rust allocator, lifetimes, slicing, parallel schedule, initialization on failures, arithmetic bounds on machine integers, row generation or BLAKE3 computation. A Rust fixture checks the positions used in the model.

## REC-11 and arithmetic weights

For a gate index, E is the equality weight for the gate point and R is the selector. The contribution has coefficients `mix × E × (R, beta, R × beta²)`. The [index lemmas](declarations.txt#L187) cover every live gate, including a partial final block. The [table theorem](declarations.txt#L218) proves the four small lookups succeed and give precisely the dense result when the point lengths match and the gates fit. Repeated destinations, zero gates, wide auxiliaries and three occurrences of the same destination all preserve the state. The same continuation therefore receives the same inputs. The argument works for arbitrary coefficient values, including zero.

The point case requires one selector per gate. A signer dot product shares one selector across its terms and still follows the dense path. The formal result assumes the modeled field operations and the decoded gate identities. It leaves the Rust implementation, the reverse linear pass and cryptographic soundness open.

## REC-10 and the packed Apple implementation

[FullPacked](FullPacked.lean) models the CPU gather and drain in the [Apple transform](../../../engine/upstream/crates/prover/pcs/src/ntt/encode.rs). For positive dimensions with a batch width dividing the step, each source, scratch and output address has an explicit inverse. Contiguous reads reverse the lane order. Every live input word arrives at the same location as in a direct transpose. Drain offsets give row-major order for any first block and number of blocks, and separate tasks have disjoint destinations. Assigning tasks to different workers preserves coverage when each task runs once.

The two full-pair examples have 49 lanes, 2²⁰ message rows and two output blocks. Gathering five or six layers in batches of eight residues needs 98 or 196 KiB per stage respectively. A second stage can hold a transformed copy. The retained codeword is 102,760,448 words or 784 MiB. Omitting seven zero words per encoded row saves 112 MiB of storage for this buffer. Peak resident memory is measured separately.

A 512-byte leaf begins with 120 zero bytes. The common hasher processes a shared 64-byte block. The remaining 448 bytes consist of a 56-byte zero prefix and 392 bytes of encoded data. Reusing the staging slot preserves this prefix. For a common encoded payload with zero padding in the wider layout, both inputs agree byte for byte, hence so does the output of any common hasher.

The drain lemmas take transformed words as given. Equivalence of the butterfly and deep transforms, the dispatch guard, actual worker scheduling and memory safety, including bounds on machine integers, remain separate obligations.

## REC-12 and the signer transpose

Each signer has 561 compression ports. The [correlation model](FullCorrelation.lean) compares each slice lookup with a direct sum of individual port products. The implementation splits a selector into ten low coordinates and two high coordinates. The proof treats arbitrary lengths, repeated weights and zero coordinates.

The proof starts with the reversed port vector and takes one polynomial multiplication per low coordinate. It identifies the coefficient when the update walks the vector in descending order. A separate argument in characteristic two removes the contribution at low coordinate zero exactly once and accounts for the predecessor separately. A high weight factors out of a complete slice without division.

The hypotheses include the construction of the equality table and the start and length conditions on the slice. Correspondence still needs a proof that the Rust walk covers every destination, selects the intended predecessor and respects array and integer bounds.

## REC-11 and consecutive auxiliary words

The [packing model](FullPackOp.lean) checks a shortcut for a run of 2 to 64 auxiliary words from one witness builder. The guard checks a common owner, the narrow auxiliary tag and consecutive 29-bit indices. The packed descriptor retains the start and width. Each coefficient is the field decoding of a little-endian single-bit word. Auxiliary values can be arbitrary base-field words.

The lemmas compare values, column evaluations, gate order and every accumulated weight with the expanded linear operations. They cover repeated gates and arbitrary prior weights. Replacing the operation leaves the target bias untouched.

The model assumes a shared continuation. Rust still needs proofs of pointer identity, absence of escaping temporary wires, correct field encodings, machine bounds and correspondence of the recorded tape and its reverse sweep. The row-mode shortcut for Boolean inputs is outside this model.

## REC-11 and matrix projection

[FullProjection](FullProjection.lean) unpacks the interleaved low coordinates, splits the equality table and regroups the direct lane sum into a low projection followed by a high projection. Each binary matrix entry counts matches. For a row shorter than 2³² bits the theorem corrects the count modulo 2³² and recovers the parity of the selected bits. In a field of characteristic two, decoding all 192 weight bits against the same basis yields exactly the original weighted sum.

This proof assumes the specified counts and input ordering. Review the Rust byte packing, zero tails, lane and feature checks, actual Apple instructions, memory accesses and worker scheduling separately. Hardware comparisons exercise particular inputs. The arithmetic identity holds for every input satisfying its stated bounds.

## REC-11 and sharing within one child

[FullTranslation](FullTranslation.lean) treats each child with its own template. An operand can be shared by stable symbolic identity or by matching ordered addition operands. An individual equation can establish a bit. Membership in a sum of products alone does not establish one.

For a coordinate of the form constant plus bit, storing the low bit translates every row by a fixed field element. A common affine fold preserves that offset, which cancels in pair differences. Terminal values still use the original coordinates. Artificial zero rows could invalidate the argument. The specialized layout requires 1,024 real signer rows, 2,335 ports and the specified counter and shared input windows. Other shapes use the ordinary calculation.

The lemmas cover limb masks, index bounds, products of either operand class, repeated occurrences, odd-length groups and adaptive continuations with identical prior states. The proof assumes a faithful field representation, the specified common and counter inputs, and agreement between the template and each assignment. Review the Rust template scan, link and counter provenance, equation order, promotions and actual terminal reads separately.

## REC-11 and the alignment map

[FullAlign](FullAlign.lean) treats each extension element as three ordered 64-bit limbs. The low two fit in 128 bits. The little-endian 16-byte and 8-byte lookups select exactly the original 192 coordinates. Multiplying the basis by the mixing scalar before either lookup gives the same result as multiplying the direct map afterwards, even for zero weights. The model uses the mathematical contract of a lookup, summing one weight per set bit.

The slice theorem compares all 64 outputs with a serial sum. Above 2,048 words, each consecutive block of at most 2,048 words must run exactly once, in any worker order. The forwarding theorem compares the complete ordered list of indexed full-word and low-word coefficients, with scalar execution below 1,024 entries and blocks of 64 otherwise. The short tail contributes exactly its live entries. Any common accumulation step therefore receives the same writes, even for repeated destinations.

The model assumes the same field operations, ordered limb encoding, transcript inputs and word indices. Review the Rust set-bit walk, each BitFold backend, the low 16-bit check, index and slice bounds, worker coverage and the actual forwarding routine separately. The argument covers equivalent arithmetic for any basis. The security of sampling that basis remains a separate question.

## REC-11 and the top-level selector

[FullTopWeights](FullTopWeights.lean) proves that masking the low bits and shifting by the split width select the same equality weight as a dense table. The actual split uses up to nine low bits. When the high table has one entry, its value is one. For a live count within the table capacity, visiting the full table through 4,096 gates and rounding larger counts to multiples of 256 both cover all live rows within that capacity.

The row theorem multiplies the first and third operands and preserves the second. It covers arbitrary data triples, Boolean rows and explicit zero padding in order. Replacing a checked equality by zero requires the original check to have succeeded. The review must establish that the Rust builder rejects failures before exposing the tape, records the correct row tags and indices, and uses the correct base and extension encodings. Machine-integer bounds, parallel collection order, subsequent folds and transcript handling for all-equality segments remain separate obligations.

## REC-10 and the Intel commitment

The full Intel parent has 49 active lanes. Its commitment still authenticates the complete padded row. [FullSplit](FullSplit.lean) represents the dense input by 48 lanes and a separate final lane. It proves coverage of the original word offsets, the order of the seven leading zeros, the last lane and the remaining 48 words, and agreement at each requested row. A list of requests preserves repeated queries. Opening a saved intermediate pass and finishing its remaining stages gives the same result as a complete transform, assuming the common lane operations and their stated zero behavior.

The final lane uses a group of eight adjacent rows. The [grouped transform](FullSplit.lean#L626) proves its indexing and last three stages agree with a scalar sweep for the modeled factor table. The proof includes the expansion of the seven factors from three lookups and three basis offsets. Connecting the basis, SIMD field arithmetic, row callbacks, gather implementation and Rust storage to these models remains open. The [independent scalar tests](../../../engine/upstream/crates/prover/pcs/src/ntt/encode.rs) exercise the full domain, padding and ordered reopenings.

## REC-11 and direct placement during row generation

[FullEmission](FullEmission.lean) proves that directly writing selected operands yields the same wide and translated arrays as gathering them afterwards. It allows arbitrary three-limb values and arbitrary initial storage. Each group consumes terms in order, while writes from different groups can interleave. The theorem derives coverage of all operands and shows that the first write to the destination table selects the prescribed coordinate. It covers the 16-bit destination bound, the reserved skip value, copying the final pick for odd lengths, empty groups and the low bit of the first limb. [Six executable checks](EmissionCases.lean) include an overlapping template outside the theorem's domain.

Each template needs distinct, disjoint and in-range picks and the stated capacity limits. Deriving the groups and template properties from the Rust builder and proving that production writes follow the modeled order are separate obligations. The layout proof assumes no relation between the rosters for the two votes.

## Replay

From `verification/recursion`, use a new absolute directory for each command. The development build uses Leap. The official build recompiles the local sources with stock Lean, checks permitted axioms, runs `leanchecker --fresh` on [FullAudit](FullAudit.lean) and replays the twelve local modules individually.

```bash
bash kernel.sh /absolute/new-leap-dir leap full
bash kernel.sh /absolute/new-kernel-dir stock full
cmp full/declarations.txt /absolute/new-kernel-dir/audit.log
python3 -B evidence.py
```

The [source manifest](../source.sha256) covers the eleven Lean models, six placement checks and nine transform checks, the audit and the checked declarations. The [input manifest](../inputs.sha256) covers the pinned project imports and engine sources. Use the [full parent replay instructions](README.md) to rerun the current checks. The pinned toolchain, dependencies, compiler, OS, hardware and available memory remain separate trust assumptions.
