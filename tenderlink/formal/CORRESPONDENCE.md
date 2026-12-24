# Tenderlink model-to-Rust correspondence audit

## Result and scope

**No reachable core agreement violation was demonstrated. The Rust implementation
has not been proved to refine `kernel.qnt`.** This audit supplies executable,
source-extracted finite guard checks, a transition monitor on the existing
retained-evidence model, and a source-level inventory of signing paths. It is not
a whole-engine proof, an unbounded arithmetic proof, or a network test.

Audited checkout: `8e27c651f` (full revision and source digests in
[`results/correspondence-source.log`](results/correspondence-source.log)). No
production Rust, existing Rust test, existing model, or central report was
changed. All line references below refer to that checkout. The scripts compile
unchanged selected Rust expressions/blocks with **non-cryptographic shims**;
they never create real keys, signature bytes, encoded packets, or node processes.

The assurance blockers are:

1. **PC-intent/lock versus actual-signature linearization.** The actual Rust
   microsteps do not admit a naive field-for-field refinement into a kernel whose
   nonnil PC and lock change are one transition. An explicit committed-
   authorization bridge is required; see below. High confidence, high-priority
   proof gap, **not a demonstrated implementation defect**.
2. **Receive's post-drive timeout continuation is not an explicit transition in
   `engine.qnt`.** The Rust selector can use retained PC rows plus accepted current-
   frame PCs after `drive`; the model has a row-only `timeoutRound`. The kernel's
   arbitrary increasing round transition is permissive enough in principle,
   but the complete Rust call must be decomposed into kernel transitions. High
   confidence that this is an unclosed correspondence obligation; no claim that
   an unsafe reachable state results.
3. **The admitted-header and provenance invariants are indispensable.** The
   extracted PV choice alone does not check `valid_round < current round` or
   authenticate its justification. The finite negative controls expose exactly
   this missing context. Admission and causal reachable-state invariants supply
   it; assuming the bare branch is sufficient would be unsound.

## Executable checks and observed results

### Unchanged Rust slices

`correspondence_check.py` extracts uniquely identified source blocks into
`correspondence_guards.rs.in`, records their source coordinates and SHA-256,
compiles with `rustc`, and exhaustively executes the finite loops below. Unique
markers fail closed if the source no longer matches. This small lexical extractor
is not a Rust parser or a proof-preserving extraction framework; rustc compiles
the resulting slices, and the printed hashes make the reviewed inputs explicit.
The scaffolding uses Boolean outstanding-validity flags. Its `verify_noting` adapter
uses the supplied authentication premise, with key-watch policy supplied by the caller.

| Check | Finite domain / observed count | Result |
|---|---|---|
| Strict threshold predicates | totals `1..64`, weights `0..total+1`, plus seven boundary cases at `u64::MAX/3`: **2,215** cases | PASS against `u128` inequalities |
| PV ready/choice and kernel implication | rounds `0..3`, absent/present lock through current round, two IDs, absent/`0..4` validRound, all statuses, justified/slot bits, 16 abstract provenance masks: **64,512** | PASS; **1,824** admitted nonnil cases satisfy kernel guard |
| Missing-premise sensitivity | Same PV table without admission/provenance premises | **732** nonnil choices violate the kernel guard when those premises are omitted; expected abstract negative controls, not reachable Rust states |
| Nonnil-PC/late-VC branch | Four weights independently `1..3`, every signer subset, all five steps, three status/asking combinations, slot bit, already-current VC bit: **77,760** | PASS; **339** nonnil lock/PC transitions and **339** late-VC updates without re-lock/sign |
| Complete-group metadata guard | Same 81 weight vectors, 16 signer subsets, three vote kinds, three ID choices, three rounds, six certificate shapes, five metadata/authentication mutations: **1,049,760** | PASS |
| Own-row/current-row guard | Four local indices, four signers, three kinds, three rounds, own-present bit: **288** | PASS |
| Mixed-round jump choice/ties | 81 weights, four signers each absent or at one of four rounds, four local indices, three current rounds: **607,500** | PASS; excludes self and uses strict distinct-signer witness weight |

Observed log: [`correspondence-guards-retry.log`](results/correspondence-guards-retry.log).
Re-run for #521 on 2026-12-11 against the two-answer source. The case counts are
unchanged. The three statuses in the PV and PC tables are now Invalid with
the install-time check in flight (`asking`, the old Indeterminate row: no
choice), Invalid (nil now), and Valid.
The jump guard test intentionally allows more accepted records than an admitted
frame to stress deduplication; it is a function-level check, not a claim that
those larger abstract lists can reach `receive_inner`.

