# Independent tenderlink fixed-height safety kernel

`kernel.qnt` is a deliberately small specification, independent of the retained
row/slot implementation model. It checks the safety argument **above the
transport layer**, not STP, execution of Rust, or a simulation of live nodes.

## What is modeled

- One fixed height, one immutable roster of positive integer weights, two
  distinct nonnil content IDs (`1`, `2`), and a separate nil value (`0`).
- Strict Byzantine weight bound `3*w(Byzantine) < Total` and strict quorum
  `3*w(signers) > 2*Total`. Signers are sets, so duplicate signatures never add
  weight. `WeakQuorum` is a test-only parameter, false in every shipped instance;
  the safety claims below do not apply when it is true.
- Correct rounds increase arbitrarily, including jumps and abandonment of a
  round before completing its votes. Nothing assumes round-entry certificates,
  timers, fairness, or synchronized participation.
- A correct signer can produce at most one semantic prevote and one semantic
  precommit per round. A nil prevote is always allowed. A nonnil prevote obeys
  the unlocked/same-lock/justified-older-polka guard. A justification is a
  **produced same-ID prevote quorum** at `lockRound <= vr < currentRound`.
  A current-round polka (including form-B evidence) is not an older
  justification.
- A correct nonnil precommit requires an actually produced same-round,
  same-ID polka and atomically establishes that lock. Nil precommits never
  unlock. Precommitting does not require the signer's own prevote to match
  that polka: no such extra restriction is silently imposed.
- `pv` and `pc` are authenticated ghost histories of produced semantic votes,
  not a bounded implementation journal. All Byzantine votes for every bounded
  round and value are present initially, allowing arbitrary Byzantine
  equivocation. This is a safety overapproximation: preproducing Byzantine
  evidence cannot manufacture a correct signature or suppress an execution.
- Any actually produced certificate may be used immediately. No per-recipient
  delivery state is modeled. Global evidence is a permissive overapproximation
  of delivery; it does not assume that a certificate with unproduced correct
  signatures can arrive. A nonnil decision certificate is **any-round** quorum
  of precommits, independently of current participant rounds or receipt order.
  The `agreement` assertion compares all such certificates, a stronger claim
  than checking only decisions that an observer happened to receive.
- Crash/restart is abstracted as stuttering, conditional on durable monotone
  round, lock, and semantic signing-once state. Re-signing may change signature
  bytes, but must preserve the chosen semantic vote content; byte-deterministic
  signatures are neither required nor modeled. This model does not establish
  that storage implements that condition.

The source boundary is the weighted fixed-height proof in
`designs/D28-weightedpacketjump/proof.md` (lines 1–117) from the supplied
`tendermint_reduced_proof` checkout, particularly WA1–WA5, L3, and L3w;
`tenderlink/src/engine/core.rs:580–744` supplies the decision, prevote, nonnil-PC,
and nil-PC guards. `Config::quorum` supplies the strict weighted threshold.

All nondeterministically available IDs are treated as valid. Agreement does
not require external validity, so this adds behavior rather than hiding a
conflict. No application-validity theorem is claimed.

## Assertions and proof boundary

`typed` checks bounded domains, authentication, persistent semantic signing
once, monotone historical voting rounds, the prevote-before-PC phase, and
nonnil-PC polka provenance. `uniquePolkas` states same-round nonnil polka
uniqueness; `agreement` states any-round decision-certificate agreement;
`lockBarrier` states that a decision certificate for `(r,v)` excludes any
conflicting nonnil polka at a round `s >= r`.

**None of uniqueness, agreement, or the lock barrier is an action guard or an
assumption.** They are checked assertions. `localInductive` combines `typed`
and `uniquePolkas`: Apalache checked both its initial condition and its
one-transition preservation, not just executions of length one. This is an
inductive proof for the instantiated finite roster/value/round domains, not a
parameterized theorem for arbitrary rosters or rounds.

