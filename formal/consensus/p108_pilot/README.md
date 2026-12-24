# Local P-108 pilot

An executable reference for Tenderlink's prevote, precommit and lock transitions.
This is a candidate specification requiring human fidelity review. Existing reviewed
TLA+ rules remain authoritative. No general refinement, agreement or liveness proof is claimed.

| File | Purpose |
|---|---|
| `spec.rs` | Pure voting interpreter; abstract values, explicit validity and host replies |
| `effects.rs` | Pending authorization, installed image, signing, publication and restart rules |
| `REFINEMENT.md` | Mapping to Rust, premises and remaining gaps |
| `model_tests.rs`, `check_models.py` | Standalone rule checks and intentional rule mutations |
| `check_replay.py` | Compare repeat, probe-off and probe-on runs; replay lock and decision probes |
| `check_signer_trace.py` | Replay independently counted completed signatures against `SignOnce` |
| `test_signer_trace.py` | Reject incomplete or malformed controlled-signer evidence |

The specifications contain no tests or engine dependencies. Component tests live under
`tenderlink/src/engine/tests/refinement_pilot*.rs`; the runtime pass script lives in
`tenderlink/tests/p108_runtime_replay.rs`. The small Boolean compatibility adapter
calls `spec.rs`; it does not contain another copy of the voting rules.

## Fidelity review

Review `spec.rs` for the intended voting choices and reaction order, then `effects.rs`
for which installed state authorizes signing and publication. Tests are separate evidence;
passing them does not establish that these candidate rules express the intended protocol.

| Candidate behavior | Existing specification to compare |
|---|---|
| Fresh/re-proposal prevotes | `../spec/Choices.tla`: `FreshPrevote`, `ReproposalPrevote` |
| Polka adoption and lock | `../spec/Choices.tla`: `AdoptValue` |
| Nil precommit preserves lock and valid value | `../spec/Choices.tla`: `NilPrecommit` |
| Strict stake threshold | `../spec/Voting.tla`: `Quorum` |
| No conflicting same-round signatures | `../spec/Signing.tla`: `SignOnce` |

Expiry inputs, round-entry evidence and coherent prior histories are caller premises.
The additional immediate prevote replay is observed implementation output, beyond the choices
checked by these TLA+ predicates. Its place in an authoritative executable spec needs review;
it must not become a protocol requirement merely because the current engine emits it.

## Coverage

- Four weighted seats, one height, two abstract values and earlier locks; selected sequences
  span rounds 0–2. Observer behavior and ordered host approval replies are explicit. The
  candidate distinguishes exact signed headers and acquisition generations. The current
  Ed25519 production matrix tests exact retransmission, and a focused Rust test projects a
  retired same-header acquisition onto the candidate. Distinct valid signatures over identical
  header content remain a separate correspondence case.
- Differential matrices vary positive weights, strict quorum boundaries, delivery order,
  validity, deadlines and host participation. Large-weight cases approach the engine's
  configured `u64` arithmetic boundary; the reference sums with `u128`.
- Independent model exploration checks reference invariants. This checks the reference,
  not the implementation. Differential tests provide the separate implementation comparison.
- Buffered failure tests decode actual installed backend bytes and observe signing and
  publication through the real interfaces. A non-nil precommit requires the retained body's
  configured digest to match its value. The tests cover retained and applied write errors,
  uncertain signer results and recovery from the surviving backend.
- Negative controls remove or change required votes, locks, certificates, persistence
  barriers and outputs. Missing callback replies or trace records are inconclusive.
- A deterministic component script compares canonical working images and every non-key
  engine field after each public input, the store's pending-write/error flags, installed images,
  complete wire frames, signing callbacks and host queries in two probe-off processes, one
  probe-on process and one process whose trace files cannot open, in all three emission modes.
  Every encoded frame decodes and re-encodes to
  the same bytes. The choice probe is projected to Rules 7 and 12; the signing probe is checked
  against the actual permit count. Every Publish probe's phase and signature digest must match
  an actual sent vote. Missing decision, signed-vote and publication probes are negative controls.
  Explicit counts and order checks reject missing snapshots and effects. The cache representation
  is excluded. This is one fixture, not a production-runtime replay facility.
- `tenderlink/src/engine/runtime/p108_pass_replay.rs` uses a narrow `cfg(test)`
  clock/pull seam to run two real `runtime::run` passes at 0 and 100 ms. The first
  exchange returns one synthetic public HELLO and its local session; the next
  pass calls the real `Network::receive` before HostWork and accepts exactly one
  authenticated input. At `AccessEngine`, independently counted receive and
  processing totals must be `(0, 0)` then `(1, 1)`; installed backend descriptors
  must match the public snapshots. The second exchange must retain the session
  and offer one independently decoded status with the expected sequence, height,
  round, step and persisted config. It compares ordered outgoing bytes and complete
  installed images on a repeated script. A 999 ms control leaves progress buffered;
  at 1,000 ms, the real due checkpoint attempts a changed image before receiving the queued
  HELLO. The synthetic backend then reports a single replacement error either
  while retaining the old image or after installing the new one. Both halt the
  runtime without a second access, outgoing handoff, retry or status publication.
  Each failed attempt's bytes match the same attempt in an independent successful
  run; reopening the physical backend yields the old or new bytes respectively.
  Each surviving image then starts a **fresh real runtime** with a fresh clock/pull
  script and is compared separately against a cleanly committed copy of exactly
  that image from the successful run. The decoded pre-restart descriptor matches
  the first public access state; the next pass accepts the HELLO. For each image,
  ordered handoffs, outgoing bytes, statuses and installed successors match its
  clean control. The two saved descriptors differ in persisted progress, so no
  cross-image equality is presumed. This tests one checkpoint error and restart,
  not later signing, arbitrary crash cuts or general recovery. No packet is
  serviced by STP.
