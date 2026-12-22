# Formal verification of recursive BLINCS proofs

[Human review queue](REVIEW.md) · [Lean declarations by question](declarations.txt) · [Production merge](../../engine/MERGE.md) · [Replay record](replay.txt) · [Agreement cases](agreement.txt)

**Current target.** [Full verification of two flat proofs](../compact/v5/FULL.md) requires all child checks in the parent circuit. Only the ordered public statements, expected configuration and parent certificate reach the recipient. The new [arithmetic and BLAKE3 backend](../../engine/src/flat/full/) has its own tests. The earlier partial merge below is kept for comparison and regression tests.

**Scope of this model.** One `CLB3MR03` parent over an ordered list of two to eight flat proofs. A two-child example can bundle two different 1,024-signer votes. Each vote has its own bitmap, roster and strict stake threshold. The caller supplies the statements and profile and obtains the authoritative roster from the chain. A parent carries no pooled quorum or finality claim. Another parent cannot be a child in this format. The flat review and the retired zkDSL recursion prototype have separate scopes.

**Design update.** The requirements for REC-01 through REC-14 are agreed. Every flat child supplies its complete roster inside the new circuit. The v3 reader and tests documented here still support both encodings. Declaration audits REC-08 through REC-14 are separate and pending. No declaration is approved by a design decision.

**Current result.** Before the parent equations are compressed, requiring every modeled tree and row equation is equivalent to direct checking of each child's modeled openings in order, with the same supplied batch values. This holds for arbitrary adaptive continuations in the model. There is an executable, independent reader of the outer certificate. The compressed proof body remains opaque to that reader. For a placement of the rows described below, Lean derives the tree checks from the BLAKE3 equations and the 18 columns of each call. **End-to-end recursive soundness, aggregate unforgeability, perfect completeness and production verifier correspondence are open.**

## What the relay can demonstrate

A relay can start with the two public child proofs and their public statements. It does not need the signatures. The verifier runs the public part of each child and obtains an ordered list of unfinished checks. The parent argument is supposed to show that one committed trace satisfies all those checks.

In the full example the parent is **515,002 bytes**. Both votes have 1,024 signers and the heights differ. Each child contributes a 145,504-byte public prefix and four 24-byte batch values. The eight-byte tag, two five-byte record headers and the 223,784-byte parent body account for the rest. The two reduced prefixes alone both fail standalone verification. Using the recorded private openings, the Lean serializer reconstructed all 43 child occurrences in the 11 parents byte for byte. These cover ten different files. It rejected a missing opening and an excess job in the full example.

