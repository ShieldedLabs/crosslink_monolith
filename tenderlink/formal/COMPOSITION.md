# D28 cross-height and configuration composition audit

## Result and scope

**Conditional composition is supported; end-to-end host refinement is not proved.**
The new `composition.qnt` checks two heights, three possible contexts, and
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
certificate round is NOT an overapproximation/refinement proof of D28's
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
semantics rather than implementing D28's PV/PC and lock state machine. It omits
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
   semantic height/kind/round/value. Correct histories obey D28's signing and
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
therefore the deterministic successor configuration agree. Repeat. For valid
CHAIN extension, add sound parent/application validation at each step. Neither
induction needs adjacent-roster overlap; both need the authorization/state
function to be genuinely unique. This prose induction is not mechanically
linked to Rust by the small composition model.

## Source map: who actually enforces each boundary

Paths below are repository-relative. `BFT` abbreviates
`zebra-crosslink/zebra-state/src/new_network/bft.rs`.

| Boundary | Enforcement observed / remaining contract |
|---|---|
| Positive weights, duplicate keys, valid verification keys, checked total | `tenderlink/src/d28.rs:124-144` rejects zero/duplicate/invalid keys, checks sum and `3*total`. `Config` fields are private (`:71-79`), accessors borrow members (`:214-215`). The constructor does NOT authorize a roster. |
| Canonical roster order and active subset | `BFT:933-958` sorts descending `(stake,pubkey)`; shared aggregation sums bonds/reward banks by key (`.../finalized_state/zebra_db/delegation.rs:203-223`). `runtime.rs:408-434` takes only the active prefix and builds `Config::crosslink`; exceeding fixed limits fails. |
| Height-specific namespace | `BFT:827-888` derives namespace from canonical slashfork schedule plus strict-upgrade branch ID, and snapshots the active roster/strict flag. Identical configured network/schedule and deterministic snapshot stake state are HOST obligations. |
| Signing binding | Native `d28.rs:258-274` binds config hash/domain/height/round/kind/signer/value. Chain PV/PC `d28.rs:281-325`, `d28/chain.rs:17-35` preserves namespace/key/value/height/kind/round but not full config hash/index. Enter/proposal headers remain config-bound. Chain-mode configuration uniqueness is therefore not furnished by the vote signature. |
| Trusted next configuration | `BFT:1632-1712` applies one admitted decision under the chain lock, derives `next_roster/next_voting` from its snapshot, stores them in `DecidedTip`; `:1718-1723` reuses that tip, not peer-supplied roster bytes. `:1619-1625` explicitly names sole-writer/next-roster assumptions. |
| Runtime config immutability | `runtime.rs:1749-1755` rejects changed config at the same successor height; `:1765-1772` rejects restored same-height config mismatch. `Engine::init` at `d28.rs:1034-1035` merely ignores non-increasing heights; it does not validate canonical prefix authority. |
| Parent binding and competing parent states | Host `BFT:2434-2449` requires parent tip hash and next canonical height. `:2454-2465` verifies parent certificate under the saved parent roster at strict-era heights. Runtime config/completion fences (`runtime.rs:758-779,1749-1755`) do NOT compare `HostTip.block_id`; immutable parent state is therefore a host premise, not a runtime-established property. |
| Application validity | Host `BFT:2405-2422` recognizes previously decided values and chain-derived genesis; `:2555-2653` checks objective tail/snapshot/linearity and returns Pass only after them. Runtime checks canonical serialization/exact body height (`:60-73`), including acquired own proposals (`:619-632`); that is NOT the ledger-validity proof. |
| Valid-only decision | `core.rs:585-592` enters Decided only for pending body marked Valid. Runtime invokes push_decided only from Decided (`:678-690`); host re-runs block rules for live decisions (`BFT:2831-2881`). |
| Pending export does not apply an invalid decision | `runtime.rs:1635-1646` exports pending body/status/cert to access. `BFT:3423-3457` only marks an already-missing PoW block as decided-needed and reports an independently checked conflicting quorum; it does NOT call apply/store or advance the tip. Those evidence-driven priority/reporting side effects occur even for Indeterminate pending bodies. |
| Current/next and skipped heights | Runtime reads only trusted host tip (`:1716-1723`), uses successor height and next roster (`:1724-1747`), and can skip ahead. The host's fetched admission validates a certificate and rules before applying (`BFT:2687-2692,2800-2889`). A successful higher INIT alone is not a chain-verification proof. |
| Observer / retired membership | `d28.rs:1068-1074` resolves own index or `usize::MAX`; `:1173-1176,1208-1216` observers publish/checkpoint state without signing. Runtime admits authenticated remote identities only from the current active config (`:1278-1294`). A retired key can be a new-roster observer but its earlier compromised keys still require historical trust. |
| Retirement and stale callbacks | Higher INIT clears old height roles/intents and checks durability (`d28.rs:1044-1099`). Runtime drops owned callbacks (`:578-586`) and resets scope before INIT (`:1849-1854`). Before applying completed callbacks it re-reads trusted tip (`:705-745`); proposal tags check height+round (`d28.rs:1505-1507`), body tags check height+exact header+generation and determinate status cannot change (`core.rs:517-542`). None substitutes for stable same-height parent state. |
| Crash/restore host trust | Runtime waits if saved signing height exceeds reconstructed chain (`:1762-1764`) and refuses config mismatch. Host replay `Source::Stored` intentionally skips cryptographic and block-rule checks (`BFT:2715-2724`) under the explicit trusted-local-row premise (`:1762-1764`). Database tampering/rollback is NOT covered by ordinary replay. |
| Strict versus legacy admission | D28 always uses strict quorum (`d28.rs:223-224`), but host selects strict/legacy by snapshot upgrade (`BFT:860-865`). Host `spawn_tenderlink` ignores its `_strict_quorum` parameter (`:3264`); runtime does not consume `HostTip.next_strict_quorum`. Legacy import can omit quorum checks when explicitly configured (`:2696-2701`). The strict D28 theorem cannot certify arbitrary legacy/import histories. |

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

Run from repository root. All proof requests below must be SERIAL on the same
assigned endpoint. No new heavy run is needed to read the retained results.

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
application-ledger proof, migration/repair proof, parameterized multi-height
machine proof, or retired-key security proof was performed by this composition
review. These remain separate obligations, not failed proof checks.
