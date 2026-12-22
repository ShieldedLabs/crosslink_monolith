# Full verification of two flat certificates

The parent proves the complete v5 verifier twice. A relay receives two public flat proofs and their ordered statements. It never needs raw signatures or signing history. The final verifier takes **one parent proof**, **two ordered public statements** and the expected configuration. Each statement is 238 bytes. Report the full parent certificate length and the 476 bytes of public input separately. An externally supplied roster commitment is part of each statement.

## What the circuit must enforce

1. Check each flat frame and public statement independently, including the enabled profile, lengths, bounds and full consumption. Each private input includes the explicit roster and all hints. No private input reference flag is needed.
2. For each child, check every key, weight, signer bit, strict quorum and roster digest. Repeating a vote remains permitted, with no pooling of stake. Each TFC and signer set must correspond to the same ordered public statement the caller checked.
3. Recompute all transcript operations, including the input digest, all challenges and grinding checks. Enforce BLAKE3 compression, chaining, domain separation, byte and field conversions, all commitment queries, authentication paths, repetitions and zero padding.
4. Enforce the standalone algebra, including gates, signature wiring, packing, row checks and terminal equalities. A host acceptance flag never satisfies a constraint by itself. All obligations must bind to the same two private inputs.
5. Verify the parent with no child reductions, proofs, rosters, hints, raw signatures or child replay. Check its own frame, public binding, commitment, transcript, constraints and final opening. Record a failed generation attempt even if retrying succeeds.

## Reusable verifier relation

[FullPair.lean](FullPair.lean) separates the public ordered pair from two private flat proofs. [The translated Rust entry point](RustRoster.lean) is a relay-side reference for the relation. It checks both children on their original bytes. It is never used as evidence of a constraint being enforced by the parent.

