# Candidate refinement relation

This is a tested design argument, not a refinement proof or human-approved specification.
It separates abstract voting, crash-sensitive effects and adapters to the real engine.

## Rules and premises

`spec.rs` interprets authenticated proposals, distinct authenticated prevotes, completed
validity results and ordered host approval replies. Certificate authenticity and evidence
for entering a new round are caller premises. Constructor inputs must represent coherent prior
history; this pilot does not prove that every accepted constructor argument is reachable. It
independently computes weighted quorums
with `u128`. Values are abstract identities; nil is `None`, not a distinguished block ID.

A current-round accepted polka sets the valid value. While still prevoting it also installs
the lock and chooses a value precommit. After a nil precommit, a late polka changes the valid
value without changing the lock or signing another precommit. Earlier locks constrain new
prevotes; a sufficiently recent certified proposal can justify another value.

The scoped input contract excludes remote prevote equivocation. The legacy Boolean adapter
ignores conflicting repeat inputs during its finite exploration; the canonical interpreter
rejects them. This is not an assumption of the separate local signer safety regression:
that regression deliberately delivers authenticated Byzantine equivocations.

| Candidate behavior | Existing specification to compare |
|---|---|
| Fresh/re-proposal prevotes | [Choices.tla](../spec/Choices.tla): `FreshPrevote`, `ReproposalPrevote` |
| Polka adoption and lock | [Choices.tla](../spec/Choices.tla): `AdoptValue` |
| Nil precommit preserves lock and valid value | [Choices.tla](../spec/Choices.tla): `NilPrecommit` |
| Strict stake threshold | [Voting.tla](../spec/Voting.tla): `Quorum` |
| No conflicting same-round signatures | [Signing.tla](../spec/Signing.tla): `SignOnce` |

The bounded exploration uses four weighted seats, one height and two abstract values.
Selected sequences cover rounds 0–2, observers and ordered host replies. Differential
matrices include positive weights near the configured `u64` boundary, with independent
reference sums in `u128`. The Boolean compatibility adapter calls the same voting reference.

## Public-input endpoints

| Reference | Independently observed Rust projection |
|---|---|
| Chosen prevote and precommit | Current own vote contents and ordered actual sends |
| Lock | Descriptor locked value and round |
| Certified value | Descriptor valid round and retained certificate identity |
| Phase | Propose, prevote or precommit descriptor step |
| Proposal validity | Exact selected header's status and outstanding first answer |
| Proposal justification | Prior-round proof retained by the engine |
| Approval effects | Actual ordered `votes_for` queries and recorded replies |

The multi-round adapter uses real `elapse` calls. The original broad one-round matrix
expires a scoped production timer directly before calling `drive`; that matrix alone does
not establish clock correspondence. The reference accepts expiry as an input, without
checking runtime scheduling or timer duration. Round entry is similarly an explicit premise.

The recovered Prevote fixture checks how online time affects voting. It reopens an
installed checkpoint at height 4, round 0, with a saved countdown of four units
and a local nil prevote. It drives the engine to one unit remaining and then to
expiry through public elapsed-time calls. The adapter reconstructs the reference
Prevote state and supplies the expiry input at the saved deadline. It checks
the resulting phase, absent lock and valid round, precommit intent, exact signed
nil precommit and ordered local send. Reopening the image installed at publication
recovers the same signed precommit. Controls require the comparison to reject an
early expiry and a missing send. The timer value at recovery and the absence of
volatile peer rows are premises of this fixture.

