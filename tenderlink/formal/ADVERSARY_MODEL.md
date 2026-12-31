# Open-world adversaries refine to the all-votes completion

`adversary_refinement.lean` supplies the missing simulation argument for the
original model's initially preproduced outsider votes. It imports the unchanged
`unbounded_protocol.lean`; no production source, original proof module, shared
manifest, package, or existing evidence file is changed. The result is a
**conditional symbolic safety refinement**, not a crypto, Rust, storage, network,
or application-correctness proof.

## Real-side model and exact simulation

For arbitrary node/value types and one fixed `Q : Tenderlink.Quorums Node`:

* `Initial Q S` requires empty PV/PC histories, round zero, no lock and lock-round
  zero **only for `Q.correct` keys**. All other histories and local fields are
  arbitrary, including infinite mathematical relations of semantic votes.
* `OpenStep.kernel` admits the original local PV, PC, round-entry and stutter
  rules against the **actual real-side state and evidence**. Correct PV/PC
  freshness is still checked against that key's whole history. Older-polkas and
  nonnil-PC backing are real-side polkas, not assumed completed evidence.
* `OpenStep.outsider` admits **any** simultaneous update of all other keys'
  histories, rounds and locks, as long as every correct key's entire PV/PC
  history and local fields are preserved. Outsider histories need not grow:
  fabrication, equivocation, arbitrary rounds/locks, deletion and replacement
  are all permitted. No agreement, lock barrier, known-safe projection,
  `Reachable`, or invariant occurs in either action guard.
* `complete Q S` retains every correct key's fields exactly. For other keys it
  assigns every possible PV and PC at every natural round (including nil),
  round zero, no lock and lock-round zero. It is not a physical memory image,
  a message-delivery schedule, or a claim that signatures already exist.

The checked proof chain is:

| Result in `Tenderlink.Adversary` | What is proved |
|---|---|
| `pv_subset`, `pc_subset` | Every actual semantic vote belongs to the completion; no statement that every completed vote was actually produced. |
| `polka_lift`, `decision_lift` | Quorum monotonicity lifts actual evidence into completed evidence. |
| `initial_projects` | Every allowed real-side initial state projects **exactly** to the original `State.initial Q`. |
| `local_projects` | Every actual-evidence original local step projects to **one original `Step`**, not a safety-conditioned continuation. It proves freshness and phase preservation at correct keys and lifts any backing polka. |
| `frame_stutters`, `step_projects` | Arbitrary outsider changes project to equality/stutter; every open-world step therefore has an original step. |
| `reachable_projects`, `certificate_agreement` | Every finite open-world reachable state projects to original reachability, and its actual certificates agree. |
| `Path.completed_pc_mono`, `finite_time_agreement` | Certificates at different positions of any finite continuation agree, even if outsider evidence from the earlier certificate was deleted. Only **completed** PC history must be monotone. |
| `behavior_reachable`, `execution_agreement` | Every finite position of an arbitrary infinite `Nat`-indexed behavior is covered; any two actual certificates, at arbitrary positions and arbitrary rounds, agree. |
| `weighted_execution_agreement` | Instantiates the unchanged proved weighted quorum interface. |

The key direction is real behavior **into** the more permissive completion.
Completion can enable additional correct steps or additional certificates;
this is harmless for universal safety. We do not need to simulate all completed
behaviors on a real network. In particular, arbitrary outsider forgetting does
not retract completed evidence, so an old actual certificate can be compared
with a later actual certificate without assuming real-side outsider histories
are append-only.

## Adaptive interpretation: a cumulative fixed classification, not mobile faults

The relation imposes no adversary strategy, knowledge, randomness or scheduling
restriction. An adversary can choose each next outsider update after observing
any finite past, selectively expose or hide its signatures, and equivocate to
different recipients. Previously produced outsider signatures may remain usable
or disappear from the real-side evidence relation. Correct local steps may use
any actually present polka, so the model is at least as permissive as using a
recipient-local subset of authenticated evidence. Delivery/view-only events
with no represented semantic effect stutter. There is no common-view,
synchrony, fairness, eventual-delivery or termination premise.

The precise classification needed to apply this to an adaptively compromised
system is **external**:

1. For this height and its fixed authorized roster, form one excluded set that
   includes **every key that ever violates the relevant local/history rules or
   is compromised while evidence for this height can still be accepted**.
   This includes later compromise of retired keys if old-height evidence is
   still accepted. The complement must follow the modeled local rules for its
   whole relevant history; correct-key authentication and nonrollback remain
   correspondence obligations.
2. Classify a future-compromised key as excluded **from the beginning of the
   mathematical analysis**. Its earlier honest behavior is allowed as a special
   case of arbitrary outsider updates. The simulation does not grant the real
   adversary early access to that key: only the abstract completion grants all
   its votes early, which enlarges behavior for a safety argument.
3. The excluded set's **cumulative weight** must satisfy the quorum premise.
   Under `Network`, this is `3 * F_ever <= W` with strict quorums
   `2 * W < 3 * signedWeight`. A bound on only the keys controlled *at the same
   time* is not enough to discharge this theorem. No mobile-corruption or
   recovery-of-trust theorem is claimed.

