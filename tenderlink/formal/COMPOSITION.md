# Tenderlink cross-height and configuration composition audit

## Result and scope

**Conditional arbitrary-height composition is now a Lean theorem; end-to-end
host refinement is not proved.** `composition_unbounded.lean` derives authorized
context uniqueness by induction on `Nat` height and instantiates its local
agreement premise with `Tenderlink.weighted_agreement` from `unbounded_protocol.lean`.
It does not assume unique context per height or global agreement. The separate
`composition.qnt` checks two heights, three possible contexts, and
completely disjoint adjacent rosters. Prefix-authenticated adoption preserves
certificate agreement without any adjacent-roster overlap. Removing that
adoption premise permits an abstract fork even though each roster separately
has strict-quorum agreement. Removing sound application validity instead permits
an invalid decision while certificate agreement still holds.

This is an abstract LOCAL defensive review, not a raw-wire experiment, an attack
against a deployed node, or a Rust proof. Production Rust is unchanged. Source
references below use this worktree's source baseline; pins are in
`results/composition-source.sha256`. The root README explicitly describes this
repository as a prototype, not production-ready engineering.

## Exact checked domain and results

`compositionBase` has context 0 at height 0 and alternatives 1/2 at height 1.
Context 1 is authorized by height-0 value 1; context 2 by value 2. Each context
has four DIFFERENT physical keys `(context,index)`, weights `[3,3,1,1]`, and
faulty indices `{2,3}`. Each correct key signs once in this model's single
certificate round. Faulty keys' signatures for both possible values are available
initially. A certificate is computed from produced signer sets with weight
strictly above `2*8/3`; agreement never occurs in an action guard. Adoption
requires an actual predecessor certificate, not a test that the predecessor
already has agreement. Height-1 values 3/4 extend parents 1/2 respectively.

This deliberately small model isolates the composition interface. Its single
certificate round is NOT an overapproximation/refinement proof of tenderlink's
multi-round locking. Use the separate `kernel.qnt` proof for the fixed-height
cross-round theorem. Ghost signatures are adversary-retained history, not
additional bounded-core storage. No receipt, timing, fair-loss, STP, or
termination premise is present.

| Check | Observed result |
|---|---|
| Quint typecheck | PASS |
| Deterministic tests | 5 PASS: either parent can reach a two-height decision; unauthorized competing contexts fork; unsound validity permits an invalid child without disagreement; same keys with different weights can support conflicting quorums |
| TLC `composition`, `safety` | Complete graph: 52 generated, **17 distinct**, queue **0**, depth 6; no violation |
| Apalache `composition`, inductive `safety`, implication `agreement` | PASS initialization, one-step preservation, implication; 30.609 seconds reported |
| TLC `compositionUnsound`, `agreementOnly` | Complete graph: 102 generated, **27 distinct**, queue **0**, depth 6; no violation despite allowing invalid children |

Induction is over all execution lengths in this finite domain, not an
unbounded-height/roster theorem. The implication check is deliberately redundant
because `agreement` is a conjunct of `safety`; initialization and preservation
are the substantive obligations. The skeleton derives one-round local agreement
from signing-once and signer-set weight, but assumes the relevant local signing
semantics rather than implementing tenderlink's PV/PC and lock state machine. It omits
nil, callback/recovery states, and explicit retired-key corruption. Its three
candidate rosters contain 12 physical keys; any authorized two-height chain
uses 8. The small graph is intentional: a split genesis
vote cannot certify anything and only one predecessor value can authorize the
second height. TLC's optimistic fingerprint-collision estimates were `3.2E-17`
and `1.1E-16`. Quint 0.35.0, Apalache 0.62.4, TLC supplied by that installation,
and Java 25 were used. Tests/exhaustive/inductive output is retained under
`results/composition-*.log`. The induction and agreement-only TLC requests
briefly shared the assigned localhost:8914 checker endpoint; each independently
reported success. No background checker was left running.

### Abstract controls, not production reproductions

* `compositionUntrusted.unauthorizedForkDetectedTest`: adopt both alternative
  height-1 rosters without predecessor certificates, then each roster certifies
  its own child. Every context has internal agreement, but height-1 agreement
  fails. Cryptographically binding each vote to its configuration does not
  authorize that configuration and does not repair this split authorization.