One receive call can run the protocol driver twice, while a validity reply runs it once.
The callback adapter preserves both reactions and every reply in order. Missing or surplus
replies reject the evidence; speculative reference evaluation is not a claim that a failed
real engine call rolls back its effects. Duplicate exact signed headers preserve completed
validity; another signed header, even with the same value and prior round, needs its own answer.
The header identity is an equality token supplied by the adapter, not a signature verifier.
The deterministic Ed25519 adapter exercises exact retransmission; it does not yet produce two
valid distinct signatures over identical header content.
Reviewing this distinction against Rust exposed a separate `resolve_id` fanout: a valid answer
for one signed header could mark another retained header valid when both named the same body.
The P-078 regression now exercises a delayed decision and a current-round proposal with equal
body bytes and different signed headers; the callback only authorizes its tagged acquisition.
The voting candidate now requires both the signed-header identity and acquisition generation
on its `Validity` input. It rejects an answer for an earlier header or a retired acquisition
of the same header, even when the body bytes match. Two generation mutation controls drop
matching at retransmission and at answer completion; both are caught. A focused real-engine
test projects the same-header reacquisition onto the candidate and checks both reject the older
answer. This is a selected correspondence check, not a proof for all acquisition schedules. The runtime regression
`delayed_validation_cannot_complete_reacquired_decision` also retains the replacement
before the old validator answer arrives, in all three emission modes. The real host scheduler and validator channel
ignore that answer, then admit a fresh check that completes the decision. A mutation
relabels the outstanding request with the replacement tag and causes premature decision.
The original fixture explicitly removes descriptor references to force same-header reacquisition.
Separate public-input runtime tests reach retirement through authenticated round advancement
and reacquire the exact old-round decision using peer-engine votes, without descriptor edits.
They check stale and fresh answers, retained-live sharing and a request-identity mutation.
Repeated state and ordered request, reply and push observations match in three emission modes.
This is a finite four-finalizer/nonmember-observer witness under the fixture's initial
conditions, not general admission or decision refinement.

The validation effect reference takes request identities at submission and completion.
The public witness supplies the current and pending acquisition roles at the boundaries
of its script. It allows one validation in flight at one height and supplies
authenticated decision evidence before the successful reply. The reference predicts
whether each reply leaves the descriptor unchanged or makes the pending decision ready.
It also requires the decision push and its successful acknowledgement in order. The
adapter compares those predictions with observed Rust state and effects, using the
existing certificate and callback payload checks for the exact decision. The reference
does not establish admission of the certificate, arbitration among multiple requests,
or behavior for failed or deferred validation and decision callbacks.

The ordered callback and multi-round voting adapters also preserve the engine-issued
`BodyTag` across completion. They map the exact signed header to a token within the
script. The multi-round comparison includes equal bodies under distinct headers and
checks that changing the header alone is enough to reject the reply. The Boolean matrix
continues to use one synthetic acquisition.

Effects compared with the voting reference are a projection: votes, approval queries, lock
and valid-value changes, including prevote retransmission when its timer is first armed.
Whether the extra prevote retransmission belongs in the authoritative spec needs fidelity review.
The trace-transparency fixture separately compares full encoded frames and state snapshots.
Every frame is decoded and re-encoded. The decision callback checks its proposal body,
height, round, value and distinct precommit votes. A separate callback summary is compared
with the production decision probe's height, round, body ID and ordered signers; mutating
the callback value is a negative control. This does not establish that every wire byte
refines an abstract protocol effect.

## Intermediate effects and crashes

The precommit and lock witness runs a real four-member engine over two rounds. It
establishes a lock on A in round zero. In round one, a timely quorum for B must stage
the new lock, valid certificate and value precommit intent together. A timeout instead
stages a nil intent while still in prevote and preserves the earlier lock. If a quorum
for B arrives after that nil vote, only the certified value advances. The checker
projects working descriptor writes, flushes, signer calls and the exact sent vote at
each selected reaction. It matches them to the independent voting reference and
checks the staged certificate's subject, distinct signers and strict quorum.

This witness uses the eager test store. The flush observations establish ordering
at the storage interface. The buffered witness below separately checks installed
bytes and crash behavior. Controls alter the lock at a staged boundary and move a
signing call before its flush.

`effects.rs` models one fixed configuration, height and round's pending precommit,
separately from the voting rules.
The voting reference supplies the allowed choice; the effect automaton checks observations:

```text
accepted value + sufficient prevotes
                 |
        legal precommit choice
                 |
Rust: stage certificate and descriptor      [not yet durable]
      install intent and matching evidence  [authorize signing]
      invoke signer                          [pending result]
      install signed own vote               [authorize publication]
      send                                   [observable effect]
```

