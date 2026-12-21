# Security claims for the flat prover and recursive merge

**Partial formal verification.** The Lean kernel checks the stated models.
The v3 Rust verifier has no end-to-end formal proof.
In particular, an accepted certificate does not yet have a proved computational
soundness bound for the v3 Fiat–Shamir protocol. These results are for
engineering review. They do not establish production readiness.

## What a certificate should mean

The verifier's caller fixes the ordered public statements, verifier version,
WHIR profile and consensus context. Each statement fixes a vote, roster length,
ordered roster commitment and signer bitmap. Each selected distinct key must
have a valid BLINCS-128 signature on its vote. Stake must exceed two thirds
**within each vote**. A merge checks two to eight statements. Repeating one
adds no stake. If consensus requires different heights or unique votes the
caller must enforce that policy. The certificate reveals roster data and
intermediate digests. Zero knowledge is outside the design.

## Recursive BLAKE3 authentication in v3

See the [recursive proof map](../verification/recursion/README.md) and
[review questions REC-01 through REC-14](../verification/recursion/REVIEW.md).
The model covers one parent over flat children. Its
[ordered forest theorem](../verification/recursion/RecContract.lean)
relates all deferred checks to directly checked openings before proof
compression. The [suffix construction](../verification/recursion/RecSuffix.lean)
uses those openings to reconstruct bytes. The [relay serializer](../verification/recursion/RecRelay.lean)
uses one supplied assignment to build every child file in the stated order.
The [proposed rule for prior issuance](../verification/recursion/RecCredit.lean)
makes the receipt and verification requirements explicit for a single
outcome of the experiment. Extracting the openings, proving native acceptance
and establishing the joint experiment are separate obligations.

The [physical rows](../verification/recursion/RecPhysical.lean) pack a
BLAKE3 call into 18 columns. Given injective encoding of 64-bit words,
valid compression gates and the [specified placement](../verification/recursion/RecPlaced.lean),
`Physical.represents` derives the authentication equations from the
fixed and copied columns. `Physical.projection` shows that the row
coefficients read the same message words. The placement still has to
be derived from the Rust builder.

For the interactive link check, `Physical.local_bound` counts final-claim
coincidences for a fixed incorrect instance under these premises and
independent uniform challenges. It assumes correct terminal evaluation.
The fraction is at most `55 / 2^192` for up to 18 rounds. The commitment,
Fiat–Shamir transcript and classical and quantum composition arguments
remain open.

The [current parent](../engine/MERGE.md) proves a set of opening equations
and replays public reductions. [MergeAuth.lean](MergeAuth.lean) establishes
the following deterministic properties.

* `linked_iff`, `skip_prefix` and `path_iff` reduce linked satisfying
  compression tapes to a keyed single-chunk BLAKE3 calculation with a
  possible known prefix, followed by the ordered sibling path.
  `batch_unique` and `batch_size` cover the fixed 24-byte projection slots.
* `initial_projection` accounts for reversal of base-field lanes.
  `extension_projection` expands each extension lane using its three
  limbs. Both agree with adjacent folds over the modeled field.
* `shared_leaf` preserves the weight of each repeated query.
  `split_checks` shows that enforcing the projected value and continuing
  with that scalar is equivalent to continuing with the direct batch. All
  final-level queries still have to match their own expected values.

These theorems assume the specified row and path equations. They do not
derive the queries from a cryptographic transcript, prove the compiled
Rust constraint generator equivalent, bound the probability that a bad
opening passes the combined proof, or prove BLAKE3 binding. The interactive
bounds below concern the stated subprotocols under their assumptions.
They cannot be used as a soundness bound for the complete v3 protocol.

## Scope of the earlier aggregate models

The following execution-proof theorems refer to the previous zkDSL guest
split. They do not certify the new parent. The roster specification still
applies to each public vote.