* `compositionUnsound.invalidDecisionWithoutDisagreementTest`: certify parent
  1, adopt only its roster, then certify child 4, which extends parent 2.
  `agreementOnly` holds; parent/application validity fails. This separates
  agreement from external validity rather than claiming validity is an
  agreement axiom.
* `compositionWeights.sameKeysDifferentWeightsTest`: same keys and namespace,
  alternative weights `[4,1,1,1]` versus `[1,4,1,1]`. Faulty keys `{2,3}` have
  weight `2/7` under either interpretation. Correct key 0 signs value 1 only;
  correct key 1 signs value 2 only. Signers `{0,2,3}` form a quorum under the
  first interpretation; `{1,2,3}` under the second. This arithmetic example
  explains why namespace/key agreement without canonical weights is inadequate.
  No bytes, packets, exploit harness, or production safety failure are constructed.

## Minimal premises: distinguish theorem from implementation obligations

### Certificate agreement

1. **One authorized interpretation per height.** The quorum weights, membership,
   vote namespace, and key identities used to compare certificates are fixed
   and common. For composition, an agreed initial prefix plus a deterministic
   successor-configuration function is one sufficient way to establish this;
   no overlap between adjacent rosters is needed. Equality of every operational
   parameter (`rho`, body bound, timeouts) is a convenient implementation
   contract, not claimed logically necessary for quorum agreement itself.
2. **Authentic evidence and non-equivocating lock authority.** An accepted
   correct signature was actually produced by that key for the relevant
   semantic height/kind/round/value. Correct histories obey tenderlink's signing and
   lock rules across crashes and all uses of the key, not just one in-memory
   Engine. A config-bound signature is not a substitute for a trusted adoption
   rule; a stateless signing helper is not a durable authority manager.
3. **Honest intersection in each height's accepted history.** Any two decision/
   polka quorum sets that the lock argument compares must intersect in a key
   whose relevant signing history is non-equivocating. The conventional
   `fault_weight < W/3` assumption is sufficient, NOT asserted necessary for
   agreement. With strict `q > 2W/3`, even `fault_weight == W/3` still gives
   honest intersection; correct-weight quorum availability/progress differs.
   Integer granularity may strengthen the exact permissible bound further.
   A fixed global fault set is not essential: a sufficient dynamic formulation
   bounds the cumulative compromised/equivocating weight at EACH height over
   its entire accepted-history lifetime, not merely simultaneous compromise.
4. **Stable semantic IDs and scope.** Distinct canonical bodies do not collide
   under the accepted content ID; height/kind/round and namespace meanings do
   not alias. Honest-intersection is about physical keys, not duplicate seats.

No sound application-validity, message-delivery, bounded scheduler, or fairness
premise is needed for this certificate-agreement claim. Genuine agreement is
not established by declaring all values valid; doing so only broadens voting
choices under the fixed-height lock theorem.

### Valid chain decisions and integrity

For **external validity**, additionally require that every correct `Valid`
verdict means the exact canonical body satisfies the application rules against
the authorized parent, and that proposals extend that parent. This includes
objective PoW/snapshot/ledger rules, not just signature verification. Soundness
is enough for safety; eventual validation completion is a termination premise.
For **authorization integrity**, require that trusted prefix/checkpoint
verification, not a peer's claim of a newer height/configuration, authorizes each
adoption. For **historical integrity**, old certificates must remain subject to
appropriate retired-key trust, forward-security/retirement, or trusted
checkpoints. A contemporaneous fault bound alone says nothing about later
fabrication of an old history.

For this bounded implementation, retiring an old height before discarding its
lock/signing workspace is essential. Abstract consensus could safely keep
independent durable histories for multiple live heights; retirement is therefore
a concrete bounded-storage obligation, not a universal minimal BFT axiom.

### Conditional induction across heights

Start with an agreed authenticated genesis/checkpoint prefix. Its deterministic
state/configuration rule gives one interpretation for height h. Apply the
fixed-height agreement theorem to that interpretation. The decided bytes and
therefore the deterministic successor configuration agree. Repeat. This height
induction is now machine-checked in `composition_unbounded.lean` (details below).
For valid CHAIN extension, additionally require sound parent/application
validation at each step. Neither claim needs adjacent-roster overlap. The Lean
proof is an abstract composition theorem, not a Rust/host refinement.

