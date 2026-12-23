# Unbounded fixed-height agreement: Lean kernel-checked proof

**PASS:** arbitrary natural-number rounds, arbitrary value types and arbitrary
finite weighted rosters. This is a conditional safety theorem of an explicit
protocol abstraction, **not** a machine-checked refinement of Rust, a storage
implementation proof, a liveness theorem, or an STP theorem. No existing model,
manifest, production source, or shared checksum file is changed.

All seven Lean files pass with Lean **4.19.0**, two workers and trust level **0**
(recheck imported declarations). The final run took 11 seconds on 2026-11-29;
full commands, source hashes and axiom reports are in
[`results/unbounded-lean.log`](results/unbounded-lean.log). The transitive axiom
sets of the audited main results contain only Lean's standard `propext`,
`Classical.choice`, and `Quot.sound`, or a subset. There is no `sorry`, `admit`,
custom axiom, trusted SMT result, native decision oracle, Veil dependency or
mathlib dependency. `omega` constructs proof terms checked by Lean.

## Exact theorem and domains

`Tenderlink.weighted_agreement` in [`unbounded_protocol.lean`](unbounded_protocol.lean)
states that **any two nonnil precommit-quorum certificates in any reachable
state have the same value**, for:

* an arbitrary node type and finite roster, not a four-node enumeration;
* arbitrary **nonnegative integer** weights, with total `W` and faulty weight `F`;
* strict quorum `3 * signerWeight > 2 * W`;
* the sufficient safety fault bound **`3 * F <= W`**;
* any value type, with `Option.none` distinguished from every nonnil value;
* arbitrary `Nat` rounds, unbounded monotone jumps, and arbitrary execution length.

The structural `Tenderlink.agreement` theorem needs an upward-closed quorum system with
honest pairwise intersection. **The weighted theorem discharges that interface:**
`Network.toQuorums` is built from the independently proved finite-sum
`Network.quorum_intersection` and `Network.quorum_mono`, not an assumed weighted
intersection axiom. `Tenderlink.execution_agreement` also compares certificates at
different positions of an arbitrary infinite `Nat`-indexed behavior, with no
fairness or delivery condition.

Zero total is allowed mathematically, but then strict quorums are impossible.
Nonvacuity is established separately with positive-weight instances below.
The roster list need not be duplicate-free for the mathematical result: repeated
entries count the same identity's multiplicity in **all** sums. This is equivalent
to combining their weights. Rust's distinct-key and positive-weight configuration
requirements remain implementation contracts, not properties proved by this file.

## Proof obligations, not assumed safety

| Layer | Checked result |
|---|---|
| `unbounded.lean:18–162` | Finite-sum monotonicity/partition inequalities; WA1 honest quorum intersection, WA2 correct quorum cohort above one third, WA3 honest witness, WA4 correct-quorum availability, WA5 quorum/witness intersection |
| `unbounded_protocol.lean:65–97` | Explicit local transition relation and candidate local/causal invariant; **neither agreement nor lock barrier is a guard** |
| `unbounded_protocol.lean:108–303` | Initialization and preservation under PV, PC, arbitrary greater-round entry, and stutter; derives signing-once, historical round bounds, lock provenance/latestness, and causal escape history |
| `unbounded_protocol.lean:305–343` | Same-round polka uniqueness; actual authorization-polka provenance for decisions; unbounded-round lock barrier by strong induction; agreement |
| `unbounded_protocol.lean:345–422` | Reachable-state and infinite-behavior results; weighted and generalized integer-threshold instantiation |

The key `escape` obligation is **proved from voting guards**, not stipulated:
a correct signer with an earlier nonnil PC cannot later prevote a different
nonnil value without an intervening conflicting polka. A changed lock supplies
its own polka provenance; an older justification supplies a polka at
`lockRound <= justificationRound < currentRound`. Strong induction on the
conflicting **certificate round**, not receipt time, then rules out a conflicting
polka at or above a decision's round.