`latestLock` records that the current lock is the latest nonnil PC in that
signer's history. `escapeHistory` records that a later conflicting PV after
an earlier nonnil PC requires an intervening conflicting polka (either its
older justification or the provenance of a changed lock). `fullInductive`
adds those strengthening assertions to `safety`. **Apalache proved base and
preservation for both two-round instances and three-round `justifiedKernel`**,
including agreement and the lock barrier; the latter also passed implication
of `agreement`. These finite-domain inductions are not unbounded-round SMT proofs.

The general mathematical argument is separate from finite checking:

1. Two strict quorums intersect in weight greater than `Total/3`, hence share a
   correct signer under the strict fault bound. Signing once derives
   same-round polka uniqueness; it is not an axiom.
2. A precommit quorum for `(r,v)` has correct signer cohort `L` of weight
   greater than `Total/3`. Each member locked `v` in `r`, with a `v` polka.
3. Suppose a conflicting polka exists at some later round and choose its
   **least certificate round** `s`. Its quorum intersects `L`. That correct
   intersecting signer cannot prevote the other ID while still locked on `v`
   unless there is a conflicting polka at `r <= t < s`. A changed lock also
   requires such a polka. At `t=r` uniqueness contradicts the `v` polka; at
   `r<t<s` minimality is contradicted. Nil does not erase the lock.
4. A second decision quorum at the same round conflicts with signing once;
   at a greater round it requires a conflicting polka, contradicting step 3.
   Compare certificate rounds, not the order certificates are delivered.

This mathematical reasoning explains extension to arbitrary finite rosters
and unbounded increasing rounds, conditional on the stated interfaces. It is
not a claim that finite TLC exploration proves those unbounded parameters,
or that this kernel mechanically refines every Rust/storage/transport step.

## Observed checks

Tool: installed Quint **0.35.0**, Apalache **0.62.4**, TLC supplied by that
installation. `package.json` and `package-lock.json` pin the Quint installation.

| Check | Domain | Observed result |
|---|---|---|
| TLC `safety`, `kernel` | weights `[3,3,1,1]`, Byzantine `{2,3}`, rounds `{0,1}`, IDs `{1,2}` + nil | Complete graph: **4,132 distinct**, **14,529 generated**, depth **11**, queue **0**; no violation |
| TLC `safety`, `uniformKernel` | weights `[1,1,1,1]`, Byzantine `{3}`, rounds `{0,1}`, IDs `{1,2}` + nil | Complete graph: **439,704 distinct**, **2,059,657 generated**, depth **16**, queue **0**; no violation |
| Apalache `--inductive-invariant localInductive`, `kernel` | same weighted two-round domain | Initial condition and step preservation pass (26.8 seconds) |
| Apalache `--inductive-invariant fullInductive`, `kernel` | same weighted two-round domain | **Full safety induction passes**, base + step (72.5 seconds) |
| Apalache `--inductive-invariant fullInductive`, `uniformKernel` | same equal-weight two-round domain | **Full safety induction passes**, base + step (96.0 seconds), isolated server port 8892 |
| Apalache `--inductive-invariant fullInductive --invariant agreement`, `justifiedKernel` | weights `[1,1,1,1]`, Byzantine `{3}`, **three** rounds `{0,1,2}` | **Full safety induction passes**, base + preservation + implication (86.9 seconds), isolated server port 8893; no complete three-round TLC graph claimed |
| TLC `fullInductive`, `kernel` | same weighted two-round domain | Complete graph again: **4,132 distinct**, **14,529 generated**, depth **11**, queue **0**; no violation |
| Seeded simulation `safety`, `uniformKernel` | same equal-weight two-round domain | 2,000 traces, 40 transitions each; no violation; **sampling, not exhaustive** |
| Deterministic positive tests, `kernel` | weighted two-round domain | 5 tests pass: either ID can decide; a later-round decision can occur; nil PC retains an earlier lock; an unjustified conflicting PV is rejected |
| Deterministic positive tests, `justifiedKernel` | equal-weight, **three** rounds `{0,1,2}` | 2 tests pass: node 0 locks ID 1 at round 0, other correct signers produce ID 2's round-1 polka; this polka permits its conflicting PV at round 2, but does **not** permit it at round 1 |
| Toy broken-lock test, `brokenLockKernel` | weighted two-round domain, only PV lock guard disabled | Test constructs two conflicting certificates and asserts `not(agreement)`; passes |
| TLC negative control, `brokenLockKernel`, `safety` | same toy broken-lock domain | Expected **failure**, counterexample found at search depth 9; not a production-implementation attack reproduction |

