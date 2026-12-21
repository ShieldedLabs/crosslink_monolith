<div class="draft-bar"><strong><span class="yellow">Unofficial draft.</span> <span class="red">WORK IN PROGRESS.</span> <span class="yellow">Not a proposal.</span></strong></div>
<div class="draft-notice">
<p>This page is written and rewritten automatically, largely by AI coding agents, as Crosslink develops. It changes often and may be incomplete, out of date or wrong. It has not been submitted to the Zcash ZIP process or reviewed by the ZIP Editors, and it is not an official statement or commitment by Shielded Labs. Do not rely on it.</p>
</div>

    ZIP: Unassigned
    Title: Crosslink: Trailing Finality
    Owners: Shielded Labs
    Status: Draft
    Category: Consensus / RPC
    Created: 2026-12-12
    License: MIT


# Terminology

The key words "MUST", "MUST NOT", "SHOULD", "SHOULD NOT", and "MAY" in this document are to be
interpreted as described in BCP 14 [^BCP14] when, and only when, they appear in all capitals.

The term "network upgrade" in this document is to be interpreted as described in ZIP 200.
[^zip-0200]

The character § is used when referring to sections of the Zcash Protocol Specification. [^protocol]

The terms "Mainnet" and "Testnet" are to be interpreted as described in § 3.12 ‘Mainnet and
Testnet’. [^protocol-networks]

The terms "block", "block header", "chain" and "work", and the other proof-of-work terms, are to be
interpreted as defined in the Zcash protocol specification. [^protocol-blockchain]

The terms "finalizer", "voting roster", "rewards roster", "bond", "staking period" and "staking day"
are to be interpreted as defined in Crosslink: Staking [^crosslink-staking].

The terms "slash fork" and "vote namespace" are to be interpreted as defined in Crosslink: Slash
Forks [^crosslink-slash-forks].

The terms "round", "proposer", "quorum" and "equivocation" are to be interpreted as defined in
Crosslink: Bounded Tendermint [^crosslink-bounded-tendermint], which specifies the protocol by which
the finalizers decide.

This ZIP introduces these terms.

Crosslink test network
: The test network that runs Crosslink. It is a separate network from Zcash's Testnet.

Trailing finality certificate (TFC)
: A block of the BFT chain. Decided by the finalizers, it finalizes one snapshot.

BFT chain
: The chain of TFCs, each naming its parent.

BFT height
: A TFC's position in the BFT chain, counted from 0.