The transition model deliberately permits immediate use of any authorized polka,
late/old certificates, arbitrary greater-round entry, nil PV/PC, and a PC whose
value differs from the signer's own PV. Nil PC never erases a lock. Correct votes
are chosen at most once per kind/round. Byzantine histories initially contain all
semantic votes at all rounds, an authenticated safety overapproximation; the
wrapper's actual signatures are produced separately. Values are not restricted
by application validity, since agreement does not require that restriction.

## Assumption minimization

1. `kernel.qnt:20`'s **at least four nodes** is unnecessary. A single correct
   positive-weight node is a nonvacuous checked instance.
2. Two IDs and two/three rounds are unnecessary. Neither is bounded in Lean.
3. With **strict** quorums, the usual strict fault bound `3F < W` is stronger than
   needed for agreement: `3F <= W` suffices for WA1–WA3 and agreement. WA4, that
   correct nodes alone form a quorum, still requires the strict bound. This is
   **not** a recommendation to change the implementation's fault contract.
4. `ThresholdNetwork` additionally proves safety for integer threshold `Qmin`
   under `W + F < 2*Qmin`. `strict_iff_minimum` proves that tenderlink's strict threshold
   is exactly `Qmin = floor(2W/3)+1`; therefore rounding can provide extra honest
   overlap. `threshold_agreement` connects this proved intersection to the same
   protocol theorem. The condition is uniformly sufficient, not claimed necessary
   for every particular roster's attainable subset weights.
5. No crash-free, synchronous, reliable-delivery, common-view, proposer-honesty,
   clock-rate, or eventual-delivery premise is used. Authentication, immutable
   per-height authority, and nonrollback of irrevocable semantic choices remain
   essential implementation/refinement premises.

## Durable authorization is not signature production

A literal mapping of every durable lock to an **already produced** PC is wrong
at Rust's pre-signature crash cut. `src/engine/core.rs:694–710` stages the PC intent
and lock before materialization; `src/engine.rs:1193–1197` checkpoints that image
before invoking the signer. There can be a durable lock/PC authorization with no
PC signature bytes yet. Conversely, a speculative workspace may be discarded.

[`unbounded_refinement.lean`](unbounded_refinement.lean) separates committed
semantic authorization, staged work, materialized signatures, and published
signatures. Its inductive subset theorem proves:

```
published signatures ⊆ materialized signatures ⊆ committed authorization history
```

Only a successful abstract durable transaction advances the kernel projection;
staging, signing, publication, and crash otherwise stutter it. Quorum monotonicity
lifts actual polkas/certificates into authorization history. Thus
`Authorization.Machine.signed_agreement` and `.published_agreement` are proved,
without assuming that signature bytes already exist when the lock commits.

The more implementation-relevant
[`unbounded_local_refinement.lean`](unbounded_local_refinement.lean) has **per-key
workspaces** and **node-local successful barriers**. A barrier replaces only its
owner's ghost authority and must linearize a finite `OwnedStep` continuation of
the original local kernel rules. This supports batched flushes rather than
requiring each physical barrier to be exactly one abstract event.
`barrier_frame` proves that other keys' PV/PC histories, rounds, locks, and staged
workspaces are unchanged. `Local.published_agreement` is then kernel checked.
The one global logical run is an analysis ghost, **not atomic global physical
storage** or an extra persistent journal granted to the implementation.

**Remaining bridge obligation:** for every concrete node-local successful
checkpoint, construct that finite same-key continuation against the current
global ghost history; prove signing uses only successfully committed authority;
prove failed barriers stop signing/publication and recovery restores the correct
whole authority. `commit(d)` at `src/engine.rs:1002–1003` only calls
`write_descriptor`; it is **not** the durable linearization point for buffered
stores. Successful `checkpoint`/`flush` at `:984–991` is the relevant interface.
A proof of the wrapper is not proof that Rust, its synchronous materialization
control flow, or its backend implements that interface. In particular, the
separate durability abstraction cannot be composed solely by looking at the
current intent fields after arbitrary abstract round changes.

## Nonvacuity and crash-cut witnesses

These are kernel-checked existence/boundary theorems, not random samples:

* `Tests.arbitrary_round_decision`: for **every Nat round and every value**, a
  one-correct-node execution produces a decision certificate.
* `Tests.older_justification_reachable`: a correct node locks `v` at round 0
  without a decision; other correct nodes form `u`'s polka at round 1. It permits
  the first node's different PV at round 2, **not** at round 1.
* `Tests.boundary_no_correct_quorum`: with `W=3,F=1`, safety's non-strict bound
  holds but correct nodes alone do not meet the strict quorum threshold.
* `Tests.rounded_*`: `W=5,F=2,Qmin=4` has honest quorum overlap despite exceeding
  one third faulty weight, yet no correct-only quorum availability.
* `Authorization.Tests.speculative_crash_rolls_back`: an uncommitted staged
  PC/lock can disappear without authorizing any PC.
* `Authorization.Tests.committed_lock_before_signature`: after a real published
  PV polka, a durable PC/lock exists before PC bytes; crash preserves that
  authority and later materialization/publication yields an actual certificate.
* `Authorization.Local.Tests.arbitrary_round_published`: every round/value has
  an actual published certificate in the node-local finite-continuation wrapper.
  This wrapper deliberately overapproximates guards by authorized evidence;
  this witness is not asserted to be a literal Rust scheduling trace.

## Source mapping and remaining scope

Source baseline: `8e27c651f2f5e62a3b6d6bdad14cc30acd4d6f36`. Hashes are in
[`results/unbounded-provenance.log`](results/unbounded-provenance.log).

| Proof interface | Rust / existing formal source |
|---|---|
| Strict weighted quorum and fixed roster | `src/engine.rs:116–145,223–227`; `kernel.qnt:10–27` |
| PV unlocked/same-lock/older-polka rule | `src/engine/core.rs:308–363,639–670`; `kernel.qnt:57–74` |
| Nonnil PC plus lock; nil retains lock | `src/engine/core.rs:672–727`; `kernel.qnt:75–84` |
| Monotone round, preserve lock | `src/engine.rs:1409–1455`; `kernel.qnt:85–89` |
| Successful authority barrier before signing | `src/engine.rs:600–610,984–1012,1173–1241` |
| Reconciliation before ordinary guards | `src/engine/core.rs:920–1065`; `src/engine/recovery.rs` |

The mapping is reviewed prose, not a formal Rust refinement. The theorem does not
prove physical region/row bounds, certificate retention/carrying, parser or
cryptographic correctness, disk/device atomicity, adaptive corruption, retired
key security, machine integer behavior, chain roster/parent authorization,
application validity, or liveness. Unbounded `Nat` rounds do not authorize Rust
integer wraparound; exhaustion must stop. Those interfaces require separate
arguments/tests. Existing finite Quint checks are complementary and unchanged.

## Reproduction (no package changes)

The official Linux Lean archive is pinned in `results/unbounded-provenance.log`.
A local Lean 4.19.0 installation suffices; no `lake`, mathlib, solver server,
network peers, npm installation or production build is needed.

From `tenderlink/formal`, set `L` to the Lean executable:

```sh
L="$PWD/results/unbounded-toolchain/lean-4.19.0-linux/bin/lean"
B="$PWD/results/unbounded-build"
mkdir -p "$B"
export LEAN_PATH="$B"
for name in unbounded unbounded_protocol unbounded_tests \
  unbounded_refinement unbounded_refinement_tests \
  unbounded_local_refinement unbounded_local_refinement_tests; do
  flock -s -w 120 /home/sam/.cache/serenum_release/memory-perf.lock \
    timeout 600 "$L" -j 2 -t 0 -o "$B/$name.olean" "$name.lean" || exit "$?"
done
```

The recorded run additionally set `ulimit -v 4194304`. All generated `.olean`
files and the downloaded toolchain are local build artifacts, not committed.
No proof server or long-running process is required. A first development attempt
with Lean's advertised `-M 2048` flag failed before checking due to an unrecognized
`max_memory` option; the final run used the OS limit instead. That failed command
is retained in provenance and is not counted as a proof pass.