## Unbounded Lean composition theorem

`composition_unbounded.lean` imports the independently checked weighted protocol
layer `unbounded_protocol.lean`. The imported sources were read and rebuilt into
private outputs in this worktree; the author's sources and `.olean` files were
not modified. Lean **4.19.0**, core/Std only, checked both composition files.
`results/composition-unbounded-check.log` records full successful elaboration and
`#print axioms` output; `results/composition-unbounded-source.sha256` pins the
sources, and `results/composition-unbounded-toolchain.sha256` pins the executable.
Existing finite-model logs were preserved. No `sorry`, `admit`, SMT oracle, or
custom axiom is used. The generic theorems report `[propext]`; weighted theorems
and nonvacuity witnesses report `[propext, Classical.choice, Quot.sound]`.
These are Lean's standard foundational axioms, not protocol safety assumptions.

### Exact definitions and contracts

* `System Context Value` contains a common `initial : Context`, a common pure
  `successor : Nat → Context → Value → Context`, and a `certificate` predicate.
  `Context` denotes the **entire interpretation**: authenticated parent/application
  state, roster/weights, namespace and semantic IDs. It is not merely height or
  a configuration hash. `Value` must name exact canonical data without collisions.
* `System.Authorized 0 c` has only the common-checkpoint constructor. At height
  `h+1`, its only constructor requires `Authorized h c`, an actual
  `certificate h c v`, and the exact child context `successor h c v`.
  Thus parent certification and deterministic state/configuration reconstruction
  are premises, not inferred host properties. There is no uniqueness/agreement
  test inside this constructor. Skipping a height requires the full certified
  prefix as ghost evidence; no receipt-order or message-arrival axiom is used.
* `Accepted h c v := Authorized h c ∧ certificate h c v`. The theorem concerns
  evidence accepted under this authority, not arbitrary peer claims or unrelated
  initial checkpoints. Authentication and semantic scope are represented by the
  evidence/history contract; Lean does not implement cryptography here.
* The general local premise is certificate agreement **within one authorized
  context**. `System.context_unique` proves uniqueness of authorized contexts by
  induction on height: predecessor contexts agree by induction, their certified
  values agree locally, and the pure successor function returns equal child
  contexts. `System.agreement` then proves agreement of all accepted values at
  every natural height. No assumption of global agreement or adjacent-roster
  overlap appears in either theorem.
* `weightedSystem` specializes certificates to
  `∃ r, (history h c).decision (network h c).toQuorums r v`. Every authorized
  `(h,c)` must have **one common cumulative authenticated ghost history**
  reachable under the abstract tenderlink protocol. All compared correct authorities'
  votes/evidence belong to that history. Independent alternative reachable
  executions MUST NOT be conflated: each might decide a different value.
  Reachability is a local-protocol premise, not a Rust refinement result.
* `weighted_local_agreement` discharges the local premise by directly applying
  `Tenderlink.weighted_agreement`. `Composition.weighted_agreement` proves arbitrary
  height agreement for these certificates. Each finite weighted `Network` carries
  `3 * faulty_mass ≤ total_mass`; strict quorum is `2*W < 3*signer_mass`.
  Honest intersection is proved in the imported layer, not assumed as agreement.
  Rosters and weights may change freely between heights, without overlap.
* `weightedBehaviorSystem` alternatively permits `∃ i r, decision` from different
  positions of **one common local trace**. `weighted_behavior_agreement` uses
  imported `Tenderlink.execution_agreement` on weighted quorums, with explicit initial
  state and `Step` at every position for each authorized context. This covers
  cross-time retained certificates, without comparing independent executions or
  imposing fairness. Every finite trace position is reachable.
* `System.predecessor` exposes the exact certified predecessor of each authorized
  noninitial context. `System.parent_binding` additionally takes a semantic
  `parent : Context → Option (Context × Value)` and the contract
  `parent (successor h c v) = some (c,v)`. It derives binding to both exact parent
  state and certified value. Sound application validation of child bodies is
  STILL a separate premise, not an implication of certificate agreement.

