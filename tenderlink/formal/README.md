# D28 safety verification above transport

This directory checks the bounded Tenderlink D28 implementation introduced on
`bounded_tenderlink`, against source baseline
`e1ccfcd53` (before these formal-only additions). It does **not** model or prove
STP. No production consensus or transport code is changed here.

**The claim is conditional safety of explicit abstractions, not “total safety”
of the Rust node.** Exhaustive finite-state checks and induction are different
from random simulation, and none is a machine-checked Rust refinement proof.
The kernel has full safety induction for two- and three-round instances, plus
complete two-round state graphs; see [KERNEL.md](KERNEL.md) for exact domains/results.
The durability model has exhaustive results for its smaller domain only; see
[DURABILITY.md](DURABILITY.md). The commands below reproduce the checks rather
than asking a reader to trust a prose verdict.

## Observed results — 2026-11-29

| Check | Result and exact scope |
|---|---|
| Full safety induction | **PASS** for `kernel` (weights `[3,3,1,1]`, two faulty weight-1 keys, two rounds), `uniformKernel` (four equal weights, one faulty key, two rounds), and `justifiedKernel` (equal weights, **three rounds**). Two nonnil IDs plus nil. Base and preservation hold; the three-round run also explicitly checks implication of agreement. |
| Complete agreement-kernel state graphs | **PASS**, 4,132 weighted states and 439,704 equal-weight states; rounds `{0,1}`, two nonnil IDs plus nil. Both queues emptied. |
| Complete durable-authority state graph | **PASS**, 3,622,266 states; one signer, two heights, two rounds, two vote kinds, **nil plus one nonnil value**. Queue emptied. |
| Weighted arithmetic | **PASS**, WA1–WA5 for all four-member weights in `1..3`, faulty subsets, and signer-set pairs under the strict fault premise. SMT initial-state checking, not sampling. |
| Typechecking and deterministic tests | **PASS**, six model/test files and **42 tests**, including intentional toy-rule failures, reachable decisions, Byzantine-proposer views and disabled-frame regression. |
| Detailed retained-evidence sampling | **PASS**, **6,000 traces**, each up to 150 transitions, using `fullStep`: `equal4` 1,000 (seed 2801), `weighted4` 1,000 (2802), `boundary4` 3,000 (2803), `heavy4` 500 (2804), `alone` 500 (2805). All five configurations rerun after the sampler guard fix. This is sampling, not exhaustive verification. |
| Rust default-feature regression suite | **PASS**, 389 tests; 8 existing ignored tests remain ignored, and the pre-existing nonterminating `tests::single_rt` demo is explicitly excluded. No production source or test modifications. |

Raw output is retained in [`results/`](results/): induction obligations, graph
counters, and test names. `sha256sum -c results/SHA256SUMS` checks model/source pins.
The tools used were Quint **0.35.0**, Apalache **0.62.4** (including TLC), Rust
evaluator **0.8.0**, Node **25.8.1**, and OpenJDK **25.0.2**. TLC uses state
fingerprints; its reported collision estimates are in the logs. Tool correctness
and the handwritten abstraction remain part of the trusted verification boundary.

## The network assumption: no delivery guarantee

For safety, a message may be lost forever, delayed arbitrarily, duplicated,
reordered, replayed, or selectively delivered. A faulty participant may send
conflicting messages to different peers. There is no FIFO, common-view,
reliable-broadcast, eventual-delivery, fairness, clock-rate, or STP-ACK axiom.
Not receiving evidence can prevent a decision; it cannot license a vote.

Authentication is **not** supplied by an assertion that STP is reliable. At the
consensus boundary, a correct identity's signed record must actually have been
produced by that identity. Byzantine identities may produce arbitrary records.
The models' append-only `signed`, `pv`, `pc`, and `headers` sets are *ghost
history*: a hostile environment may retain and replay old signatures. They are
not extra storage granted to the bounded implementation.

Progress is a separate question. “Messages will probably arrive” is not a
sufficient deterministic termination assumption: useful proposal messages can
keep disappearing while unrelated messages arrive. No liveness theorem or
probabilistic delivery claim is made by these checks.

## Other essential assumptions

1. **One authorized configuration per height.** Participants agree on actual
   public keys, their positive integer weights, height, and signing namespace.
   Byzantine weight is strictly less than one third of that total, not fewer
   than one third of the participant count. The abstraction uses fixed faults;
   it does not model adaptive key corruption or retired-key compromise.