TLC uses fingerprint-based explicit-state exploration, not a proof-assistant
kernel. Its reported optimistic collision estimates were `2.3E-12` for the
weighted graph and `3.9E-8` for the uniform graph. There are no symmetry
constraints, fairness assumptions, state constraints, or depth cutoffs in
these exhaustive runs. A stutter transition prevents deadlock at bounded
terminal rounds; the finite round set still limits the theorem.

## Reproduction

From repository root, point `Q` at the installed executable (or an equivalent
Quint 0.35.0 installation). On the test host, the default Java 17 cannot load
the current Apalache classes; use the installed Java 25 per command. Do not
change the machine's default JVM. The host's `/tmp` was full, hence `TMPDIR`.

```sh
Q=/home/sam/dev/crosslink_monolith/tenderlink/formal/node_modules/.bin/quint
export JAVA_HOME=/usr/lib/jvm/java-25-openjdk
export PATH="$JAVA_HOME/bin:$PATH"
export TMPDIR=/var/tmp

"$Q" typecheck tenderlink/formal/kernel.qnt
"$Q" test tenderlink/formal/kernel.qnt --main kernel
"$Q" test tenderlink/formal/kernel.qnt --main justifiedKernel
"$Q" test tenderlink/formal/kernel.qnt --main brokenLockKernel

# Real induction obligations: base and step, not depth-1 reachability.
"$Q" verify tenderlink/formal/kernel.qnt --main kernel \
  --inductive-invariant localInductive --max-steps 1
"$Q" verify tenderlink/formal/kernel.qnt --main kernel \
  --inductive-invariant fullInductive --max-steps 1
"$Q" verify tenderlink/formal/kernel.qnt --main uniformKernel \
  --inductive-invariant fullInductive --max-steps 1 \
  --server-endpoint localhost:8892
"$Q" verify tenderlink/formal/kernel.qnt --main justifiedKernel \
  --inductive-invariant fullInductive --invariant agreement \
  --server-endpoint localhost:8893

# Exhaustive finite reachability; max-steps is not a TLC cutoff.
for MAIN in kernel uniformKernel; do
  printf '%s\n' '{"workers":2,"maxHeap":"-Xmx2G","stackSize":"-Xss16m"}' |
    "$Q" verify tenderlink/formal/kernel.qnt --main "$MAIN" \
      --backend tlc --invariant safety --tlc-config /dev/stdin
done

"$Q" run tenderlink/formal/kernel.qnt --main uniformKernel \
  --invariant safety --max-samples 2000 --max-steps 40 --seed 9281

# Expected nonzero exit: checker sensitivity to a toy weakened rule.
printf '%s\n' '{"workers":2,"maxHeap":"-Xmx2G","stackSize":"-Xss16m"}' |
  "$Q" verify tenderlink/formal/kernel.qnt --main brokenLockKernel \
    --backend tlc --invariant safety --tlc-config /dev/stdin
```

The first induction attempt used subset predicates without explicit variable
membership domains; Apalache rejected that encoding before checking the
step. Explicit `in(powerset(...))`/`in(setOfMaps(...))` domains fixed it. A
subsequent attempt lost its Java-17 server connection; the explicit Java-25
environment above recovered the tool. Neither failed attempt is counted as a
verification pass.