### Nonvacuity, not progress

`composition_unbounded_tests.lean` builds an actual local history using correct
PV followed by polka-backed PC, and proves it reachable. At height `h` its
positive-weight roster is the singleton physical key `[h]`; every pair of distinct
heights has disjoint rosters (`disjoint_rosters`). The whole certified value
sequence is the context, and prepending the certified value is the deterministic
successor, with an explicit exact parent projection. `all_heights_accepted`
constructs accepted evidence at **every Nat height**, not just heights 0/1.
`model_agreement` applies the linked weighted theorem to this nonempty model;
`three_heights` also checks a concrete three-height/parent-binding instance.
This is existence of compatible finite local executions and arbitrary certified
prefix lengths, not a scheduler, eventual-delivery or liveness theorem.

The remaining host boundaries are unchanged: missing aggregate versus known
empty stake, immutable same-height parent, durable authority, authentication,
retired-key trust, application validity and deterministic reconstruction must be
established by a separate implementation/refinement argument. In particular,
`successor` being a function does not prove that the Rust host computes it from
its database, nor that two reconstructed databases contain identical parent state.

## Source map: who actually enforces each boundary

Paths below are repository-relative. `BFT` abbreviates
`zebra-crosslink/zebra-state/src/new_network/bft.rs`.

| Boundary | Enforcement observed / remaining contract |
|---|---|
| Positive weights, duplicate keys, valid verification keys, checked total | `tenderlink/src/engine.rs:124-144` rejects zero/duplicate/invalid keys, checks sum and `3*total`. `Config` fields are private (`:71-79`), accessors borrow members (`:214-215`). The constructor does NOT authorize a roster. |
| Canonical roster order and active subset | `BFT:933-958` sorts descending `(stake,pubkey)`; shared aggregation sums bonds/reward banks by key (`.../finalized_state/zebra_db/delegation.rs:203-223`). `runtime.rs:408-434` takes only the active prefix and builds `Config::crosslink`; exceeding fixed limits fails. |
| Height-specific namespace | `BFT:827-888` derives namespace from canonical slashfork schedule plus strict-upgrade branch ID, and snapshots the active roster/strict flag. Identical configured network/schedule and deterministic snapshot stake state are HOST obligations. |
| Signing binding | Native `engine.rs:258-274` binds config hash/domain/height/round/kind/signer/value. Chain PV/PC `engine.rs:281-325`, `engine/chain.rs:17-35` preserves namespace/key/value/height/kind/round but not full config hash/index. Enter/proposal headers remain config-bound. Chain-mode configuration uniqueness is therefore not furnished by the vote signature. |
| Trusted next configuration | `BFT:1632-1712` applies one admitted decision under the chain lock, derives `next_roster/next_voting` from its snapshot, stores them in `DecidedTip`; `:1718-1723` reuses that tip, not peer-supplied roster bytes. `:1619-1625` explicitly names sole-writer/next-roster assumptions. |
| Runtime config immutability | `runtime.rs:1749-1755` rejects changed config at the same successor height; `:1765-1772` rejects restored same-height config mismatch. `Engine::init` at `engine.rs:1034-1035` merely ignores non-increasing heights; it does not validate canonical prefix authority. |
| Parent binding and competing parent states | Host `BFT:2434-2449` requires parent tip hash and next canonical height. `:2454-2465` verifies parent certificate under the saved parent roster at strict-era heights. Runtime config/completion fences (`runtime.rs:758-779,1749-1755`) do NOT compare `HostTip.block_id`; immutable parent state is therefore a host premise, not a runtime-established property. |
| Application validity | Host `BFT:2405-2422` recognizes previously decided values and chain-derived genesis; `:2555-2653` checks objective tail/snapshot/linearity and returns Pass only after them. Runtime checks canonical serialization/exact body height (`:60-73`), including acquired own proposals (`:619-632`); that is NOT the ledger-validity proof. |
| Valid-only decision | `core.rs:585-592` enters Decided only for pending body marked Valid. Runtime invokes push_decided only from Decided (`:678-690`); host re-runs block rules for live decisions (`BFT:2831-2881`). |
| Pending export does not apply an invalid decision | `runtime.rs:1635-1646` exports pending body/status/cert to access. `BFT:3423-3457` only marks an already-missing PoW block as decided-needed and reports an independently checked conflicting quorum; it does NOT call apply/store or advance the tip. Those evidence-driven priority/reporting side effects occur even for pending bodies that are not Valid (since #521: Invalid, re-asked). |
| Current/next and skipped heights | Runtime reads only trusted host tip (`:1716-1723`), uses successor height and next roster (`:1724-1747`), and can skip ahead. The host's fetched admission validates a certificate and rules before applying (`BFT:2687-2692,2800-2889`). A successful higher INIT alone is not a chain-verification proof. |
| Observer / retired membership | `engine.rs:1068-1074` resolves own index or `usize::MAX`; `:1173-1176,1208-1216` observers publish/checkpoint state without signing. Runtime admits authenticated remote identities only from the current active config (`:1278-1294`). A retired key can be a new-roster observer but its earlier compromised keys still require historical trust. |
| Retirement and stale callbacks | Higher INIT clears old height roles/intents and checks durability (`engine.rs:1044-1099`). Runtime drops owned callbacks (`:578-586`) and resets scope before INIT (`:1849-1854`). Before applying completed callbacks it re-reads trusted tip (`:705-745`); proposal tags check height+round (`engine.rs:1505-1507`), body tags check height+exact header+generation, and a Valid status cannot change (`core.rs:517-542`; since #521 Invalid may become Valid). None substitutes for stable same-height parent state. |
| Crash/restore host trust | Runtime waits if saved signing height exceeds reconstructed chain (`:1762-1764`) and refuses config mismatch. Host replay `Source::Stored` intentionally skips cryptographic and block-rule checks (`BFT:2715-2724`) under the explicit trusted-local-row premise (`:1762-1764`). Database tampering/rollback is NOT covered by ordinary replay. |
| Strict versus legacy admission | Tenderlink always uses strict quorum (`engine.rs:223-224`), but host selects strict/legacy by snapshot upgrade (`BFT:860-865`). Host `spawn_tenderlink` ignores its `_strict_quorum` parameter (`:3264`); runtime does not consume `HostTip.next_strict_quorum`. Legacy import can omit quorum checks when explicitly configured (`:2696-2701`). The strict tenderlink theorem cannot certify arbitrary legacy/import histories. |

## Focused host obligation: missing stake cache versus a true empty set

`BFT:1736-1744` performs nonfinalized snapshot lookup, then finalized lookup,
then `unwrap_or_default()`. `apply_decision` treats empty as a legitimate
zero-stake transition and carries forward the previous roster (`:1664-1690`).
The code explicitly acknowledges that a torn stake cache appears identical.
A real zero-stake ghost-roster rule is deterministic given the agreed prior
roster and is NOT by itself a safety defect.

The problematic CONDITIONAL state is: two nodes have the same admitted parent
and snapshot S; S's true nonempty aggregate is R'; one lookup returns missing
(or a corrupted empty aggregate), the other returns R'. The first silently
retains R, the second adopts R'. If R differs from R', prefix equality no longer
implies equal authorized config. A later same-height fence cannot repair this:
each node's own HostTip agrees with its own derived configuration. This is a
failure of the host state-reconstruction premise, not a counterexample under it.

Evidence AGAINST treating this as a demonstrated ordinary-operation fork:

* Nonfinalized chain pushes an aggregate after every completed bond transition
  (`.../non_finalized_state/chain.rs:2247-2256`); lookup indexes it by block height
  (`:681-685`). The outer lookup searches held chains (`non_finalized_state.rs:819-824`).
* Finalized commit stages the aggregate in the SAME batch as the block and bond
  writes (`.../finalized_state/zebra_db/block.rs:688-701`), specifically to avoid
  torn block/stake state. Finalized lookup returns an Option (`zebra_db/delegation.rs:193-197`).
* Both paths call the same aggregation definition, then canonical sorting removes
  HashMap iteration order (`delegation.rs:210-223`; `BFT:947-951`).

No reachable missing-cache state under correct ordinary writes was demonstrated.
No production fork or exploit is claimed. Deployment obligation: establish that
an available snapshot always has its correct aggregate, including upgrades,
restoration, repair and database-version transitions. Defensive hardening would
preserve `None` versus `Some(empty)` and refuse/park signing and next-config
publication until a missing aggregate is authenticated/reconstructed; apply the
ghost rule only to a positively known empty aggregate. This is a recommended
host boundary, not a production Rust change in this review.

## Reproduction

Run from repository root. The Lean files need the separately authored
`unbounded.lean` and `unbounded_protocol.lean` imports. In the isolated review,
those sources lived at `/var/tmp/d28-unbounded-20261129/tenderlink/formal`; the
retained source manifest pins those exact paths plus this worktree's sources.
After integration they can instead be read from the same `formal` directory.
The following light elaborations create only temporary outputs in this worktree:

```sh
F="$PWD/tenderlink/formal"
A="${TENDERLINK_LEAN_IMPORTS:-/var/tmp/d28-unbounded-20261129/tenderlink/formal}"
L="$A/results/unbounded-toolchain/lean-4.19.0-linux/bin/lean"
B=$(mktemp -d "$F/results/composition-unbounded-build.XXXXXX")
export LEAN_PATH="$B"
"$L" --root="$A" -o "$B/unbounded.olean" "$A/unbounded.lean" &&
"$L" --root="$A" -o "$B/unbounded_protocol.olean" "$A/unbounded_protocol.lean" &&
"$L" --root="$F" -o "$B/composition_unbounded.olean" "$F/composition_unbounded.lean" &&
"$L" --root="$F" "$F/composition_unbounded_tests.lean"
# Remove ONLY these generated outputs, even after a failed elaboration:
rm -f "$B/unbounded.olean" "$B/unbounded_protocol.olean" "$B/composition_unbounded.olean"
rmdir "$B"
sha256sum -c tenderlink/formal/results/composition-unbounded-source.sha256
sha256sum -c tenderlink/formal/results/composition-unbounded-toolchain.sha256
```

One initial source-rebuild invocation failed because the external source was not
under Lean's default package root; `--root` corrected it. That invocation's output
is retained separately in `composition-unbounded-import-root-failed.log` and is
not counted as a pass. The subsequent complete source rebuild and composition
tests passed. The historical finite-model commands follow. All Quint proof
requests below must be SERIAL on the same assigned endpoint. No new heavy run
is needed to read their retained results.

```sh
Q=/home/sam/dev/crosslink_monolith/tenderlink/formal/node_modules/.bin/quint
export JAVA_HOME=/usr/lib/jvm/java-25-openjdk
export PATH="$JAVA_HOME/bin:$PATH"
export TMPDIR=/var/tmp
export JAVA_OPTS=-Xmx4G
# Wrap EACH command/group below with:
# flock -s -w 120 /home/sam/.cache/serenum_release/memory-perf.lock ...
# and an external <=600-second job timeout.
"$Q" typecheck tenderlink/formal/composition.qnt
for M in composition compositionUntrusted compositionUnsound compositionWeights; do
  "$Q" test tenderlink/formal/composition.qnt --main "$M" --max-samples 1 --seed 1 --verbosity 1
done
"$Q" verify tenderlink/formal/composition.qnt --main composition \
  --backend tlc --invariant safety --tlc-config tenderlink/formal/tlc.json \
  --server-endpoint localhost:8914
"$Q" verify tenderlink/formal/composition.qnt --main composition \
  --inductive-invariant safety --invariant agreement --max-steps 1 \
  --server-endpoint localhost:8914
"$Q" verify tenderlink/formal/composition.qnt --main compositionUnsound \
  --backend tlc --invariant agreementOnly --tlc-config tenderlink/formal/tlc.json \
  --server-endpoint localhost:8914
sha256sum -c tenderlink/formal/results/composition-source.sha256
```

No full Rust suite, whole-node execution, live network, physical persistence test,
application-ledger proof, migration/repair proof, Rust/host refinement, or retired-
key security proof was performed by this composition review. These remain
separate obligations, not failed proof checks. The abstract parameterized
multi-height theorem above does not discharge them.