Under [REC-03](REVIEW.md#decisions-for-the-owner), a successful parent must preserve honest signer attribution for every child. The reconstruction theorem starts with suitable openings. An extractor is one optional way to supply them in a security proof. Participants need never retain signatures for later aggregation.

Under [REC-04](REVIEW.md#decisions-for-the-owner), anyone may forward a parent without child proofs or proof of provenance. Always verify it. Publication of a child never relaxes security for a new parent. The [candidate receipt rule](RecCredit.lean) is a study of one optional internal argument. It adds no verification or retention rule.

## How to audit the split

Use [the printed declarations](declarations.txt) to see actual hypotheses. The Lean source contains the proofs. Each numbered item in the [review queue](REVIEW.md) has its own section in the printout.

| Boundary | Checked statement | What remains outside |
| --- | --- | --- |
| [Wire format](RecFrame.lean) and [reader](RecReference.lean) | `Reader.read_iff`, `Reader.rejected` and `Reader.roundtrip` cover arbitrary byte lists under the framing rules. Only the first roster can be reused. `seed_injective` distinguishes ordered inputs **before hashing**. | Digest binding, roster truth and consumption of the opaque parent body. |
| [Planning](RecSchedule.lean) | `plan_iff` and `public_checks` require supported arity, one profile, screened statements and a common stack dimension. `ladder` checks all 60 table entries. | The rest of native child admission and derivation of the challenges from the live transcript. |
| [Tree](RecSparse.lean) and [leaf](RecCircuit.lean) | `wired_iff` and `opening_at` turn shared wires into a correctly oriented path for every original occurrence. `padding_iff` and `leaf_iff` handle omitted blocks and the leading zeros in a partial block. This uses the [Clean-backed compression relation](../../formal/MergeAuth.lean). | Physical storage, sorting, aliasing and the implementation of the BLAKE3 domains. |
| [Rust geometry](host/README.md) | Charon and Aeneas cover the complete BLAKE3 flag function and selected block and column computations. `Host.same_tag` compares the two call sites using [shared definitions](RecLayout.lean). | The projection boundary, assignment of loop inputs, memory and compiler correspondence. |
| [Projections](RecCircuit.lean) | `projected`, `batched_iff` and `individual_iff` use the same message words as the hash. They preserve repeated queries and each final equality. | Instantiation of the field, its basis, limb encoding and arithmetic implementation. |
| [Deferred walk](RecWalk.lean) | `discharge_iff` requires all deferred equations on the given openings. It preserves the next claim and terminal check, including when the batching scalar is zero. | Producing that walk from a native proof, including all native sumchecks, grinding, Fiat–Shamir and terminal checks. |
| [Forest](RecContract.lean) | `forest_iff` and `recover` compose the split over ordered lists with no silent truncation. `Own` means that suitable openings exist. | Proving the packed argument enforces these obligations and composing honest attribution across the ordered children. |
| [Addresses](RecWires.lean) and [segments](RecSegments.lean) | `projection_cell` locates each retained coefficient in the hash message. `coverage`, `disjoint` and `alloc` partition the rows and check coefficients with no gaps or overlaps. | The Rust loops choosing these indices, initializing scratch space and writing the actual table. |
| [Fixed and copied wires](RecDestinations.lean) | Every modeled column has one role. `distinct` and `satisfies_iff` connect that layout to the [wire instructions](../../formal/Wiring.lean). | Proving the Rust constraint builder emits precisely these instructions. |
| [Physical columns](RecPhysical.lean) | `compression` derives the keyed compression with the intended counter, length and flags. `root` pins the digest in the last row of a tree. | Injectivity of the concrete embedding of 64-bit words. Enforcing the modeled compression gates on the committed data. |
| [Physical placement](RecPlaced.lean) | `auth` derives shared authentication paths. `projection` identifies every coefficient’s input with the actual hashed word. `complete` combines exact equations with the ordered serializer and explicit native hypotheses. | Deriving the addresses, column roles and placement from the production builder. Proving the verifier enforces the gates and the row equations for that same table. |
| [Suffix](RecSuffix.lean) | `rebuild` constructs bytes read back with the same prefix. The [back cursor](RecTokens.lean) reverses token order. [Row and sibling lemmas](RecOpenings.lean) handle partial zeros, little-endian words and missing siblings in ascending order. | Transferring the modeled opening checks to the native transcript and its final decision. |
| [Dimensions](RecCapacity.lean) | `forest_bound` gives at most 106,272 active calls for scheduled children, below the 262,144-call cap. `child_bound` gives a conservative 519,552-byte opening budget. `frame_limit` bounds the complete envelope by 9,438,192 bytes. | The transcript following the specified schedule and correct allocation. |
| [Read counts](RecPacked.lean) | `child_bound` gives at most 145,944 prefix bytes. `complete` constructs a child of at most 665,496 bytes. The analogous parent body budget is at most 530,328 bytes. | `Reads` and `Follows` are explicit obligations on successful native replays. Generation, including finite grinding, remains open. |
| [Relay](RecRelay.lean) | `consumes` and `ordered` prove the serializer consumes exactly the expected work and openings. `from_openings` produces an ordered list of independently accepted files under explicit native hypotheses. | Extracting those openings from a successful prover. Deriving the native read counts, schedule and acceptance from the implementation. |
| [Shape premises](apple/RecGuard.lean), [separate audit](apple/declarations.txt) | `premises_iff` shows `Reads` and `Follows` hold for a replay exactly when a public guard (counted prefix length, then the ladder's shape, depth, kind and query count at every level) changes none of its successful deferrals. `reads` holds outright for the guarded form of any verifier and `follows` for every planned list, `no_new` and `accepted_of_guarded` show the guard admits nothing new, and `accepted_iff` shows it is invisible on parents under the two premises. `from_openings` and `assemble` restate the relay and assembly results for a guarded verifier without either shape premise; their `NativeBridge` is then the guarded model's. | Not yet part of the main audit inventory: [checked separately](apple/README.md) on the model replayed here. That the Rust replay passes this guard on every successful run. The [agreement run](RecCases.lean) checks the prefix length, depth and query count on its observations. `NativeBridge`, the body argument and generation stay as before. |
| [Proposed issuance rule](RecCredit.lean) | `without_result`, `new_parent`, `new_child` and `quorum` describe which submitted results would suffice for every vote. | REC-04 permits forwarding without receipts. If using this proof route, define the joint experiment, prove provenance and account for extractor resources and errors. |
| [Composition](RecBundle.lean) | `unique_input` binds the preimage to the ordered forest. `ordered_children` requires body realization and a bridge to accepted bytes. `quorum_at` also needs the child validity premise. `assemble` requires successful generation of a bounded, accepted body. | Discharging these premises. `failure` is a deterministic case split with no bound on either event. |

The [model](RecContract.lean) exposes the remaining interfaces as parameters. A proof about every implementation satisfying an explicit premise does not show that the Rust implementation satisfies it. An existential statement about openings does not by itself give an efficient extractor.

## What the physical proof requires

A row has four 64-bit words for the chaining value, eight for the message, two for the counter and control fields, and four for the output digest. [`Physical.cell`](RecPhysical.lean) specifies the order and the packing of the two 32-bit halves. The field representation must distinguish all 64-bit values. [`Enabled`](RecPhysical.lean) requires the 336 carries and the BLAKE3 gate equations for that row. Those conditions are inputs to the proof.

[`Physical.Placed`](RecPlaced.lean) records the query shape, the consecutive rows for each leaf, the positions of the parent rows, which outputs are copied into which side of each parent, and where the missing siblings are read. It fixes the public controls, key columns and expected root. It never assumes that the **actual** root or copied digests agree with their targets. Lean derives these equalities from the fixed and copied column checks. For instance, if both children of a node are present, neither input can be supplied as a free sibling. The left four words must equal the left output and the right four must equal the right output.

This still requires correspondence between Rust’s chosen indices and the modeled placement. [The Rust translation](host/README.md) proves some of the arithmetic used to choose columns. It does not cover the loops that allocate these rows or the memory from which the values are read.

## What the interactive bound covers

[REC-12](declarations.txt#L672) asks why the parent can batch many equations. [The error vector](RecLinks.lean) contains one entry for each nonfinal batch and one for every final occurrence. [The batching proof](RecBatching.lean) distinguishes a nonzero row error from an incorrect fixed or copied wire. In the first case, fixing the other coefficients leaves at most one value that can cancel the error. In the second case the existing [wire batching theorem](../../formal/Wiring.lean) applies. [The interactive proof](RecSoundness.lean) then counts transcripts across adaptive sumcheck rounds.

For a fixed incorrect instance, with independent uniform field challenges and a correct terminal comparison, the modeled fraction of accepting challenge transcripts is at most `(3d + 1) / |K|`, where `d` is the number of rounds. [`Physical.local_bound`](RecPlaced.lean) specializes this to **at most `55 / 2^192`**. It derives the field size from the scalar encoding bijection, uses characteristic two and derives the 18-round ceiling from the 262,144-call limit. The [general theorem](RecDestinations.lean) assumes an implication named `binding`. The [physical theorem](RecPlaced.lean) derives that implication from word encoding, placement and compression gates on a fixed table. The proof system must still bind the table to a commitment and connect the claim and the terminal evaluation to that table.

This local calculation leaves open commitment binding, query derivation, the rest of the packed proof, Fiat–Shamir, grinding, extraction and classical and quantum security under adaptive reuse. The [flat security goals](../profiles/SUITES.md) require separate arguments for both adversary models.

## Running the full checks

[Current verifier hashes](upstream-active.sha256) cover the patched verifier crate and its local compact reader. Check them from `engine/upstream` after setup. The [original six hashes](upstream.sha256) belong to the [archived v4 replay](../compact/cases/native.sh).

From this directory, use x86-64 Linux with Python 3.11 or later, the [pinned extraction tools](../rust/README.md#reproduce-on-x86-64-linux), the Lean dependencies of both projects and the locked Rust dependencies in Cargo's local cache. [Engine setup](../../engine/setup.sh) uses the local upstream checkout when present. With no local copy it fetches the pinned upstream commit. The script uses a new absolute directory and leaves its logs there.

```sh
bash check.sh /tmp/recursive-v3-check
```

1. [Check the source manifests, review links and the names printed for each question](evidence.py). Regenerate the [Rust arithmetic projection and Aeneas translation](host/README.md).
2. Start the two independent official Lean builds and the [Rust suite](cases.sh) in separate directories. The test driver is compiled in a [disposable copy](prepare.sh). Only that copy observes the pre-hash seed bytes and exports the openings and physical calls.
3. Verify 10 standalone children and 11 parents with fresh [CLI processes](verify.py). Use only statements and proof files. Check the ordinary rejection code on eight invalid inputs. Compare the digest of the sorted observation manifest against [the pinned digest](cases.sha256).
4. [Change one counter](compare.sh) in a scratch copy to ensure the checker rejects the wrong wire. Then [recompute the openings in Lean](RecCases.lean) and match [the recorded results](agreement.txt). This test uses root digests, challenges expressed as coefficients and expected terminal values supplied by the Rust driver. It does not derive them from the sponge. The serializer uses the observed query geometry and opening data. Its test inputs use placeholders for field values that serialization never reads. The field equations are checked separately. The test field operations and adapter are outside the logical proof.

The source manifests pin the proof and test code independently of review decisions. Recompute them with `python3 -B evidence.py --write` only after inspecting changes to the relevant declarations and implementation. A new manifest never changes review status.

## Checking both roster encodings

For [REC-06](REVIEW.md#decisions-for-the-owner), we proved the same ordered triple A, B, A twice. A has four signers and B has six. The unmodified verifier accepted both certificates. Lean parsed both into identical child prefixes and scalar slots, while the bytes passed into the seed hash differed. The total change was 432 bytes. The last record gained 208 bytes and the new packed proof body gained 224 bytes. This is one measured case.

| Third record | Reuse flags | Body bytes | Certificate bytes |
| --- | --- | ---: | ---: |
| Reference to the first roster | 0, 0, 1 | 214,432 | 240,623 |
| Explicit repetition | 0, 0, 0 | 214,656 | 241,055 |

The following optional experiment starts from the output of `check.sh`. It changes the writer in a new copy and leaves the verifier and checkout alone. The verifier receives the public statements and one certificate per run.

```sh
set -eu
run=/tmp/recursive-v3-check/rust
tmp=$(mktemp -d)
cp -a "$run/driver" "$tmp/driver"
(
  cd "$tmp/driver/src/engine"
  sed -i '/^            let record = if reuse {/i\            let reuse = reuse && false;' src/flat/recursion.rs
  export CARGO_TARGET_DIR="$tmp/target" CARGO_PROFILE_RELEASE_LTO=off
  export CARGO_PROFILE_RELEASE_CODEGEN_UNITS=8
  cargo build --offline --locked --release --bin crosslink-engine
)
cd "$tmp"
export CROSSLINK_NO_GPU=1 RAYON_NUM_THREADS=4
cp "$run/cases/m1x3/certificate" reference
for child in a1 b1; do
  cp "$run/cases/$child.flat" "$run/cases/$child.statement" .
done
"$tmp/target/release/crosslink-engine" --log-inv-rate 1 merge prove explicit \
  a1.statement a1.flat b1.statement b1.flat a1.statement a1.flat
for file in reference explicit; do
  "$run/target/release/crosslink-engine" --log-inv-rate 1 merge verify \
    "$file" a1.statement b1.statement a1.statement
done
sha256sum reference explicit
```

## Rechecking the model

Use the pinned Lean version and the dependencies of [the formal project](../../formal/lakefile.toml). From this directory, supply a **new** absolute directory for each run. The optional development command requires Leap for the pinned version.

```sh
bash kernel.sh /tmp/recursive-dev leap
bash kernel.sh /tmp/recursive-official stock
cmp declarations.txt /tmp/recursive-official/audit.log
```

The stock command creates a separate Lake project, copies the Lean sources, reuses only third-party dependencies, disables the artifact cache and builds using the official toolchain. [The audit](RecAudit.lean) enumerates the definitions, proofs and opaque declarations in the recursive modules, `MergeAuth`, `Wiring`, `LinkSumcheck` and `LinkSecurity`. It checks their transitive axiom dependencies against `propext`, `Classical.choice` and `Quot.sound`. The final `leanchecker --fresh` run is independent of Leap. Kernel checking validates the declarations. Human review is still required for the meaning of the statements, the abstraction boundaries and correspondence to the deployed code.