Snapshot
: The proof-of-work block a TFC finalizes: the parent of the first header the TFC carries. Written
  $\mathsf{snapshot}(B)$ for a TFC $B$. The snapshot of the genesis TFC is given under [BFT
  genesis](#bft-genesis).

Confirmation depth $\sigma ⦂ \mathbb{N}$
: The number of proof-of-work headers a TFC carries above its snapshot.

Fat pointer
: The field of a proof-of-work block header that names a TFC and carries the finalizer signatures
  that decided it. Written $\mathsf{LF}(H)$ for the TFC that the fat pointer of a block $H$ names.

Cold key, hot key, key rotation, key number
: A finalizer's identity key, its voting key, the signed message that replaces the hot key, and that
  message's sequence number. See [Finalizer keys and signatures](#finalizer-keys-and-signatures).

Decided TFC
: A TFC with a valid fat pointer whose parent is decided; the genesis TFC is decided by
  construction.

Not yet determinable
: The third outcome of judging a TFC or a proof-of-work block, beside valid and invalid: this node
  lacks data that the rule needs, and takes no position until it arrives.

Slash fork activation height
: The field of a TFC that bars a proof-of-work block below that height from naming it.

Local finality $\mathsf{fin}$
: The block a node treats as final; it moves only forward, along the node's best chain.

BFT-final snapshot
: The snapshot of the newest TFC a node knows to be decided.

Activation stages $h_0 ⦂ \mathbb{N}$, $h_1 ⦂ \mathbb{N}$, $h_2 ⦂ \mathbb{N}$
: Three heights that bring the BFT chain into being. See [Activation stages](#activation-stages).

Honest at time $t$
: A node is honest at time $t$ in an execution if it has followed the protocol up to and including
  $t$. A node that an adversary cuts off from the network is not honest.

Prefix Consistency, Prefix Agreement, Final Agreement, one-third bound
: Assumptions about the two subprotocols. See [Model and assumptions](#model-and-assumptions).

Assured Finality, local finalization linearity, finalization safety hazard
: The safety goals of this ZIP and the record of their failure. See [Security
  properties](#security-properties).

The following notation is used. $A \preceq B$ means that block $A$ is an ancestor of block $B$ or
equal to it, and $A \prec B$ that it is a strict ancestor. $A \parallel B$ means $A \preceq B$ or
$B \preceq A$. $\mathrm{lca}(A, B)$ is the newest block that is an ancestor-or-equal of both.
$H\lceil^k$ is $H$ with its last $k$ blocks pruned: the ancestor of a block $H$ that is $k$ blocks
below it, or the genesis block if $H$ is fewer than $k$ blocks above it. It is also written
$\mathsf{prune}_k(H)$. Comparisons of blocks are on the proof-of-work chain unless a TFC is named,
and then on the BFT chain.


# Abstract

Crosslink adds a second chain to Zcash, the BFT chain, whose blocks are decided by finalizers
running bounded Tendermint. Each block of the BFT chain, a trailing finality certificate (TFC),
finalizes one block of the proof-of-work chain, its snapshot, once that block lies under a fixed
number of proof-of-work blocks. Proof-of-work blocks point at TFCs through a fat pointer outside
their header, and TFCs carry proof-of-work headers, so each chain refers to the other. From the two chains
a node derives a fork choice and a local finality: the block it treats as final, which it never
rolls back. A stall of the BFT chain does not stop proof-of-work blocks, rewards or transactions.

This ZIP specifies the TFC and when it is valid, the keys finalizers vote with, the fat pointer and
the block commitment to it, when a proof-of-work block is valid, how a node chooses its
best chain and derives local finality, what wallets and light clients are told about finality, and
how the BFT chain begins. It lets an exchange, a merchant or a bridge treat a transaction as
irreversible on the word of a supermajority of stake, and not on a confirmation depth chosen by
guesswork.

Finality adds no data about shielded transactions to the chain. It publishes which finalizers signed
each TFC and when each rotated its voting key, and a wallet that asks a node about the finality of a
transaction tells that node it is interested in it.


# Motivation

Proof of work gives Zcash probabilistic finality only: the deeper a block, the less likely a
reorganization removes it, and no depth makes removal impossible. A transaction that an exchange, a
merchant or a bridge must treat as irreversible is accepted today at a depth chosen by guesswork,
and the cost of a deep reorganization to an attacker with enough hash rate is bounded by that hash
rate and not by anything the protocol commits.

A finality layer lets a node and its users treat a block as final once finalizers holding a
supermajority of stake have signed for it. A node that has treated a block as final does not follow
a chain that excludes it, whatever that chain's work. Proof of work keeps ordering transactions and
issuing the coin; the finalizers add a second, independent set of signers whose agreement a
reorganization would have to contradict.

The two chains refer to each other so that neither can finalize something the other does not hold. A
TFC finalizes a block only after that block has $\sigma$ proof-of-work confirmations, so the
finalizers never finalize a block that proof of work itself has not already buried. A proof-of-work
block cites the newest TFC it knows, so the work that follows a decision commits to it.

Finality that depends on a minority of the system staying live would be a weaker thing than the coin
it protects. This ZIP therefore does not let a stall of the BFT chain stop proof-of-work blocks,
rewards or transactions; a stall leaves local finality where it is.


# Privacy Implications

Finalizer keys, signatures and fat pointers are public. They reveal which finalizers signed which
TFC, and when each finalizer rotated its voting key, and nothing about shielded transactions.

Finality status of a block or transaction is a fact about the chain and is the same for every node
that asks, up to what the node has seen. A wallet that asks a node whether a particular transaction
is final tells that node it is interested in that transaction. A wallet that asks for its finality
status at a time that correlates with a transaction it made leaks that correlation to the node it
asks, in the same way that asking for the transaction itself does.

The block commitments field binds the fat pointer. A full node sees it in the block; a light client
sees it when a server supplies it with the header. Both can then see the signers of the TFC it
names, whose identities are already public on the BFT chain.

A light client's request for a TFC, or for the roster of a BFT height, names a public object of the
chain and no wallet data; it reveals no more than a request for a block header does, namely that a
client of this network is asking.


# Requirements

- A TFC finalizes a proof-of-work block only after that block has $\sigma$ confirmations in the
  proposer's view.
- Final snapshots move forward along one proof-of-work chain.
- Every node derives the same roster for a BFT height from proof-of-work state alone.
- A node never rolls back its local finality.
- Block production, and the issuance of the coin, continue while finality stalls.
- Finalizer signatures resist quantum computers.
- A node that holds only proof-of-work headers can check that a fat pointer is valid, given the
  roster of its BFT height.
- Two honest nodes' local finalities are prefix-compatible: one is an ancestor of the other, or they
  are equal.
- A change to the finalizers' voting keys takes effect without a network upgrade.
- Whether a TFC or a proof-of-work block is valid is a function of chain data alone: two nodes
  holding the same data agree. A node that lacks data judges neither way and waits.
- A block has one identity, the proof-of-work hash, whatever fat pointer accompanies it.


# Non-requirements

- The proof-of-work chain is not bounded in how far it runs ahead of finality.
- Consensus does not read local finality; it differs between honest nodes.
- A node does not follow the heaviest chain unconditionally. A node whose local finality excludes a
  heavier chain stays on its own.
- A TFC is not produced at a fixed rate. A BFT height can wait indefinitely for a proposal that a
  majority of honest finalizers will vote for.
- Local finality is not a guarantee of liveness: a node that has finalized a block on a branch that
  the rest of the network abandons does not rejoin it by itself.
- The roster is not a property of finality. Which finalizers are on it, how stake is delegated and
  how rewards are paid are specified in Crosslink: Staking [^crosslink-staking].
- The distance between the best tip and local finality is not bounded, and no rule restricts blocks
  by it.
- The depth to which a node can reorganize its best chain is a behaviour of Zcash nodes that this
  ZIP does not change.


# Specification

## Overview

Two chains refer to each other.

- The proof-of-work chain is Zcash's, with a fat pointer added to each block. All ledger
  state, including bonds and rosters, lives on it.
- The BFT chain is a sequence of TFCs, one per BFT height. Each TFC names its parent TFC, carries
  exactly $\sigma$ proof-of-work headers, and finalizes the parent of the first of them.

The finalizers decide each TFC with bounded Tendermint (Crosslink: Bounded Tendermint
[^crosslink-bounded-tendermint]). Their stake and identities come from bonds on the proof-of-work
chain (the rosters [^crosslink-staking-rosters]).

A proof-of-work block refers to a TFC by hash, with the signatures that decided it. A TFC cannot
contain its own signatures, and a TFC carries proof-of-work headers, so the reference is by hash.

A node holds a best proof-of-work chain, chosen by Fork choice, and a local finality that only moves
forward along it. A decision of the BFT chain does not move local finality by itself. It moves only
when a block on the node's best chain cites the decision and the snapshot is buried at least
$\sigma$ deep on that chain.

The sections below give, in order: the TFC and its validity; the keys finalizers vote with; honest
voting; the fat pointer and how a block carries it; the validity of proof-of-work blocks;
fork choice and local finality; what the ledger reads from finality; what wallets are told; and how
the BFT chain begins.

## Model and assumptions

The rules below, and the safety goals under [Security properties](#security-properties), refer to
executions. An execution is the complete set of events, the messages sent and received and the
decisions taken by nodes, of one run from its initiation up to a given time. Times are totally
ordered and start at 0. $\mathit{best}_i^t$ and $\mathsf{fin}_i^t$ are the best chain and the local
finality of node $i$ at time $t$, and $\mathit{best}_i^0 = \mathsf{fin}_i^0$ is the genesis block.
Where a rule has no need of a node or a time, they are left out.

Messages can be delayed or dropped without bound; each is received at most once; and a message is
authenticated as coming from its sender wherever a protocol needs that. Neither synchrony nor
partial synchrony is assumed. A property below is claimed for every execution that satisfies its
assumptions, and whatever probability the assumptions fail with passes to the conclusion unchanged.

### The proof-of-work subprotocol

- Whether a proof-of-work block is valid depends only on the block and its ancestors, and a block is
  valid only if its parent is. Every consensus rule of Zcash on transactions and on block height is
  as Zcash defines it. A chain a node holds keeps its whole ancestry, so this ZIP never reorders,
  removes or rewrites a transaction.
- A proof-of-work header can be checked for valid proof of work and for the difficulty and time that
  its position requires, from headers alone.
- The score of a chain is its total work, and it rises with every block. A node chooses its best
  chain by [Fork choice](#fork-choice).
- A producer can extend a valid chain only if it wins a random draw, in proportion to its hash rate.
- Unless an adversary censors what a node learns, it is hard to make the node switch to a chain
  whose last common ancestor with its previous best chain is more than $\sigma$ blocks below the tip
  of that best chain.

Crosslink assumes of the proof-of-work subprotocol one of two properties, according to the goal
(see [Security properties](#security-properties)). Neither is assumed of the BFT subprotocol.

- **Prefix Consistency** at depth $\sigma$. For all times $t \le u$ and all nodes $i$ and $j$,
  possibly the same, such that $i$ is honest at $t$ and $j$ is honest at $u$:
  $\mathit{best}_i^t\lceil^{\sigma} \preceq \mathit{best}_j^u$.
- **Prefix Agreement** at depth $\sigma$. For all times $t$ and $u$ and all nodes $i$ and $j$ such
  that $i$ is honest at $t$ and $j$ is honest at $u$:
  $\mathit{best}_i^t\lceil^{\sigma} \parallel \mathit{best}_j^u\lceil^{\sigma}$. That is, honest
  nodes agree on their confirmed prefixes, whenever they look, with only the caveat that one may
  have seen more of the chain than the other.

Prefix Consistency compares the $\sigma$-pruned chain of one node with the unpruned chain of the
other, and holds of a protocol in which a block $\sigma$ deep stays in every honest node's chain
from then on. Prefix Agreement is its consequence for two nodes that each look at their own pruned
chain.

### The BFT subprotocol

- The TFCs a node holds form a tree rooted at the genesis TFC. Whether a TFC is valid depends only
  on the TFC and its ancestors, and a TFC is valid only if its parent is (see [Validity of trailing
  finality certificates](#validity-of-trailing-finality-certificates)).
- At each BFT height the finalizers on the voting roster hold voting units, one for each unit of
  stake at that height. A voting unit is cast for a TFC when the TFC is valid and a precommit for it,
  signed by the unit's holder, exists. A TFC is decided when more than two thirds of the units have
  been cast for it, and its fat pointer is the proof.
- A voting unit is cast non-honestly for a height if it is cast by someone other than its holder
  (key compromise, or a flaw in the voting protocol); or it is cast for two different TFCs at that
  height; or its holder, following the honest voting rules and the view it had, should not have cast
  it.
- A TFC is final in its own context: a decided TFC and its ancestors are final, and nothing
  later is needed to make them so. Finality of a TFC does not depend on the TFC that follows it.

Crosslink assumes of the BFT subprotocol one of two properties, again according to the goal.

- **One-third bound on non-honest voting.** For every BFT height, strictly fewer than one third of
  its voting units are ever cast non-honestly. It counts every ballot of the whole execution,
  including a ballot signed long afterwards with a key that was compromised later, for a height
  long finished. A finalizer's hot keys therefore have to stay secret for good, and a retired hot
  key has to be securely deleted.
- **Final Agreement.** For all decided TFCs $C$ and $C'$ that nodes have held at times when they were
  honest, $C \parallel C'$. The decided TFCs of an execution lie on one chain.

Bounded Tendermint gives Final Agreement under the one-third bound, and Final Agreement can fail
from the moment the bound is broken, at any time of the execution. Bounded Tendermint is safe with
no assumption about message delivery, which is why the model assumes none.

## Security properties

The goals of this ZIP are properties of $\mathsf{fin}$. A node reports a block as final exactly when
it is an ancestor of $\mathsf{fin}$ or equal to it (Rule S1).

- **Local finalization linearity.** A node $i$ has it up to time $t$ if $\mathsf{fin}_i^r \preceq
  \mathsf{fin}_i^s$ for all times $r \le s \le t$: its local finality never rolls back. Rule L1
  gives it by construction.
- **Assured Finality.** For all times $t$ and $u$ and all nodes $i$ and $j$, possibly the same,
  such that $i$ is honest at $t$ and $j$ is honest at $u$: $\mathsf{fin}_i^t \parallel
  \mathsf{fin}_j^u$. With $i = j$ it is local finalization linearity, so Assured Finality implies
  it. The converse fails: linearity on each node does not give agreement between nodes.
- **Finalization safety hazard.** When a node updates $\mathsf{fin}$ (Rule L1) and the new candidate
  conflicts with $\mathsf{fin}$, neither being an ancestor of the other, the two are on different
  forks. That can happen only if the assumptions that Assured Finality needs have failed, and the
  node records it under Rule L1. The record holds $\mathit{best}$ and the history of updates of
  $\mathsf{fin}$ from the last one that was an ancestor of the candidate.

Crosslink aims for Assured Finality under either of two sets of assumptions, each sufficient alone.

1. Prefix Agreement of the proof-of-work subprotocol at depth $\sigma$, with nothing assumed of the
   BFT subprotocol.
2. Final Agreement of the BFT subprotocol, with nothing assumed of the proof-of-work subprotocol.

The rules that carry these goals are Tail Confirmation, Linearity, Valid Context, Extension, Last
Final Snapshot, the candidate with its clamp, and the voting rules. The [Security
argument](#security-argument) says what is shown from them and what is not yet written.

## Trailing finality certificates

A TFC has these fields.

- A version.
- A BFT height.
- The fat pointer to its parent TFC. The genesis TFC has none.
- Exactly $\sigma$ proof-of-work headers, deepest first.
- The slash forks the TFC activates, in order of activation height (slash forks in trailing finality
  certificates [^crosslink-slash-forks-slash-forks-in-trailing-finality-certificates]).
- The slash fork activation height: the activation height of the newest slash fork in force.
- The key rotations the TFC carries.

The hash of a TFC identifies it. Finalizers vote for that hash. A TFC's BFT height is one more than
its parent's, and the genesis TFC has height 0. The hash covers every field, so a vote for a TFC is
a vote for its headers, its slash forks, its slash fork activation height and its rotations, and a
block producer chooses only which precommits a fat pointer carries, never what the TFC holds.

The hash is a keyed BLAKE3 hash of the serialized TFC, 32 bytes long. The key is the 32-byte output
of BLAKE3's key-derivation mode over empty input, with a context string that names the use.

TODO: The final context string of the TFC hash key.

A TFC's version is never below its parent's, and is at most the highest version this ZIP defines.
Version 2 has the fields above except the key rotations. Version 3 adds the key rotations. A TFC of
version 2 carries no rotations, and a node that holds only version 2 TFCs has no hot key in force
beyond those of the bootstrap configuration (see BFT genesis).

### Encoding of a trailing finality certificate

All integers are little-endian. The fields of a TFC are written in this order.

| Field | Size | Type | Meaning |
|---|---|---|---|
| Version | 4 | unsigned integer | The TFC version. |
| BFT height | 4 | unsigned integer | The height of this TFC, counted from 0. |
| Parent fat pointer | variable | fat pointer | The fat pointer to the parent TFC, as under Fat pointer. In the genesis TFC, the null fat pointer. |
| Reserved | 4 | unsigned integer | Zero. |
| Header count | 4 | unsigned integer | The number of carried headers; equal to $\sigma$. |
| Headers | variable | headers | The carried headers, deepest first. Each is a proof-of-work block header, as under Block header encoding. |
| Slash fork count | 1 | unsigned integer | The number of slash forks the TFC carries. |
| Slash forks | variable | slash forks | Each slash fork in order of activation height. See below. |
| Slash fork activation height | 8 | unsigned integer | The height below which no proof-of-work block names this TFC. |
| Key rotations | variable | key rotations | Version 3 only. The rotations the TFC carries, sorted by cold key. TODO: encoding. |

A slash fork is written as

| Field | Size | Type | Meaning |
|---|---|---|---|
| Activation height | 8 | unsigned integer | The proof-of-work height $A$ at which it activates. |
| BFT height | 8 | unsigned integer | The BFT height from which it takes effect; $2^{64} - 1$ for a slash fork that acts on the proof-of-work chain only. |
| Finalizer count | 4 | unsigned integer | The number of finalizers it terminates, from 1 to $\mathsf{MAX\_TERMINATED} ⦂ \mathbb{N}$. |
| Terminated finalizers | 96 each | finalizer address | Each as 32 bytes of finalizer key followed by 64 bytes of that key's signature consenting to act as a finalizer (finalizers [^crosslink-staking-finalizers]), in ascending order of key (the slash fork rules [^crosslink-slash-forks-slash-fork-rules]). |

The slash fork fields and the slash fork activation height are present from version 2. The encoding
is canonical: a TFC is valid only if re-encoding its decoded fields gives exactly the bytes
received, so trailing bytes make it invalid. The BFT height is 4 bytes in a TFC and 8 bytes in a fat
pointer, a vote and a slash fork; a BFT height above $2^{32} - 1$ has no TFC.

Bounds a decoder enforces before it allocates: the header count equals $\sigma$ (the field is kept
so a decoder can refuse early); the slash fork count is at most 255, by its width; the finalizer
count of a slash fork is at most $\mathsf{MAX\_TERMINATED}$, a constant of Crosslink: Slash Forks
[^crosslink-slash-forks-constants]. A TFC is at most $\mathsf{MAX\_PROPOSAL\_SIZE} ⦂ \mathbb{N}$
bytes (Crosslink: Bounded Tendermint [^crosslink-bounded-tendermint]), since it is the proposal's
value.

TODO: The encoding of rotations in a version 3 TFC, and of finalizer addresses in a slash fork, under the post-quantum scheme.

TODO: Which rotations a proposer includes when they do not all fit under $\mathsf{MAX\_PROPOSAL\_SIZE}$.

### Snapshots and confirmation depth

The snapshot of any TFC other than the genesis TFC is the parent of the first header it carries. The
$\sigma$ carried headers are therefore the confirmations above the snapshot, and the snapshot is not
among them. A TFC names its snapshot by the parent hash of its deepest header and does not carry the
snapshot's height; a node that needs the height asks its chain.

Formally, for a TFC $B$ that carries headers $b_1, \dots, b_\sigma$, deepest first, let
$\mathsf{snapshot}(B)$ be the block whose hash is the parent hash of $b_1$. The headers are a chain
of descendants of $\mathsf{snapshot}(B)$: $b_1$ names it as its parent and each $b_{i+1}$ names
$b_i$.

A proposal at tip $T$ of the proposer's best chain carries headers $T - \sigma + 1$ through $T$, so
its snapshot is $T - \sigma$. The snapshot of each TFC is therefore $\sigma$-confirmed in the
proposer's view by construction.

For example, with $\sigma = 4$, a proposer whose best chain has its tip at height 100 carries the
headers at heights 97, 98, 99 and 100. The snapshot is the block at height 96. A finalizer whose
best chain contains that block and has its tip at height 100 or above votes for the proposal, and
one whose tip is at height 99 does not yet.

The snapshot is a block of the proof-of-work chain that the TFC does not contain, and the carried
headers are not blocks the validator needs to hold. They are the proposer's view at proposal time,
and proof of work may orphan them later.

| Constant | Value |
|---|---|
| $\sigma$ | Mainnet: TODO. Crosslink test network: 4. |

TODO: How is the value of $\sigma$ chosen for Mainnet?

### Finalizer keys and signatures

A finalizer is identified by a long-lived cold key. The cold key signs with a hash-based signature
scheme (BLINCS), which rests on hash functions alone and so survives a break of the hot signature
schemes. It signs key rotations and nothing else. The cold key is the finalizer's identity: bonds
are delegated to it (finalizers [^crosslink-staking-finalizers]), rosters list it, and slash forks
terminate it.

A finalizer votes and signs proposals with a hot key. A hot key is a pair of keys, one Ed25519 and
one ML-DSA-44. A signature by a hot key consists of a signature under each, and is valid only if
both are valid. A break of one scheme alone therefore forges nothing. No signature scheme that uses
floating-point arithmetic is used. A finalizer holds one hot key in force at each BFT height. Two
votes at one height under different hot keys are equivocation, judged by finalizer and not by key
(equivocation [^crosslink-bounded-tendermint-equivocation]).

| Key or signature | Size in bytes |
|---|---|
| Ed25519 public key | 32 |
| Ed25519 signature | 64 |
| ML-DSA-44 public key | 1,312 |
| ML-DSA-44 signature | 2,420 |
| Hot key | 1,344 |
| Hot signature | 2,484 |

TODO: Sizes and encodings of the cold key and the cold signature.

A key rotation consists of

- the cold key,
- a key number,
- the replacement hot key, and
- a signature by the cold key over, in this order, a fixed namespace string, the network, the
  protocol version, the cold key, the key number and the replacement hot key.

The network and the namespace string are signed and not stored. The network is signed so that a
rotation made on one network is not valid on another, and the signature covers every field so that
an old signed hot key cannot be attached to a new key number. Key number 1 is a finalizer's first
rotation. Each later rotation has a key number exactly one greater than the last one in force. The
key number is a 64-bit unsigned integer. A finalizer with no rotation has no hot key in force.

TODO: The namespace string, the network identifier and the version as signed.

A TFC carries key rotations. A TFC MUST NOT carry more than one rotation for a finalizer, and MUST
list its rotations sorted by cold key. A rotation is valid only if

1. its cold signature is valid under its cold key,
2. its key number is exactly one more than the key number of the finalizer's last rotation in force,
   or is 1 if there is none, and
3. its cold key is on the voting roster of the TFC's BFT height, or would be on it were every
   finalizer counted whether or not it has a hot key in force (the voting roster
   [^crosslink-staking-voting-roster]).

A TFC that carries an invalid rotation is invalid.

A rotation in a TFC at BFT height $H$ is in force from BFT height $H + 1$. Votes at height $H$,
including every prevote and precommit on the TFC that carries the rotation, on any other proposal of
that height and in every round, are signed with the key in force before it. The rotations of TFCs at
heights below $H$ are in force at $H$, in the order of the TFCs.

The voting roster counts a finalizer only if its cold key has a hot key in force. The hot keys of
the first roster come from the network's bootstrap configuration (see BFT genesis). A finalizer that
no bond has named and no rotation has given a hot key to is not on the roster.

A fat pointer or a proposal at BFT height $H$ is checked against the hot keys in force at $H$. The
state of rotations is, for each cold key, its last key number and, for each of its hot keys, the BFT
height from which it was in force. It is a function of the decided TFCs alone, and it never rolls
back, because decided TFCs do not revert. A node rebuilds it by replaying the decided TFCs in order,
and keeps it for as long as it needs to check old fat pointers and old evidence of equivocation. A
checkpoint of a node's state includes it.

A rotation is revoked by a later one. Until a decided TFC carries the later rotation, which is one
TFC or two while the BFT chain is live, a thief that holds the old hot key can still sign votes with
it. A BFT height that is stalled cannot change its keys, since the quorum of a height has to be
fixed before the height begins. A retired hot key keeps its force at every height at which it was in
force, and a second vote that it signs at such a height is valid evidence of equivocation.

A proposer carries rotations and does not sign them. A finalizer that wants a rotation to take
effect signs it with its cold key, makes it available to proposers, and keeps voting under the old
key until a decided TFC holds it. A rotation in a proposal that is not decided counts for nothing. A
proposer SHOULD include every valid rotation it holds, up to the limit on the size of a TFC.

A TFC carries at most one rotation per finalizer, so the roster size caps the rotations of one TFC,
and a finalizer rotates at most once per BFT height. A finalizer that has lost its hot key keeps its
seat and its stake counts toward the quorum, but it casts no votes until a TFC carries a rotation
signed by its cold key.

TODO: Does a hot key have a maximum lifetime, so that a key that is never rotated is retired?

TODO: How is a finalizer's identity written as an address under the post-quantum keys?

### Validity of trailing finality certificates

Notation for a TFC $B$ with parent $P$: $\mathsf{ht}(B)$ is its BFT height, $\mathsf{ver}(B)$ its
version, $\mathsf{pfp}(B)$ its parent fat pointer, $b_1, \dots, b_\sigma$ its carried headers,
$\mathsf{snapshot}(B)$ the block that $b_1$ names as its parent, $\mathsf{saf}(B)$ its slash fork
activation height, and $\mathsf{SF}(B)$ the slash forks it carries. $\mathsf{hash}(B)$ is its hash.
A TFC $B$ other than the genesis TFC is valid, beside the rules of bounded Tendermint, only if all
of the following hold. They are objective: every validator checks the same bytes the same way,
whatever its own best chain.

1. **Chain.** $\mathsf{ht}(B) = \mathsf{ht}(P) + 1$, and $\mathsf{pfp}(B)$ is a valid fat pointer
   for $P$ that names $\mathsf{hash}(P)$. Every validator checks $\mathsf{pfp}(B)$ against the
   roster of height $\mathsf{ht}(P)$.
2. **Version.** $\mathsf{ver}(B) \ge \mathsf{ver}(P)$, and $\mathsf{ver}(B)$ is a version this ZIP
   defines. A TFC below version 3 carries no key rotations.
3. **Tail Confirmation.** $B$ carries exactly $\sigma$ headers, and for every $1 \le i \le \sigma$:
    - $b_i$ names $b_{i-1}$ as its parent, with $b_0 = \mathsf{snapshot}(B)$;
    - $b_i$ has valid proof of work as Zcash defines it for a header (a well-formed difficulty
      threshold within the network's limit, a hash below it, a valid Equihash solution); and
    - $b_i$ carries the difficulty threshold and a time that a block at its position on the chain
      ending at $\mathsf{snapshot}(B)$ requires under Zcash's difficulty adjustment and
      median-time-past rules.
4. **Linearity.** $\mathsf{snapshot}(P) \prec \mathsf{snapshot}(B)$, strictly. If $P$ is the genesis
   TFC, $\mathsf{snapshot}(P) \preceq \mathsf{snapshot}(B)$.
5. **Key rotations.** Every rotation in $B$ is valid, as under Finalizer keys and signatures.
6. **Slash forks.** $\mathsf{SF}(B)$ is the slash forks that the network's schedule gives for
   $\mathsf{ht}(B)$, in order of activation height (slash forks in trailing finality certificates
   [^crosslink-slash-forks-slash-forks-in-trailing-finality-certificates]). If $\mathsf{SF}(B)$ is
   not empty, $\mathsf{saf}(B)$ is the greatest activation height in it and
   $\mathsf{saf}(B) \ge \mathsf{saf}(P)$. Otherwise $\mathsf{saf}(B) = \mathsf{saf}(P)$.
7. **Encoding.** The bytes of $B$ are canonical (see Encoding of a trailing finality certificate),
   and $B$ is at most $\mathsf{MAX\_PROPOSAL\_SIZE}$ bytes.

Judging a TFC has three outcomes: valid, invalid, or not yet determinable by this node. A rule that
reads only the bytes of $B$ (Version, Encoding, the header count, the proof of work of each header,
the linkage of the headers, the rotations' own signatures, and the slash forks against the schedule)
gives valid or invalid at once. A rule that reads chain data the node may lack gives not yet
determinable until the node holds it: the snapshot of $B$ and of $P$ and their ancestry (Tail
Confirmation's difficulty and time, Linearity), and the roster of $\mathsf{ht}(P)$ (Chain). Once the
data is held the outcome is valid or invalid for good, for the data is fixed by the bytes of the
blocks.

The genesis TFC has height 0, a null parent fat pointer and $\mathsf{saf}$ equal to the greatest
activation height among the slash forks it carries, or 0 if none. It is valid only if it is the
genesis TFC the node derives (see BFT genesis), and its decision needs no votes.

A validator MUST hold $\mathsf{snapshot}(B)$, with its ancestry, to judge $B$, and does not need the
blocks behind the carried headers, which proof of work may orphan. A TFC whose snapshot, or whose
parent's snapshot, the validator does not hold is not yet determinable: the validator takes no
position until the block arrives. A TFC that fails a rule on its own bytes is invalid without
waiting.

A validator SHOULD order its checks so that the work an adversary can cause is bounded by the proof
of work the adversary has done. It first runs every rule that reads only the bytes of $B$, including
the proof of work of each carried header, which costs one hash and one Equihash verification and
needs no block. It then checks that the headers link to a snapshot on a chain it holds, with the
difficulty and time that chain requires. Only then does it fetch or validate any block it does not
hold, and the headers it fetches for are by then known to carry valid work. A proposal whose headers
link to no chain the validator holds may be dropped or given low priority; if the proposer was
honest, other validators that are synchronized will vote for it. By Linearity, a validator has to
follow one proof-of-work chain for a given chain of TFCs, which with agreement of the BFT chain and
an adversary with a minority of hash rate is one chain with short side branches.

The consequence of Linearity for a chain of TFCs is [Rule C4](#conflicting-trailing-finality-certificates).

Whether $\mathsf{snapshot}(B)$ is $\sigma$ deep on the validator's own best chain is not part of
validity. A validator accepts a decided TFC on its fat pointer wherever its snapshot lies. The
honest-voting rule below carries that condition, because validity is the same for every validator
and a node's best chain is not.

### Voting on trailing finality certificates

Validity is the same for every validator. Whether a finalizer votes for a valid proposal depends on
what it has seen. Let $\mathit{best}$ be a finalizer's best chain, with tip $T$. The finalizer votes
for a proposal $B$ at a moment only if

- **Valid proposal criterion.** $B$ is a valid TFC (see Validity of trailing finality certificates),
  and
- **Confirmed best-chain criterion.** $\mathsf{snapshot}(B)$ is in $\mathit{best}$ at depth at least
  $\sigma$, that is, $\mathsf{snapshot}(B) \preceq T\lceil^{\sigma}$.

A finalizer for which $B$ is not yet determinable, or that does not hold $\mathsf{snapshot}(B)$,
does not vote for $B$.

1. **Asked before every vote.** The finalizer evaluates the conditions before every prevote for $B$,
   before every precommit for $B$, and before it adopts $B$ as its valid value in a round, each time
   anew.
2. **Withholding.** A finalizer for which the condition is false does none of these. Bounded
   Tendermint proceeds as if the messages that call for the vote had not arrived: the timeout of the
   step votes nil, and a later evaluation that finds the condition true votes for $B$ if the step
   has not ended.
3. **Decisions.** The condition is not asked of a decision. A node decides on a quorum of precommits
   for a valid TFC wherever its snapshot lies (decisions [^crosslink-bounded-tendermint-decisions]).

#### Honest proposal

A proposer SHOULD set the headers of its proposal to the last $\sigma$ headers of its own best
chain, $T\lceil^{\sigma}$ being the snapshot, and SHOULD make no proposal while that would violate
Linearity, until its best chain changes. It MAY propose a window of $\mathit{best}$ that ends below
its tip. Validators do not check any of this.

TODO: A liveness argument for strict Linearity. A proposer whose best chain offers no fresh headers beyond the previous snapshot waits for the next proof-of-work block, and bounded Tendermint's timeouts carry the wait.

## Block format

### Fat pointer

A fat pointer names a TFC and proves that it was decided. It consists of

- the hash of the TFC,
- its BFT height,
- the round of bounded Tendermint in which it was decided, and
- the signatures of the finalizers whose precommits decided it, each naming its signer.

The signatures are over the precommit vote for the TFC, followed by the vote namespace of its BFT
height unless that is all zero (votes [^crosslink-bounded-tendermint-votes], the vote namespace
[^crosslink-slash-forks-vote-namespace]). Let $V$ be the voting roster of the BFT height $H$ of the
TFC (the voting roster [^crosslink-staking-voting-roster]) and $S$ the sum of the stakes of its
members, as the roster fixes them at that height. A fat pointer for a TFC at height $H$ is valid
only if all of the following hold.

1. Its BFT height is $H$, and its round has the precommit bit set.
2. The signers are members of $V$, with no member twice, and they appear in the order of $V$: by
   stake, largest first, with ties going to the larger finalizer key. Duplicates, strangers and
   disorder are refused together.
3. The stake of the signers is at least $\lfloor 2S/3 \rfloor + 1$, that is, more than two thirds of
   $S$.
4. Every signature is valid under the hot key of its signer in force at $H$, over the precommit vote
   for the TFC's hash at $H$ and the round the fat pointer names, followed by the vote namespace of
   $H$ unless that is all zero.
5. It has no more signatures than $V$ has seats.

If $S$ is 0, because $V$ is empty, the only valid fat pointer is the one for the genesis TFC.

The round is the round whose precommits the pointer carries. It is not required to be the round in
which any particular node decided: a value can gather a quorum of precommits in more than one round,
nodes keep the certificate they assembled, and every such certificate is valid. Two fat pointers for
one TFC that name different rounds or carry different signers are both valid, and name the same TFC.

A fat pointer has a variable number of signatures, and any set of signers that satisfies the rules
is valid, including supersets of a minimal quorum. A miner that holds more precommits than a quorum
MAY include them all.

A certificate does not carry the public keys of its signers. It names each signer by its position in
$V$, and the keys come from the roster and from the rotations in force at $H$. Hot public keys are
1,344 bytes, and carrying them would double a certificate.

The null fat pointer names no TFC. It is all zero bytes in its fixed part, with no signatures. The
fat pointer that names the genesis TFC has height 0 and round 0 and no signatures: the genesis TFC
is decided without votes, and is valid by construction when it is the genesis TFC the node derives.

A TFC stands as decided on one valid fat pointer; further fat pointers for the same TFC change
nothing.

The fixed part of a fat pointer is

| Field | Size | Type | Meaning |
|---|---|---|---|
| TFC hash | 32 | bytes | The hash of the TFC. |
| BFT height | 8 | unsigned integer | The BFT height of the TFC. |
| Round | 4 | unsigned integer | The round that decided it, with its highest bit set. The bit marks the vote as a precommit; the other 31 bits are the round. |

The signatures follow the fixed part, preceded by their number as a 2-byte unsigned integer. A
decoder refuses a number above the seats of the largest roster the network allows, before it reads
the signatures, and the roster rule (5 above) is then checked against the roster of the BFT height.

TODO: Byte encoding of the signer positions and the signatures under the post-quantum scheme, and the size of the signature entry (2,484 bytes of hot signature each).

### Block header encoding

The block header is a Zcash block header (§ 7.6 ‘Block Header Encoding and Consensus’
[^protocol-blockheader]): its Equihash input followed by its Equihash solution. It holds no fat
pointer, and a miner's hardware sees the same input as for Zcash. The block carries its fat pointer
outside the header, and the block commitments field binds the two. The fat pointer counts against
the block size limit as Zcash defines it, as any other serialized byte of the block.

A block that carries no fat pointer holds the null fat pointer, so by Extension it can follow only a
parent whose pointer is null.

#### Fat-pointer history commitment under the proposed next upgrade

Under a proposed future upgrade with no activation height yet, a proof-of-work
block commits to an append-only, branch-local history of the fat-pointer
certificates actually cited by blocks on that branch. The tree has depth 32.
Each non-null certificate contributes one leaf the first time it is cited on
that branch. Repeating the parent's exact certificate adds no leaf. A branch
may skip TFC heights; skipped certificates contribute no leaves. A null
citation is allowed only while the history is empty.

For an active block, the Crosslink input to ZIP 244 is
H(pow_fat_pointer_history_root || ZERO_32). The block commitment is
H(history_root || auth_root || crosslink), using ZIP 244's existing
ZcashBlockCommit personalization for the outer hash. The history root
occupies the Crosslink input, and the zero terminator is inside that input.
The fat pointer remains outside the Zcash header.

Each leaf is H(tfc_digest || height || round || bitmap || signature_digest).
The vote's 44-byte fixed part supplies the TFC digest, height and precommit
round word in little-endian encoding. The 32-byte bitmap marks each signer
in the voting roster's order, with seat zero in bit zero of the first byte.
signature_digest is BLAKE2b-256 over the ordered Ed25519 signatures using
ZcashCLFatPtrSig. Leaf hashes use ZcashCLFPLeafV01. Internal PoW nodes use
ZcashCLPoWFPNode, and the unoccupied leaf is 32 zero bytes. These domains
produce the padded root of a depth-32 binary tree.

Separately, a version-3 TFC carries the root of the BFT certificate history
through its immediate predecessor. That predecessor is the exact fat pointer
in the TFC body, including its signer set. Its tree uses the same leaf
encoding and ZcashCLBFTFPNode for internal nodes. The TFC root is
authenticated by the signatures over the TFC. PoW and BFT trees can have
different roots when valid certificates for the same TFC use different signer
sets. The first version-3 TFC starts a new BFT history at the upgrade
boundary. No prior certificate is silently backfilled.

TODO: Set the activation height, finalize the post-quantum signature encoding,
and specify consensus proof openings before activating this commitment.

TODO: Where in the block the fat pointer is carried, and how a block marks that it carries one (GitHub issue #550).

### Block commitments

The block commitments field commits to the fat pointer as well as to what ZIP 244 specifies
[^zip-0244]. For a block with the null fat pointer the field is ZIP 244's block commitments. For a
block with a non-null fat pointer, it is the BLAKE2b-256 hash, personalized with a 16-byte string,
of the following 64 bytes.

- ZIP 244's block commitments for the block, computed as for a block with a null fat pointer.
- The fat pointer commitment: the BLAKE2b-256 hash, personalized with a 16-byte string, of the 44
  bytes of the fixed part of the fat pointer, the signer digest and the signature digest.
- The signer digest is the BLAKE2b-256 hash, personalized with a 16-byte string, of the 2-byte
  signer count followed by each signer identifier in pointer order.
- The signature digest is the BLAKE2b-256 hash, personalized with a 16-byte string, of the
  signatures alone in pointer order.

TODO: The three 16-byte personalization strings of the block commitments field.

A verifier of ZIP 221 [^zip-0221] or ZIP 244 [^zip-0244] data therefore needs only the fat pointer
commitment beside what it reads from those ZIPs. The fat pointer commitment opens with the fixed
part, so a light client that wants the TFC hash, height and round needs the signer and signature
digests, without the signers or signatures.

### Block hashes

The hash of a block is the double SHA-256 hash of its header, as in Zcash. One proof of
work therefore has one block hash, whatever fat pointer accompanies it, and the block commitments
bind the fat pointer. This hash is the one a block's child names as its previous block, the one a
TFC's first header names as its snapshot, and the one a TFC's carried headers name between
themselves.

### Validity of proof-of-work blocks

Let $\mathsf{rank}(H)$ be 0 if the fat pointer of a block $H$ is null, and otherwise one more than
the BFT height of the TFC it names. Beside the consensus rules of Zcash, a proof-of-work block $H$
with parent $P$ is valid only if all of the following hold.

1. **Activation.** If the height of $H$ is at most $h_2$, its fat pointer is null.
2. **Valid Context.** If its fat pointer is not null, it is a valid fat pointer (see Fat pointer)
   for a TFC that is decided, that is, a valid TFC with a valid fat pointer and a decided parent.
3. **Extension.** $\mathsf{LF}(P) \preceq \mathsf{LF}(H)$ among the TFCs, ordered by the parent
   hashes their fat pointers name, with the null pointer below every TFC. A block with the null
   pointer therefore never follows a parent with a non-null one, and a block never names an earlier
   TFC than its parent does. Where the TFCs form one chain this is
   $\mathsf{rank}(H) \ge \mathsf{rank}(P)$. Where two TFCs exist at one BFT height, a block whose
   parent names one of them satisfies Extension only by naming that TFC or a descendant of it; it
   does not name the other.
4. **Last Final Snapshot.** If its fat pointer is not null,
   $\mathsf{snapshot}(\mathsf{LF}(H)) \preceq H$. The snapshot lies on the chain of $H$; it is not
   $H$ itself, since a TFC names a block that exists before it.
5. **Slash fork activation height.** If its fat pointer is not null, the height of $H$ is at least
   the slash fork activation height of $\mathsf{LF}(H)$.

The null pointer is therefore valid in a block at any height above $h_2$ only if its parent's is
null too. Naming the TFC that $P$ names always satisfies Extension, Last Final Snapshot and the
slash fork activation height, since $P$ already did.

#### Determinability

A block whose fat pointer names a TFC the node does not hold, or whose snapshot, or whose parent's
snapshot, the node cannot place on a chain, is not yet determinable. The node holds the block
without judging it and evaluates it again when the TFC or the block arrives. The decision of a rule
that depends on the cited TFC is the same for every node that holds it. A block that violates a rule
from data that is immutable once held, such as Activation, Extension between two pointers that
resolve, the slash fork activation height or Last Final Snapshot once the snapshot is placed, is
invalid for good. Last Final Snapshot cannot become true later, because the ancestry of a block is
fixed by its bytes. The signatures of a fat pointer are checked after every rule that can defer, so
a block that waits is not verified again each time.

The pointer is a certificate and not only a hash: a block whose pointer names a decided TFC but
whose signatures do not satisfy the quorum rule is invalid.

A miner SHOULD name, in each block, the latest decided TFC that satisfies these rules on the chain
it extends. Naming the parent's TFC always satisfies them. A miner that builds a block from a
template made before the latest decision cites an older TFC and adds a block of lag to local
finality.

A node that holds a block it cannot yet determine MAY drop it without prejudice; it is not rejected
for good.

## Fork choice

### Notation

The notation $\preceq$, $\mathrm{lca}$, $\mathsf{prune}_k$, $\mathsf{LF}$ and $\mathsf{snapshot}$ is
as defined under Terminology. Blocks $a$ and $b$ conflict when neither $a \preceq b$ nor
$b \preceq a$.

- A chain is identified by its tip block. $\mathsf{height}(a)$ is the height of block $a$.
- $\mathsf{fin}$ is the node's local finality. $\mathit{best}$ is its best chain.
- A chain is eligible if all of its blocks are valid and none of them is not yet determinable (see
  Validity of proof-of-work blocks).

### Best chain

Rule F1. A node MUST hold $\mathit{best}$ and $\mathsf{fin}$ with
$\mathsf{fin} \preceq \mathit{best}$ at all times.

Rule F2. A node MUST determine $\mathit{best}$ exclusively by applying the Zcash fork-choice
rules (§ 3.3 ‘The Block Chain’ [^protocol-blockchain]) to the set of eligible chains $C$ satisfying

$$\mathsf{fin} \preceq C.$$

Before activation, $\mathsf{fin}$ has no value and this condition holds for every chain.
The reorganization limit that Zcash nodes enforce still applies (see BFT finality).

Each node applies F2 using its own $\mathsf{fin}$. Two nodes that see the same chains in a
different order can reach different local finalities and choose different best chains.

### Local finality

For a block $H$ whose fat pointer is not null, define

$$\mathsf{candidate}(H) = \mathrm{lca}\big(\mathsf{snapshot}(\mathsf{LF}(H)),\ \mathsf{prune}_\sigma(H)\big).$$

A block whose fat pointer is null has no candidate.

Rule L1. While a node can follow the BFT chain (see [BFT finality](#bft-finality)), it updates
$\mathsf{fin}$ whenever its best chain changes. If the new tip $H$ has no candidate, $\mathsf{fin}$
is unchanged. Otherwise let $N = \mathsf{candidate}(H)$. If $\mathsf{fin} \preceq N$, the node sets
$\mathsf{fin} := N$. Otherwise $\mathsf{fin}$ is unchanged. If $N$ and $\mathsf{fin}$ conflict, the
node SHOULD record a finalization safety hazard (see [Security properties](#security-properties)).
A candidate that is a strict ancestor of $\mathsf{fin}$ is no hazard. A reorganization can put the
candidate below $\mathsf{fin}$.

Rule L2. A node MUST store $\mathsf{fin}$ durably before it reports a change of $\mathsf{fin}$, and
MUST keep it across restarts.

Rule L3. Before its first update, $\mathsf{fin}$ is the block set at activation (see [Activation
stages](#activation-stages)). Before activation $\mathsf{fin}$ has no value and L1 does not run.

Rule L4. A node that adds several blocks to one chain at once MAY run L1 for the last of them only.
Along one chain $\mathsf{candidate}$ does not move backward, because the pointers of later blocks
name TFCs at or above those of earlier ones (Extension), the snapshots of those TFCs are on one
chain and rise (Linearity), and $\mathsf{prune}_\sigma$ rises with the tip.

By Last Final Snapshot, $\mathsf{snapshot}(\mathsf{LF}(H)) \preceq H$, so both arguments of the lca
lie on the chain of $H$, and $\mathsf{candidate}(H)$ is the lower of the two:

$$\mathsf{candidate}(H) = \begin{cases} \mathsf{snapshot}(\mathsf{LF}(H)) & \text{if } \mathsf{height}(\mathsf{snapshot}(\mathsf{LF}(H))) \le \mathsf{height}(H) - \sigma, \\ \mathsf{prune}_\sigma(H) & \text{otherwise.} \end{cases}$$

Properties that follow from L1 to L3 and F2:

- $\mathsf{candidate}(H) \preceq \mathsf{prune}_\sigma(H)$ for every $H$ that has one.
- $\mathsf{fin}$ never moves backward and $\mathsf{fin} \preceq \mathit{best}$.
- After each update, $N \preceq \mathsf{fin} \preceq \mathit{best}$, because $N$ and $\mathsf{fin}$
  both lie on $\mathit{best}$.
- For some earlier best chain $C$ of the node, $\mathsf{fin} \preceq \mathsf{prune}_\sigma(C)$: a
  node finalizes only blocks that its own best chain has buried $\sigma$ deep, whatever the BFT
  chain decided.

A proposer at tip $T$ finalizes the block at height $T - \sigma$, and the first block that can cite
that decision is $T + 1$, so local finality trails the best tip by at least $\sigma + 1$ blocks, and
by more for every block mined from a template that predates the latest decision.

#### Worked example

Let $\sigma = 4$, let $P_n$ be the block at height $n$ of one chain, and let $\mathsf{fin} = P_4$.

- TFC $T_5$ carries $P_4, P_5, P_6, P_7$, so $\mathsf{snapshot}(T_5) = P_3$. Its child $T_6$ carries
  $P_6, P_7, P_8, P_9$, so $\mathsf{snapshot}(T_6) = P_5$, a strict descendant of $P_3$ as Linearity
  requires.
- The best tip is $P_{10}$ and names $T_6$. Then $\mathsf{prune}_4(P_{10}) = P_6$, and
  $\mathsf{candidate}(P_{10}) = \mathrm{lca}(P_5, P_6) = P_5$. Since $P_4 \preceq P_5$, the node
  sets $\mathsf{fin} := P_5$.
- A branch $Q_8, Q_9, Q_{10}$ forks from $P_7$ and has more work than $P_8, P_9, P_{10}$. Since
  $P_5 \preceq Q_{10}$, F2 lets the node switch. $Q_{10}$ names $T_5$, because the miner of $Q_8$
  had seen only $T_5$. Then $\mathsf{prune}_4(Q_{10}) = P_6$ and
  $\mathsf{candidate}(Q_{10}) = \mathrm{lca}(P_3, P_6) = P_3$. Since $P_5 \not\preceq P_3$,
  $\mathsf{fin}$ stays $P_5$: the candidate moved backward and finality did not.
- A branch $R$ forks from $P_4$ and has more work than the best chain. Since $P_5 \not\preceq R$, F2
  refuses it. The refused switch is the only visible sign of the conflict.

#### Order of observation

Suppose a lighter branch $A$ carries a fat pointer that moves $\mathsf{fin}$ past the fork point,
and a heavier branch $B$ does not. A node that processes $A$ first sets $\mathsf{fin}$ on $A$ and
then refuses $B$. A node that processes $B$ first keeps $\mathsf{fin}$ at or below the fork point
and switches to $A$ when the Zcash fork-choice rules select $A$. Under Linearity no later
snapshot is on $B$ past the fork point.

### Linearity and proof-of-work reorganizations

Let $B$ be the newest decided TFC the node holds and $H$ the tip of its best proof-of-work chain.

Rule R1. If the best chain does not contain $\mathsf{snapshot}(B)$, the node cannot propose a
valid successor to $B$ using a snapshot from that chain. Linearity requires the snapshot of
every successor to $B$ to lie on a chain containing $\mathsf{snapshot}(B)$.

By Last Final Snapshot, no block on the best chain can name $B$ or any of its descendants.
Under Final Agreement and Linearity, the snapshot cited by $H$, $\mathsf{candidate}(H)$ and
$\mathsf{fin}$, whenever defined, all lie on the common prefix of the best chain and the chain
ending at $\mathsf{snapshot}(B)$. For $\mathsf{fin}$ this follows from F1 and B2.

This case can arise when the node learns of a decision on another branch or when its best
chain reorganizes. For example, if $\mathsf{snapshot}(B)$ is $\sigma$ blocks below the tip,
a reorganization that replaces the last $\sigma + 1$ blocks removes it from the best chain.
F2 permits the switch only if the incoming chain contains $\mathsf{fin}$ when defined.

Once the best chain contains $\mathsf{snapshot}(B)$, local finality can advance beyond the
fork point under L1, provided the node can still follow the BFT chain under B4.

### Conflicting trailing finality certificates

Two different TFCs at one BFT height, each with a valid fat pointer, require that the two quorums,
each more than two thirds of the stake, overlap in more than one third of it, and every member of
the overlap signed precommits for both. Bounded Tendermint assumes that fewer than one third of the
stake does so, and Crosslink assumes it.

What a node knows when it holds two such TFCs:

- Signing two precommits for different values at one BFT height and round is equivocation
  [^crosslink-bounded-tendermint-equivocation]. A node checks it from the two fat pointers and the
  roster. Blocks do not carry it, and no rule punishes it automatically; whether to terminate the
  finalizers involved is a judgement for a slash fork (Crosslink: Slash Forks
  [^crosslink-slash-forks]).
- Given the same inputs to L1, either TFC gives the same result for $\mathsf{fin}$ (Rule C2).
- The roster of BFT height $H + 1$ is read from the snapshot of the TFC at $H$, so nodes that
  disagree on which TFC counts at $H$ derive different rosters from there on.

The TFCs a node holds, with their parents, form a tree rooted at the genesis TFC. A TFC fork is two
TFCs of one BFT height with different hashes.

Rule C1. One chain of proof-of-work blocks names TFCs on one path of the tree. Extension compares
TFCs by ancestry in the tree, so a block that names a TFC of the same BFT height as its parent's
TFC, but a different one, is invalid.

Rule C2. Two nodes updating $\mathsf{fin}$ under L1 obtain the same result even if they hold
different TFCs on a fork, provided they start with the same $\mathsf{fin}$ and previous tip,
select the same best chain, resolve its tip's fat pointer to the same snapshot (or both see a
null pointer), use the same $\sigma$ and agree on whether they can follow the BFT chain under B4.

Rule C3. If proof-of-work Prefix Agreement holds at depth $\sigma$, the local finalities of
any two honest nodes at any two times lie on one proof-of-work chain, even if the nodes hold
conflicting TFCs. One node's $\mathsf{fin}$ may be an ancestor of the other's. Under F2 a node
refuses a branch that excludes its $\mathsf{fin}$.

Rule C4. The snapshots of the TFCs on any one BFT chain lie on a single proof-of-work
chain. By Linearity, each snapshot is a strict descendant of the preceding snapshot,
except that the first child of the genesis TFC may repeat the genesis snapshot.

TODO: Which TFC chain a node follows under a TFC fork, and whether and how it accepts a proof-of-work block that names a TFC it did not store (GitHub issue #537).

TODO: What bounds the work and storage of checking the ancestry of a named fork, which takes one certificate check per TFC since the fork point and so grows with the length of a finality stall?

## Finality

### BFT finality

Rule B1. The BFT-final snapshot of a node is $\mathsf{snapshot}(B)$ for the newest decided TFC $B$
it holds, including a TFC loaded for historical reference under Rule B4. The first header in $B$
names the snapshot by its parent hash. Losing the corresponding block does not change that hash.
Nodes that hold the same TFCs agree on the snapshot. It may lie off the best chain indefinitely.

Rule B2. Under Final Agreement and Linearity, whenever both quantities are defined,
$\mathsf{fin} \preceq \mathsf{snapshot}(B)$. The initial $\mathsf{fin}$ under L3 is the genesis
snapshot. L1 advances $\mathsf{fin}$ at most to the snapshot of a cited TFC. All these snapshots
lie on the path to $\mathsf{snapshot}(B)$, and B4 preserves $\mathsf{fin}$.

A node can follow the BFT chain until it establishes that reaching a block required by a decided
TFC would exceed the Zcash reorganization limit. This can happen as the best chain grows or when
the node obtains a missing block and learns where the required chain forks. A missing block alone
leaves the node able to follow the BFT chain. Replacing exactly the permitted number of blocks
is within the limit.

Rule B3. While it can follow the BFT chain, a node MUST sync the chain leading to the BFT-final
snapshot and MUST hold the bonds along it, even when another chain is $\mathit{best}$. This
includes seeking missing blocks needed to process a decided TFC.

Rule B4. Once a node cannot follow the BFT chain, it stops participating in BFT. A finalizer in
this state votes for no proposal. The node keeps validating and extending its own proof-of-work
chain with $\mathsf{fin}$ fixed at its value before the conflict was established. It SHOULD report
the condition to its operator. This state persists across restarts. To rejoin, the node obtains
a chain containing the required block, as a new node does.

| Quantity | Defined by | Kind |
|---|---|---|
| $\mathit{best}$ | Rule F2 | Node-local result. |
| $\mathsf{candidate}(H)$ | $\mathrm{lca}(\mathsf{snapshot}(\mathsf{LF}(H)), \mathsf{prune}_\sigma(H))$ | Objective function of a block and its ancestry. |
| $\mathsf{fin}$ | Rule L1 | Node-local, monotone. |
| BFT-final snapshot | Rule B1 | Objective. |

$\mathsf{fin}$ reaches the BFT-final snapshot only through the node's own best chain: a block that
cites the decision must be on it, and the snapshot must be $\sigma$ deep on it. No quantity of the
protocol lies between the best tip and $\mathsf{fin}$; a block above $\mathsf{fin}$ is confirmed to
a proof-of-work depth and not final.

### Ledger state

Rule S1. A node reports a block as final if and only if it is an ancestor of $\mathsf{fin}$ or equal
to it.

Rule S2. Consensus MUST NOT read $\mathsf{fin}$. Every quantity that all nodes must compute
identically comes from objective chain data. Specifically:

1. The roster, voting power and slash fork membership for BFT height $H$ are read from the bonds at
   $\mathsf{snapshot}$ of the TFC at height $H - 1$ (the rosters [^crosslink-staking-rosters]). For
   BFT height 1 it is the block at $h_1$, the snapshot of the genesis TFC; BFT height 0 has no
   roster, since its TFC is decided without votes. If no finalizer has stake at that snapshot, the
   stakes are those of the previous height. That snapshot may lie above $\mathsf{fin}$ and off
   $\mathit{best}$. A node computes the bonds at any block it holds from that block's own ancestry.
   A stall of the BFT chain freezes the roster: the roster of the height awaiting a decision does
   not change, however the bonds change meanwhile.
2. Every proof-of-work block pays its rewards, whatever the state of finality (rewards
   [^crosslink-staking-rewards]).
3. The staking actions in a block are validated against the chain of that block.
4. A withdrawal is valid only if the chain it extends has finalized enough (withdrawal finality
   [^crosslink-staking-withdrawal-finality]). That is read from the TFCs the chain cites, never from
   $\mathsf{fin}$.

## Wallets and light clients

### Finality for wallets

Rule WL1. A node MUST make these views available to wallets.

| View | Value | Meaning |
|---|---|---|
| Best tip | The tip of $\mathit{best}$. | The result of Fork choice. |
| Confirmed | A block of $\mathit{best}$ at a stated depth. | Proof-of-work confirmation only. |
| Final | $\mathsf{fin}$. | No value before activation. |
| Block status | $\mathsf{fin}$ and $\mathit{best}$ together. | Final if an ancestor of $\mathsf{fin}$ or equal to it. In the best chain, with its confirmations, if on $\mathit{best}$ above $\mathsf{fin}$. Otherwise not in the best chain, which includes unknown blocks. |
| Transaction status | The status of its block. | A mempool transaction has no block status. |
| Notification | A change of $\mathsf{fin}$. | Sent only after $\mathsf{fin}$ is stored (L2). |

Rule WL2. Block and transaction status MUST read $\mathsf{fin}$ and $\mathit{best}$ at one moment,
so no answer mixes two.

Rule WL3. A confirmed block MUST NOT be presented as final. A wallet SHOULD show a transaction as
final only when its node reports it final, and SHOULD show confirmation depth apart from finality.

#### What a final block promises

The node does not remove it from its best chain. Two honest nodes' final blocks are
prefix-compatible: one is an ancestor of the other, or they are equal. That holds under proof of
work's agreement at depth $\sigma$ alone (see [Rationale for voting and
safety](#rationale-for-voting-and-safety)). A node that is behind reports an ancestor of what a node
that is ahead reports, and only the reporting node has checked its statement. What a confirmed block
promises is proof of work's own: as safe as the depth and honest hash rate make it. It conflicts
with $\mathsf{fin}$ only if proof of work's agreement at depth $\sigma$ has failed.

Rule WL4. A node SHOULD NOT report $\mathsf{fin}$, or a status derived from it, to a client until it
is synced: its best chain contains a checkpoint block that its release names, $\mathsf{fin}$ is at
or above that block, and the time in the header of $\mathsf{fin}$ is within $\mathsf{SYNC\_RECENCY}$
of the current time. Until then it reports confirmation only. A node that has been offline has an
old $\mathsf{fin}$; every block at or below it is still final, so a status that passes WL4 stays
true, and a client that wants to know how recent it is reads the time of the block.

| Constant | Value |
|---|---|
| $\mathsf{SYNC\_RECENCY}$ | TODO |

TODO: What is the value of $\mathsf{SYNC\_RECENCY}$?

### Light client protocol

A light client holds a header chain. It can check these statements without trusting its server.

1. The proof of work, linkage and total work of the headers (see proofs of chain work
   [^crosslink-networking-proofs-of-chain-work]).
2. That a header's block commitments bind a given fat pointer, so the server cannot substitute
   another.
3. Given a TFC: that its hash is the one the fat pointer names, that its $\sigma$ headers have valid
   proof of work and link to its snapshot, and that the snapshot is on the client's header chain.
   The client then knows which block that TFC finalizes.
4. Given the roster of the BFT height and the hot keys in force: that the signatures of the fat
   pointer are valid and the signers hold more than two thirds of the roster's stake.

A light client cannot check $\mathsf{fin}$, which is a node's private memory, so "final" from a
server is that server's claim. It can check this statement instead: a block is at or below the
snapshot of a TFC whose fat pointer is valid and bound by a header of the client's best header
chain. A TFC is about $\sigma$ headers (1,487 bytes each with the Equihash solution), plus its slash
forks and key rotations, so a client downloads that much for each fat pointer it checks.

The roster of height $H$ comes from the bonds at the snapshot of the TFC at $H - 1$, and the hot
keys in force come from key rotations in TFCs. A light client holds neither, so for check 4 it takes
them from the server.

TODO: What commitment, in a TFC or a header, lets a light client check the roster and the hot keys in force at a BFT height without trusting the server?

## Activation stages

The BFT chain begins from proof-of-work state alone. Three heights define how. With $P$ the staking
period and $D$ the staking day window (see staking days [^crosslink-staking-staking-days]),

$$h_0 = 2P, \qquad h_1 = 3P + D, \qquad h_2 = \tfrac{7}{2}P.$$

- $h_0$ is the first block that may carry a staking action. A staking action in a block below $h_0$
  is invalid. $h_0$ is a multiple of $P$, so it opens a staking day.
- $h_1$ is the first block after the staking day that begins at $3P$ has ended. Every bond created
  in that staking day counts in the stake at $h_1$, and the stake at $h_1$ selects the roster of BFT
  height 1.
- $h_2$ is the height halfway through the staking period that begins at $3P$. A block at height
  $h_2$ or below has the null fat pointer. A block above $h_2$ may name a TFC. The block at $h_2$ is
  the first to pay the staking subsidy (see when the staking subsidy begins
  [^crosslink-staking-deployment]).

A network's parameters MUST satisfy: $P$ even, so that $h_2$ is an integer; and $h_2 - h_1$ greater
than the reorganization limit that Zcash nodes enforce. The last makes $h_1$ identical on every
chain a node can follow at the moment it reaches $h_2$. Since $h_2 - h_1 = P/2 - D$, it requires
$P/2 - D$ to exceed that limit. Because $h_0 = 2P$ is a multiple of $P$, activation starts at a
height that is a multiple of the staking period.

| Stage | Formula | Mainnet | Crosslink test network |
|---|---|---|---|
| $h_0$ | $2P$ | TODO | 20,736 |
| $h_1$ | $3P + D$ | TODO | 34,560 |
| $h_2$ | $7P / 2$ | TODO | 36,288 |

The test network's calendar is $P = 10{,}368$ and $D = 3{,}456$.

Local finality is set at activation. The first time a node's best chain contains a block at height
$h_2$, the node sets $\mathsf{fin}$ to the ancestor of that block at height $h_1$, stores it, and
starts the BFT chain. Every block at or below $h_1$ is then final for the node. A node that syncs
from genesis does this when it reaches $h_2$, and arrives at the same $\mathsf{fin}$ as one that was
running at the time.

A reorganization of the block at height $h_2$ itself, which can change the block at that height but
not the block at $h_1$, does not change this $\mathsf{fin}$.

## BFT genesis

The genesis TFC is the same on every node, and every node derives it from its own chain, never from
the network. It has these contents.

- BFT height 0, and no parent: its parent fat pointer is null.
- The $\sigma$ headers that follow $h_1$, at heights $h_1 + 1$ through $h_1 + \sigma$. Its snapshot
  is therefore the block at $h_1$.
- The slash forks that the network's configuration schedules at BFT height 0, and a slash fork
  activation height set as for any TFC.
- No key rotations.

It is decided without votes. Its fat pointer names it at BFT height 0 and round 0 and has no
signatures, and it is valid by construction. The first TFC that is voted on is BFT height 1. Its
roster is the roster at the snapshot of the genesis TFC, the block at $h_1$ (the voting roster
[^crosslink-staking-voting-roster]), with the hot keys that the network's bootstrap configuration
gives. The TFC at BFT height 1 may have the block at $h_1$ as its snapshot, repeating the genesis
TFC's, as Linearity allows for a child of the genesis TFC.

The bootstrap configuration is part of the network's consensus parameters and is the same on every
node: a list of pairs, a finalizer's cold key and its hot key in force at BFT height 1. A finalizer
that the list does not name has no hot key in force at height 1 and is not counted.

If the roster of BFT height 1 is empty, because no stake is bonded to a finalizer with a hot key at
the block at $h_1$, no TFC after the genesis TFC is ever decided. The roster of height 1 is fixed by
the stake at $h_1$ and nothing later changes it, so the chain continues as proof of work, with
$\mathsf{fin}$ at the block at $h_1$ and the genesis TFC the only one a block can name.

TODO: Encoding of the bootstrap configuration, which depends on the post-quantum key encodings.

## Parameters

| Parameter | Mainnet | Crosslink test network |
|---|---|---|
| $\sigma$ | TODO | 4 |
| $P$ | TODO | 10,368 |
| $D$ | TODO | 3,456 |
| Roster size | TODO | 12 |
| $h_0$, $h_1$, $h_2$ | See Activation stages. | 20,736, 34,560, 36,288 |

TODO: What are the Mainnet values of $\sigma$, $P$, $D$ and the roster size, and how large is the gap $h_2 - h_1$, given that the test network's gap is half a staking day?

## Changes to ZIP 244 [^zip-0244]

TODO: Write the change to the block commitments of ZIP 244 as replacement text.

## Changes to the Zcash Protocol Specification

TODO: Write the changes to § 7.6 ‘Block Header Encoding and Consensus’ [^protocol-blockheader] as replacement text: the block commitments field that binds the fat pointer, and the added block validity rules.

## Applicability

The rules of this ZIP apply to Mainnet and to the Crosslink test network. The parameter values that
differ between them are given under [Parameters](#parameters).


# Rationale

## Rationale for the model and assumptions

The assumptions are stated of executions. An argument of the form "in an
execution where these properties are not violated, this cannot happen" needs no probability, and
whatever probability the premises fail with passes to the conclusion. Any probabilistic reasoning is
done separately, and the property that failed in a given execution is the one the argument needs,
whatever the odds of its failing.
Prefix Consistency and Prefix Agreement hold at a large enough $\sigma$ for a proof-of-work protocol
because honest nodes collectively find blocks faster than an adversary, and communicate well enough
to act as one network racing it. A private mining attack that tries a rollback of $\sigma$ blocks
then fails with high probability, and private mining is the best attack. Prefix Agreement quantifies
over two different times so that honest nodes cannot agree on one chain in some periods and on a
different chain in others. Read over the whole tree of chains that honest nodes ever held as their
best, it says that when every branch of up to $\sigma$ blocks is stripped off, what is left is one
chain.

Prefix Consistency rules out a network partition that lasts more than a short time next to
$\sigma$ block intervals: with nodes $i$ and $j$ on two sides of a full partition, the best chain of $i$ pruned by
$\sigma$ would hold blocks that $j$ cannot learn. Bounded Tendermint is safe through a partition,
and the model assumes neither synchrony nor reliable delivery so that the construction is no weaker
for safety than bounded Tendermint alone. The assumption is not too strong for that, because a node
that is badly connected is not honest: an adversary can censor an arbitrary part of what it sends and
receives, so it is treated as under the adversary's control, which costs the other nodes nothing.

The one-third bound counts the ballots of a whole execution because a key that is compromised later
can sign a ballot for a height that ended long before.

## Rationale for the chain rules

A TFC that repeated its parent's snapshot would finalize nothing, so the next snapshot is strictly
beyond the previous. Bounded Tendermint can wait with no proposal, and proof of work does not stop,
so the wait ends with the next block. Strict Linearity also limits the BFT chain to one TFC per
snapshot, and makes the snapshots of decided TFCs a strictly increasing sequence on one chain.

Linearity carries the safety of finality, and with it the design's simplicity:

- Along one chain of TFCs the snapshots cannot roll back. If the decided TFCs lie on one chain, the
  snapshots they name lie on one chain, so the finalized chain is one proof-of-work chain, and
  Assured Finality follows with nothing assumed of proof of work.
- Because it is one proof-of-work chain, no transaction is reordered or dropped to make finalized
  chains fit together: the ledger a node finalizes is a prefix of a chain that proof of work chose,
  with its heights and its transactions as mined.
- A proposal cannot be built on a proof-of-work chain that forks from a much earlier block, where the
  difficulty could have been much lower, and a subverted BFT chain can disrupt the proof-of-work
  chain no more than proof of work alone allows, for a rollback of any depth.
- Either a TFC makes progress, because its snapshot is beyond its parent's, or it carries nothing new
  that a validator needs to check.

An adversary can start a private attack from the base of an accidental fork, so that the work behind
it is not all its own. Accidental forks are short, and $\sigma$ is chosen with them in mind.

The linearity rule compares with the snapshot of the parent TFC, whether or not that TFC is final in
the context of the child, because the rule has to hold once it is, whichever descendant makes it so.

A TFC carries proof-of-work headers, so embedding the TFC in a block would be recursive, and the
signatures that decided a TFC cannot be part of it. A fat pointer names the TFC by hash and carries
the signatures beside it. A block names one TFC and the TFC determines its own finality, so the
block needs no further field to say which TFC is final in its context. The price is that a block may
name a TFC that the node has not yet received, which the node then holds without judging.

The headers a TFC carries are the proposer's best chain at proposal time, and proof of work may
orphan them afterwards. They show every validator that the snapshot had $\sigma$ confirmations when
the proposal was made, and tell the validator which blocks to fetch. A validator can check the work and the
difficulty of the tail before it fetches anything. Showing the headers lets a proposer propose its
own best chain at once, without guessing which blocks the validators hold; that improves the trade between finalization latency and security. A header holds
no fat pointer, so a TFC does not grow with the signatures of older TFCs, which would put a
certificate inside each of its successors.

The order of validation matters because a validator that fetched and validated blocks before it
checked the work behind them could be made to spend unbounded effort. A TFC's rules that read only
its own bytes are checked first, then the proof of work of its headers, then their link to a chain the
validator holds, and only then the blocks. It is the same discipline that Bitcoin and Zcash nodes
follow for headers, and it bounds the effort by the speed with which the network finds work.

Taking the lowest common ancestor with $\mathsf{prune}_\sigma$ in $\mathsf{candidate}$ stops a TFC
whose headers lie on a chain the node saw only shallowly from finalizing a block the node's own
chain has buried less than $\sigma$ deep. Last Final Snapshot makes the snapshot an ancestor of the
block, but does not give it depth $\sigma$ on the block's chain. When the $\sigma$ headers of
$\mathsf{LF}(H)$ are all ancestors of $H$, the clamp does not bind, and it rarely binds in practice.
It binds when they lie on another chain that extends past $H$'s own, for example a short side chain
whose blocks sit just above a snapshot and cite a TFC whose headers continue on a different, longer
chain. Last Final Snapshot admits such a block. A subverted BFT protocol can decide a TFC whose
headers come from any chain with valid proof of work, including one an adversary mined privately.
With the clamp, a node's $\mathsf{fin}$ lies in $\mathsf{prune}_\sigma$ of its own earlier best
chain, and with proof of work's agreement at depth $\sigma$, honest nodes' local finalities stay
prefix-compatible without any assumption about the BFT protocol. Without it a subverted BFT protocol
alone could give honest nodes conflicting local finalities.

## Rationale for fork choice and local finality

Under F2, a BFT decision cannot directly change $\mathit{best}$. Receiving a missing TFC can
make a chain eligible (see Determinability). The node then applies the same fork-choice rules.

Local finality advances only to blocks the node's best chain has buried $\sigma$ deep.
A node whose finality excludes a heavier chain gives up its own liveness for as long as that
chain dominates. In exchange, a subverted BFT protocol can choose
when to finalize a block that the node's chain has buried $\sigma$ deep, and nothing else. A block
producer therefore uses nothing from the BFT chain beyond the rules of this ZIP to decide which
proof-of-work chain to extend. Any further constraint would let an adversary that has subverted the
BFT protocol influence the best chain in a way the safety argument does not consider.

$\mathsf{fin}$ is kept as local state because the candidate of the best chain can roll back when the
best chain reorganizes, even by fewer than $\sigma$ blocks. If the decided TFCs lie on one chain the
new snapshot is then an ancestor of the old one, and the candidate rolls forward again along the same
path. An application of the node must not see the temporary rollback.

The best chain is not restricted by its distance from $\mathsf{fin}$: block production, rewards and
transactions continue in a stall of the BFT chain. A rule that stopped or restricted the chain at a
distance from finality would let an attacker who can stall the BFT chain stop the coin, which is a
bigger harm than the lag it prevents. Two costs follow. A miner with enough hash rate to dominate
the best chain can withhold the progress of finality at no cost in validity, because naming the
parent's TFC is always valid. And an application that wants more than confirmation depth and less
than a stop has no view that is both available and guaranteed to contain $\mathsf{fin}$ except the
best chain itself.

Honest nodes reach one chain through different histories, so their local finalities are
prefix-compatible and not equal. A roster, a voting power or a slash fork membership read from it
would differ between honest validators at the same BFT height. Prefix compatibility is not enough
for a consensus input: it needs a proof that every validator derives the same value.

## Rationale for voting and safety

Validity is objective and the same for all validators. Honest voting depends on what a finalizer has
seen, and the safety argument assumes that fewer than a third of the stake votes against it. Folding
the voting rule into validity would make a proposal valid for one node and invalid for another,
forever, because best chains differ and move; and a decision that a quorum made would be invalid for
nodes that have not seen the snapshot yet.

Keeping the two apart also makes finality safe against a flaw in the BFT protocol or in its
assumptions, even a complete break of the signature scheme, for as long as proof of work is safe. A
TFC that all of the stake signed is still not valid, and no honest node accepts it, unless it
satisfies the rules of validity. If more than two thirds of the units are cast for an invalid TFC,
something is seriously and visibly wrong, and no node follows it. The confirmed best-chain
criterion holds of the snapshot and not of the carried headers: the finalizer's best chain may fork
after the snapshot, and the headers are the proposer's view, so a finalizer does not require them to
be on its own chain.

There are two independent arguments for safety. Under Prefix Agreement of the proof-of-work chain
at depth $\sigma$, each local finality lies on the $\sigma$-confirmed prefix of a node's own best
chain, and honest nodes agree on that prefix. Under Final Agreement of the BFT chain, Linearity puts
the snapshots of decided TFCs on one chain, and every local finality is at or below one of them. The
rules both depend on are Tail Confirmation, Linearity, Valid Context, Extension, Last Final Snapshot
and the candidate with its prune clamp.

More than two thirds of the roster's stake is the smallest threshold for which any two quorums share
stake that is not faulty, whatever the total. The usual threshold of $2f + 1$, with $f$ the largest
integer below a third of the total, is the same only when the total is a multiple of three plus one;
otherwise two such quorums can share only faulty stake.

## Rationale for syncing

A node's $\mathsf{fin}$ begins at activation and moves only forward, so a node that has just started
or has been offline holds an old one. Every block at or below it is still final, so what it reports
is true, but a client that takes a node's word for the present state is told nothing recent. A node
therefore reports finality only once its best chain holds a checkpoint block that its release names,
its $\mathsf{fin}$ is at or above that block, and the time of $\mathsf{fin}$ is recent.

## Rationale for finalizer keys and rotation

A hash-based cold key survives a break of the hot schemes and can sign a finalizer's move to a
replacement scheme. A hot key is a hybrid so that a break of one scheme alone does not forge a vote.
The cold signature covers every field of a rotation, since signing only the new hot key would let an
old signed key be attached to a new key number and put a stolen key back in force; the network is
signed so a rotation on a test network does not replay on another. A retired hot key keeps its force
for evidence of equivocation, and the one-third bound counts every ballot of the whole execution, so
an honest finalizer securely deletes a key when it retires it.

A rotation in a transaction would take effect only from finalized state, and finality can lag far
behind. A rotation in a TFC is in force from the next BFT height. It is not in force at the height
that carries it, because a height also has nil votes, votes on other proposals and later rounds, and
a vote's key would then depend on the proposal it names. The thief of a hot key would still hold a
valid key for every proposal that leaves the rotation out, so the height would not be revoked
anyway, and every check of a vote would first have to read the proposal it names. Waiting one height
costs one TFC.

Any key number higher than one more would let a briefly held or coerced cold key sign the maximum
number and end rotation for that finalizer. Exactly one more limits a thief to the rotations it got
signed, which it can race against the owner one number at a time. A rotation is therefore never
signed ahead and left on the machine that votes.

No proof-of-work action registers a finalizer; a bond only names one. A finalizer with no hot key
stays off the roster. Counting it would let stake retargeted to a new cold key leave too little
stake able to vote to decide the TFC that carries its first rotation, and the BFT chain would stop
for good. Off the roster, that stake waits a TFC or two, like stake outside the top finalizers.

## Rationale for genesis from proof-of-work state

Every node derives the genesis TFC and the first roster from its own chain, so no ceremony, message
or vote agrees them. The activation stages put $h_1$ deeper than the reorganization limit Zcash
nodes already enforce when the BFT chain starts, so the block at $h_1$ is on every chain a node can
follow.

## Security argument

Crosslink has these security goals.

- **Safety.** Assured Finality (see [Security properties](#security-properties)), under either of
  two assumptions that are each sufficient alone: Prefix Agreement of the proof-of-work subprotocol
  at depth $\sigma$, or Final Agreement of the BFT subprotocol. A subverted BFT subprotocol, with
  more than one third of the stake faulty, may fork the BFT chain, but does not give two honest nodes
  conflicting local finalities while Prefix Agreement holds.
- **Agreement on rosters.** Honest validators derive the same roster for a BFT height whatever their
  local finalities.
- **Liveness.** Proof-of-work blocks, rewards and transactions continue whatever the state of the BFT
  chain. The BFT chain decides a new TFC at a height when more than two thirds of the stake is honest
  and the timing assumptions of bounded Tendermint hold. $\mathsf{fin}$ advances when a block of the
  best chain cites a decided TFC.

The assumptions are these. The proof-of-work subprotocol has Prefix Consistency and Prefix
Agreement at depth $\sigma$, which holds while the honest hash rate outpaces the adversary's and
honest nodes' messages reach each other soon enough. The BFT subprotocol has the one-third bound on
non-honest voting, and so Final Agreement.

Four facts follow from the rules directly.

- **Local fin-depth.** For a node $i$ honest at $t$ there is a time $r \le t$ with
  $\mathsf{fin}_i^t \preceq \mathsf{prune}_\sigma(\mathit{best}_i^r)$. Let $r$ be the last time at
  which $\mathsf{fin}_i$ changed. Then $\mathsf{fin}_i^t = \mathsf{candidate}(H)$ for the tip $H$ of
  $\mathit{best}_i^r$, which is an ancestor of $\mathsf{prune}_\sigma(H)$ because a lowest common
  ancestor is an ancestor of both its arguments. If it has never changed, $\mathsf{fin}_i^t$ is the
  block set at activation, or the genesis block before it, and that is an ancestor of every
  $\mathsf{prune}_\sigma$.
- **Prefix of TFCs.** If $H_1 \preceq H_2$ are valid blocks with non-null fat pointers, then
  $\mathsf{LF}(H_1) \preceq \mathsf{LF}(H_2)$: by Extension along the blocks between them, no block
  names an earlier TFC than its parent does.
- **Assured Finality under Prefix Agreement.** Let $i$ be honest at $t$ and $j$ at $u$. By Local
  fin-depth there are $r$ and $s$ with $\mathsf{fin}_i^t \preceq
  \mathsf{prune}_\sigma(\mathit{best}_i^r)$ and $\mathsf{fin}_j^u \preceq
  \mathsf{prune}_\sigma(\mathit{best}_j^s)$. By Prefix Agreement the two pruned chains are
  prefix-compatible, and two ancestors of two prefix-compatible blocks are prefix-compatible,
  because both lie on the longer of the two chains. So $\mathsf{fin}_i^t \parallel
  \mathsf{fin}_j^u$. Nothing was assumed of the BFT subprotocol.
- **Assured Finality under Final Agreement.** Every value of $\mathsf{fin}$ is the snapshot of the
  genesis TFC, or $\mathsf{candidate}(H)$ for a block $H$, which is at or below
  $\mathsf{snapshot}(\mathsf{LF}(H))$, and by Valid Context $\mathsf{LF}(H)$ is decided. Under Final
  Agreement the decided TFCs lie on one chain, and by Linearity their snapshots lie on one chain, so
  any two values of $\mathsf{fin}$ are ancestors of two prefix-compatible blocks, and are
  prefix-compatible themselves. Nothing was assumed of proof of work.

Conflicting local finalities therefore need a failure of Prefix Agreement at depth $\sigma$ and also
a failure of Final Agreement. Rosters follow from the same agreement: the roster of height $H$ is
read from the snapshot of the TFC at $H - 1$ only, so honest validators that hold the same TFC at
that height derive the same roster.

Liveness, in outline. The outline is not a proof.

- **Proof of work.** F2 excludes only chains that do not contain $\mathsf{fin}$. By Local fin-depth
  and Prefix Consistency, every chain that the honest hash rate extends contains every honest
  node's $\mathsf{fin}$. While these properties hold, F2 excludes no such chain. A stall of the
  BFT chain freezes $\mathsf{fin}$ and leaves Zcash fork choice above it unchanged.
- **BFT chain.** A height decides when more than two thirds of the stake is honest, messages arrive
  within bounded Tendermint's timeouts, and a proposal exists that honest finalizers will vote for:
  one whose snapshot is $\sigma$ deep on their own best chains and strictly extends the previous
  snapshot. Proof of work supplies a new such proposal with every block unless best chains disagree
  about the snapshot, so a reorganization deeper than the proposal's lead delays the next TFC by
  about one block interval per round of disagreement.
- **Progress of $\mathsf{fin}$.** A decided TFC moves $\mathsf{fin}$ only when a block of the best
  chain cites it. A miner that names an older TFC in every block, or builds from an old template,
  delays finality without invalidating its blocks. With a majority of hash rate behind such miners,
  $\mathsf{fin}$ stalls though the BFT chain does not. Finality then trails the best tip by an
  unbounded number of blocks, which Rationale for fork choice and local finality accepts.
- **Partitions.** A partition in which one side finalizes past the fork point leaves the other side
  able to switch to it and the first side's nodes never switching to the other, whatever its work.
  Which nodes land on which side depends on how stake and hash rate are distributed.

TODO: A security argument for Crosslink, in this book: safety and liveness under the stated assumptions.


# Deployment

## Network upgrade

Crosslink is activated by a network upgrade, which also activates the transaction version that
carries staking actions (Crosslink: Staking [^crosslink-staking]) and the block that carries a fat
pointer. This ZIP requires Crosslink: Staking, Crosslink: Bounded Tendermint
[^crosslink-bounded-tendermint] and Crosslink: Slash Forks [^crosslink-slash-forks], deployed with
it. Before activation, a node follows the consensus rules of Zcash unchanged. At and after
activation, a node applies this ZIP from the heights given under [Activation
stages](#activation-stages).

A node that has not upgraded does not parse a block that carries a fat pointer, and so rejects
every block above $h_2$ that has one. It stays on the chain that ends at $h_2$, and does not follow
the upgraded network.

TODO: Network upgrade name and activation height per network.

TODO: Name the network upgrade and its ZIP.


# Reference implementation

TODO: Link the reference implementation.

TODO: Post-quantum finalizer keys and rotations are not implemented. Votes and fat pointers use Ed25519 signatures alone, and a signature entry of a fat pointer carries its signer's 32-byte key and not the signer's position in the roster.

TODO: The check of a fat pointer accepts a fat pointer with no signatures and round 0 against a roster of zero stake, at any BFT height and not only for the genesis TFC, where the Fat pointer rules accept only the genesis TFC's (GitHub issue #547). The node's admission of a decision from a peer refuses such a height past genesis.

TODO: A TFC writes each terminated finalizer of a slash fork as a 32-byte key, not a 96-byte finalizer address (GitHub issue #440).

TODO: The block header holds the fat pointer, a block is identified by a hash that includes it, and a TFC carries its headers with their fat pointers (GitHub issues #417, #540 and #550).

TODO: The node reports finality over placeholder RPC methods, with three statuses and no confirmation count, and without the condition of WL4. The light-wallet server does not yet tell clients about finality.

TODO: A node that cannot follow the BFT chain, as in B4, drops BFT altogether, and its operator resynchronizes.

TODO: The code enforces non-strict Linearity, $\mathsf{snapshot}(\mathrm{parent}(B)) \preceq \mathsf{snapshot}(B)$, in `BftRunner::validate`: a TFC whose snapshot equals its parent's is accepted.

TODO: `crosslink_update_fin` reports a refused switch on stdout only, so the finalization safety hazard is not recorded in anything that survives a restart.

TODO: `MAX_BLOCK_REORG_HEIGHT` is 99 in the code, where the intended reorganization limit is 999, so a node drops BFT (B4) at a smaller depth than intended.

TODO: `BftBlock::new` and the deserialization of TFCs do not check that each header names the one below it; only `BftRunner::validate` does.


# Open issues

TODO: How is a finalizer's identity written as an address under the post-quantum keys?

TODO: Can the fat pointer be made a fixed size, for example with an aggregate or threshold scheme?

TODO: What commitment lets a light client verify the roster and the hot keys of a BFT height?

TODO: When may a node that syncs from nothing trust a finalized block, given forks of the TFC chain built from old keys or cheap old work (GitHub issue #542)?


# Acknowledgements

Crosslink is inspired by Crosslink 2, designed by Nate Wilcox and Daira-Emma Hopwood in the
Zcash Trailing Finality Layer book [^tfl-book].


# References

[^BCP14]: [Information on BCP 14 — "RFC 2119: Key words for use in RFCs to Indicate Requirement Levels" and "RFC 8174: Ambiguity of Uppercase vs Lowercase in RFC 2119 Key Words"](https://www.rfc-editor.org/info/bcp14)

[^protocol]: [Zcash Protocol Specification, Version 2026.9.1 [NU7] or later](https://zips.z.cash/protocol/protocol.pdf)

[^protocol-blockchain]: [Zcash Protocol Specification, Version 2026.9.1 [NU7]. Section 3.3: The Block Chain](https://zips.z.cash/protocol/protocol.pdf#blockchain)

[^protocol-networks]: [Zcash Protocol Specification, Version 2026.9.1 [NU7]. Section 3.12: Mainnet and Testnet](https://zips.z.cash/protocol/protocol.pdf#networks)

[^protocol-blockheader]: [Zcash Protocol Specification, Version 2026.9.1 [NU7]. Section 7.6: Block Header Encoding and Consensus](https://zips.z.cash/protocol/protocol.pdf#blockheader)

[^zip-0200]: [ZIP 200: Network Upgrade Mechanism](https://zips.z.cash/zip-0200)

[^zip-0221]: [ZIP 221: FlyClient - Consensus-Layer Changes](https://zips.z.cash/zip-0221)

[^zip-0244]: [ZIP 244: Transaction Identifier Non-Malleability](https://zips.z.cash/zip-0244)

[^crosslink-bounded-tendermint]: [Draft ZIP: Crosslink: Bounded Tendermint](draft-shieldedlabs-crosslink-bounded-tendermint.md)

[^crosslink-bounded-tendermint-decisions]: [Draft ZIP: Crosslink: Bounded Tendermint, section "Decisions"](draft-shieldedlabs-crosslink-bounded-tendermint.md#decisions)

[^crosslink-bounded-tendermint-equivocation]: [Draft ZIP: Crosslink: Bounded Tendermint, section "Equivocation"](draft-shieldedlabs-crosslink-bounded-tendermint.md#equivocation)

[^crosslink-bounded-tendermint-votes]: [Draft ZIP: Crosslink: Bounded Tendermint, section "Votes"](draft-shieldedlabs-crosslink-bounded-tendermint.md#votes)

[^crosslink-networking-proofs-of-chain-work]: [Draft ZIP: Crosslink: Network Protocol, section "Proofs of chain work"](draft-shieldedlabs-crosslink-networking.md#proofs-of-chain-work)

[^crosslink-slash-forks]: [Draft ZIP: Crosslink: Slash Forks](draft-shieldedlabs-crosslink-slash-forks.md)

[^crosslink-slash-forks-constants]: [Draft ZIP: Crosslink: Slash Forks, section "Constants"](draft-shieldedlabs-crosslink-slash-forks.md#constants)

[^crosslink-slash-forks-slash-fork-rules]: [Draft ZIP: Crosslink: Slash Forks, section "Slash fork rules"](draft-shieldedlabs-crosslink-slash-forks.md#slash-fork-rules)

[^crosslink-slash-forks-slash-forks-in-trailing-finality-certificates]: [Draft ZIP: Crosslink: Slash Forks, section "Slash forks in trailing finality certificates"](draft-shieldedlabs-crosslink-slash-forks.md#slash-forks-in-trailing-finality-certificates)

[^crosslink-slash-forks-vote-namespace]: [Draft ZIP: Crosslink: Slash Forks, section "Vote namespace"](draft-shieldedlabs-crosslink-slash-forks.md#vote-namespace)

[^crosslink-staking]: [Draft ZIP: Crosslink: Staking](draft-shieldedlabs-crosslink-staking.md)

[^crosslink-staking-deployment]: [Draft ZIP: Crosslink: Staking, section "Deployment"](draft-shieldedlabs-crosslink-staking.md#deployment)

[^crosslink-staking-finalizers]: [Draft ZIP: Crosslink: Staking, section "Finalizers"](draft-shieldedlabs-crosslink-staking.md#finalizers)

[^crosslink-staking-rewards]: [Draft ZIP: Crosslink: Staking, section "Rewards"](draft-shieldedlabs-crosslink-staking.md#rewards)

[^crosslink-staking-rosters]: [Draft ZIP: Crosslink: Staking, section "Rosters"](draft-shieldedlabs-crosslink-staking.md#rosters)

[^crosslink-staking-staking-days]: [Draft ZIP: Crosslink: Staking, section "Staking days"](draft-shieldedlabs-crosslink-staking.md#staking-days)

[^crosslink-staking-voting-roster]: [Draft ZIP: Crosslink: Staking, section "Voting roster"](draft-shieldedlabs-crosslink-staking.md#voting-roster)

[^crosslink-staking-withdrawal-finality]: [Draft ZIP: Crosslink: Staking, section "Withdrawal finality"](draft-shieldedlabs-crosslink-staking.md#withdrawal-finality)

[^tfl-book]: [Zcash Trailing Finality Layer](https://github.com/zodl-inc/tfl-book)
