# Unbounded weighted-quorum arithmetic

`weighted_arithmetic.qnt` proves six arithmetic statements with Quint 0.35.0
and Apalache 0.62.4. Unlike `quorums.qnt`, this is **not a finite enumeration
of four validators or small weights**: all eight input masses are chosen from
Quint's infinite `Nat` set. The SMT initial-state obligation ranges over every
nonnegative integer assignment. The deliberately false large-domain control
produced a value of `10^30`, independently checking that this run was not silently
restricted to machine integers or the earlier `1..3` weights.

## Encoding and premises

Partition a roster by membership in signer sets A and B and in the faulty set.
`h00,h10,h01,h11` are the four honest masses; `b00,b10,b01,b11` are the four
faulty masses. For example, `h11` is honest weight in A intersect B. The masses
are nonnegative and disjoint by this mathematical interpretation. No quorum
intersection or agreement condition appears in the initializer.

Let W be their total, F the faulty total, and Q(X) mean `3*weight(X) > 2*W`.
A witness set has `3*weight(X) > W`. The actual Config constructor requires
positive member weights, unique keys, and a positive total; zero **partition
cells** are nevertheless essential and permitted here. The arithmetic proof
also handles the all-zero assignment, without claiming quorum availability
there. A positive honest intersection mass implies at least one honest key.

The translation from an arbitrary roster into its eight aggregate masses is
mathematical set partitioning, not a verification of Rust's weight accumulator.
The separate Lean weighted theorem proves its own finite-sum intersection
lemma; machine-width/source-slice checks are a different implementation layer.

## Checked statements

| Claim | Premise | Conclusion |
|---|---|---|
| WA1 | `3F <= W`, Q(A), Q(B) | A and B have positive honest intersection |
| WA2 | `3F <= W`, Q(A) | Honest weight inside A is a witness (`>W/3`) |
| WA3 | `3F <= W`, A is a witness | A has positive honest weight |
| WA4 | **`3F < W`** | All honest weight together is a strict quorum |
| WA5 | Q(A), B is a witness | A and B intersect; no fault-bound premise needed |
| Integral intersection | `F < 2*(floor(2W/3)+1)-W`, Q(A), Q(B) | Positive honest intersection |

The sixth premise is a sharp sufficient scalar bound when arbitrary integral
subset masses are allowed: every quorum has at least `floor(2W/3)+1` weight.
A particular roster's attainable subset sums can yield stronger intersection
properties still. The minimal structural premise for the lock argument is
**honest intersection of the relevant quorums**, not an axiom about the number
of validator seats.

### Safety is not availability

At exactly one-third faulty weight, strict `>2/3` quorums still intersect in
honest weight, but honest validators alone need not reach quorum. The usual
strict `<1/3` operating bound guarantees both the intersection facts and honest
quorum availability; it is stronger than agreement alone needs.

Integer granularity makes the distinction particularly clear at W=5, F=2:
quorums require weight 4, so any two intersect in weight at least 3, which cannot
all be faulty. The correct weight is only 3, however: faulty withholding can
prevent every decision. **This is not a recommendation to raise the protocol's
operating fault limit, and no liveness or deployment guarantee is claimed.**

## Observed results and controls

* `arithmeticSafety`: **PASS**, six initial-state SMT obligations; 5.894 seconds
  reported by Quint, exit 0. This is a universal arithmetic check, not a
  transition-system theorem about consensus executions.
* Three deterministic tests: **PASS**. They exercise the exact-one-third
  boundary, the W=5 integral-granularity example, and an abstract missing-fault-
  bound example.
* `withoutFaultControl`: **expected counterexample**. With no fault bound,
  all mass can be faulty, so two quorums need not have an honest intersection.
* `strictAvailabilityControl`: **expected counterexample**, positive W=3,
  F=1, honest mass 2. Non-strict fault safety does not imply strict honest quorum
  availability.
* `unboundedDomainControl`: **expected counterexample**, an input mass of
  `1000000000000000000000000000000` (10^30). This tests the model's domain, not
  the Rust machine arithmetic.

All three expected failures explicitly reported `error: found a counterexample`
and exit 1; they were not compiler failures or timeouts. Raw outputs are
`results/weighted-arithmetic-*.log`. The controls are abstract mathematical
examples, not application attack reproductions.

## Reproduction

From `tenderlink/formal`, after `npm ci`:

```sh
export JAVA_HOME=/usr/lib/jvm/java-25-openjdk
export PATH="$JAVA_HOME/bin:$PATH" TMPDIR=/var/tmp
./node_modules/.bin/quint typecheck weighted_arithmetic.qnt
./node_modules/.bin/quint test weighted_arithmetic.qnt --max-samples 1 --seed 1
./node_modules/.bin/quint verify weighted_arithmetic.qnt \
  --invariant arithmeticSafety --max-steps 0 --server-endpoint localhost:8918
# Each of the following MUST fail with a counterexample, not an infrastructure error:
for INV in withoutFaultControl strictAvailabilityControl unboundedDomainControl; do
  ./node_modules/.bin/quint verify weighted_arithmetic.qnt \
    --invariant "$INV" --max-steps 0 --server-endpoint localhost:8918
done
```

Run checker requests serially on their endpoint. The recorded investigation
wrapped each checker group in the shared host admission lock and a 180-second
external timeout, with at most two Java processors. No delivery, STP, signature,
application-validity, storage, or Rust-refinement claim follows from these
arithmetic checks alone.