* [Assurance.invalid_vote](Assurance.lean) localizes an invalid accepted
  aggregate to one or more of three events in the model. The execution proof
  could pass without a satisfying guest execution. Different child or ordered
  list bytes could hash to the same digest. Or a standalone child could pass
  while authentication, roster validation or a selected signature fails.
  The theorem assumes injective field encoding and a fixed point dimension.
  It proves a logical implication. Bounding the event probabilities for an
  efficient adversary requires additional cryptographic arguments.
* [Security.conditional_soundness](Security.lean) establishes the intended
  predicate for every input given a bound guest execution, agreement of the
  host and guest records, correct native admission and authentication, and
  standalone signature soundness. The last premise is substantial.
  `conditional_completeness` constructs acceptance given standalone builders
  and a complete VM prover. [Recursive.join_iff](Recursion.lean) proves that
  splitting the native and guest checks preserves the standalone terminal
  equation at the same point. An opening witness in these theorems is a
  mathematical object. The results provide no efficient extractor.
* [FlatRoster.check_iff](FlatRoster.lean) proves equivalence between decoded
  admission and the specification for 1–1,024 positive-stake, distinct keys,
  nonzero height, a precommit, in-range bits and strict weighted quorum.
  The model proves exact sums, count of distinct signers, prefix and integer
  bounds, and the connection to Clean's quorum circuit. Two accepted rosters
  with identical ordered keys and weights have signer intersection above
  one third of the stake. `Security.no_conflict` excludes a conflicting
  pair if at most one third of the stake is faulty and honest keys follow
  the non-equivocation rule for that pair. Consensus must supply the rule.

## Interactive wiring check

Fix a trace and expanded wiring schedule before sampling challenges. Let
`q = 2^192` and let `d ≤ 20` cover up to 1,024 × 561 rows after padding.
Assume a field of characteristic two and size q, independent uniform challenges,
the true committed trace at opening time and correct honest folds.

| Step | Kernel-checked result | Error contribution |
| --- | --- | ---: |
| [Wiring](Wiring.lean) | Agreement of tiled streaming and dense evaluators. A violated wire gives a nonzero residual polynomial of total degree at most d + 1 when destinations are distinct. | (d + 1) / q |
| [LinkSumcheck](LinkSumcheck.lean) | The compressed quadratic has the required endpoints. A false starting claim can agree with the honest terminal claim on at most the stated fraction of paths, even with adaptive messages. | 2d / q |
| [Terminal](Terminal.lean) | A different 32-word vector sent before five fresh coordinates has a nonzero difference polynomial of degree at most five. | 5 / q |

[LinkSecurity.interactive](LinkSecurity.lean) combines the first two counts.
`Terminal.full_size` counts full transcripts including the last query. The
combined bound is **(3d + 6) / q ≤ 66 / 2^192** for this interactive wiring
check on a fixed invalid trace. It excludes every other proof component and
the cost of replacing ideal challenges with a hash transcript.

* [WireGuard.batch_distinct_iff](WireGuard.lean) relates a 32-bit seen mask
  and sticky overlap flag to distinct destination cells across signature
  blocks. The [Rust verifier](../engine/src/flat/wiring.rs) now enforces
  that precondition. A shared source may still feed multiple destinations.
* [GroupedWiring.folded_product](GroupedWiring.lean) proves the nine-group
  prover dot product agrees with the 18-column wiring matrix after arbitrary
  linear combinations of active rows. It uses the same distinct-destination
  guard and the prover's two additional bitmask checks. `input_weight`
  derives the coefficient from the guard and `mask_eq` checks the exact
  grouping of the input columns. The model keeps all four dense output
  coefficients. `split_first_round` proves that low rows with a zero high
  partner contribute the same sum to both first-round coefficients.
  `grouped_rounds_match_every_dense_message` compares the
  Rust source accumulation and folded transcript with an independent dense
  evaluation of the shared schedule.