2. **Authentication and collision resistance.** Correct signatures cannot be
   forged; a symbolic value ID cannot name two different bodies. Cryptographic
   implementations, raw packet parsers, and signature validation are not proved
   by declaring symbolic records. Selected Rust tests check that boundary.
3. **Sound application validity.** A `Valid` verdict implies a valid value for
   the agreed parent/application state. The detailed model has unknown, valid,
   and invalid bodies. Its fixed validity predicate is an abstraction of the
   host callback, not a proof of ledger validation.
4. **Durable authority.** Recovery restores the last atomically committed whole
   authority, not an earlier signed state or a mixture of configurations. Locks
   and semantic signing choices cannot be rolled back. Signature *bytes* may
   differ when re-signing the same semantic content.
5. **No integer wraparound.** Round exhaustion stops progress. Rust checks
   `3*total` on configuration construction and uses checked round/time arithmetic;
   Quint integers themselves do not establish machine-integer safety.

These premises are weaker than reliable transport but stronger than “we can
send messages.” Removing them changes the theorem, not just the test setup.

## Models and what they establish

| File | Scope | Deliberate boundary |
|---|---|---|
| `kernel.qnt` | Strict weighted quorums, actual signature provenance, signing once, arbitrary increasing rounds, nil, locking, older-polka justification, any-round decision-certificate agreement | Evidence can be used immediately once signed; no storage, proposers, or transport mechanics. This permissive abstraction includes more voting schedules than D28. |
| `d28.qnt` | One current PV/PC column per signer, protected own columns, per-frame supported replacement, greatest-cut jump before merge, no future-vote accumulation, proposal slot/exact header identity, form A versus B, late VC, pending/old-round DEC, validity and completed-transition recovery | VC is value/round metadata, not a physical proposal/region allocator; timers may expire nondeterministically; raw verified groups are flattened at the admission boundary. |
| `durability.qnt` | Separate volatile/durable images, intent/checkpoint/sign/publish cuts, crash, round/height retirement, precommit lock publication | Atomic image replacement is assumed, not proved. One generic vote kind plus PC; no proposal-body staging or quorum proof. |
| `quorums.qnt` | WA1–WA5 arithmetic for every four-member weight assignment in `1..3`, every faulty set, and every pair of signer sets satisfying the fault premise | Finite arithmetic check; the general algebra below is not inferred from finite enumeration. |
| `d28_tests.qnt`, `boundary_tests.qnt` | Reachable decisions, old DEC after crash/advance, retained pending validation, late VC without relock, exact form-A authorization, form-B handling, packet jumps, duplicates, nil, Byzantine proposer/invalid body, opaque signature identities | Deterministic tests show behaviors are reachable and specific rules distinguish inputs; they are not proofs over all schedules. |

`d28.qnt` encodes absent row as `-1`, nil as `0`, valid body IDs as `1,2`, and
invalid body ID as `3` in the four-member configurations. They are never interchangeable.
A header has `(round, value, validRound, salt)`: `salt` distinguishes two valid
signature-byte identities with identical semantic content. Correct proposers
publish once; Byzantine proposers can supply both identities and arbitrary
values/older-round claims.

The detailed `fullStep` combines useful structured deliveries with arbitrary
sequences of up to `N+1` already signed records, including repetition, conflicting
Byzantine records, mixed rounds/kinds, and an optional header. This generator is
limited explicitly to `N <= 4`; it is not a claim about arbitrary roster sizes.
Some flattened combinations are more permissive than an actual wire frame.
No random run, however large, exhausts that transition relation.

Local state retains only the current rows and a bounded ENTRY, SLOT, VC and
PEND representation. Ghost history grows with the verification domain. This
structural model is **not** a byte/RSS bound or a proof of the three-body/four-
region allocator. Pre-round startup, full tagged-callback generation handling,
observers, configuration transitions, and machine-integer overflow are not
fully modeled in `d28.qnt`; corresponding Rust tests are supporting evidence,
not a refinement certificate.

### Assertions, not assumed outcomes

The kernel checks same-round polka uniqueness, all-round decision-certificate
agreement, and the decision lock barrier. None appears in its action guards.
`fullInductive` strengthens them with latest-lock and causal conflicting-vote
history. Apalache checks initialization and preservation; with `--invariant
agreement` it additionally checks that the inductive predicate implies agreement.
A depth-one **induction obligation** is not a depth-one execution search.

