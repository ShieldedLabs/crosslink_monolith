# Checking the fat-pointer constraints

For the new **flat-only** application contract, human review questions and
official combined replay, start with the [verification project](../verification/README.md).
Its scope excludes recursion. The earlier models below remain available as
a baseline, together with the [original results and open obligations](SECURITY.md).
The flat and recursive engines have partial Lean proofs with explicit
assumptions. The original gate and stake models below use Clean.

[MergeAuth.lean](MergeAuth.lean) covers the [v3 parent](../engine/MERGE.md).
It relates linked compression tapes to the full BLAKE3 chaining
calculation, justifies skipping a public prefix, checks path orientation
and gives a unique serialization for projection scalars. It proves that
reversing first-level weights and expanding deeper lanes into three limbs
produce the standalone folds. `shared_leaf` and `split_checks` retain the
effect of repeated queries and the individual terminal constraints. These
are identities about the modeled equations. The transcript construction,
Rust tree indices and the full computational argument remain outside the proof.

For the GFNI path in the first four sumcheck rounds over BLAKE3 calls,
[Buckets.lean](Buckets.lean) checks the mask layout in `column_inputs`,
`woven` and `combine_column`. The four words hold 256 sums. The
`tail_key` lemma proves the multiply and shift select the remaining
four bits for a 16-entry histogram. The `nine_columns` theorem shows
that interpolating the weighted products of four-bit columns gives
the same result as folding the inputs first. For the next round,
`paired_offsets` and `packed_products` relate the two adjacent byte
lookups to independent weighted products. Rust tests include partial
planes and challenges 0 and 1. The SIMD instructions themselves are
outside the Lean model.

The ARM64 prover uses an ordered nibble table and converts the packed
trace to field rows one round earlier. In [Buckets.lean](Buckets.lean),
`mixed_octets` checks the two byte indices for the mixed products in
the first two rounds. `direct_eq_compact` proves the two weighted
lookups agree and
`packed_capacity_arm64` proves the existing buffer fits every supported
trace, including a partially filled final row. In [Encoding.lean](Encoding.lean),
`shift_insert_rotate` checks the 64-bit identity used by the NEON
Keccak opcode in the historical VM experiment. These proofs model the operations. The assembly
and compiler remain outside the Lean model.