* [Folds.complete](Folds.lean) covers the honest high-coordinate-first
  recurrence over padded rows, point reversal and the final dot product.
  `normalized_messages` proves that carrying a common multiplier through
  the message sequence gives the same entries as folding both tables
  directly. `update_zero` handles a missing upper row when the challenge
  differs from one. `update_scaled` also covers taking the upper row at
  one. `scaled_products` is independent of the column count. Rust tests
  force both exceptional challenges (zero and one) and compare the full
  grouped transcript with the dense reference using fresh and nonzero
  scratch buffers. The field inverse implementation is outside this model.
  [PackedIO.verify_iff](PackedIO.lean) proves the low-word opening equation
  from exact individual block openings on a common layout with zero padding.
  `PackedIO.lane_values` proves that combining low-point evaluations
  with lane weights recovers the full point evaluation. `wire_message`
  and `wire_opening` check both uses of the 32 words per lane, before
  and after sampling the five word coordinates. `lane_slice`
  checks the word, call and lane ordering for one bit of a 64-word
  strip. `lane_transpose` proves the projection identity given an
  additive coordinate map and a packing basis. It leaves the concrete
  field representation and the implementation of the transpose abstract.
  The Rust tests `strip_slices_match_direct_bit_evaluations_with_padding`
  and `prepared_lanes_match_direct_projection` check the two halves of
  this computation against direct evaluation on partial stacks.
  `stackIndex` and `stack_position` describe the bijection from strip,
  group, lane and word to stack offset. `stack_padding` shows that
  filling spare lanes with a repeated input before masking yields
  the zero-padded row sequence. Rust initializes three equally sized
  slices in parallel. Its call to `assume_init_vec` requires every slot
  to have been written on success. The proof models the layout only.
  It does not check Rayon's execution or Rust memory safety.
  `witness_stack_matches_scalar_rows_for_every_padding_length` and
  `invalid_compression_aborts_stack_construction` exercise successful
  fills, partial groups, all padding lengths and early errors.
  The proof of the count and these algebraic lemmas use separate models.
  Connecting all of them to the actual transcript reader remains open.

## Interactive BLAKE3 compression check

Fix the entire Boolean witness table **before** the verifier samples any
of these challenges. Suppose at least one active row has an incorrect
carry tape or digest for its padded compression input. Under independent
uniform challenges in a characteristic-two field of size q, and given
the **exact 64 final slices of that table**, the probability that the
arithmetic reduction accepts is at most **(11,055 + 3d) / q**.
Here d is the logarithm of the padded call count.

| Step | Why an incorrect claim can survive | Error contribution |
| --- | --- | ---: |
| [Gate powers](HashBinding.lean) | At least one nonzero residual in 11,008 gates gives a nonzero polynomial of degree at most 11,007. | 11,007 / q |
| [Row selector](HashBinding.lean) | The residuals across the rows are evaluated at d coordinates. | d / q |
| [Call sumcheck](HashProtocol.lean) | A checked quadratic is fixed before each fresh challenge. | 2d / q |
| [Gate reduction](HashProtocol.lean) | Fourteen rounds reduce 16,384 padded gates to one triple. | 28 / q |
| [Joint claim](HashSoundness.lean) | A false terminal product requires a different triple. Its three coordinates and the two memory limbs are batched at a fresh scalar. | 4 / q |
| [Word reduction](HashSoundness.lean) | Eight rounds reduce the 256 padded words to 64 slices. | 16 / q |

`HashRounds.Soundness.interactive` counts all accepting paths for
adaptive prover messages. The memory query comes after the triple and
before the two limbs. Any wrong gate product gives different tuples
for every one of those memory queries, so this argument adds no error
for the four memory coordinates. It makes no independent claim about
the correctness of the memory limbs. `full_size` specializes the count
to d ≤ 20 and q = 2^192, giving **11,115 / 2^192**.

This is a component bound in the interactive model. The verifier still
needs to authenticate the slices. The calculation excludes the link
check, commitment scheme, Fiat–Shamir, implementation errors and the
connection from the padded inputs to BLINCS-128. It does not give a
security level for a fat pointer.

## Interactive packing check