The detailed model checks authenticated rows, correct signing once, lock/VC
provenance, exact pending certificates, justified-header provenance, current
own-vote consistency, distinct/typed ENTRY evidence, decision agreement, validity,
and certificate/polka uniqueness. A faulty model that never decides would pass
agreement vacuously, so the test suite explicitly reaches decisions for either
value, after round changes, through delayed DEC, and with a Byzantine proposer.

### Why the agreement argument does not need timely messages

Let total weight be `W`, faulty weight `B < W/3`, and quorums have weight
strictly greater than `2W/3`.

* Two quorums overlap in weight greater than `W/3`, hence in a correct signer.
  A correct signer votes once per kind/round, so two distinct values cannot
  both have prevote quorums in one round.
* A precommit quorum for value `v` at round `r` has a correct cohort `L` of
  weight greater than `W/3`. Each signed after establishing a lock on `v`
  supported by an actual prevote quorum at `r`.
* Suppose a conflicting later prevote quorum exists. Choose its **least
  certificate round** `s`, not the earliest time someone receives it. That
  quorum intersects `L`. The intersecting correct signer could vote differently
  only with an intervening conflicting older polka, or after relocking on a
  polka. Either gives a conflicting polka in `[r,s)`, contradicting same-round
  uniqueness or minimality. Nil votes, pruning and monotone round jumps do not
  erase the lock.
* A conflicting decision quorum requires such a conflicting polka; therefore
  all decision certificates agree, including old certificates delivered late.

This is the general conditional mathematical argument, following D28's source
proof. Its unbounded quantifiers are **not** certified merely by the finite
instances in this directory.

## Correspondence to the Rust implementation

Paths below are relative to `tenderlink/`; line references use baseline `e1ccfcd53`.

| Obligation / action | Source |
|---|---|
| Positive weights, distinct keys, checked total; strict quorum/witness | `src/d28.rs:116–145,223–227` |
| Group signature, height, kind and distinctness checks | `src/d28/core.rs:9–47,74–106` |
| Per-tuple support, deduplicated across a frame | `src/d28/core.rs:74–139` |
| Jump before merge; protected own signing column | `src/d28/core.rs:277–307` |
| Greatest weighted cut, self exclusion, single-frame witness | `src/d28/core.rs:405–453` |
| Exact-header slot replacement and form-A justification | `src/d28/core.rs:308–363` |
| Prevote lock/justification predicate | `src/d28/core.rs:639–670` |
| Polka, lock and nonnil PC; late VC without second PC | `src/d28/core.rs:672–714` |
| Nil PC and evidence-backed next round | `src/d28/core.rs:717–744` |
| Any-round DEC, pending pin, valid-only decision | `src/d28/core.rs:249–267,479–515,585–615` |
| Tagged validity resolution | `src/d28/core.rs:524–551` |
| Preserve lock/VC/PEND on ordinary round entry | `src/d28.rs:1409–1455` |
| Intent/checkpoint before signer invocation | `src/d28.rs:1173–1241,1533–1598` |
| Reconcile and reinsert durable choices before ordinary guards | `src/d28/core.rs:920–1065`, `src/d28/recovery.rs` |

This is a reviewed, handwritten mapping, not mechanically checked refinement.
The original design/proof lives in the separate supplied
`tendermint_reduced_proof/designs/D28-weightedpacketjump/` checkout; the tests and
models here do not depend on that path being installed.

## Host/chain composition remains conditional

Fixed-height agreement does not establish that all nodes use the same roster
or validate against the same parent. `D28-PROOF.md:21–63` spells out that
composition contract. In chain-compatible mode PV/PC signing preserves the
existing namespace/key/value/height/round contract and does **not** add D28's
entire configuration hash. The host must uniquely authorize each height's roster.

The runtime checks same-height configuration consistency
(`src/d28/runtime.rs:1749–1772`). The host selects strict versus legacy
certificate rules by upgrade height in `strict_quorum_at`
(`zebra-state/src/new_network/bft.rs:860–865` in `zebra-crosslink/`), whereas the
D28 core always uses strict weighted quorum. This package does not establish
that every sync/admission/legacy-upgrade path satisfies the same authorized
configuration, threshold and parent-validity contract. Nor does it defend
against later compromise of retired keys. These are explicit deployment proof
obligations, not a newly demonstrated implementation exploit.