| Statement | What to review |
| --- | --- |
| [`Child`, `Relation` and `Claim`](declarations.txt#L331) | Each independent standalone verification under the same expected configuration. No child proof is needed to express the final public claim. |
| `ordered`, `lengths`, `both_admitted` | Injectivity of raw concatenation for equal-length statements, exact child caps and separate ordered admissions against caller-selected chain contexts. Digest binding is a separate requirement. |
| `child_opening`, `Opening.serializable`, `claim_iff` | Equivalence to normalized witnesses, including serialization, full transcript consumption, both sets of equations and size bounds. This establishes the target for a circuit implementation. |
| `translated` and `mixed` | Equivalence to the extracted Rust pair checker, conditional on the [transcript and algebra contracts](declarations.txt#L148). The executable Lean backend satisfies both. Their native Rust proofs are still open. |

Read the [complete statements](declarations.txt#L317) and [proofs](FullPair.lean) together. The existence of an opening is insufficient by itself to establish aggregate unforgeability.

## Roster hash in the relay

The [portable verifier](../../../engine/compact/src/lib.rs) computes the commitment itself before reading the transcript. [The compression proof](StandardMix.lean) covers both halves of the output for arbitrary block words, key, length, counter and flags. [Byte conversion and derive-key](StandardBlock.lean) cover each single-block call. [The two roster domains](StandardRoster.lean) bind the exact row bytes or ordered pair of child digests. Together these [discharge the roster hash assumptions](declarations.txt#L510) of the [tree traversal](RosterTree.lean). Every input reaching that step has already passed the admission checks.

This result covers the translated Rust implementation used by the flat verifier. Correspondence of the parent circuit’s hash constraints and the native transcript has to be established independently.

## Statement hash in the relay

The translated driver computes the seed before passing control to the native reader. The seed is the keyed BLAKE3 digest for the existing `flat/input` domain over the exact concatenation of the public statement, roster and hints. The three slices can end in the middle of any block or chunk. The driver holds one input block at a time.

* [Byte loading](StandardParts.lean) proves exact order and zero padding for a window in those three slices, including a window spanning both cuts.
* [Chunk processing](StandardChunk.lean) covers counters, lengths and flags through the last block. [The tree proof](StandardTree.lean) covers the ordered split, chunk numbers, parent and root flags, domain key and final bytes.
* [The exported theorems](declarations.txt#L547) give the exact 32-byte seed for all inputs up to 1 MiB and rejection for larger inputs. Admission implies the size bound. [Native tests](../../../engine/tests/compact_v5.rs) compare the slices against the concatenated input at block, chunk and capacity boundaries.

The [remaining reader contract](declarations.txt#L148) starts with a signer count, this seed and the unconsumed suffix. The native transcript must still produce the same event sequence or rejection as Lean. The separate algebra contract covers the verdict on those events. The parent circuit has its own seed computation with its own correspondence obligation.

## Proof transport

The native transcript consumes a single unread window from both ends. The Lean reader pre-splits the proof using the selected signer count and stores the back bytes in reverse order. A Merkle row or sibling keeps its original byte order. The [portable Rust primitives](../../../engine/compact/src/lib.rs) read one token from either end without allocation. Their [translated postconditions](declarations.txt#L558) cover arbitrary machine slices and lengths, including an empty token, exact exhaustion, and rejection without a subtraction underflow.

[TapeCursor.lean](TapeCursor.lean) compares complete reads of **a given chronological token sequence**. Three consecutive eight-byte words can form one scalar. If the sequence’s total front length equals the prescribed front budget, the [framing theorem](declarations.txt#L571) gives equivalent complete consumption by the single window and the reference cursor. Truncated packets may fail at different intermediate reads. [The first-step theorems](declarations.txt#L577) relate each extracted operation to the remaining trace.

[TapeScalar.lean](TapeScalar.lean) proves that the translated [scalar reader](../../../engine/tape-scalar.patch) returns the same three little-endian words and unread suffix as consecutive eight-byte reads. On failure it consumes only complete words. On success the packed integer is exactly the first 24 bytes in little-endian order. Requiring the two high words to vanish is equivalent to the [nonce width check](declarations.txt#L639). This result does not cover the grinding hash predicate.

[The scalar event theorem](declarations.txt#L641) assumes the reference front region contains at least 24 bytes and the unread window equals that region followed by the back bytes in wire order. Under those hypotheses, the independent Lean reader records the extracted integer and leaves the same unread window. It absorbs exactly those bytes in the reference sponge. The physical buffer proof below covers the translated transitions. Production hashing, conversion and integration still need correspondence proofs.

[TapeDigest.lean](TapeDigest.lean) covers both 32-byte digest reads. A [commitment root](declarations.txt#L692) produces its exact bytes and two scalar observations in order. Each observation contains 16 consecutive root bytes followed by eight zero bytes. A [Merkle sibling](declarations.txt#L702) comes from the back in its original byte order and leaves the reference sponge unchanged. The correspondence to the reference cursor assumes that the selected end contains a complete token. [Short windows](declarations.txt#L686) reject before returning an updated slice.

[TapeOod.lean](TapeOod.lean) connects the [translated controller](RustRoster.lean) to the first three operations in the independent schedule. It reads a commitment, draws one challenge per remaining variable, then reads one out-of-domain evaluation. The [exact result](declarations.txt#L792) uses the extracted root and scalar readers with the independent sponge. A missing root consumes nothing and suppresses all draws. A truncated value retains the root observations, all draws and any complete eight-byte words consumed from the value. The [initial opening](declarations.txt#L802) succeeds exactly when 56 bytes are available. The proof derives the initial front budget from the schedule.

The [initial replay theorem](declarations.txt#L822) covers the first opening. [TapeSchedule.lean](TapeSchedule.lean) extends it to every nonfinal WHIR level in the independent schedule. Each [interior call](declarations.txt#L795) needs either 56 front bytes or an empty back region, a representable unread window and no cached grinding challenge. The [schedule proof](TapeSchedule.lean#L470) derives these conditions from the initial split. Successful rounds consume the prescribed front bytes. Adaptive Merkle operations never consume front bytes or grow the back. The extra draw after position sampling leaves no pending challenge.

[The executable backend](declarations.txt#L868) reconstructs that unread window at each opening and invokes the translated controller. [Normal execution](declarations.txt#L880) is separate from the read decision, including on truncated proof suffixes. For every signer count from 1 to 1,024 and every seed and machine slice, [the complete replay](declarations.txt#L890) returns the same event list or rejection. [The driver](declarations.txt#L895) agrees with the independent verifier for every configuration and request. This backend still uses the independent sponge, shape computation, remaining reader operations and algebra. The [production adapter](../../../engine/src/flat/v5/ood.rs) and its callers require separate correspondence proofs.

[TapeSponge.lean](TapeSponge.lean) models the three 64-byte blocks in the [production transcript](../../../engine/proof-hash/src/lib.rs). The [frame theorem](declarations.txt#L953) covers zero through four pending slots and the exact zero padding at each block boundary. An observation or nonce occupies 24 data bytes plus an eight-byte little-endian tag. [Writing a slot](declarations.txt#L979) preserves the other bytes and first advances the chain when four slots are full.

The [portable Rust BLAKE3 routines](declarations.txt#L924) translated by Charon and Aeneas give the reference [initial chain](declarations.txt#L971) and [squeeze result](declarations.txt#L974). The first 32 output bytes determine the challenge and grinding word. The second 32 become the new chain. [The opening theorem](declarations.txt#L984) preserves a valid state for a subsequent squeeze, including after a short read. Rejection still stops the verifier. The scheduled backend continues to use the independent sponge. The [production transcript](../../../engine/proof-hash/src/lib.rs) now delegates its three-block buffer to the [translated Rust module](../../../engine/compact/src/lib.rs).

[TapeBuffer.lean](TapeBuffer.lean) relates all 192 bytes and the pending count to this model. The [callback contract](declarations.txt#L1009) requires the exact low and high outputs for each frame. The [portable translation](declarations.txt#L1037) satisfies it. The translated writes and squeezes preserve the layout, including implicit rollover and complete reset. Safe Rust callers construct the buffer from a chain or clone it. The block array and count are private. The [read-only snapshot](declarations.txt#L1100) returns the full layout and a count no greater than four. [Nonce setup](declarations.txt#L1121) proves that cloning, absorbing the tagged zero nonce and reading the last slot selects the intended block and half, including after a rollover. The native `blake3::Hasher` callback, domain constants, limb and tag conversions, nonce search and call sites need separate correspondence proofs.

[TapeBufferReader.lean](TapeBufferReader.lean) executes the translated opening controller with this physical state and the portable hash. The callbacks serialize observations and record events in Lean. [Initialization and the first opening](declarations.txt#L1091) need only two 32-byte inputs, a proof suffix and the draw count. [The exact result](declarations.txt#L1074) covers both short reads. [Interior openings](declarations.txt#L1081) require the schedule invariant and an incoming buffer representing the current sponge. Preserving this relation across all intervening native operations remains open.

The [reader and algebra contracts](declarations.txt#L148) now let the tape relation refer to the submitted proof suffix. This permits a native proof to require equality of the copy retained for equation replay. Lean reads its events directly. The [native transcript](../../../engine/tape-digest.patch) calls the extracted root and sibling readers in both checked and replay modes. [Integration tests](../../../engine/tests/compact_v5.rs) compare observed roots with two explicit scalar reads across sponge boundaries and check repeated left and right paths. Native correspondence must still cover cursor and path counter mutation, the remaining adaptive schedule and its budgets, authentication paths and row padding, transcript state, grinding, repeated queries, rejection and equation replay. These transport results alone establish no certificate acceptance or parent circuit enforcement.

## Complete replay with the physical buffer

[PhysicalKernel.lean](PhysicalKernel.lean) starts with the signer count, 32-byte statement seed and proof suffix. The [replay theorem](PhysicalKernel.lean#L94) gives the reference event sequence or ordinary rejection for every count and machine slice. Rust faults and divergence are separate outcomes and are excluded by the proof. No event list, intermediate state, successful parse or callback premise is supplied by the caller.

* [PhysicalTape.lean](PhysicalTape.lean) carries the same translated 192-byte buffer through every opening, scalar and challenge. The [state relation](PhysicalTape.lean#L34) compares the exact remaining front and back bytes, event order and cached challenge. The translated portable BLAKE3 operations supply both transcript hash outputs.
* [PhysicalChecks.lean](PhysicalChecks.lean) checks the two high nonce limbs, tag 4 and the 17-bit predicate. The [challenge reader](PhysicalTape.lean#L131) consumes the cached value once before squeezing again. The translated back and sibling reads feed the Lean Merkle traversal. Shared paths retain every requested row in query order, including repeats.
* [PhysicalRoute.lean](PhysicalRoute.lean) proves [positive query counts](PhysicalRoute.lean#L112) and composes the checks [through the final round](PhysicalRoute.lean#L209). The final level consumes its cached challenge during position sampling even without a later extra draw. Successful replay requires two empty regions and an empty cache.

The [translated driver with this backend](PhysicalKernel.lean#L109) agrees with the independent verifier on every configuration and request, using Lean for the equation check. The backend splits the suffix into two slices before replay. Native Rust instead updates one unread window. Correspondence of that mutable cursor with adaptive scheduling, native domain and byte conversions, optimized hash callbacks, Merkle processing and equation replay remains open. This result covers verification of submitted nonces. It gives no guarantee about finding one during proving.

## Extracted transcript controllers

[The native flat reader](../../../engine/src/flat/v5.rs) first computes the dimensions from the number of selected validators. It reads the initial commitment, runs the prefix, then processes every WHIR level. The [composition theorem](declarations.txt#L2224) gives identical acceptance and rejection for all configurations and byte lists when the extracted driver uses the following controllers with the physical Lean callbacks and Lean equations.

| Review the extracted operation | What the Lean statement covers | What remains outside the theorem |
| --- | --- | --- |
| [Dimensions](declarations.txt#L1323) | Every machine input. Reject outside 1 through 1,024. Recover the exact six fields for supported counts. | Production caller dispatch. |
| [Position decoder](declarations.txt#L1437) and [sampling](declarations.txt#L1482) | Exact little-endian positions across word boundaries. Keep repetitions and the final short batch, with the same sampler effects. | The outer sampling loop is modeled in Lean. |
| [Round arithmetic](declarations.txt#L1589) and [ordered table](declarations.txt#L1673) | Every supported count yields the prescribed folds, remaining variables, depth, queries, data words, padded words and final flag. | The count list is supplied by Lean. The [upstream table test](../../../engine/src/flat/v5/level_tests.rs) checks the native values separately. |
| [Prefix](declarations.txt#L1771) and [physical execution](declarations.txt#L1829) | Exact ordering of draws and batched scalar reads. Generic failures retain the first error and reached state. | The actual Rust transcript callbacks are instantiated separately. |
| [One WHIR phase](declarations.txt#L1993) and [physical callbacks](declarations.txt#L2138) | Check either the next root or residual scalars, the 17-bit nonce, sampled positions, the optional extra draw, opening and final rounds. The adapter uses the physical buffer and returns ordinary rejection on an error. | Native Merkle processing, optimized hashing and conversions. The rejected physical program exposes no state. |
| [Combined replay](declarations.txt#L2204) | The same ordered events or rejection for every signer word, 32-byte seed and tail. [The loop in Lean](Controller.lean) threads each returned root into its successor. | Native loop correspondence, transport and the equation evaluator. |

The [extraction script](controllers.py) translates four complete dependency-free files used directly by the engine. It checks that each compilation depends only on its one source, runs the Rust module tests, and compares generated Lean and manifests byte for byte. The source and compiler pins remain part of the trust boundary.

## Two replayed child witnesses

[RelayTape.lean](RelayTape.lean) ties each admitted input to its submitted statement, roster, hints and suffix. It recomputes the seed from the three prefix slices and obtains the signer count by dividing the hint length by 80. The [event theorem](declarations.txt#L2276) proves there is exactly one accepted sequence precisely when the admitted input passes. It also requires the roster root and the equation check on that same sequence.

The [claim](declarations.txt#L2289) is equivalent to two such inputs, in the submitted order and under the expected configuration. The [caller theorem](declarations.txt#L2294) keeps each context and optional bitmap pin independent. The [translated relay checker](declarations.txt#L2301) checks the supplied pair of child packets. These statements concern the verifier relation. They leave open the proof that the production circuit enforces this relation and the separate argument for cryptographic security. No reviewer sign-off follows from the kernel replay.

## Recipient checks

[FullParent.lean](FullParent.lean) checks the actual [portable parent interface](../../../engine/compact/src/lib.rs) translated by Charon and Aeneas. The [native verifier](../../../engine/src/flat/full/mod.rs) supplies the cryptographic body callback. The independent Lean envelope accepts exactly two 238-byte statements, the expected `CLBFULL6` profile and a nonempty body within the 1 MiB total limit. The child packets never cross this interface.

| Declarations | What is checked |
| --- | --- |
| [`profile`, `Accepts`, `Law`](declarations.txt#L390) | The marker, complete suffix, size bounds and the precise remaining body premise. |
| `translated_payload`, `translated` | Every representable input either fails framing or passes the entire body with the statements in the original order. Only the body contract can establish cryptographic acceptance and exact internal consumption. |
| `translated_for`, `pinned_children` | Each expected context and optional bitmap restriction is enforced independently. If the two-child claim holds, each child then meets its own standalone caller policy. This conditional theorem does not derive the claim from the parent body. |
| `lengths` | Every accepted parent supplies exactly 476 bytes of public statements, in addition to its bounded packet. |

[Framing tests](../../../engine/tests/parent_frame.rs) check the marker, length boundaries and both signer policies. A test backend panics if invalid framing reaches it. The [full integration run](../../recursion/full/check.sh) checks the native implementation separately against three expected parent files, including two independently signed 1,024-signer votes.

## Evidence boundaries

The [v3](../../recursion/README.md) and [v5](README.md) partial WHIR merges are intermediate baselines. Both expose reductions and require child checks at the recipient. Their size figures do not measure full recursion. A circuit witness is private to the computation in the sense that the recipient need not supply it. The protocol has no zero-knowledge requirement.

[REC-01 through REC-14](../../recursion/REVIEW.md) track requirements and pending audits. Full recursion inherits the flat completeness and security requirements. Statement validity, honest attribution, soundness of the commitment and proof system, security against classical and quantum adversaries, and correct compiler and hardware execution are separate questions. Extraction is optional as a proof technique.

## Deferred design bookmark

How should full recursion verify an arbitrary number of fat pointers? This question is deferred. No future tree shape, fan-in, public-input encoding or recursive child format has been chosen. Keep the single-child relation reusable. The current work covers exactly two flat proofs.