[HashPacking.sound](HashPacking.lean) treats the first set of 64
slice values as an untrusted message. If that message differs from
the virtual slices, a dot product with 64 independent, uniform field
elements agrees with probability at most 1/q. The prover can adapt
the h subsequent reduction messages to earlier challenges. Assuming
exact final evaluations of the packed stack, the entire packing check
accepts the incorrect message with probability at most **(1 + 2h) / q**.
The physical table has 2^h block positions after padding.

[HashLayout](HashLayout.lean) proves two deterministic identities.
`slices` reconstructs the virtual 64 values from three strips, assuming
unused whole groups are zero and the stored groups fit in the stack.
`physical_slice` identifies each of the final evaluations with a direct
sum over the word addresses of that stack. These results apply to
arbitrary field entries, including invalid active compressions.
The [Rust test](../engine/src/flat/packing.rs) compares the two sets
of slice values directly against bits in the same stack and checks
that changing the last virtual slice fails verification. It covers the
three lane reuse modes. This is an implementation test at selected
points. The physical evaluation still needs authentication.

## Through the combined opening

[HashContinuation](HashContinuation.lean) proves that replacing an
ideal check by a later reduction adds at most the later reduction's
error when the bound holds for each prefix. It allows subsequent
prover messages to depend on all preceding challenges.
[HashStack](HashStack.lean) applies this to the first two bounds
above for BLAKE3 and packing. It permits arbitrary entries in the
stored groups and requires omitted groups to be zero. At 1,024
signatures there are 574,464 active calls, nine groups of 65,536
calls and three strips. These occupy 27 positions in a 32-block
cube. Thus d = 20 and h = 5.

| Interactive check on a fixed table with a bad active compression | Additional error | Cumulative error |
| --- | ---: | ---: |
| Through 64 virtual slices | 11,115 / q | 11,115 / q |
| Through 64 physical slices | 11 / q | 11,126 / q |
| Two rows of eight ring-switch challenges | 2 / q | 11,128 / q |
| One scalar for nine link blocks and one out-of-domain claim | 10 / q | 11,138 / q |

[RingMap](RingMap.lean) proves that the two rows of field challenges
batch distinct slice vectors with error at most 2/q. It assumes the
first 64 Frobenius conjugates of the word generator are distinct.
The optimized evaluation formula additionally uses that 64 squarings
fix the generator. [RingStack.dense_target](RingStack.lean) relates
the true slice target to a weighted sum of the packed witness words.
[RingBatch](RingBatch.lean) covers the final scalar, the order of
claims and the multilinear extension of the joint weight. The Rust
agreement test checks the actual generator, target and weight against
direct evaluation for four dimensions. The Lean results are symbolic
in the field and generator.

[HashOpening.full_size](HashOpening.lean) counts all accepting paths
through the 154 challenges of **this arithmetic subprotocol** with
q = 2^192. It assumes a fixed Boolean witness before the initial
batching, independent uniform challenges, and an ideal check of the
combined opening value. Arbitrary claimed and true side values may
be fixed before the last 17 challenges. Intervening link messages
are outside the count. The proof does not require the side values
to match for its bound on incorrect compressions.

The last column is conditional on the combined evaluation being
authenticated. The proof leaves WHIR soundness, transcript security,
the connection between the compression table and valid votes, and
the recursive verifier outside its scope. The wiring result above
has separate hypotheses. These two bounds do not by themselves
give an end-to-end error probability.

## Other checked components

* [Unrank](Unrank.lean) proves that the four greedy WOTS rank selections
  reconstruct every 128-bit input and produce the prescribed 64 digits.
  [Wots](Wots.lean) proves the 89-step schedule preserves endpoints.
  [Blake3](Blake3.lean) proves the Clean full adder and ripple addition.
  `carry_bits` and `trace_adder` connect the witness generator's
  32-bit carry expression to the Clean adder specification at every
  position. `pack_pair` checks the little-endian packing of two words.
  `eight_calls_match_scalar_strips_and_check_every_digest_word` compares
  the parallel and scalar witnesses against the same BLAKE3 examples
  and flips each claimed output word in each lane. The separate
  `flat_calls_match_guest_lookups` test compares all 561 calls with the
  guest's schedule.
