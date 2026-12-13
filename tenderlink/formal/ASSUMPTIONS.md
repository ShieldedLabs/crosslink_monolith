# Safety assumptions, implementation duties, and what remains unproved

**There is no unconditional total-safety certificate for this Rust node.** The
formal results prove explicitly defined abstractions. Selected unchanged Rust
slices are checked separately. The two baseline host findings in
[HOST_AUDIT.md](HOST_AUDIT.md) are addressed by the host safeguards documented in
[README.md](README.md#host-remediation--issue-428), with explicit residual operator
requirements below. Neither finding was a reproduced consensus fork, and the
fixes do not establish whole-node Rust correspondence.

This document separates **external requirements**, **properties the algorithm
must establish**, and **trust in the verification tools**. Calling every missing
implementation proof an “axiom” would hide the most important work.

## 1. Which safety claim?

| Claim | Meaning | What is not implied |
|---|---|---|
| Certificate agreement | In one execution and one authorized height/context, two nonnil precommit-quorum certificates name the same value. | That the value is a valid ledger block; that a certificate is ever formed. |
| Chain/prefix agreement | Authenticated adoption from a common initial prefix yields the same certified value and successor context at every height. | Correctness of the host's state reconstruction or an untrusted starting checkpoint. |
| External validity | A decided canonical body satisfies application rules and extends the authorized parent. | Agreement by itself does not prove this. |
| Crash-safe signing | Retained authority cannot authorize two different contents for the same effective key/height/round/kind; locks survive required cuts. | Checksums alone do not prevent rollback or loss of the whole signing database. |
| Retention/callback safety | Retained references keep their contents; an accepted callback names its original acquisition rather than a recycled one. | A process-wide memory/RSS bound, allocator correctness, or physical storage correctness. |

All histories compared in an agreement theorem belong to **one common global
execution**. Two different possible executions may legitimately decide different
values. The proof does not assert that consensus has a predetermined outcome.

## 2. Small structural assumptions for agreement

### A. Honest quorum intersection in the agreed interpretation

Every two relevant quorum signer sets have a common key whose entire relevant
signing history obeys the correct rules. Weights count **stake, not node count**.
For positive integer total `W`, the implementation's strict quorum is

```
3 * signerWeight > 2 * W
Qmin = floor(2 * W / 3) + 1
```

The checked general sufficient bound is `W + F < 2 * Qmin`, where `F` is faulty
weight. The familiar `3 * F < W` is sufficient. With this **strict** quorum,
`3 * F <= W` also suffices for agreement, although it does not ensure that honest
nodes alone can form a quorum. Integer rounding can provide additional overlap.
These are sufficient numerical conditions, not a claim that one inequality is
necessary for every particular roster's attainable subset weights. The structural
intersection condition is what the agreement proof actually uses. The abstract
quorum interface also requires upward closure: adding signers cannot invalidate
a quorum. The weighted construction proves this from nonnegative finite sums;
it is not a separate network axiom. Correct membership and distinct-key counting
in actual certificate verification remain implementation duties.

For historical certificates, the bound concerns the **cumulative compromised or
rule-violating keys for that height over the lifetime in which its evidence is
accepted**, not just keys compromised simultaneously. Later compromise of retired
keys is not ruled out by a contemporaneous one-third bound. Appropriate key
retirement/forward security or trusted checkpoints are additional ways to limit
that historical trust problem; they are not implemented or proved here.
[ADVERSARY_MODEL.md](ADVERSARY_MODEL.md) proves that arbitrary outsider updates
and evidence deletion refine into the all-votes kernel completion, including an
explicit union-over-time fault classification. Applying that classification to
real keys and enforcing its cumulative weight bound remain external duties; the
proof does not turn a contemporaneous fault bound into a lifetime bound.

This is a mathematical weakening of the agreement premise, **not a recommendation
to relax the implementation's operational fault contract**. Availability of an
honest quorum still uses the strict fault bound, and liveness needs more besides.
See [UNBOUNDED.md](UNBOUNDED.md) and
[WEIGHTED_ARITHMETIC.md](WEIGHTED_ARITHMETIC.md).

### B. One authenticated interpretation of each height

Keys, weights, semantic height, signing namespace, certificate-acceptance rules,
parent state, and value meaning must have one authorized interpretation. Agreement
on a namespace or key list without agreement on weights is insufficient.
Chain-compatible PV/PC signatures do **not** bind the entire D28 configuration hash.
The strict-quorum D28 theorem does not certify the host's separate legacy/genesis
certificate-admission rules; those historical/upgrade boundaries need their own
authorized-prefix argument.

For a chain this need not be an independent unexplained axiom at every height:
the Lean composition theorem derives context uniqueness from a **common trusted
initial prefix**, genuine predecessor certificates, and a common deterministic
successor-state/configuration rule. The host must actually implement that rule
using the certified data. Different cache availability or local timing must not
change its answer. Adjacent validator rosters need not overlap.

Parent-bound validity and configuration reconstruction remain host obligations.
For active BFT adoption, unavailable snapshot or aggregate state must cause waiting
or refusal before publishing a successor context. It must never be interpreted as
zero stake. The protocol's previous-roster carry-forward applies only to positively
established empty stake state, not a failed lookup. A readable but incorrect stored
aggregate still violates the deterministic reconstruction contract; distinguishing
missing from empty does not prove the staking calculation or database contents.
The stale-read/live-stake mismatch in the baseline `HOST_AUDIT.md` is a failure to
establish this precondition, not a failure of quorum intersection arithmetic.
See [COMPOSITION.md](COMPOSITION.md).

### C. Authentic evidence and stable semantic identity

An accepted signature attributed to a correct key must really have been produced
by that key for the relevant namespace/height/kind/round/value. Distinct canonical
bodies must not share the accepted content identity. Encoding, parsing and hash
binding must preserve these meanings; nil cannot alias an admitted nonnil value.

This assumes the appropriate cryptographic unforgeability and collision-resistance
properties, not reliable transport. It does not assume deterministic signature
bytes: different valid encodings of the same semantic signature are permitted.
Authentication of every admitted row/certificate and exact body/reference binding
are implementation duties, not consequences of declaring symbolic signatures.
Cryptographic guarantees are idealized here; the proof does not make actual hash
collisions or signature forgery mathematically impossible.

Keys counted as correct must be suitable for the **actual verification semantics**;
merely decoding a public key is not a proof of unforgeability. Any stake whose
accepted signatures are adversary-producible must count toward the faulty weight,
even if its nominal owner is honest. The source audit found a relevant lifecycle
qualification: the upgrade-gated finalizer-address check rejects newly admitted
small-order keys, but aggregate/roster construction does not itself remove all
legacy unsuitable-key stake. Whether such stake exists in an actual authorized
roster was not inspected. This is a conditional admission/trust requirement, not
a demonstrated fork or a claim that the present roster violates the fault bound.

## 3. Additional requirements for crash-safe implementation

### D. Persistent, atomic, nonrollbackable authority

A successful full barrier must durably commit the complete authority image and
its referenced content/evidence. Recovery must not lose an already acknowledged
signing choice or restore a mixture of images. An interrupted or failed replacement
may recover the complete old or complete new image, but that does not permit
rollback of an earlier acknowledged barrier. A load failure or missing fragment
must not be treated as a genuinely fresh signer. Permanent refusal to load/sign is
allowed: safety requires no storage availability. The contract constrains images
that recovery **accepts** and authority exposed after successful barriers; an
unreadable store may halt safely. Complete-image replacement is this implementation's
chosen sufficient storage interface, not a claim that every safe storage design
must use this exact representation.

This is a **node-local** storage contract, not a globally atomic transaction across
validators. Buffered `commit(d)` only stages descriptor bytes; the successful
checkpoint/flush is the relevant durable boundary. A durable precommit intent and
lock can exist before signature bytes are produced. The abstraction therefore
separates committed semantic authorization, actual signatures and publication.

Unkeyed checksums and a generation counter stored inside the same image cannot
detect restoring an older, otherwise valid whole image. Filesystem/device sync
semantics, malicious storage modification, backups and operator restore policy are
not proved by the models. Ephemeral active signing and recovery that discards the
signing store while retaining its key violate this requirement. The host now
suppresses BFT launch with ephemeral storage and warns against destructive signer
recovery. It does not detect every rollback or loss of an entire persistent store.

**Operational axiom for a correct signer:** throughout the lifetime of an accepted
signing scope, its physical key is used only through the latest acknowledged
signing authority. Restart, resync, database repair, backup restoration, migration,
and switching binaries must not reset that authority or roll it back. An old
backup and a synced chain do not reconstruct unpublished signing choices. If the
latest authority is lost or cannot be established, the key must not resume signing
in an overlapping scope. Recover the complete latest authority, or use a
protocol-authorized replacement identity or a provably disjoint signing domain;
simply changing the database path, port, or process is not a new domain.

A node that violates this contract, accidentally or deliberately, is outside the
correct-signer set for the affected history; its weight must be included in the
fault budget. This is an explicit limit of the guarantee, **not** a claim that
storage loss cannot occur or that operator instructions mechanically prevent it.

### E. One effective authority for a physical signing key and scope

All uses of a key in an overlapping vote scope must share the same nonrollbackable
authority or be provably disjoint. Rust ownership of one `Engine`, a non-Clone store,
and RocksDB's directory lock do not fence a second independent database, raw signer,
legacy engine, or deployment using the same physical key. Ordinary startup was not
found to launch duplicate engines, but global key/scope exclusivity remains an
operational requirement. The chain namespace alone is not network/genesis isolation.

“Correct key” cannot mean merely “not intentionally malicious”: accidental
signing-history loss or conflicting independent key owners also invalidate its
correct-history premise. Do not count the weight of such a key as safely honest
without establishing the authority contract.

### Duties that must NOT be hidden in D/E

The code still has to enforce write-before-sign, immutable current choices,
monotone retirement, lock provenance, publication fencing, and fail-stop behavior
after uncertain storage errors. These are not assumed as safety outcomes in the
operational durability models. Their abstractions prove them; the concrete Rust,
backend and host correspondence is not fully machine checked.

[durability2-audit.md](durability2-audit.md) maps the relevant ordering and error
paths. [DURABILITY.md](DURABILITY.md) gives exact verified domains and results.

## 4. External validity is an extra claim

A correct `Valid` verdict must concern the **exact retained canonical body** and
mean that it satisfies the application rules against the agreed parent/configuration.
Its validity must remain sound while that verdict is reused. Soundness is enough
for safety; eventual completion of validation is a progress condition. An `Invalid`
verdict need not mean objective invalidity: false negatives are allowed, and
since #521 an `Invalid` ("no") is not final and is asked again on later ticks,
so a temporary "not known yet" is an `Invalid`. There is no `Indeterminate`. Nonnil PC and decision authorization still require
an appropriately bound `Valid` judgment; neither other status is a substitute.
The older finite `d28.qnt` and `retention.qnt` oracles imposed the stronger
restriction that `Invalid` also be correct; their historical results retain that
scope rather than silently becoming false-negative coverage. The additive
[PERMISSIVE_VALIDITY.md](PERMISSIVE_VALIDITY.md) wrapper exercises false negatives
and additional same-ID resolution without changing the original voting/locking
actions. The additive [retained-body extension](RETENTION_PERMISSIVE.md) relaxes
the original retention oracle too, preserving all other actions and adding
local Lean erasure lemmas. These tests, simulations and local lemmas are not a
complete transition simulation, combined induction or whole-Rust refinement proof.

The separate [VALIDITY.md](VALIDITY.md) Lean wrapper derives judgment provenance
from a valid-only nonnil-PC rule and embeds in the original agreement kernel.
Its general validity-only lemma needs **one sound, judgment-enforcing participant
in each accepted certificate**, not pairwise honest quorum intersection. The
witness can differ between certificates; other validators need not agree on
verdicts or complete validation. This is a sufficient contract, not a claim of
logical necessity for every possible application-validation mechanism.

The weighted agreement premises imply that a quorum contains a correct participant;
sound judgments by correct participants therefore suffice for the instantiated
validity theorem. The concrete PC `Status::Valid` branch is source-extracted and
Kani checked, but host ledger/PoW judgment soundness and the whole callback/body
mapping remain implementation obligations. For a fixed parent the source audit
found no demonstrated unsound retained `Valid` latch merely because a local PoW
branch later became unavailable.

## 5. Concrete refinement obligations still open

The strongest current theorem is not a proof about every compiled Rust execution.
In particular:

- Construct a single compatible global authorization history from real node-local
  checkpoints. `Local.Transition.barrier` currently takes a finite legal kernel
  continuation as an interface premise; it does not derive it from Rust.
- Establish admission/provenance, phase, older-polka justification, retained evidence,
  callback lifetime and retirement invariants across **all** public calls, recovery
  cuts and error paths. Ghost history remembers discarded evidence; current rows
  alone cannot replace it.
- Prove the supplied backend and runtime implement the atomic/fail-stop/publication
  contracts, rather than relying only on source inspection and simulated disks.
- Establish host-authorized context reconstruction and sound external validation.
  The follow-up host guards address the two ranked findings, but their local tests
  and source review are not a proof of every host execution or staking replay.
- Cover all machine counters, arithmetic, encodings and container invariants.
  Kani checks production-width selected slices, but some harnesses use four members
  and explicit provenance shims. Arbitrary-roster whole-engine refinement is open.
- Relate logical bounded pools to every actual allocation and the process-wide memory
  policy. Four-region/three-reference lemmas are not a whole-node memory proof.

The complete invariant-preservation obligations for the original detailed model
and the combined retained-state model remain **unproved**, even at their selected
finite bounds. The additional checks prove the detailed model's four voting
actions preserve its full candidate/correspondence/decision postcondition, and
prove the retained-state candidate implies original safety and preserves its
callback monitor through every action. These are meaningful partial obligations:
neither establishes closure of the complete candidate under every modeled step.
Their exact bounds, two-sided-oracle qualifications, complete-domain construction
arguments and unchanged-action boundaries are in the
[detailed follow-up](detail_refinement_followup.md) and
[retention follow-up](RETENTION_FOLLOWUP.md). Historical obligations and results
remain in [DETAIL_REFINEMENT.md](DETAIL_REFINEMENT.md) and
[RETENTION_COMBINED.md](RETENTION_COMBINED.md).

The other detailed boundaries are in [CORRESPONDENCE.md](CORRESPONDENCE.md),
[PROOF_REVIEW.md](PROOF_REVIEW.md), [RETENTION.md](RETENTION.md),
[EVIDENCE_AUDIT.md](EVIDENCE_AUDIT.md), [RX_TIMEOUT.md](RX_TIMEOUT.md), and
[MACHINE_ARITHMETIC.md](MACHINE_ARITHMETIC.md). Exhaustion must stop safely rather
than wrap; arbitrary mathematical rounds are not a claim of infinite machine capacity.

## 6. What safety does NOT assume

No reliable STP, eventual delivery, FIFO order, common network view, fairness,
clock synchronization, honest proposer, deterministic signature bytes, or
adjacent-roster overlap is needed for the stated agreement theorem. Messages may
be lost forever, delayed, duplicated, replayed, reordered, or selectively delivered.
No proof about STP is attempted. Authentication still rejects altered/forged evidence
under its separate premise.

There is no liveness theorem. “Messages probably arrive” does not itself guarantee
that the useful messages, scheduling, validation and honest quorum activity required
for progress eventually occur. A safe execution is permitted to stop deciding.
Nonvacuity witnesses separately show that the models also admit actual decisions.

## 7. Verification trust is separate from protocol premises

- **Lean:** trust the checked definitions/statements, Lean's kernel and standard
  logical foundations, toolchain execution and hardware. Audited axiom closures
  contain only `propext`, `Classical.choice`, `Quot.sound`, or subsets—not an
  unproved protocol-specific safety axiom, `sorry`, or trusted SMT oracle.
- **Quint/Apalache/TLC:** trust the handwritten abstraction, translation, evaluator,
  solver/model checker and runtime. Finite induction, complete finite state graphs,
  deterministic tests and random traces are different evidence classes. TLC's
  fingerprint collision qualification remains in its retained output.
- **Kani/CBMC:** trust source extraction/glue, Rust translation, solver/toolchain,
  and the explicit interface/structural premises of each harness. Full-width
  bitvectors remove small-integer sampling, not the whole-engine refinement gap.
- **Source audit:** manually reviewed control flow and citations are evidence,
  not mechanically checked reachability or proof of a deployed occurrence.

Reproduction commands, source hashes, successful logs, and failed/unfinished attempts
are retained. A hash ties a result to bytes; it does not prove those bytes correct.
