# V5 native transcript callback correspondence

This check projects the actual Rust bodies in the patched verifier's
`transcript.rs` at their original line numbers. The projection adds no
production code. The separate `engine/tape-bulk.patch` and
`engine/tape-samples.patch` replace two iterators with counted loops. The
`engine/tape-merkle.patch` helper processes one sibling level.
The proof format and nonce parameters remain unchanged.

## What to review

* `ReaderTranscript.initial_window` checks the IV and public digest order,
  the zero path-byte counter and empty read log, the requested mode, the
  empty challenge cache and the initial front/back split for any shape.
  `counters` checks the mode, path-byte and scalar-count accessors.
* `ReaderTranscript.digest_window` checks the actual two-iteration array
  loop in `next_digest`. A successful read consumes exactly 32 bytes and
  appends two padded scalars in order. Each scalar is observed with tag 1.
  The reference records one digest event. A short digest leaves the entire
  transcript unchanged. The front needs room for 32 bytes or an empty back
  region, and the scalar log needs room for two entries.
* `ReaderTranscript.scalars_repeat` identifies the extracted `next_scalars`
  with ordered repetitions of the extracted `next_scalar` for every count
  and initial native state. It erases only the result vector representation.
  The equality preserves the exact state returned with the first error.
  `scalars_window` relates this to the independent `FlatProtocol.readScalars`
  walk. On success the returned values match the appended log in order and
  the reference events in reverse chronological order. On truncation the
  reference fails, the native call returns `ProofExhausted` and the log
  gains exactly one entry per complete 24-byte scalar. Every complete
  eight-byte word is consumed, including those within the partial scalar.
  The unread slice is exactly the final zero to seven bytes. Both paths
  preserve mode, path count and openings. `scalars_fit` checks that
  success requires at least 24 front bytes per requested scalar and
  returns exactly the requested count. These last two lemmas require a represented window,
  an empty challenge cache, an unread length fitting in `usize`, sufficient
  front bytes or an empty back region, and `LogBound` on the incoming log.
  `Started.logBound` establishes that reserve at initialization.
* `ReaderTranscript.back_exact` and `sibling_exact` cover raw row and sibling
  token acquisition from any bounded native window. Errors leave the entire
  state unchanged. Success increments the path counter by exactly the token
  length, preserves the sponge and read log, and maintains the length bound.
  The `_window` forms use `BackBudget` to link to the reference `takeBack`.
  Either the back region contains the complete token, or the entire unread
  window is short. If a proposed split places part of a token in the front,
  the raw single-slice primitive alone cannot enforce that split.
* `ReaderTranscript.finish_window` returns the exact log when both regions
  are empty and rejects trailing bytes even on unchecked replay. This is an
  exhaustion check. Content checks remain the caller's responsibility.
* `ReaderNonce.GrindExit` specifies the consumed and remaining bytes, scalar
  log, error, buffer and one-use cache. `grind_exact` establishes it for all
  machine bit counts and both values of `checked`. Zero bits return immediately.
  A truncated read consumes only whole eight-byte words. A complete read
  records the scalar before testing its upper two limbs. A nonzero upper
  limb rejects even on unchecked replay and before tag 4 is absorbed.
* A narrow nonce uses tag 4, then one squeeze. The fourth little-endian
  word supplies the checked low-bit predicate and enters the cached challenge.
  The mask covers the entire word for 64 or more bits. The cached challenge
  remains set even when the checked mask fails. Replay skips only that mask.
  `mixed_exact` relates the four decoded words to `TapeBuffer.mix` for all
  byte strings. `sample_cached` consumes the cache with no squeeze and
  `sample_fresh` uses exactly one squeeze.
* [`ReaderSamples.lean`](ReaderSamples.lean) covers bulk challenges.
  `ReaderTranscript.samples_repeat` proves that the extracted loop calls
  `sample` in order for each element, preserving its complete final state
  and returning the ordered values. `samples_zero` returns an empty vector
  and the initial transcript, including any cached challenge. Given a
  `ReaderNonce.Window`, `samples_window` links the result to the independent
  `FlatProtocol.draw` loop. A positive count consumes a pending challenge
  first and leaves the cache empty. The returned challenge sequence appears
  in reverse order at the head of the reference event history. The native
  unread slice, entire scalar and opening log, path counter and mode remain
  unchanged. No empty-cache or front-byte budget is needed for this call.
* `checked17_reference`, `sample_reference` and `value_reference` connect
  the three projected native methods to the independent Lean walks via
  `PhysicalChecks.nonce`, `PhysicalTape.sample` and `PhysicalTape.value`.
  Normal scalar observations use tag 1. The independent walks discard state
  on rejection. Separate operational theorems retain the returned native
  state for review.