## Run locally

Requirements: Node >=18, Java >=21 for the pinned Apalache release, network
access for the first pinned tool download. No testnet or deployed peers/devices
are contacted. Some Rust regression tests use localhost STP; this is not an STP
proof. Quint's evaluator and Apalache are cached under the user's tool cache.
No global npm installation or system JVM change is necessary.

```sh
cd tenderlink/formal
npm ci --ignore-scripts --no-audit --no-fund
# On the verification host only (default java was 17; Java 25 is installed):
export JAVA_HOME=/usr/lib/jvm/java-25-openjdk
export PATH="$JAVA_HOME/bin:$PATH"
export TMPDIR=/var/tmp  # /tmp was full on this host

npm test                    # typechecking + positive/negative-control tests
npm run verify:finite       # complete finite graphs + weighted arithmetic
npm run verify:inductive    # three-round base/preservation/implication obligations
npm run simulate            # seeded retained-evidence sampling, NOT proof
```

The finite graph checks use `tlc.json` (two workers, 3 GiB heap). They check all
reachable states in their finite domains, not a depth-limited prefix. Apalache
induction still has **finite round/value/roster domains** despite proving all
execution lengths within them. Tool failure, timeout, or an unfinished graph is
never a pass. The two-nonnil-value durability graph was not completed; only the
nil/one-nonnil graph is reported exhaustive. That graph exercises nil/nonnil
choice conflicts, but not relocking between two different nonnil values; the
latter has a deterministic reachability test only. See [DURABILITY.md](DURABILITY.md).

Negative controls deliberately weaken **toy model** rules: forget the lock,
sign before persistence, restore an old signing image, or split lock publication
from a precommit intent. They must expose a violation. Threshold tests separately
check strict-boundary conformance; merely replacing `>` with `>=` is not claimed
to break agreement under every strict fault bound.

Selected implementation regression checks (91 tests, all passed in this work):

```sh
cargo test --offline --locked --manifest-path tenderlink/Cargo.toml \
  --lib d28::tests:: -- --test-threads=2
cargo test --offline --locked --manifest-path tenderlink/Cargo.toml \
  --test d28_public --test d28_durable --test d28_chain --test d28_wire \
  -- --test-threads=2
```

Run those two commands from the repository root. They include signature/group
validation, all tested crash cuts, exact-header aliasing, stale validity tags,
strict weight boundaries, finite-integer exhaustion, malformed wire data, and
loss/reordering in an in-memory network. They do not prove STP or production
RocksDB/device durability. The whole Zebra node suite was not run.

A broader default-suite attempt completed 229 library tests (two ignored) but
could not terminate: the pre-existing `tests::single_rt` at `src/lib.rs:6671`
calls `run_instances(usize::MAX)`, which awaits `std::future::pending()` at
`:4955`. That run was cancelled, not counted as a suite pass, and is preserved
in `results/rust-suite-incomplete.log`. No Rust test/source change was made.
The bounded rerun **completed successfully: 389 passed, 0 failed, 8 existing
ignored tests, and that one explicitly filtered demo**, across the default-
feature library, integration and doc-test targets. Bench-feature-only tests
were not enabled. The exact rerun command, from repository root, is:

```sh
cargo test --offline --locked --manifest-path tenderlink/Cargo.toml \
  -- --test-threads=2 --skip tests::single_rt
```

Its complete output is `results/rust-suite.log`. An intervening cancelled
retry is also retained as `results/rust-suite-cancelled.log`; it is not counted
as a pass. The cancellation exposed a harness subprocess-cleanup defect, not a
D28 failure; its orphan was stopped and the defect reported separately.

The first detailed-model sampling batch completed the 1,000 equal-weight,
1,000 unequal-weight and 3,000 boundary-weight traces, then was stopped while
the single-correct-node instance spent minutes enumerating disabled inputs.
`arbitraryFrame` now selects only recipients satisfying `receive`'s existing
`phase != decided` guard **before** choosing a packet. This removes no enabled
transition. The 50-trace diagnostic and a regression reaching all decisions then
checking that frame reception is disabled both pass. The interrupted output is
preserved as `results/simulation-aborted.log`; unfinished sampling is not a pass.