* [Compression](Compression.lean) proves that the bitwise equations of
  the seven-round compression model determine a unique tape of 336
  carry words and the word-level digest for each padded input. The proof
  includes the 256 output equations and the high carry of every addition.
  The [streamed comparison](CheckCompression.lean) checks every
  modeled linear form against the implementation for both test signatures
  and 16 corrupted rows. This is a test of Rust agreement, with the
  universal theorem limited to the Lean schedule. Correct encoding of
  the padded input and its binding to the signature remain external.
* [LinearWires](LinearWires.lean) checks additivity of all three linear
  forms over Boolean rows before taking any products, including the
  IV cancellation, permutations, supplied carries and final claimed
  outputs. This holds for arbitrary word values. It does not yet prove
  the extension-field implementation. Rust checks the latter with
  `linear_forms_commute_with_folding` and compares the on-demand
  differences with explicitly materialized field rows and gate products
  in `dense_step_matches_separate_fold_and_gate_evaluation`.
* [HashRounds](HashRounds.lean) proves completeness of the honest
  BLAKE3 sumcheck at the level of field-valued triples. For any power of
  two rows of valid compressions or zeros, `complete` starts with a zero
  claim and proves each round check and the last row's weighted residual.
  The proof works for arbitrary gate weights, selectors and challenges
  over a field of characteristic two. It accounts for low-coordinate-first
  pairing, the first message with no stored residuals and the omission
  of the 256 output gates from the quadratic term. The final residual uses
  all 11,008 gates. The result stops at the folded triples.
  The Rust test `factored_round_matches_direct_polynomial` checks the
  coefficient and update code against direct polynomial evaluation.
* [HashSelector](HashSelector.lean) proves `active_mass`, the low-bit
  scan for the IV selector on active calls. It includes the full cube,
  the zero prefix and every intermediate length. `projection` proves
  that folding the triples is equivalent to evaluating the same linear
  forms on the 11,904 folded bits and the folded IV selector, given those
  formulas for each row. The Rust test
  `active_selector_matches_dense_evaluation` checks every prefix up to
  2,048 rows at Boolean and extension-field points.
* [HashLayers](HashLayers.lean) connects the honest BLAKE3 claim to both
  layers of [gkr.rs](../engine/src/gkr.rs). `Layer.complete` proves
  the call reduction reaches a claim that agrees with the 14-round gate
  reduction, the combined wire and memory claim, and the eight-round
  reduction to 64 slices. It accounts for both zero-padded tables,
  the gate weight on the first and third coordinates, the IV constant,
  the two memory limbs and the low-bit-first pairing of whole blocks.
  The hypothesis supplies per-row linear formulas. The model defines
  the transpose by sums of coefficients. The Rust reverse pass, the
  encoding of field elements and binding the supplied slices to the
  commitment remain separate obligations. The test
  `both_layers_match_direct_wires_and_slices` checks the actual Rust
  transpose and transcript against direct sums for arbitrary field
  inputs with three choices each of selector and batching challenge.
* [FieldWires](FieldWires.lean) instantiates the linear formulas from
  the Boolean compression program. `matrix_value` holds for arbitrary
  supplied bits and IV selector. `complete` requires the active rows to
  be valid compressions and every other row to be zero. Its weights are
  consecutive powers starting at exponent zero in gate order. The
  [matrix comparison](CheckWireMatrix.lean) exercises all 393,150,720
  binary coefficients of the forward and transposed Rust wiring against
  Lean. This establishes test agreement for the basis inputs. The
  universal proof applies to the Lean model.