The buffered backend observer decodes the actual replacement bytes, verifies retained
certificate rows, and checks strict quorum with independent arithmetic. Installed value
intent must match lock, valid value and certificate. Nil intent can be installed while the
descriptor still says prevote; successful publication requires the subsequent phase update.
This intermediate state must not be rejected merely because endpoint phases differ.
For a non-nil precommit, the observer hashes the actual body bytes in the certified
slot of the decoded durable replacement and requires that digest to equal the signed value.
Missing or mismatched retained bodies are separate negative controls. This checks the
local precommit boundary, not later network availability or historical serving.

The observer checks a successful intent flush before signing and an installed exact signed
vote before sending. Failed writes may retain old bytes or apply the complete replacement
before reporting error. Both outcomes halt the engine. Restart must use precisely the
surviving installed image; it can finish the same intent, never choose another vote.
The abstract effect machine now treats a returned signature as process-local evidence.
If a crash leaves only an unsigned intent, a later signed-image installation requires a
new observed signing call. A signed image already durable at restart remains valid.

The first replacement that contains a signed precommit is exercised for value and nil
votes with both write-error outcomes. The backend records the prior and attempted image
bytes and checks which image actually survives. Recovery signs exactly once when only
the intent survives and reuses the exact installed vote when the signed image survives.
The sink compares each published vote against that installed record, including its
co-signature field, which ordinary vote equality ignores. The fixture uses single-key
signers. It checks one signer call before the signed-image cut and zero or one on
recovery according to the surviving bytes. Model controls reject a second call both
before installing the signed image and after recovering it. The buffered byte comparison
uses the backend's actual prior and attempted images. The runtime checkpoint fixture
separately compares attempted bytes with a successful control and does not exercise signing.

The observer also checks that a retained certified value cannot be lost or changed at the
same round. A later valid value can advance while an earlier lock and a nil vote remain.
Buffered failures exercise both surviving images during that transition.

A failed vote-signing callback also halts the engine, including errors after a signature may
already have been produced. The local fix enforces this for every error variant. The standard
runtime's participation permit checks before invoking the signing closure, propagates its
failures, and returns success once that closure succeeds. A late-quorum regression uses only honest, non-equivocating peers: after an uncertain nil
signature at the timeout, the old engine signs a value from the late quorum. `SignOnce`
rejects that actual trace. No live-node exploit or full regtest reproduction is claimed.

## External decision admission and composition

The decision admission reference checks one certificate at one height for a known
four-member roster. The adapter supplies the authenticated header and ballots and
the digest of the submitted body. The reference independently checks the decision
subject, distinct signer seats and strict weighted quorum. The adapter shares production
identity, digest and signature primitives. The admission comparison does not independently
verify those primitives. The Rust cases reject a
missing proposal, mismatched body or certificate round, insufficient weight, a repeated
signer and mismatched ballot kinds or subjects. A valid certificate can wait for
validation or decide immediately if the body is already valid. With weights 5, 2, 1, 1,
the fixture rejects exactly 6 of 9 and accepts 7 of 9 from two signers. The comparison checks
the full signed header, body and ordered votes delivered to the callback. Replaying the
same package after decision leaves storage and callback count unchanged. The callback is
checked immediately after the valid reply and again after replay. These checks concern
a live kernel. Recovery from a decided image deliberately re-emits the kernel callback.

The composed witness starts at the failed signed-value replacement and reopens each
possible surviving image. After the authorized precommit is recovered, a later-round
certificate arrives twice for the same body under a different signed header. A reply
for the still-live current proposal leaves the deferred decision unchanged. A reply
with the pending header and the current acquisition generation is rejected. The reply
for the exact pending acquisition produces one kernel decision callback with the
admitted certificate. The earlier lock and recovered precommit stay intact, with no
new signing or vote publication. The kernel callback is this witness's endpoint.
Host push and acknowledgement are covered by the separate retirement witness.

The public retirement witness checks the body bytes received by the real validation
callback as well as the outstanding acquisition tag. Push and acknowledgement are checked
against the actual pushed body, certificate pointer and returned tip in the Rust harness.
The reference effect replay associates those separately checked events with the expected
pending identity. It is not a separate oracle for those callback payloads.

## Runtime pass checks

The unit fixture `tenderlink/src/engine/runtime/p108_pass_replay.rs` supplies pass milliseconds
and ordered transport pulls through a `cfg(test)` adapter. It retains the real runtime order:

```text
timer → checkpoint → receive → HostWork schedule → poll → schedule
      → publication → access → exchange
```

Passes at 0 and 100 ms offer one synthetic HELLO and its session. `AccessEngine` must observe
receive/processing totals `(0, 0)` then `(1, 1)`, with installed descriptors matching public
snapshots. The second exchange retains the session and offers a decoded status with the
expected sequence, height, round, step and persisted configuration. Repeating the script
compares ordered outgoing bytes and complete installed images.

The checkpoint control at 999 ms leaves progress buffered. At 1,000 ms, replacement occurs
before receiving the queued HELLO. The backend can retain the old image or install the new
one before reporting failure. Both outcomes halt before the second access, outgoing handoff,
retry or status publication. Failed-attempt bytes match the corresponding successful write.
Reopening yields the appropriate surviving image. Each image then starts a fresh runtime and
is compared against a cleanly committed copy of that same image. The first public snapshot
matches the recovered descriptor, the next pass accepts the HELLO, and ordered handoffs,
statuses and installed successors match the image-specific clean control.

The integration fixture `tenderlink/tests/p108_runtime_replay.rs` drives three production
`runtime::run` passes with one synthetic roster member and an idle transport. A barrier in
`AccessEngine` lets the driver finish each pass before waking the next. Moving the trusted
tip from height 0 to 1 retires a pending proposal and installs height 2. A second proposal
completes with `None`. Checks require old-scope access before retirement, retirement before
new acquisition, exact callback order, zero transport receives, an unchanged image after
`None`, and reopened descriptors matching public snapshots. Two invocations compare public
snapshots, callback events and every installed image byte.

Both fixtures exercise private `HostWork` through the runtime. They create local
`SharedTransport` sockets and keep synthetic keys in memory. The unit fixture supplies its
own exchanges without servicing STP. Open runtime obligations include general recording,
cross-process comparison, controlled randomness, host validity replies, decisions, transport
admission, retransmission, later signing, arbitrary crash cuts and an independent voting
oracle. The integration fixture controls only trusted-tip changes and a `None` proposal.

## Independent checks and limits

Model exploration checks invariant preservation in bounded reference state spaces. Rust
matrices check endpoints and selected ordered effects. Backend and signer fault injection
checks intermediate effects and recovery. Actual signing probes are additionally replayed
against the existing reviewed `Signing.tla::SignOnce` condition, with an independent completed
signature count so a missing event cannot produce a positive result.

The transparency fixture uses public synthetic input and fixed Ed25519 fixture keys through the
current hot-key API, in all three emission modes. Two probe-off processes must produce identical
bytes; a probe-on process and a process whose trace files cannot open must match them.
It records canonical
working images and all non-key engine fields after each input, actual installed images,
wire sends, decisions, acquisition/retry requests and host queries. The exhaustive field
pattern requires review when an engine field is added. Receive-refusal flags are included; the
secret-bearing key/watch object is excluded. Key rotation, changing refusal policy and
co-signature behavior are separate obligations. Dirty/publication/poison flags are included; physical cache internals are excluded.
The choice probe's lock and decision rows satisfy Rules 7 and 12 in TLC. Its decision heights
match actual callbacks; choice and signing probe counts match the observed backend, host and
signer effects. Each published probe's phase and signature digest match an independently
observed wire send. Deleting one decision, completed-signature or publication probe, or
changing the captured decision value, is rejected.
These checks establish completeness only for this fixed input script, not arbitrary execution paths.
Equality with tracing on/off is evidence for this fixture, not an overhead measurement or
universal transparency proof. The failed-open case tests one recorder failure boundary, not
midstream write failure or a blocked filesystem. A production replay must still avoid retaining
private keys and supply a deterministic signer seam; that refactor is outside this pilot.

Remaining gaps include general proposal admission, arbitrary rosters/heights, decisions in
the abstract interpreter, complete frame refinement, arbitrary round-entry evidence, runtime
clock correspondence, real process crashes, rollback/key duplication, storage hardware
assumptions and multi-node safety/liveness. The effect relation is a safety projection, not
a complete representation of every intermediate engine state. Human review of the rule
priorities, premises and public-input mapping is required before making this authoritative.