`correspondence_frames.py` additionally extracts actual `Votes` dense/sparse
iteration, accepted-vote indexing, full-group checks, tuple support, jump, row
merge, and timeout selectors. Its independent set-based specification compares
those slices on bounded metadata only:

- **898,776** generated cases: every list length `0..5` over eight abstract vote
  records, three weight vectors (`[1,1,1,1]`, `[3,3,1,1]`, `[1,1,1,7]`), own-PV
  present/absent, and four group layouts. **883,634** contain rejected nonempty
  groups; **33,232** jump. Every tested case matches flattening, distinct tuple
  weight, jump-before-merge, protected own row, and current-round row isolation.
- **62,208** timeout-selector cases: current round `0..2`, all 16 retained-PC
  occupancy masks, four input PCs independently at rounds `0..2`, and all 16
  authentication masks. Two inputs share a signer and may disagree. The retained
  row is preferred, otherwise the first accepted current-round PC is selected;
  signers are counted once. Clearing RX removes RX-only evidence. PASS.
- These are exhaustive **within these explicit alphabets/layouts**, not all
  possible raw groups, byte arrays, signatures, rosters, or Rust states.
- The timeout test does **not** execute `receive_inner` or its interleaved
  `drive/start` operations; it does not close blocker 2.

Observed log: [`correspondence-frames-timeout.log`](results/correspondence-frames-timeout.log).
The compiler emits three expected visibility warnings because the copied public
`Votes` API contains the template's private abstract `Vote`; assertions pass.

### Existing-model transition monitor

`correspondence.qnt` wraps **unmodified** `engine::fullStep`; no correspondence guard
filters the action. It stores the preceding nodes and authenticated ghost history
and checks each newly produced correct vote against the independent kernel's PV
or PC rule. It also checks previous PV before PC, signing once, monotone rounds,
lock retention on nil PC, lock changes only on nonnil PC, and any-round decision
certificate plus Valid pending body. It checks `detail::safety` as well.

Observed:

- Quint typecheck PASS; four deterministic tests PASS: delayed old-round DEC
  after round advance and recovery; nil PC then late VC; nil retains an earlier
  lock; and missing-justification rejection.
- Equal weights `[1,1,1,1]`, faulty `{3}`, rounds `0..2`, two nonnil IDs plus nil:
  **500 traces of 100 transitions**, requested seed `291101`, no violation.
- Weights `[3,3,1,1]`, faulty `{2,3}`, same rounds/IDs:
  **500 traces of 100 transitions**, requested seed `291102`, no violation.
- These are **sampling results, not exhaustive checking or induction**. The
  monitor is not a cross-language Rust execution test. Its comparison also copies
  the kernel guards rather than importing a verified refinement relation.

Logs: `correspondence-tests.log`, `correspondence-equal-sampling.log`,
`correspondence-weighted-sampling.log`. Each sampling log includes the evaluator's
own replay seed. No Apalache/TLC proof of this new monitor is claimed.

## Signing-path inventory and kernel mapping

Within `Engine`, all vote cryptography goes through `materialize`
(`src/engine.rs:1173–1202`, sole `Vote::try_sign` call at 1196). Proposal header
cryptography goes through `complete_proposal` (1540–1603, call at 1569).
The public raw `Vote::{sign,try_sign}` and `Header::{sign,try_sign}` constructors
are **not** consensus authorization guards.

