# Chain Rules

The two chains stay consistent through a few rules on what counts as a valid TFC and a valid
proof-of-work block. This page states each rule informally, says what it is for, and links the ZIP
rule that defines it: [Validity of trailing finality
certificates](../../zips/draft-shieldedlabs-crosslink-finality.md#validity-of-trailing-finality-certificates)
and [Validity of proof-of-work
blocks](../../zips/draft-shieldedlabs-crosslink-finality.md#validity-of-proof-of-work-blocks). Both
kinds of validity are objective: every validator that holds the same data reaches the same verdict,
whatever its own best chain.

## When a TFC is valid

A TFC is valid, beside the rules of bounded Tendermint, when

- its BFT height is one more than its parent's, and it names a valid fat pointer for the parent;
- its version is not below its parent's, and no rotation appears before the version that defines
  rotations;
- it carries $\sigma$ consecutive proof-of-work headers, each with valid proof of work and the
  difficulty and time its position requires, the deepest naming its snapshot as parent (the Tail
  Confirmation rule);
- its snapshot is strictly later on one proof-of-work chain than its parent's snapshot (the
  Linearity rule); and
- its key rotations are valid, its slash forks are the ones the network's schedule gives for its
  height, and its encoding is canonical.

The validator must hold the snapshot to judge a TFC. Until it does, the TFC is [not yet
determinable](two-chains.md#not-yet-determinable).

Tail Confirmation lets a validator check that the snapshot has $\sigma$ confirmations in the
proposer's view, and check the work and difficulty of the tail before fetching a block. A proposal
whose headers fork from a much earlier block, where the difficulty could have been far lower, links
to no chain the validator holds and is dropped.

Linearity is strict. A TFC that repeated its parent's snapshot would finalize nothing, so the next
snapshot is always beyond the previous one. This costs bounded Tendermint no liveness: its nodes
can wait while none of them holds a valid proposal, and proof of work does not stop, so the wait
ends with the next block on a chain that contains the parent's snapshot. Strict Linearity also
limits the BFT chain to one TFC per snapshot. The first TFC after the genesis TFC may repeat the
genesis TFC's snapshot, because the genesis TFC finalizes the block that [activation](activation.md)
fixes. Linearity compares with the parent's snapshot whether or not the parent is final in the
context of any particular child, because the rule has to hold whichever descendant makes it final.

## When a proof-of-work block is valid

Beside Zcash's rules, a block $H$ with parent $P$ is valid when

- if its height is at most the activation height $h_2$, its fat pointer is null (the Activation
  rule);
- if its fat pointer is not null, the pointer is valid for a decided TFC (the Valid Context rule);
- the TFC it names is at least as late in the BFT chain as the one $P$ names, with the null
  pointer below every TFC (the Extension rule);
- the snapshot of the TFC it names is an ancestor of $H$ (the Last Final Snapshot rule); and
- its height is at least the slash fork activation height of the TFC it names.

Naming the same TFC as the parent satisfies every rule that depends on the parent, since the parent
already did. A chain that never updates its citation stays valid at any height, which is why
finality can fall arbitrarily far behind the tip (see [the finality
gap](finality-and-ledger-state.md#the-finality-gap)) and why a stall of the BFT chain does not stop
proof-of-work blocks, rewards or transactions.

Extension means a block never names an earlier TFC than its parent does, so along one chain the
cited TFCs only move forward. It also settles which TFC a block may name when two TFCs exist at one
BFT height: a block whose parent names one of them names that one or a descendant of it. Last Final
Snapshot places the snapshot on the block's own chain, so a node never finalizes a block that its
chain does not contain. The check is a lookup from the block to its TFC and from the TFC to its snapshot, and the
snapshot cannot arrive later and change the answer, since a block's ancestry is fixed by its bytes.
The slash fork activation height keeps a block below a slash fork's activation from naming a TFC
that carries it (see [Slash Forks](../slash-forks.md)).

## Why these rules give safety

The rules give safety by two independent routes.

- **Linearity, with the agreement of the BFT chain.** If every honest node's decided TFCs lie on
  one BFT chain, Linearity puts their snapshots on one proof-of-work chain, and every local finality
  lies at or below one of those snapshots. Assured Finality then follows with nothing assumed of
  proof of work. This holds while fewer than one third of the voting power is ever cast
  non-honestly, the bound that bounded Tendermint needs. The bound counts every ballot of the whole
  execution, so a finalizer keeps its voting keys secret for good and deletes a key when it retires
  it.
- **Last Final Snapshot, with the $\sigma$ carried headers.** Together with the way a node
  finalizes (see [Fork Choice and Local Finality](fork-choice.md)), these make every block a node
  finalizes a $\sigma$-confirmed prefix of its own best chain. Proof of work's own agreement on
  such prefixes then gives Assured Finality with nothing assumed of the BFT protocol.

Together they make the finalized ledger a prefix of one proof-of-work chain, unmodified: no
transaction is reordered or dropped to make finalized chains fit together, and every consensus rule
on transactions applies as Zcash defines it. They also limit what a subverted BFT protocol can do,
since the finalized chain is a proof-of-work chain and its safety is no worse than proof of work's
own.

The assumptions and goals are in [Model and
assumptions](../../zips/draft-shieldedlabs-crosslink-finality.md#model-and-assumptions) and
[Security properties](../../zips/draft-shieldedlabs-crosslink-finality.md#security-properties). The
argument is in the ZIP's [Security
argument](../../zips/draft-shieldedlabs-crosslink-finality.md#security-argument) and in the
[Analysis](../../analysis/security.md).

## Proposing and voting

Validity is the same for everyone. Whether a finalizer votes for a valid proposal depends on what it
has seen, and the two are kept apart. A TFC that more than two thirds of the voting power signed is
still not valid unless it meets the rules above, so no honest node accepts it, and the finalized
chain stays safe against a flaw in the BFT protocol or its assumptions, even a complete break of
the signature scheme, for as long as proof of work holds. Folding the voting condition into
validity would make a proposal valid for one node and invalid for another for good, since best
chains differ and move, and would invalidate a decision that a quorum made for nodes that have not
yet seen the snapshot.

An honest proposer carries the last $\sigma$ headers of its own best chain, so a decision at tip
$T$ finalizes the block at height $T - \sigma$. It makes no proposal while that would violate
Linearity, and waits for the next block. The proposer may instead propose a window of its best
chain that ends below its tip. No validator can tell whether the headers were the tail of the
proposer's best chain, so honest proposal is behaviour and not a rule.

An honest finalizer votes for a proposal only if it is a valid TFC and its snapshot lies on the
finalizer's own best chain at least $\sigma$ blocks below the tip (the voting rule). The headers
above the snapshot need not lie on the finalizer's chain, since the chain may fork after the
snapshot. The finalizer asks the question before every prevote and precommit for the proposal and
before it adopts the proposal as its valid value. A finalizer for which the answer is no withholds
its vote, and bounded Tendermint proceeds as if the message had not arrived: the timeout votes nil,
and a later evaluation that finds the condition true still votes if the step has not ended. The
question is not asked of a decision. A node accepts a decided TFC on its fat pointer wherever its
snapshot lies.

## Which TFC a block names

An honest miner names, in each block, the latest decided TFC that satisfies the rules on the chain
it extends. Which of two decided TFCs at one BFT height it names is open (see [Fork Choice and Local
Finality](fork-choice.md#two-tfcs-at-one-bft-height)). Naming the parent's TFC is always valid, and
no rule bounds the distance to the snapshot, so this behaviour is the only thing that makes a miner
advance its citation. A miner that builds from a template made before the latest decision names an
older TFC and adds a block of lag to finality.

The miner chooses among valid chains by the rules above and by work, and by nothing else from the
BFT protocol. Any further constraint would let an adversary that has subverted the BFT protocol
steer the best chain in ways the safety argument does not cover. Finality enters chain selection in
one place, through local finality, described on [Fork Choice and Local
Finality](fork-choice.md).

## Reorganizations below the newest snapshot

Let $B$ be the newest decided TFC. Linearity requires every later snapshot to extend its snapshot.
When a node's best chain reorganizes onto a branch that forks below $B$'s snapshot, no TFC after
$B$ can be proposed from that branch, and no block on it can name $B$ or a later TFC, because Last
Final Snapshot would need the snapshot to be an ancestor. Local finality on that branch stays at or
below the fork point, and finality resumes when a chain that contains $B$'s snapshot is the node's
best chain again. Under honest proposal at every block the newest snapshot sits about $\sigma$
blocks below the proposer's tip, so a reorganization slightly deeper than $\sigma$ reaches this
case.

## Finalizer keys

A finalizer is identified by a long-lived cold key under a hash-based signature scheme, which
survives a break of the voting schemes and signs only key rotations. It votes with a hot key, a pair
of an Ed25519 key and an ML-DSA-44 key whose signature is valid only if both parts are, so a break
of one scheme alone forges no vote.

A key rotation replaces the hot key. A finalizer signs it with its cold key and makes it available
to proposers, which carry it in a TFC. It is in force from the next BFT height. A rotation in force
at the height that carries it would make the key that signs a vote depend on which proposal the
vote names, and a thief of the old key would still hold a valid key for every proposal that leaves
the rotation out. Each rotation carries a key number exactly one greater than the last, which limits
a thief of the cold key to the rotations it has already got signed. A finalizer with no hot key in
force has no seat on the roster: otherwise stake retargeted to a new cold key could leave too little
stake able to vote to decide the TFC that carries the key's first rotation, and the BFT chain would
stop for good. A retired hot key keeps its force at every height at which it was in force, so a
second vote signed with it is evidence of equivocation.

The ZIP defines keys and rotations in [Finalizer keys and
signatures](../../zips/draft-shieldedlabs-crosslink-finality.md#finalizer-keys-and-signatures).
Its `TODO` lines list what is undecided, including the encoding of the cold key and signature.