- `tenderlink/tests/p108_runtime_replay.rs` drives **production `runtime::run`** for
  three bounded passes with a single synthetic roster member and no peers or seeds.
  A test driver waits for the end of each real pass before waking the next; the
  scripted trusted tip moves from height 0 to 1, retiring a pending host proposal
  and installing height 2. A second host proposal then completes with `None`.
  The independently reopened backend must match each public access snapshot;
  old-scope access must precede retirement, and retirement must precede the
  new proposal. Exact callback order, zero transport receives and unchanged
  image after the `None` reply are checked. Two independent invocations compare
  public snapshots, callback events and every installed image byte. Synthetic
  test signing keys remain in memory and are never captured as inputs.

### Runtime replay boundary

The integration test exercises the **real** private `HostWork::schedule/poll`
inside the production runtime loop; it does not replace that order with calls
on `Engine`. It is a fixed, quiescent-host *pass script*, not a deterministic
replay of arbitrary production traffic. It uses the real `SharedTransport`
(local socket, no dials, peers, injections or live remote networking). Its
`AccessEngine` callback blocks only in this test to place a barrier at the
end of a pass. No vote validation, decision callback, outgoing peer frame,
transport admission, retransmission, or crash cut is in this script. Host tip
changes and a `None` proposal are the only controlled asynchronous replies.
The unit-test seam exists only under `cfg(test)` in `runtime.rs`. It supplies
ordered pass milliseconds and one `NetworkThreadPull` per exchange, retaining
production timer → checkpoint → receive → HostWork schedule → poll → schedule
→ publication → access → exchange order and its ordinary decoding/peer checks.
Production builds retain the original clock and `ConsumerHandle::service` call;
the public API and protocol are unchanged. The fixture still creates a local
`SharedTransport` to attach the BFT consumer, but its scripted exchanges never
call its service, dial, or send packets. The capture contains only public wire
bytes, snapshots, images and outgoing handoffs; test keys are synthetic and not
recorded. `HostWork` and its methods remain private, with pending host futures
in this first input script. There is not yet a general recorder, cross-process
trace comparison, injected randomness, real transport-admission proof, host
validity reply, decision, arbitrary crash cuts, or independent voting oracle
for this runtime script. Matching an image-specific clean restart does not prove
refinement or that missing transport inputs will be retransmitted.

The generic signer-error regression is separately kept in `signer_errors.rs`. It demonstrates
why every failed vote-signing callback must deactivate the engine before another vote can be
attempted. The regression injects an error after the signing closure succeeds. The standard
permit wrapper returns success once that closure succeeds, and propagates failures within it.
No external attack on a running node is demonstrated by this regression.

The fixtures use a fixed Ed25519 signing configuration through the current hot-key API.
The replay records the receive-refusal flags; key rotation, changing refusal policy,
co-signature behavior and the secret-bearing key/watch object are outside this fixture.

## Run

Use Rust supporting edition 2024 and the repository's locked dependencies. The replay now
requires Java and `tlc` on `PATH`; no live network or production keys are used.
Cargo dependencies must already be available for an offline run.

```sh
cargo test --locked --manifest-path tenderlink/Cargo.toml --lib refinement_pilot -- --nocapture
cargo test --locked --manifest-path tenderlink/Cargo.toml --lib signer_error_requires_recovery
cargo test --offline --manifest-path tenderlink/Cargo.toml --test p108_runtime_replay
cargo test --offline --manifest-path tenderlink/Cargo.toml --lib engine::runtime::p108_pass_replay
python3 -B formal/consensus/p108_pilot/check_models.py
python3 -B formal/consensus/p108_pilot/check_replay.py
python3 -B -m unittest discover -s formal/consensus/p108_pilot -p 'test_*.py'
```

To replay the controlled signer test, capture its production signing probes, read the
independent completed-signature count printed by the test, then supply that count:

```sh
SIGNING_TRACE=/tmp/p108-signing.trace cargo test --locked \
  --manifest-path tenderlink/Cargo.toml --lib signer_error_requires_recovery \
  -- --exact engine::tests::signer_errors::signer_error_requires_recovery_before_more_votes --nocapture
python3 -B formal/consensus/p108_pilot/check_signer_trace.py \
  /tmp/p108-signing.trace --expected-signatures 105
```

Use a fresh trace path: production trace writers append. Runtime integration tests require
localhost sockets. The candidate needs fidelity review before it can become authoritative.