* The `ReaderNonce` window lemmas handle a single unread slice containing both cursor
  regions. The front must hold 24 bytes or the back region must be empty.
  This includes every truncation in the front-only case. Sampling needs no
  front budget. The independent cursor stores the back region reversed.
  `resume` recovers the next window invariant and the ordered event history
  for any successful operation.

Humans should review the exact extracted source selection and external
models alongside the Lean statements in [the declaration audit](WideAudit.lean). This check does
not approve a protocol profile, establish the security of grinding or
prove the complete controller calls the methods in the required order.

## Preconditions and translation boundaries

1. `nonce.py` checks the complete SHA-256 of seven source files. It keeps
   selected line ranges byte for byte, inserts blank lines for other items,
   adds imports for the isolated crate and supplies non-executable
   `Step::output` and `hash` placeholders behind the opaque hash interface.
   The additional verifier hash module contributes only the Digest declaration.
   The projector keeps `Read`'s default and equality derivations. It excludes
   unrelated clone, formatting, marker and Eq derivations from translation. Review
   must confirm the projected imports, data declarations and removed
   unrelated items preserve the resolution and meaning of each selected
   body. The placeholders must never be linked. The compiler target, Charon
   and Aeneas are pinned by the repository's Rust extraction profile.
2. The Aeneas discriminant macro uses the same top-level Lean instance
   name for the verifier error enum here and in the WHIR projection.
   The projector renames the local `VerifierError` token to
   `TranscriptVerifierError` in the two generated files. It checks that
   reversing this renaming recovers both files byte for byte and records
   the hashes before and after renaming. The Rust enum and all of its
   constructors retain the original order and payloads. The two `*External.lean` files are hand-written. The emitted
   axiom templates are hashed but never imported. The generic template for
   `Option::unwrap_or_else` omits the mutable capture returned by the
   translated closure. The scoped `FnOnce` interface retains that state and
   passes through the original state if the cache was populated. The mask
   closure has no captures. Review the models of those two option methods
   and `u64::checked_shl` against the pinned standard library. Additional
   adapters represent the empty vector default and by-value, front-first
   fixed-array iteration. The only projected array loop visits two owned
   triples of machine words, in low then high order. It does no mutation
   of the input array.
3. The scalar, root, back and sibling adapters reuse the existing
   `RustRoster` translations directly. The hash transcript is represented
   by its sole `TapeBuffer` field. Initialization uses the portable
   `FS/init` XOF on the two digests, then `RustRoster.tape_buffer`.
   Its wrapper uses `TapeBufferReader.encode` for the three little-endian
   words and tag, `RustRoster.tape_absorb` and `RustRoster.tape_squeeze`
   with the existing portable XOF, and decodes the low 32-byte output as
   four little-endian words. Review the wrapper and mapping to the production
   `proof_hash` crate. Native BLAKE3 and accelerated kernels still need
   independent correspondence checks. The real `E` declaration and constructor
   are projected. No field multiplication is used here.
4. The caller establishes a valid represented buffer, an empty cache before
   observations and enough space to append one scalar. System allocations
   must succeed. The zero-bit lemma and cached-sample lemma need no such
   premises. The physical event list is ghost state. The main verifier still
   must establish the caller's choice of IV and public input, the window
   budgets and dataflow through the callbacks. The reference nonce walk is tied to checked 17-bit verification.
   Unchecked replay has its own exit theorem and confers no acceptance.

5. The original `next_scalars` map/collect closure hit the Aeneas
   mutable-borrow cycle diagnostic in `InterpBorrowsCore.ml:98`.
   `engine/tape-bulk.patch` changes the actual Rust implementation to a
   loop that propagates the first error and grows the vector incrementally.
   No allocation is sized directly from the requested count. The projected
   loop uses the existing Aeneas vector semantics. Its correspondence proof
   concerns this loop. Differential tests compare it with the old closure,
   without claiming a formal translation of the old closure.
6. The original `samples` map/collect closure encountered the same Aeneas
   diagnostic. `engine/tape-samples.patch` replaces this exact-length
   iterator with a counted loop and `Vec::with_capacity(count)`. The
   differential test compares it with the original closure across both
   modes, zero to five prior scalar reads, a prior back read, an empty or
   populated cache and 40 batch sizes from zero through 1,024. The Lean
   proof applies to the extracted counted loop. The Aeneas model ignores
   reserved capacity. Rust callers must request a vector that fits the
   platform's allocation limits, and allocation must succeed. The theorem
   for all machine counts in that model confers no guarantee that arbitrary
   machine-sized allocations can succeed.