| Rust path | Intended kernel step | Checked source conditions / remaining relation |
|---|---|---|
| `drive`, `core.rs:640–665`, nonnil PV | `prevote(p,v)` | Valid current slot; when validRound exists, `justified`; unlocked, same locked ID, or lockRound <= validRound. `Header::verify` (`engine.rs:388–402`) supplies strict older round. `receive_inner:354–361` supplies a verified same-ID old-round polka, or own retained VC publication (`engine.rs:1575–1597`) supplies it. Historical provenance must survive slot/certificate reuse as a ghost fact. |
| Invalid/lock-incompatible choice, or PV timeout, `core.rs:647–668` | `prevote(p,nil)` | Nil is always kernel-permitted; intent/signing-once and current-round invariants remain necessary. |
| Current same-ID PV quorum, `core.rs:672–716` | `precommit(p,v)` | Only Prevote phase changes lock and installs nonnil PC intent; slot Valid and current same-ID row quorum required. Phase implies prior authorized PV in reachable execution. Lock, VC reference, validRound, phase, and PC intent share one descriptor publication. See linearization caveat below. |
| Late current polka after already-PC, same branch | stutter | Updates VC/validRound but not lock or PC intent. No second PC is requested. |
| Nil quorum/PC timeout, `core.rs:717–728` | `precommit(p,nil)` | Only Prevote phase; no lock write. |
| `start`, `engine.rs:1409–1455` | `enter(p,r)` plus stutters | Clears round-local intents/slot/rows, preserves lock, VC, pending DEC. Jump callers select a greater round; timeout callers use checked `r+1`. Initial round 0 belongs to initialization. ENTER signatures have no PV/PC safety role. |
| `recover_inner`, `core.rs:920–1065` | recovery stutter plus completion of already committed authorizations | Validates descriptor, referenced headers/bodies/certificates; materializes recorded intents before driving. It does not reauthorize a fresh content choice. Correctness needs the committed-authority bridge and reachable durable-state invariant, not just a successful parser. |
| `complete_proposal`, `engine.rs:1540–1603` | stutter in PV/PC kernel | Body and proposal intent checkpoint precedes header signature; equal current header content is reused, differing same-round content rejected. A header does not itself authorize a vote. |
| External/local DEC, `core.rs:249–267,479–491,585–615` | observe a kernel certificate; lock/PV/PC state stutters | Same-ID same-round distinct-signer precommit quorum; no requirement that certificate round equal current round. Pending does not become Decided until Valid. |

Observers (`me == usize::MAX`) do not produce correct-member votes. Their local
lock/phase changes cannot be matched to a member's PC history by mapping every
Engine object to a kernel signer; omit observers from that signer projection and
check their decisions against authenticated certificates instead.

### Why the PC-intent bridge is required

The kernel's `precommit` (`kernel.qnt:75–84`) adds a semantic PC and updates its
lock atomically. Rust first publishes a descriptor with lock/VC/PC intent
(`core.rs:681–708`), then checkpoints, signs, writes OWN, and emits. A crash between
those operations can expose a retained lock with **no actual signature yet**.
Thus identifying the kernel's history only with actual emitted/signed bytes and
its lock directly with every Rust working-copy lock does not match that cut.

A sufficient candidate bridge, **not mechanically proved here**, is:

1. Define a global, monotone ghost history `A` of irrevocably committed semantic
   vote authorizations, and a separate history `S` of actual signatures. Add a
   vote to `A` at the first physical commit that makes its intent durable; the
   nonnil-PC authorization and lock advance are one abstract kernel event.
2. Do not add an authorization merely at `Engine::commit(d)` or a buffered
   `write_descriptor` success. `Storage` explicitly permits staging
   (`engine.rs:590–617`). `DurableStore::write_descriptor` stages through
   `update_metadata` (`durable.rs:236–245,431–441`); the physical commit is the
   all-regions `replace_regions` in `flush` (`285–318`). Eager mode commits at the
   mutation; buffered mode waits for a barrier.
3. `materialize` verifies intent height/round/kind/local signer and equality with
   an existing current OWN (`engine.rs:1181–1191`); otherwise **checkpoint at 1195
   precedes signing at 1196**. Thus, under the storage contract, `S` is a subset
   of `A`. A signature followed by OWN-write failure cannot justify changing the
   authorization; recovery must complete/reuse its already durable content.
4. Older justification/polka evidence used to authorize a vote consists of
   previously authenticated signatures. Its signer set is therefore also in
   `A`; positive weights make quorum membership monotone. A kernel theorem over
   a valid authorization execution can imply agreement of actual signature
   certificates without pretending every authorization already has bytes.
5. An ambiguous replacement error may have committed the old **or** new image.
   Add the authorization only in the new-image physical outcome. No output is
   permitted on that failing continuation. `mutation_result` maps all mutation/
   replacement errors to Storage and poisons the adapter (`durable.rs:225–233`);
   `Engine::finish` deactivates on Storage/Corrupt/Exhausted (`engine.rs:1008–1012`).
   Reloading the physical image is mandatory; never resume the newer cache.