Run the following from this directory with Elan, Cargo and Python 3.11+
available.
The engine setup pins a separate leanVM checkout. Lake reads
`lean-toolchain` and `lake-manifest.json` for the exact Lean and
[Clean](https://github.com/Verified-zkEVM/clean) versions. The first build
downloads Mathlib and may require several GiB of disk on the development
machine. Validators can verify proofs without installing Lean.

```sh
../engine/setup.sh
./check-agreement.sh
(cd ../engine && cargo test --locked --release -- --include-ignored --test-threads=1)
```

## Development and official replay

Use [Leap](https://github.com/zksecurity/leap) for rapid incremental
checks during development. Leap `4.35-0.10` built the proof modules and
ran the axiom audit with this project's pinned Lean 4.35.0 and Clean
revision on x86-64 Linux. With pinned dependencies already available,
the following commands build a changed library, then the whole project.
Leap's first conversion of dependencies can take longer than a rebuild.

```sh
leap build --offline MergeAuth
leap build --offline
leap --offline lean Audit.lean
leap --offline lean CheckWireMatrix.lean
```

Leap 4.35-0.10's `lean` subcommand checks the source of a standalone
executable. It rejects Lean's `--run` flag. The official check below uses
stock `lean --run` for the actual comparisons. No Leap installation or
cache is needed to reproduce them.

After each development cycle, run `./check-agreement.sh`. It selects the
official toolchain through Elan, copies sources and the manifest to an
empty directory, and links only the dependency packages. It disables
Lake's artifact cache, rebuilds every local proof library, audits the
declarations, and explicitly names every library for kernel replay by
`leanchecker`. The vector checks use the same fresh build. This command
can run without Leap. It excludes existing local `.olean` files, Leap
caches and inherited Lean search paths. By default it reuses the official
artifacts for imported dependencies.

Use `./check-agreement.sh --kernel-only` for the source rebuild, audit and
local replay without the Rust agreement tests. Add `--replay-imports`
to either command for an additional `leanchecker --fresh` pass over the
audit module and all of its imported declarations, including dependencies,
starting from an empty kernel environment. This can take several minutes.

[Audit.lean](Audit.lean) checks axiom dependencies of definitions, opaque
constants and theorems in all listed proof modules. It permits only
`propext`, `Quot.sound` and `Classical.choice`. The count includes
compiler-generated declarations. Register new proof modules in both
`lakefile.toml` and the audit list. [check-registry.py](check-registry.py)
compares the Lean sources to the libraries, default build targets, audited
names and fresh replay inputs. It excludes `.lake` and the explicitly
listed executable scripts. A missing registration fails the check.

The agreement script regenerates the small input sets and compares them
with the checked-in TSV files. It requires each of ten named Rust tests
to run and pass, including the engine tests under the engine's Cargo
configuration. The larger BLAKE3 check streams the witness and gate
values directly from Rust to Lean.

| File | Cases | Coverage |
| --- | ---: | --- |
| vectors.tsv | 277 | Original preflight predicates |
| wots.tsv | 5 | Gated and optimized steps |
| blake3.tsv | 16 | Full-adder assignments |
| flat.tsv | 52 | Production roster parser with synthetic signature hints, including exact quorum and word boundaries |
| unrank.tsv | 43 | BLINCS-128 rank slices and 64 digits |
| encoding.tsv | 5 | Historical guest encoding, regenerated by Lean |
| merge.tsv | 5 | v3 leaf chaining, skipped blocks, path orientation, root and projection bytes checked in Rust |

The vectors are implementation checks. They establish agreement on those
cases only. Run the Rust checks against the committed vectors without Lean using

```sh
RUSTFLAGS='-C target-cpu=native' cargo test --release --locked --manifest-path ../native-blake3/Cargo.toml --lib clean_adder_agreement
cargo test --manifest-path ../statement/Cargo.toml --test agreement
cargo test --manifest-path ../blincs/Cargo.toml --lib wots_schedule_agrees_with_lean
cargo test --release --locked --manifest-path ../lean/Cargo.toml --lib -- batch::tests::flat_calls_match_guest_lookups --exact --include-ignored
(cd ../engine && cargo test --release --locked --lib agrees_with_lean)
```

## What the proofs establish

`FatPointer.lean` defines three Clean circuits. Each definition includes a
soundness proof for arbitrary satisfying assignments and a completeness
proof for the supplied witness generator under the stated assumptions.

* `seat` checks two Boolean flags and a nonzero active stake. A selected seat
  must have a valid signature and contributes its full stake. An unselected
  seat contributes zero. `seat_iff` relates this assertion to the executable
  `seatWeight` predicate for weights that fit in the field.
* `mergeCircuit` checks the sums of both child counts in a prime field of
  order greater than 2⁴⁵. It assumes the child bounds checked by the guest.
  `merge_bounds` proves these bounds are preserved. `partition` proves that
  accepted sibling ranges cover the parent exactly, with no overlap.
* `quorumCircuit` uses Clean's 44-bit less-than circuit on twice the total
  and three times the signed stake. With at most 1,024 seats and 32-bit
  stakes, both products fit in 44 bits. Its specification uses the executable
  `quorum` predicate. `quorum_iff` proves the strict threshold is equivalent
  to at least `floor(2 * total / 3) + 1` for valid counts.

`Tree.lean` models a batch as a tree of seats. `Fold.bounds` proves
the intermediate stake bounds. `Fold.exact` proves ordered coverage and
exact stake sums. At the root, `certificate` establishes that each index
occurs exactly once, every selected member has a valid signature bit and
positive stake, and signed stake exceeds two thirds of the full roster
stake. Padding carries zero stake.

## WOTS chain schedule

`Wots.lean` treats each layer's 64 digits as any permutation of the BLINCS
buckets. The digits 0 through 4 occur 23, 14, 12, 9 and 6 times respectively.
`layer_cost` proves that the Rust schedule makes exactly
`23 × 0 + 14 × 1 + 12 × 2 + 9 × 3 + 6 × 4 = 89` chain calls.
`signature_cost` proves that three layers require 267 calls, saving 501
compared with the 768 chain calls in the four-step Epoch circuit.

For each digit `d`, the prototype computes all four candidate hashes and
selects the candidate at step `s` if `d ≥ 4 − s`. The Clean assertion
`gate` proves the selection rule for a field element. `gate_iff` connects
it to the step condition. `same_endpoint` and `all_endpoints` prove that
starting directly at step `4 − d` preserves every chain endpoint for any
step-specific hash, with the original address and step numbers.

The Rust test `wots_schedule_agrees_with_lean` checks gate bits and step
indices for every chain of the 32-byte reference vote. It reconstructs the
public root with the four-step schedule and compares it with both the
optimized Rust verifier and the Epoch implementation.

## BLAKE3 compression

[Blake3.lean](Blake3.lean) models one full adder over the two-element
field in Clean. Its assertion checks the product used in the packed
BLAKE3 circuit. `gate_iff` relates it to integer addition with one input
carry and one output carry. `Ripple.correct` proves the value and range
of a chain of these gates. `add32` shows that discarding the final carry
gives addition modulo 2³² when the incoming carry is zero.

The Rust test `clean_adder_agreement` checks all 16 assignments in parallel
against the linear wire forms used by sumcheck. It also checks the carry
word produced by the native witness generator. The theorem concerns the
Boolean rows before multilinear folding. It assumes the wiring and bit
representation modeled by `Ripple`.

[Compression.lean](Compression.lean) applies the adder specification to
all 32 bits of a word. `gates_iff` proves the carry word is unique,
including its final bit. `sum_word` identifies the sum reconstructed by
XOR with wrapping addition. A program indexed by its number of additions
uses each reconstructed sum as input to the remaining operations.
The seven-round schedule specifies the column and diagonal mixing steps,
rotations, message permutation and final XORs. For a given padded block,
`wires_iff` says that the modeled packed equations hold with 336 supplied
carry words exactly when the tape is the generated tape and the eight
claimed words equal the word-level compression. `gate_count` gives 11,008
bit constraints even when the supplied values are wrong.
`loopPlan_eq` checks the nested pass and column indexing against the
explicit eight G invocations. `rotate_xor_bit` checks the masked bit
position used by the linear evaluator for every rotation.

[LinearWires.lean](LinearWires.lean) proves `wires_xor` for the entire
seven-round schedule. Taking the XOR of two input rows, including their
supplied carries and claimed outputs, gives the pointwise XOR of the
three linear forms of every gate. This is true even if a claim is false.
`xor_initial` shows why the four IV words cancel when both rows are
active. The nonlinear products are evaluated after taking differences.

The [Rust example](../engine/examples/compression_vectors.rs) takes both
signatures from the test batch and records the actual three-strip witness
and all three linear forms at each gate. [CheckCompression.lean](CheckCompression.lean)
compares each output, carry and wire against the model for all 1,122
calls. It also checks eight rows with a changed output word and eight with
a changed carry. For a standalone comparison in your normal Lake build, use

```sh
set -o pipefail
lake build Compression
(cd ../engine && cargo run --release --locked --example compression_vectors) |
  lake env lean --run CheckCompression.lean
```

These theorems are relative to the stated word-level schedule. The live
comparison checks selected executions of the optimized Rust code.
Separate obligations include the schedule of calls made by BLINCS,
padding and domain flags, and the commitment to the bits.

## From compression gates to 64 slices

[HashRounds.lean](HashRounds.lean) proves that valid compression rows
and zero rows start at a zero claim and satisfy the factored BLAKE3
sumcheck at every round. [HashSelector.lean](HashSelector.lean) relates
the folded triples to the active-row selector and the folded input,
output and carry bits. [HashLayers.lean](HashLayers.lean) proves
`FatPointer.HashRounds.Layer.complete` for the two further GKR layers.
The verifier checks the last claim using 64 field values, one per lane.
This theorem assumes that the given linear forms evaluate to the
specified triples on every row. It concerns honest field arithmetic.
The proof does not cover the Rust reverse pass or WHIR authentication.

[FieldWires.lean](FieldWires.lean) discharges the per-row linearity
hypothesis for the word-level model. It decodes 36 input and output
words and 336 carry words, with each word stored low bit first. XOR
additivity gives a matrix over any field of characteristic two. The last
column accounts for the IV on real calls. `FieldWires.complete` starts
from valid active rows and all-zero padding.

The [matrix test](../engine/examples/wire_matrix.rs) evaluates every
witness basis bit and the IV selector with the Rust forward pass. It
then evaluates the reverse pass for 64 gates at a time, using the 192
independent bits of an extension-field element to compare the three
components of every gate. [CheckWireMatrix.lean](CheckWireMatrix.lean)
compares all 11,905 columns with the Lean schedule, with no digest or
random sample. This is an exhaustive comparison of the binary
coefficients for these implementations. It does not certify the
compiler or prove Rust linearity on arbitrary inputs.

[HashBinding.lean](HashBinding.lean) proves that a bad active compression
gives a nonzero gate residual and bounds the two initial batching steps.
[HashProtocol.lean](HashProtocol.lean) models adaptive messages with a
tree whose next message can depend on the challenges already seen.
[HashSoundness.lean](HashSoundness.lean) counts accepting paths through
both message formats, the gate triple check and the joint memory claim.
The theorem assumes exact access to the final slices. See the
[interactive bound and its scope](SECURITY.md#interactive-blake3-compression-check).

[HashPacking.lean](HashPacking.lean) checks the next sumcheck over
the packed blocks, including the dot product with 64 fresh weights.
[HashLayout.lean](HashLayout.lean) proves the equality between the
virtual 256-word rows and the three stored 64-word strips. The
remaining 70 virtual words are zero. The final point evaluates the
stack in word, low call and high block order. The Rust test
`packing_matches_virtual_and_physical_bit_slices` compares both sets
of 64 values with direct evaluation of the raw stack at the two
points. It uses reordered compression calls from a fixture to test
the layout independently of signature wiring.

## From the packed witness to one opening claim

[HashContinuation.lean](HashContinuation.lean) composes adaptive
checks by counting accepting prefixes and suffixes.
[HashStack.lean](HashStack.lean) applies this to the compression and
packing checks. [RingMap.lean](RingMap.lean) models the two rows of
eight field challenges in leanVM's ring switch. It proves the optimized
target and weight formulas, then bounds collisions for different
slice vectors. [RingStack.lean](RingStack.lean) relates the target to
the packed stack with the same address and bit conventions.

[RingBatch.lean](RingBatch.lean) proves the verifier's reverse fold
uses the intended powers on the target and basis. It includes the
last scalar used to batch the other opening claims.
[HashOpening.lean](HashOpening.lean) counts accepting paths through
that scalar, assuming the final combined evaluation is correct. See
the [assumptions and scope](SECURITY.md#through-the-combined-opening).
The Rust test `ring_switch_matches_direct_packed_words` checks the
generator, all 64 bit positions, direct weighted sums and every
supported length of the side-claim vector.

## Flat and recursive protocols

[SECURITY.md](SECURITY.md) gives the conditional correctness and soundness
statements for the current engine, the interactive error calculation,
consensus assumptions and the remaining obligations. The legacy tree
model above uses signature-validity bits as inputs.