## Native Merkle sibling loop

The production helper `Transcript::merkle_level` expands one known frontier
into ordered left/right digest pairs. It uses the next known digest when
its index is the current index XOR 1 and calls `self.sibling()?` otherwise.
The caller keeps the existing leaf reads, parent hash calls, root check
and ordered path reconstruction. The proof format and transcript domains
stay fixed.

* `ReaderMerkle.level_scan` proves the translated loop equals the adjacent
  scan in `MerkleFrontier`, consuming the actual translated sibling reader.
  The result projection retains indices, digests, error and native state.
  It assumes twice the incoming vector length fits usize, without assuming
  sorted input, valid digests or success.
* `ReaderMerkle.level_pull` relates the exact output and remaining bytes
  to the back-only operation used by the path storage walk. It assumes the
  native counter plus unread length also fits usize. Mode, sponge and Read
  are unchanged. The sum of the path-byte counter and unread length stays
  constant, including on truncation.
* `ReaderMerkle.supported_parents` assumes a represented cursor, the
  counter bound, at most 226 sorted distinct positions, and sufficient
  back bytes for this level or an empty front. It proves the saved table
  is sorted, covers every input and sibling, and gives exactly the
  independent parent list and remaining cursor when reduced using the
  independent hash. Truncation preserves the completed prefix of whole
  sibling reads and returns ProofExhausted. `level_single_slice` handles
  the physical unread bytes without imposing a front/back split.

The original body produced Charon LLBC, then hit Aeneas's nested-loop
return limitation. A direct helper split using the original iterator hit
an internal iterator translation error. The indexed helper isolates this
single loop and adds no external translation contracts. Its test compares
against the old iterator on 7,638 cases covering both modes, all subsets
of the first eight positions, a 226-node sparse level, every whole-digest boundary and the last byte before each boundary, and irregular high, duplicate and unsorted keys.

Source correspondence for sorting, leaf decoding, the outer traversal,
the hash implementation and the final binary searches and vector writes
remains separate. The element counts concern logical vectors. Allocation,
compiler and hardware behavior remain external.

## Reproduce from `pq-fat-pointer`

Use the pinned Linux x86-64 extraction tools and Lean dependencies.
`kernel.sh` prepares the pinned upstream checkout, regenerates the
translated methods, compares the complete files and builds a new project.
Use separate directories for Leap development and stock replay.

```bash
set -euo pipefail
v=verification/compact/v5
scratch=$(mktemp -d)
bash engine/setup.sh
cargo test --offline --manifest-path engine/upstream/Cargo.toml -p verifier --lib -- transcript:: --test-threads=1
python3 -B "$v/nonce.py" "$scratch/first"
python3 -B "$v/nonce.py" "$scratch/second"
cmp "$scratch/first/projection/rust_nonce.llbc" "$scratch/second/projection/rust_nonce.llbc"
bash "$v/kernel.sh" --leap "$scratch/dev"
bash "$v/kernel.sh" "$scratch/official"
cmp "$scratch/official/audit.log" "$v/declarations.txt"
```

