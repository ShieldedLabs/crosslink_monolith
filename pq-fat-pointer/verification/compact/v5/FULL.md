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
| [`Child`, `Relation` and `Claim`](declarations.txt#L404) | Each independent standalone verification under the same expected configuration. No child proof is needed to express the final public claim. |
| `ordered`, `lengths`, `both_admitted` | Injectivity of raw concatenation for equal-length statements, exact child caps and separate ordered admissions against caller-selected chain contexts. Digest binding is a separate requirement. |
| `child_opening`, `Opening.serializable`, `claim_iff` | Equivalence to normalized witnesses, including serialization, full transcript consumption, both sets of equations and size bounds. This establishes the target for a circuit implementation. |
| `translated` and `mixed` | Equivalence to the extracted Rust pair checker, conditional on the [transcript and algebra contracts](declarations.txt#L221). The executable Lean backend satisfies both. Their native Rust proofs are still open. |

Read the [complete statements](declarations.txt#L390) and [proofs](FullPair.lean) together. The existence of an opening is insufficient by itself to establish aggregate unforgeability.

## Roster hash in the relay

The [portable verifier](../../../engine/compact/src/lib.rs) computes the commitment itself before reading the transcript. [The compression proof](StandardMix.lean) covers both halves of the output for arbitrary block words, key, length, counter and flags. [Byte conversion and derive-key](StandardBlock.lean) cover each single-block call. [The two roster domains](StandardRoster.lean) bind the exact row bytes or ordered pair of child digests. Together these [discharge the roster hash assumptions](declarations.txt#L583) of the [tree traversal](RosterTree.lean). Every input reaching that step has already passed the admission checks.

This result covers the translated Rust implementation used by the flat verifier. Correspondence of the parent circuit’s hash constraints and the native transcript has to be established independently.

## Statement hash in the relay

The translated driver computes the seed before passing control to the native reader. The seed is the keyed BLAKE3 digest for the existing `flat/input` domain over the exact concatenation of the public statement, roster and hints. The three slices can end in the middle of any block or chunk. The driver holds one input block at a time.

* [Byte loading](StandardParts.lean) proves exact order and zero padding for a window in those three slices, including a window spanning both cuts.
* [Chunk processing](StandardChunk.lean) covers counters, lengths and flags through the last block. [The tree proof](StandardTree.lean) covers the ordered split, chunk numbers, parent and root flags, domain key and final bytes.
* [The exported theorems](declarations.txt#L620) give the exact 32-byte seed for all inputs up to 1 MiB and rejection for larger inputs. Admission implies the size bound. [Native tests](../../../engine/tests/compact_v5.rs) compare the slices against the concatenated input at block, chunk and capacity boundaries.

The [remaining reader contract](declarations.txt#L221) starts with a signer count, this seed and the unconsumed suffix. The native transcript must still produce the same event sequence or rejection as Lean. The separate algebra contract covers the verdict on those events. The parent circuit has its own seed computation with its own correspondence obligation.

## Proof transport

The native transcript consumes a single unread window from both ends. The Lean reader pre-splits the proof using the selected signer count and stores the back bytes in reverse order. A Merkle row or sibling keeps its original byte order. The [portable Rust primitives](../../../engine/compact/src/lib.rs) read one token from either end without allocation. Their [translated postconditions](declarations.txt#L631) cover arbitrary machine slices and lengths, including an empty token, exact exhaustion, and rejection without a subtraction underflow.

[TapeCursor.lean](TapeCursor.lean) compares complete reads of **a given chronological token sequence**. Three consecutive eight-byte words can form one scalar. If the sequence’s total front length equals the prescribed front budget, the [framing theorem](declarations.txt#L644) gives equivalent complete consumption by the single window and the reference cursor. Truncated packets may fail at different intermediate reads. [The first-step theorems](declarations.txt#L650) relate each extracted operation to the remaining trace.

[TapeScalar.lean](TapeScalar.lean) proves that the translated [scalar reader](../../../engine/tape-scalar.patch) returns the same three little-endian words and unread suffix as consecutive eight-byte reads. On failure it consumes only complete words. On success the packed integer is exactly the first 24 bytes in little-endian order. Requiring the two high words to vanish is equivalent to the [nonce width check](declarations.txt#L712). This result does not cover the grinding hash predicate.

[The scalar event theorem](declarations.txt#L714) assumes the reference front region contains at least 24 bytes and the unread window equals that region followed by the back bytes in wire order. Under those hypotheses, the independent Lean reader records the extracted integer and leaves the same unread window. It absorbs exactly those bytes in the reference sponge. The physical buffer proof below covers the translated transitions. Production hashing, conversion and integration still need correspondence proofs.

[TapeDigest.lean](TapeDigest.lean) covers both 32-byte digest reads. A [commitment root](declarations.txt#L765) produces its exact bytes and two scalar observations in order. Each observation contains 16 consecutive root bytes followed by eight zero bytes. A [Merkle sibling](declarations.txt#L775) comes from the back in its original byte order and leaves the reference sponge unchanged. The correspondence to the reference cursor assumes that the selected end contains a complete token. [Short windows](declarations.txt#L759) reject before returning an updated slice.

[TapeOod.lean](TapeOod.lean) connects the [translated controller](RustRoster.lean) to the first three operations in the independent schedule. It reads a commitment, draws one challenge per remaining variable, then reads one out-of-domain evaluation. The [exact result](declarations.txt#L865) uses the extracted root and scalar readers with the independent sponge. A missing root consumes nothing and suppresses all draws. A truncated value retains the root observations, all draws and any complete eight-byte words consumed from the value. The [initial opening](declarations.txt#L875) succeeds exactly when 56 bytes are available. The proof derives the initial front budget from the schedule.

The [initial replay theorem](declarations.txt#L895) covers the first opening. [TapeSchedule.lean](TapeSchedule.lean) extends it to every nonfinal WHIR level in the independent schedule. Each [interior call](declarations.txt#L868) needs either 56 front bytes or an empty back region, a representable unread window and no cached grinding challenge. The [schedule proof](TapeSchedule.lean#L470) derives these conditions from the initial split. Successful rounds consume the prescribed front bytes. Adaptive Merkle operations never consume front bytes or grow the back. The extra draw after position sampling leaves no pending challenge.

[The executable backend](declarations.txt#L941) reconstructs that unread window at each opening and invokes the translated controller. [Normal execution](declarations.txt#L953) is separate from the read decision, including on truncated proof suffixes. For every signer count from 1 to 1,024 and every seed and machine slice, [the complete replay](declarations.txt#L963) returns the same event list or rejection. [The driver](declarations.txt#L968) agrees with the independent verifier for every configuration and request. This backend still uses the independent sponge, shape computation, remaining reader operations and algebra. The [production adapter](../../../engine/src/flat/v5/ood.rs) and its callers require separate correspondence proofs.

[TapeSponge.lean](TapeSponge.lean) models the three 64-byte blocks in the [production transcript](../../../engine/proof-hash/src/lib.rs). The [frame theorem](declarations.txt#L1026) covers zero through four pending slots and the exact zero padding at each block boundary. An observation or nonce occupies 24 data bytes plus an eight-byte little-endian tag. [Writing a slot](declarations.txt#L1052) preserves the other bytes and first advances the chain when four slots are full.

The [portable Rust BLAKE3 routines](declarations.txt#L997) translated by Charon and Aeneas give the reference [initial chain](declarations.txt#L1044) and [squeeze result](declarations.txt#L1047). The first 32 output bytes determine the challenge and grinding word. The second 32 become the new chain. [The opening theorem](declarations.txt#L1057) preserves a valid state for a subsequent squeeze, including after a short read. Rejection still stops the verifier. The scheduled backend continues to use the independent sponge. The [production transcript](../../../engine/proof-hash/src/lib.rs) now delegates its three-block buffer to the [translated Rust module](../../../engine/compact/src/lib.rs).

[TapeBuffer.lean](TapeBuffer.lean) relates all 192 bytes and the pending count to this model. The [callback contract](declarations.txt#L1082) requires the exact low and high outputs for each frame. The [portable translation](declarations.txt#L1110) satisfies it. The translated writes and squeezes preserve the layout, including implicit rollover and complete reset. Safe Rust callers construct the buffer from a chain or clone it. The block array and count are private. The [read-only snapshot](declarations.txt#L1173) returns the full layout and a count no greater than four. [Nonce setup](declarations.txt#L1194) proves that cloning, absorbing the tagged zero nonce and reading the last slot selects the intended block and half, including after a rollover. The native `blake3::Hasher` callback, domain constants, limb and tag conversions, nonce search and call sites need separate correspondence proofs.

[TapeBufferReader.lean](TapeBufferReader.lean) executes the translated opening controller with this physical state and the portable hash. The callbacks serialize observations and record events in Lean. [Initialization and the first opening](declarations.txt#L1164) need only two 32-byte inputs, a proof suffix and the draw count. [The exact result](declarations.txt#L1147) covers both short reads. [Interior openings](declarations.txt#L1154) require the schedule invariant and an incoming buffer representing the current sponge. Preserving this relation across all intervening native operations remains open.

The [reader and algebra contracts](declarations.txt#L221) now let the tape relation refer to the submitted proof suffix. This permits a native proof to require equality of the copy retained for equation replay. Lean reads its events directly. The [native transcript](../../../engine/tape-digest.patch) calls the extracted root and sibling readers in both checked and replay modes. [Integration tests](../../../engine/tests/compact_v5.rs) compare observed roots with two explicit scalar reads across sponge boundaries and check repeated left and right paths. The [single-window proofs](NONCE.md) cover individual operations. Establishing every precondition during the adaptive schedule, authenticating complete paths and checking native equation replay remain open. These transport results alone establish no certificate acceptance or parent circuit enforcement.

## Complete replay with the physical buffer

[PhysicalKernel.lean](PhysicalKernel.lean) starts with the signer count, 32-byte statement seed and proof suffix. The [replay theorem](PhysicalKernel.lean#L94) gives the reference event sequence or ordinary rejection for every count and machine slice. Rust faults and divergence are separate outcomes and are excluded by the proof. No event list, intermediate state, successful parse or callback premise is supplied by the caller.

* [PhysicalTape.lean](PhysicalTape.lean) carries the same translated 192-byte buffer through every opening, scalar and challenge. The [state relation](PhysicalTape.lean#L34) compares the exact remaining front and back bytes, event order and cached challenge. The translated portable BLAKE3 operations supply both transcript hash outputs.
* [PhysicalChecks.lean](PhysicalChecks.lean) checks the two high nonce limbs, tag 4 and the 17-bit predicate. The [challenge reader](PhysicalTape.lean#L131) consumes the cached value once before squeezing again. The translated back and sibling reads feed the Lean Merkle traversal. Shared paths retain every requested row in query order, including repeats.
* [PhysicalRoute.lean](PhysicalRoute.lean) proves [positive query counts](PhysicalRoute.lean#L112) and composes the checks [through the final round](PhysicalRoute.lean#L209). The final level consumes its cached challenge during position sampling even without a later extra draw. Successful replay requires two empty regions and an empty cache.

The [translated driver with this backend](PhysicalKernel.lean#L109) agrees with the independent verifier on every configuration and request, using Lean for the equation check. The backend splits the suffix into two slices before replay. Native Rust instead updates one unread window. The [native opening](FrontOod.lean) and [sibling loop](MerklePull.lean) have their own local proofs. The adaptive schedule, remaining conversions, optimized hash callbacks, complete Merkle traversal and equation replay still need to be connected. This result covers verification of submitted nonces. It gives no guarantee about finding one during proving.

## Extracted transcript controllers

The [native reader](../../../engine/src/flat/v5.rs) derives the dimensions, chooses the query counts, reads the first commitment, runs the prefix and processes each WHIR level. [NativeSchedule.replay_exact](declarations.txt#L3092) proves that the extracted controllers with the physical Lean callbacks return exactly the independent event sequence or the same rejection for every signer count, seed and suffix.

| Review the operation | What the Lean statement covers | What remains outside the theorem |
| --- | --- | --- |
| [Dimensions](declarations.txt#L1396) | Every machine input. Reject outside 1 through 1,024. Recover the exact six fields for supported counts. | Production caller dispatch. |
| [Query counts](declarations.txt#L2500) and [schedule](declarations.txt#L2530) | The [native table](WHIR_CONFIG.md), lookup and round parameters agree at every supported signer count. | The lifted table and compiler adapters require review. |
| [Position decoder](declarations.txt#L1519), [loop](declarations.txt#L2784) and [sampling](declarations.txt#L2835) | Exact little-endian positions across word boundaries, repetitions, final short batch and sampler effects. | The physical sampler is instantiated in Lean. |
| [Prefix](declarations.txt#L1844) and [physical execution](declarations.txt#L1902) | Exact ordering of draws and batched scalar reads. Generic failures retain the first error and reached state. | The actual Rust transcript callbacks are instantiated separately. |
| [One WHIR phase](declarations.txt#L2066) and [physical callbacks](declarations.txt#L2207) | Check either the next root or residual scalars, the 17-bit nonce, sampled positions, the optional extra draw, opening and final rounds. The adapter uses the physical buffer and returns ordinary rejection on an error. | Native Merkle processing, optimized hashing and conversions. The rejected physical program exposes no state. |
| [Outer loop](declarations.txt#L2641) and [composition](declarations.txt#L2686) | Every returned root feeds the next phase. Preserve phase and schedule rejection and every loop index. | The native call sites and callbacks need separate correspondence. |
| [Nonce operations](NONCE.md) | The projected [17-bit check](declarations.txt#L3996) agrees with the independent walk under its buffer and capacity conditions. The cache supplies the next challenge once. | These are local callback proofs. The composed walk uses physical Lean callbacks. |

[controllers.py](controllers.py) translates eight complete dependency-free files used directly by the engine. The extraction checks source isolation, Rust tests and exact generated bytes. The [WHIR table](whir_config.py) and [transcript methods](nonce.py) use separate reproducible source projections. Review those boundaries alongside the compiler and Aeneas models. The table is lifted explicitly and the generated nonce error type is renamed reversibly to avoid an Aeneas name collision.

## One suffix for both passes

The [translated binding](../../../engine/src/flat/v5/binding.rs) keeps the exact proof suffix only after a successful first walk. [Copying and reuse](declarations.txt#L2984) hold for every submitted slice. The second pass must decode the statement, construct its context, solve the equations over the retained suffix and return the same observations. [The binding contract](declarations.txt#L2993) separates these obligations from their implementation. Panics and divergence do not count as ordinary rejection.

* The [decoder](declarations.txt#L3216) and [typed projection](declarations.txt#L3256) preserve the public statement, including the precise signer bits.
* The [extracted vector reader](declarations.txt#L3566) visits selected seats in order. Each path recovers one 48-byte key and one 80-byte hint. [Plan agreement](declarations.txt#L3597) covers the per-signer hash inputs. [Link agreement](declarations.txt#L3675) uses those recovered values at the prescribed offsets in the 561-call layout. The [equation check](declarations.txt#L3693) agrees for all event sequences.
* [TwoPass.contracts](declarations.txt#L3030) instantiates these obligations with the first reader, the extracted parsers and the independent replay and equations. It compares lists of events. The [combined result](declarations.txt#L3098) is exact agreement on all representable requests. [The child theorem](declarations.txt#L3102) checks both flat certificates in order.

## Native observation records

What must match across the two passes? The native `Read` stores field values and per-query paths. The Lean event list also includes challenges and omits sibling digests. Treating these as the same list would miss what the Rust verifier compares.

* [Equality](declarations.txt#L4874) on the translated vectors amounts to exact equality of the independent contents. [Injectivity](declarations.txt#L4873) covers all scalar limbs, each query index and leaf word, and every 32-byte sibling in order. This comparison does not use a hash.
* The [capture function](ReadCapture.lean) uses both the original suffix and the events. It reconstructs the stored scalar words from digest halves, ordinary values and nonces. It reads the required leaves and siblings from the back, checks that the resulting openings match the events, and requires exactly the front byte count to remain. [Observation order](declarations.txt#L4923) includes duplicate queries. [The model of sampled paths](declarations.txt#L4785) describes the paths under the stated bounds.
* [Single-window state](FrontReader.lean) ties an actual translated transcript to a reference cursor. The scalar log has a conservative reserve of 16 bytes per recorded element plus the unread length. One digest read consumes 32 bytes and appends two elements. Scalar and nonce reads each consume 24 bytes for one element. This invariant prevents logical index overflow. It says nothing about physical allocation success.
* The [initial opening](declarations.txt#L5422) composes the translated commitment controller, digest, single-challenge and scalar methods. It covers any proof bytes, both modes and a machine-word draw count. Before byte 32 the digest fails without modifying the state. Between bytes 32 and 55 the [precise exit](declarations.txt#L5406) includes the digest and challenges and consumes only complete scalar limbs. From byte 56 the independent and translated methods return the same root and related states. The three method wrappers in [ood.rs](../../../engine/src/flat/v5/ood.rs) and the [projection contracts](NONCE.md) still require review.
* A [translated sibling loop](declarations.txt#L5227) uses the same back reads as the capture function. A sorted frontier with at most 226 distinct positions and the stated window budget has the [expected ordered parent inputs](declarations.txt#L5189). The proof uses the independent parent hash. It does not certify the native hash, outer traversal or final authentication check.

[Conditional agreement](declarations.txt#L4986) using this representation applies to all requests. Its [two premises](ReadBinding.lean#L58) require the actual first walk and the actual equation pass each to reject or produce precisely the predicted stored record. Neither premise is assumed to hold in production. The local lemmas above help discharge parts of them. The optimized field operations, remaining callbacks and enforcement inside the recursive circuit require separate proofs.

### Checking the contents directly

The [diagnostic](cases/storage.sh) compares eight complete records byte for byte. Both native passes must agree. An independent process derives each Lean record from the original statement and packet. The diagnostic includes every scalar limb, path count, index, leaf word and sibling digest. It uses a separate encoding for testing. These bytes never enter the public statement or the certificate. [The pins](cases/storage.sha256) include a sparse roster and two full 1,024-signer proofs. The [42 decision cases](cases/mixed.tsv) exercise a separate corpus with one valid certificate and 41 rejections.

## Two replayed child witnesses

[RelayTape.lean](RelayTape.lean) ties each admitted input to its submitted statement, roster, hints and suffix. It recomputes the seed from the three prefix slices and obtains the signer count by dividing the hint length by 80. The [event theorem](declarations.txt#L2345) proves there is exactly one accepted sequence precisely when the admitted input passes. It also requires the roster root and the equation check on that same sequence.

The [claim](declarations.txt#L2358) is equivalent to two such inputs, in the submitted order and under the expected configuration. The [caller theorem](declarations.txt#L2363) keeps each context and optional bitmap pin independent. The [translated relay checker](declarations.txt#L2370) checks the supplied pair of child packets. These statements concern the verifier relation. They leave open the proof that the production circuit enforces this relation and the separate argument for cryptographic security. No reviewer sign-off follows from the kernel replay.

## Recipient checks

[FullParent.lean](FullParent.lean) checks the actual [portable parent interface](../../../engine/compact/src/lib.rs) translated by Charon and Aeneas. The [native verifier](../../../engine/src/flat/full/mod.rs) supplies the cryptographic body callback. The independent Lean envelope accepts exactly two 238-byte statements, the expected `CLBFULL6` profile and a nonempty body within the 1 MiB total limit. The child packets never cross this interface.

| Declarations | What is checked |
| --- | --- |
| [`profile`, `Accepts`, `Law`](declarations.txt#L463) | The marker, complete suffix, size bounds and the precise remaining body premise. |
| `translated_payload`, `translated` | Every representable input either fails framing or passes the entire body with the statements in the original order. Only the body contract can establish cryptographic acceptance and exact internal consumption. |
| `translated_for`, `pinned_children` | Each expected context and optional bitmap restriction is enforced independently. If the two-child claim holds, each child then meets its own standalone caller policy. This conditional theorem does not derive the claim from the parent body. |
| `lengths` | Every accepted parent supplies exactly 476 bytes of public statements, in addition to its bounded packet. |

[Framing tests](../../../engine/tests/parent_frame.rs) check the marker, length boundaries and both signer policies. A test backend panics if invalid framing reaches it. The [full integration run](../../recursion/full/check.sh) checks the native implementation separately against three expected parent files, including two independently signed 1,024-signer votes.

## Evidence boundaries

The [v3](../../recursion/README.md) and [v5](README.md) partial WHIR merges are intermediate baselines. Both expose reductions and require child checks at the recipient. Their size figures do not measure full recursion. A circuit witness is private to the computation in the sense that the recipient need not supply it. The protocol has no zero-knowledge requirement.

[REC-01 through REC-14](../../recursion/REVIEW.md) track requirements and pending audits. Full recursion inherits the flat completeness and security requirements. Statement validity, honest attribution, soundness of the commitment and proof system, security against classical and quantum adversaries, and correct compiler and hardware execution are separate questions. Extraction is optional as a proof technique.

## Deferred design bookmark

How should full recursion verify an arbitrary number of fat pointers? This question is deferred. No future tree shape, fan-in, public-input encoding or recursive child format has been chosen. Keep the single-child relation reusable. The current work covers exactly two flat proofs.