* [Buckets](Buckets.lean) proves that collapsing a histogram by adding
  its upper half into its lower half recovers the sum of weights for
  each set bit of the key (`bitSums_eq`). The first two rounds
  share five-bit keys. `product_bit`, `woven` and `split_bits` check
  products of XOR differences and their positions in the packed words.
  `binary_round` proves the interpolation from three of those bits.
  `product_bound` and `distinct_products` check the range and uniqueness of
  nonzero unordered nibble pairs. `nibble_lookup` proves the weighted
  table dot product including zero factors and both factor orders.
  `byte_round` combines three lookups for the eight-call product.
  Both interpolation proofs assume
  the keys represent the low, high and XOR evaluations. For rounds five
  and six, `weighted_bytes` proves that grouping weighted left inputs by
  bytes of the right input gives the direct product sum. `byte_sum` and
  `packed_products` derive the two operands from 64-bit shifts, XOR and
  little-endian byte extraction, assuming each table entry is the sum
  of its selected bit weights. For rounds seven and eight,
  `gate_columns` proves the same bit order for transposed XORs of
  whole words. `gate_tile` shows that sixteen groups of four products
  give the weighted sum over all 64 gates, assuming `BitFold` implements
  the indicated table sum. `packed_capacity` proves the byte-count
  inequality for reusing the packed allocation after eight rounds.
  These theorems model the operations independently of Rust, the
  allocator and the compiler. The Rust test
  `packed_rounds_match_direct_products` checks the machine-word operations
  on padded and unpadded inputs against direct sums for the first ten rounds,
  including differences that span several packed words.
  `weighted_bytes_cover_all_keys_and_scalar_tails` exercises every
  right-input key, repeated values and incomplete batches of four gates.
  `gate_tiles_match_direct_lookup_for_both_widths` compares the
  tiled fold with the direct implementation at both word widths.
  `five_bit_keys_cover_every_pair_in_every_position` and
  `compact_nibble_table_covers_both_orders_and_zero` check all 256
  input pairs. `histogram_bits_include_each_weight_exactly_once`
  exercises all five-, six- and eight-bit keys in isolation.
  `Buckets.factored_coefficient` proves that splitting the selector into
  low and high tables gives the same coefficient sum at the flattened
  row indices. `Buckets.fold_value` checks the shared quadratic factor.
  The Rust test `factored_round_matches_direct_polynomial` compares the
  three coefficients and every folded value with direct evaluation on
  both sides of the 1,024-pair tile boundary.
* [Encoding](Encoding.lean) covers little-endian limbs, eight header cells,
  192-bit value packing, hint constraints, odd-length padding and ordered
  child digests. [Binding](Binding.lean) proves injectivity before hashing
  at a fixed dimension and identifies the actual byte inputs in a binding
  failure for the earlier guest boundary. Its Keccak function is abstract.
* [WhirRows.grouped_iff_paired](WhirRows.lean) proves the grouped opening
  scheduler preserves slot coverage, uniqueness and predecessor checks,
  including tails and repeated sampled positions. It assumes the generator
  powers have the required order, faithful loop and memory semantics, and a
  common row predicate. It does not verify the WHIR row predicate itself.

## Remaining obligations for end-to-end assurance

1. Prove that the emitted schedule covers exactly BLINCS-128 verification,
   including all FORS and hypertree paths, addresses, message binding,
   signature inputs and key encoding. Prove the Rust and zkDSL schedules
   agree with the modeled BLAKE3 compression for all inputs. Establish
   the connection between the bit constraints and committed words.
2. Connect the separate arithmetic and wiring proofs, prove WHIR binding
   and the recursive opening argument with concrete parameters for each enabled profile.
   Account for concurrent proofs, all random challenges, transcript domain
   separation and Fiat–Shamir in the intended adversary model.
3. Connect canonical parsing, roster commitment, point and digest encoding,
   compiler, memory, arithmetic and Rust implementations to these models.
   Establish sound extraction or an equivalent computational reduction
   for the recursive proof. State the hash and signature assumptions needed
   for the intended post-quantum claim.
4. Validate consensus policy, resource limits and malformed-input behavior.
   Seek independent review before use with real stake.

Run the [reproduction checks](README.md) to build the proofs, audit axiom
dependencies and compare the model with selected Rust executions.
