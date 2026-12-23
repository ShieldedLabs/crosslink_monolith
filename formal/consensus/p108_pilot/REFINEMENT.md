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

One receive call can run the protocol driver twice, while a validity reply runs it once.
The callback adapter preserves both reactions and every reply in order. Missing or surplus
replies reject the evidence; speculative reference evaluation is not a claim that a failed
real engine call rolls back its effects. Duplicate exact headers preserve completed validity;
a different value or prior round is a distinct abstract proposal.

Effects compared with the voting reference are a projection: votes, approval queries, lock
and valid-value changes, including prevote retransmission when its timer is first armed.
The trace-transparency fixture separately compares full encoded frames and state snapshots.
It does not establish that every wire byte refines an abstract protocol effect.

## Intermediate effects and crashes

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

The observer checks a successful intent flush before signing and an installed exact signed
vote before sending. Failed writes may retain old bytes or apply the complete replacement
before reporting error. Both outcomes halt the engine. Restart must use precisely the
surviving installed image; it can finish the same intent, never choose another vote.

The observer also checks that a retained certified value cannot be lost or changed at the
same round. A later valid value can advance while an earlier lock and a nil vote remain.
Buffered failures exercise both surviving images during that transition.

A failed vote-signing callback also halts the engine, including errors after a signature may
already have been produced. The local fix enforces this for every error variant. The standard
runtime's participation permit checks before invoking the signing closure, propagates its
failures, and returns success once that closure succeeds. A late-quorum regression uses only honest, non-equivocating peers: after an uncertain nil
signature at the timeout, the old engine signs a value from the late quorum. `SignOnce`
rejects that actual trace. No live-node exploit or full regtest reproduction is claimed.

## Independent checks and limits

Model exploration checks invariant preservation in bounded reference state spaces. Rust
matrices check endpoints and selected ordered effects. Backend and signer fault injection
checks intermediate effects and recovery. Actual signing probes are additionally replayed
against the existing reviewed `Signing.tla::SignOnce` condition, with an independent completed
signature count so a missing event cannot produce a positive result.

The transparency fixture uses public synthetic input and fixed Ed25519 fixture keys through the
current hot-key API, in all three emission modes.
It records canonical
working images and all non-key engine fields after each input, actual installed images,
wire sends, decisions, acquisition/retry requests and host queries. The exhaustive field
pattern requires review when an engine field is added. Receive-refusal flags are included; the
secret-bearing key/watch object is excluded. Key rotation, changing refusal policy and
co-signature behavior are separate obligations. Dirty/publication/poison flags are included; physical cache internals are excluded.
Equality with tracing on/off is evidence for this fixture, not an overhead measurement or
universal transparency proof. A production replay must still avoid retaining private keys
and supply a deterministic signer seam; that refactor is outside this pilot.

Remaining gaps include general proposal admission, arbitrary rosters/heights, decisions in
the abstract interpreter, complete frame refinement, arbitrary round-entry evidence, runtime
clock correspondence, real process crashes, rollback/key duplication, storage hardware
assumptions and multi-node safety/liveness. The effect relation is a safety projection, not
a complete representation of every intermediate engine state. Human review of the rule
priorities, premises and public-input mapping is required before making this authoritative.