The stock build checks the full `WideAudit` closure with
`leanchecker --fresh`. Use [check.sh](check.sh) to include the differential
tests, the independent Lean verifier and both native Rust passes.
See [native observation records](FULL.md#native-observation-records) for the
scope of the comparison and the open premises.

## Native Merkle leaf reader

[The translated word loop](MerkleWords.lean) decodes complete
little-endian words and preserves their order. [The leaf reader](MerkleLeaves.lean)
covers the supported v5 geometries. Its postcondition accounts for rejected
short reads, consumed bytes, padded words and the remaining unread slice.
[The leaf image](MerkleLeafImage.lean) connects those words to the independent
leaf hash. [The storage bridge](ReadCapture.lean) uses the same rows for the
record of queries.

The Rust differential test compares the indexed loop with the prior
iterator in both transcript modes. It exercises incomplete tokens and
the supported padding widths. Authentication path reconstruction and
the final comparison with the commitment root have separate obligations.

## Native Merkle path reconstruction and root decision

[The indexed lookup](MerkleSearch.lean) finds the requested entry in the
sorted leaf or sibling table. [Path reconstruction](MerkleRebuild.lean)
proves the order and contents of the returned words and recorded paths,
including repeated query positions. It assumes the native traversal has
produced the specified level history.

[The root comparison](RootDecision.lean) checks the bytes of each final
digest in checked mode. For a valid final frontier this agrees with the
independent singleton-root test. [The history corollary](RootHistory.lean)
connects the same predicate to traversal history. Unchecked recording
allows the same root mismatch as the prior Rust reader. The native loop
that builds the complete level history and its connections to the BLAKE3
helpers remain separate proof obligations.

## Native shared-level traversal

[The parent reduction](NativeParents.lean) consumes complete pairs in order
and preserves their parent indices. Its translated parent hash callback uses
the independent Lean BLAKE3 model. [The traversal proof](NativeClimb.lean)
derives the exact level history from the native sibling reads. It includes the
remaining suffix, preserved transcript state and rejection when a sibling read
is short. The native hash implementation and the outer Merkle opening still
need to be linked to this result.

## Native first-pass control

[The first-pass controller](NativeWalk.lean) composes the extracted nonce,
query positions, layer dispatch and read-log propagation. It also relates
the native front and back storage to the independent reader, including a
physical read that crosses the front budget. The theorem takes the initial
transcript and the Merkle opening operation as parameters. The native caller is checked below. The second pass remains separate.

## Native hash and authenticated openings

[The native leaf proof](NativeLeafHash.lean) checks little-endian serialization
and BLAKE3 output for every supported leaf length. [Parent hashing](NativeParentHash.lean)
uses the same BLAKE3 model on the ordered digest pair. [The opening
theorem](NativeAuthenticated.lean) composes the wire reads, root check and
preservation of repeated query occurrences.

[Transcript hashing](NativeTapeHash.lean) and [the v5 domain](NativeDomain.lean)
link the production Rust BLAKE3 calls to the independent transcript model.
[The first-pass composition](NativeFirst.lean) uses those results with the
native Merkle opening proof. Its entry point composes the extracted controllers in Lean.

## First-pass Rust caller

[The caller projection](walk.py) retains the original v5 rate, IV, walker,
`Solver::walk`, `Native::read`, `binding::Tape` and `binding::read` bodies.
Only the first-pass members of the two traits and their implementations are
needed. [The manifest](walk.json) pins all three Rust files, the retained
lines, tool flags, LLBC, generated Lean and imported definitions.

[The caller proof](NativeCaller.lean) connects that control flow to
`ReaderOpening.first_checked`. It covers invalid signer counts, the rate-one
query lookup, checked mode, the exact IV and public seed, the final transcript
check and the conversion from ordinary errors to `None`. A successful tape
retains the submitted suffix unchanged. `admitted` derives the seed and count
from the admitted fields, including the exact hint width. `binding_eq`
identifies this result with the full two-pass binding after repackaging the two
tape fields. `remaining` states the separate equation-pass obligation.

[The imports](RustWalk/FunsExternal.lean) use the extracted OOD read and
the translated introduction and outer loop with extracted readers. Rust
library error helpers have explicit Lean definitions. The caller discards
diagnostics, so the shim models ordinary error construction with tags and
assumes it terminates normally. The Aeneas model still distinguishes
failure or divergence from ordinary rejection.

## Rust callback adapters

[The adapter projection](adapters.py) keeps the complete OOD wrapper and
all fifteen methods in the five v5 reader traits. It retains both
position-error branches. [The proofs](NativeAdapters.lean) show equality
to the methods used in the first-pass schedule, including scalar limb
order, value-batch errors, the schedule, every phase and Merkle opening.
[The manifest](adapters.json) records the original files, projected bytes,
tools, translation and imported Lean definitions.

The following boundaries need source review.

* [The imported operations](RustAdapters/FunsExternal.lean) connect the
  projected interfaces to the separate controller and transcript
  translations. The external Rust signatures typecheck call sites.
  Placeholder bodies stay opaque to Charon and absent from the Lean
  computation. The two error variants for positions have distinct
  constructors until the diagnostic conversion.
* The pinned Aeneas translator reports a nested borrow cycle when its
  transcript stub contains a second borrowed slice under the mutable OOD
  reader. A type projection maps the underlying proof lifetime to an
  opaque state. The original exclusive reader borrow and Rust method
  bodies remain. The Lean state is the translated transcript with its
  complete proof slice. Source-level Rust borrowing and aliasing remain
  assumptions at this boundary.
* Aeneas includes a function restoring the borrow in each concrete OOD
  callback and omits that function from its generic trait declaration.
  The projector reversibly specializes the three return types and
  distinguishes the duplicate position-error name. All executable bodies
  are unchanged apart from that name. `root_back`, `draw_back` and
  `value_back` show that each callback returns the identity restoration
  on the updated state. `ood_read` checks the resulting composition.

The caller result does not establish allocator or compiler behavior,
the compiled binary, or the equation pass.

## Native flat constructor and checked WHIR rows

[The instance projection](instance.py) retains the native statement encoder,
path construction and compact verification constructor. The constructor model
preserves the statement transcript seed and the selected roster order.
[The equation-pass projection](equations.py) connects the actual adapter
methods to their translated callees, including the first/second observation
binding decision. The full result still depends on the second-pass law.

[WHIR capture](WhirEntry.lean) connects the exact authenticated first-pass
event list to the ordered WHIR proof sections, including repeated positions,
physical exhaustion and rejection. [The final row checks](WhirFinal.lean)
connect the extracted arithmetic to the reference equations. The deferred
basis and induced-weight evaluations are discharged separately.

## Public v5 entry points

[The entry projection](entry.py) retains both exported Rust functions
and their exact version 5, profile 1 and `[1, 1, 0, 0]` parameter values.
It compiles the byte-identical compact crate as the external `rust_roster`
library, using its `compact` dependency name from Cargo. [The manifest](entry.json)
pins both sources, the intermediate archive, the imported signatures and
the generated code. The archive uses a normalized compilation directory.

[The method imports](RustEntry/FunsExternal.lean) pass both fields of the
native kernel to the separate translation of the complete compact driver.
The projection copies the original kernel signatures and checks that
[the equation projection](equations.json) includes both method bodies
at the same source revision. The entry model uses those translated methods.
The extra local parameter for the open equation callback is reversible.

[The public entry theorems](NativeEntry.lean) distinguish two guarantees.

* For any equation callback, malformed statement or packet lengths cause
  rejection. A wrong expected vote, roster length, roster commitment or
  required bitmap also causes rejection. If the expected context matches,
  the exact submitted statement and packet go to the standalone verifier.
  The expected bitmap may be left unpinned. The submitted bitmap is still
  part of the verified statement.
* Conditional on `NativeEquations.SecondLaw`, standalone decisions agree
  with the reference and contextual decisions agree with the intended
  delivery relation on all machine slices. Neither the actual equation
  callback nor the source of trusted chain inputs is certified here.

## Native equation pass and opening

`exit.py` projects the retained v5 `read_equations` caller, its IV and rate,
the exact `Instance`, `Opening` and `StackShape` records. The manifest pins
all sources, selected bytes, LLBC and both handwritten imports. The projection
keeps the caller's `?` control flow. The host error converts to a unit tag for
ordinary rejection. Failure and divergence in Aeneas remain separate. The
opaque basis carrier models calls as `Slice E → Result E`.

`NativeExit.entry` fixes the IV, seed, packet suffix and every WHIR argument.
`NativeExit.finish_exact` checks physical exhaustion using the extracted
transcript. `NativeExit.Reduce` requires ordinary rejection exactly at a
rejected constraint prefix. A successful reduction passes the matching
shape, root, claim, basis, checked cursor and stored observations to WHIR.
`NativeExit.Suffix` requires WHIR and final exhaustion to deliver the same
complete log as the first pass on acceptance, or an ordinary error.

`NativeExit.reached` composes these two obligations. `NativeReached.standalone`,
`accepts` and `delivered` cover arbitrary input slices. An invalid structural
walk returns before calling the equation solver. `NativeReached.of_total`
keeps the stronger `NativeEquations.SecondLaw` available for evaluating
the second pass in isolation. The wrapper proof alone makes no claim
about the optimized reduction, host callback implementations, compiler,
runtime resource failures or cryptographic security.

## Checked WHIR dispatch and native domain operations

[The dispatch correspondence](NativeSecond.lean) relates the selected
standalone WHIR branch to the checked host, including the final transcript
exhaustion and the exact read returned to the v5 outer verifier.
[The initial reduction theorem](NativeInitialExit.lean) connects the first
digest, OOD challenges, and scalar to the same authenticated observation
sequence.

The standalone host uses extracted counted loops for scalar rounds,
query positions, inverse, normalizers, and weighted query columns.
The [domain correspondence](WhirDomain.lean) covers the checked field
calculation on the translated operations. The [named-roster release
audit](named-roster/README.md) connects these transcript results to the
pre-WHIR GKR, packed opening and signature-linking checks.

## Typed WHIR claim storage

The standalone checked host stores delayed OOD and query claims in two
typed records. The extracted append, count, direct lookup and activation
loops preserve the ordered claim lists and their challenges. Aeneas
also checks the vector movement used to extend and rotate query
coordinates. The bridge proves agreement with the independent fold for
every supported state, including repeated queries and the inactive
prefix. These definitions compose into the checked suffix that reaches
transcript exhaustion.