6. The relation must cover working versus committed state, intermediate program
   counters, arbitrary crash cuts, and complete global execution prefixes.
   Recovery or one public call can perform several kernel steps; a finite
   sequence is required, not necessarily one kernel step per Rust API call.
   Buffered unpublished preparation can be discarded as stuttering only when
   no sign/output depending on it has escaped.

`AtomicBlockStore` requires single-writer, whole-image old-or-new replacement and
forbids sending after ambiguous error (`atomic.rs:25–75`). Per-region atomicity
alone is insufficient. Descriptor structural validation (`recovery.rs:6–143`)
rejects many bad states, but does **not** prove arbitrary caller-supplied durable
images are historically reachable. In particular the older-polka provenance of
a persisted `justified` latch is a causal invariant, not reconstructed from an
unbounded retained certificate history. This bounded design needs a proven
reachable-state invariant; inventing initial descriptors is outside the claim.

## Receive, retained evidence, decisions, and callbacks

- **Flattened length bound is correct at the admitted core boundary.**
  `core.rs:223–228` rejects more than `N+1` groups, any group's physical storage
  length over `N`, or more than `N+1` vote positions. Therefore
  `engine.qnt:152,310–328` does not need longer flattened lists for these admitted
  inputs. This says nothing about wire decoder resource behavior.
- Groups are accepted in full only after height/authentication/shape/distinct
  signer/threshold checks (`core.rs:9–48`). A malformed group contributes no
  record (`49–61`). The verified-outer shortcut requires **exact vote equality**;
  it does not waive group kind, duplicates, or threshold checks. The finite
  extracted tests exercise both dense and sparse layouts and accepted/rejected
  material, without proving signature verification itself.
- `jump` runs before row merge (`core.rs:277–307`). It selects one best record
  per nonself signer and a maximum strict-witness cut (`405–454`). Tuple support
  is distinct per `(round,kind,id)`, not per complete frame (`107–138`), so a
  faulty signer's different tuples are not incorrectly collapsed into one.
- Current rows admit only current-round PV/PC, and current OWN is protected
  (`285–305`). Retained VC, ENTRY, and pending DEC may legitimately have other
  rounds. They must not be silently coerced into current rows. The finite source
  tests confirm the selected guards, not all storage/reference alias cases.
- **Unclosed timeout continuation:** `core.rs:366–385` runs after `drive`, then
  combines retained PC and accepted RX evidence for the round **as it stands
  now**, and may call `start(r+1)`. `engine.qnt:223–229` only expresses row-backed
  timeout. The new selector test proves its finite local selection rule, not
  that complete Rust calls are simulated by the retained-evidence action set.
  A direct kernel proof can abstract a strictly increasing round as `enter`,
  provided every intervening sign/lock transition is separately accounted for.
- External DEC verifies the header/body and exact Decision group but deliberately
  accepts an old or future certificate round (`core.rs:230–267`). Pinning alone
  is not finalization. `drive:585–593` requires Valid, and
  `decide_output:570–578` fences publication. Local PC-row certificate pinning
  (`595–615`) has the same pending-validity gate.
- Runtime `HostWork::schedule` calls `push_decided` only at `Step::Decided`
  (`runtime.rs:678–690`). However its public snapshot exposes a pending body,
  certificate **and validity status** even while it is not Valid
  (`1635–1645`); `chain::decision_fat_pointer` is an authenticated certificate
  conversion, explicitly not chain-state validation (`chain.rs:37–49`). External
  consumers must not mistake this availability for host finalization authority.
- A validity callback must match current height, exact header identity, and body
  generation in a live slot or pending slot (`core.rs:517–551`); nonmatching
  events return Stale. Since #521 only Valid latches: a callback may change
  Invalid to Valid, never Valid to Invalid. A fresh
  independently Valid same-ID copy may resolve retained copies (`493–515`),
  which is deliberately different from accepting an old callback.
- Proposal callback matching is height+round plus current proposer/phase and
  absence of own PV (`engine.rs:1474–1507`). Runtime additionally checks trusted-tip
  completion before applying acquisition or validity (`runtime.rs:705–735`) and
  rejects same-height configuration changes (`758–779`). These source checks are
  not an executable proof of callback scheduling or host cancellation safety.

Relevant existing regressions were **read, not rerun** in this audit:
`tests.rs:901` form-B/nil-PV behavior, `962` own-row protection, `1036` stale body
generation, `1063` fresh valid DEC alias, `1209` indexing differential, `1344`
whole malformed group rejection, `1408` sparse jump ordering, `1461` jump
comparison, `1562` timeout evidence/RX clearing; `runtime.rs:2293–2318` completion
fence. No full Rust suite, live network test, or STP proof was run.