This cumulative distinction is explicit in Lean, not only prose:
`everExcluded excluded n := exists t, excluded t n` and `cumulativeNetwork`
compute the faulty set as that union. `cumulative_correct_iff` proves that a
correct key is in the roster and excluded at **no** time.
`cumulative_execution_agreement` requires the weight bound on the union itself
and the open-world rules for the resulting never-excluded keys. The external
classification premise is not inferred from a contemporaneous fault bound,
a key-erasure claim, or a concrete corruption detector. Event indices classify
the whole evidence-acceptance window; they are not a protocol clock.

The theorem formally verifies the completion/simulation and conditional
certificate consequences. It does **not** formally extract a trace or its
whole-history correct set from Rust, cryptographic signatures, a running node,
or a concrete adaptive-corruption machine. Recipient-local authentication,
semantic record/value binding, durable authority, parser correctness and
mapping actual events to these steps remain separate proof obligations. The
existing durability wrappers address different abstractions; their composition
with this open-world wrapper is not asserted to be an end-to-end refinement.
Dynamic rosters **between heights** require the separate authorized-composition
argument; this module fixes one roster/quorum system for the height.

## Nonvacuity, including genuine outsider mutation

`overwriteOutsiders Q S U` takes an **arbitrary entire state template** `U` and
replaces every outsider field/history by it. `overwrite_frame`,
`overwrite_outside` and `arbitrary_outsider_step` prove that this is always an
open-world step, that all correct fields are preserved, and that outsider data
is exactly the supplied template, not a restricted sample.

`Tests.arbitrary_round_with_outsider_updates` has a weighted two-key roster:
trusted weight 3, outsider weight 1 (`W=4,F=1`). For **every natural round,
every value, and two arbitrary outsider templates A and B**, it constructs:

* a finite real-side execution with an actual trusted PV, actual trusted PC and
  actual decision certificate at that round;
* outsider data exactly A in that deciding state;
* a subsequent arbitrary outsider update yielding data exactly B;
* the trusted votes and actual decision certificate on both sides.

`Tests.equivocate_then_forget` is a closed Boolean specialization at **every
round**: the outsider has PCs for both `true` and `false` at that round, then
its **entire PC history becomes empty**, while the trusted `true` PC and actual
certificate remain. These are kernel-checked reachability/existence witnesses,
not liveness theorems, live keys, attacks, or concrete network schedules.

## Rechecking and retained evidence

**Observed PASS, 2026-11-29 15:20:46 UTC:** the fresh eight-module trust-zero
check completed successfully. `results/adversary-final-check.log` records the
exact command, pinned inputs, all module checks, 23 new proof axiom reports,
and `ADVERSARY_FRESH_EIGHT_MODULE_TRUST_ZERO_PASS`. Every new proof depends
only on `propext`, `Classical.choice` and `Quot.sound`; there is no `sorryAx`,
custom axiom or native oracle in the successful output. This was a functional
proof check, not a timing/memory performance measurement.

Development evidence is retained as `results/adversary-attempt-*.log`. Attempt
01 failed elaboration (constructor patterns, a reserved constructor name, and
branch-local proof arguments); it is **not** a pass. Later focused passes use
the same private imports initially rebuilt from the original pinned sources.
The final check rebuilds **all seven unchanged original modules and the new
module** in a fresh private directory; it never borrows author `.olean` files.

The supplied tool is Lean 4.19.0, core/Std only. Every functional Lean invocation
uses `-t0 -j2`, a 4 GiB OS virtual-memory limit, a 600-second command timeout and
shared `flock -s -w 120` on
`/home/sam/.cache/serenum_release/memory-perf.lock`. No `-M`, installation or
global configuration change is used. Final source/tool pins and exact command
output are retained separately under the `results/adversary-*` prefix; the
shared `SHA256SUMS` and original logs/pins are untouched.

Reproduction shape, from this worktree root (`build` must be new):

```sh
source="$PWD/tenderlink/formal"
lean="$source/results/unbounded-toolchain/lean-4.19.0-linux/bin/lean"
build="$source/results/adversary-private-recheck"
mkdir "$build"
cp "$source"/unbounded*.lean "$source/adversary_refinement.lean" "$build/"
export lean build LEAN_PATH="$build"
flock -s -w 120 /home/sam/.cache/serenum_release/memory-perf.lock \
  timeout 600 sh -ec '
    ulimit -v 4194304
    for name in unbounded unbounded_protocol unbounded_tests \
      unbounded_refinement unbounded_refinement_tests \
      unbounded_local_refinement unbounded_local_refinement_tests \
      adversary_refinement; do
      "$lean" -t0 -j2 --root="$build" -o "$build/$name.olean" "$build/$name.lean"
    done
  '
```

`#print axioms` audits every exported proof in the new module, including both
witnesses and the cumulative specialization. Lean's ordinary logical axioms
`propext`, `Classical.choice` and `Quot.sound` are permitted; no `sorryAx`, custom
axiom or native oracle may occur in a successful final check. Trust remains in
Lean/core/Std, the formalization and the explicitly stated correspondence and
classification premises, not in an assertion that the real adversary produced
all votes initially.