## Minimal external premises versus obligations still to prove

For fixed-height **agreement**, the essential external premises are:

1. One agreed immutable ordered key/weight/domain configuration for that height;
   positive weights and Byzantine weight strictly below one third. Chain-mode
   PV/PC bytes bind namespace/key/value/height/kind/round, **not** the whole tenderlink
   config or signer index (`chain.rs:1–7,17–34`). Two rosters sharing keys and
   namespace are not cryptographically separated.
2. Authentication and content identity: no forged correct signatures, and no
   relevant body/header identity collisions. Key ownership includes **all**
   simultaneous Engine instances, raw signing callers, and legacy signing users
   of that effective key/height/namespace. A single store's exclusive-writer
   promise alone does not establish exclusive signing authority.
3. Correct physical backend semantics: successful durable replacement, old/new
   recovery on crash/error, no rollback of previously committed signing
   authority, and no forged mutable storage image. This audit relies on the
   published interface and leaves backend realization to the durability work.
4. Execution respects the Rust/API/storage ownership contracts. Custom Storage
   implementations must satisfy the documented failure/output discipline;
   `MemoryStore` is only a logical reference harness, not physical durability.

No delivery, fairness, timer duration, proposer honesty, or deterministic
signature-byte premise is needed for agreement. External application validity
is needed to claim a **valid** decided body and for authorized chain/configuration
composition, but is not an additional premise of the abstract agreement kernel.
The kernel's four-node instantiation restriction is not a mathematical weighted
intersection requirement for every deployment.

Do **not** promote the following local properties to hidden environmental axioms:
non-equivocation, lock monotonicity, phase-before-PC, historical justified-polka
provenance, row authentication/current-round membership, and retained-reference
correctness. They are the Rust refinement obligations. This audit has only
bounded executable evidence for selected pieces. The next proof should establish
them over reachable committed and in-flight states, connect the authorization
bridge to the global kernel run, handle the receive timeout continuation and
multi-step public calls, and then lift actual certificates by `S subseteq A`.
Machine-width/round-encoding verification and configuration/host composition are
separate workstreams; no result from them is silently included here.

## Reproduction and failure accounting

From repository root (all commands local; each heavy call is bounded and shares
the host's memory/performance admission lock):

```sh
Q=/home/sam/dev/crosslink_monolith/tenderlink/formal/node_modules/.bin/quint
LOCK=/home/sam/.cache/serenum_release/memory-perf.lock
flock -s -w 120 "$LOCK" timeout 180s python3 tenderlink/formal/correspondence_check.py
flock -s -w 120 "$LOCK" timeout 180s python3 tenderlink/formal/correspondence_frames.py
"$Q" typecheck tenderlink/formal/correspondence.qnt
flock -s -w 120 "$LOCK" timeout 120s "$Q" test \
  tenderlink/formal/correspondence.qnt --main correspondence
flock -s -w 120 "$LOCK" timeout 300s "$Q" run \
  tenderlink/formal/correspondence.qnt --main correspondence --invariant checked \
  --max-samples 500 --max-steps 100 --seed 291101
flock -s -w 120 "$LOCK" timeout 300s "$Q" run \
  tenderlink/formal/correspondence.qnt --main correspondenceWeighted --invariant checked \
  --max-samples 500 --max-steps 100 --seed 291102
```

Observed tools: rustc `1.94.0 (4a4ef493e 2026-03-02)`, Quint `0.35.0`, Rust evaluator
`0.8.0`. The source scripts remove their temporary build directories on exit.
There were no production/test edits and no full Cargo build in this audit.

Failed development attempts are retained and **not** counted as verification:
`correspondence-guards.log` has a template Sink-trait compilation error, fixed
before the successful retry; `correspondence-typecheck.log` and
`correspondence-typecheck-export.log` have nested-import/export-name errors;
`correspondence-typecheck-final.log` has a missing explicit parameter-type error.
Despite that historical filename, it is a **failed intermediate** attempt. The
subsequent typecheck/test/sampling executions are the passes reported above.
`correspondence-final-checks.log` records the final owned-artifact check after the
timeout-selector addition; the older model sampling is unchanged by that Rust-
slice-only addition. The raw logs are evidence of exactly these bounded checks,
not a certification of full Rust safety.
