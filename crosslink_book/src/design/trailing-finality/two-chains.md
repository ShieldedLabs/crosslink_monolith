# The Two Chains

Crosslink runs two chains that refer to each other. The proof-of-work chain is Zcash's own, with one
field added to each block header. The BFT chain is a sequence of trailing finality certificates
(TFCs), each decided by the finalizers with [Tenderlink](../bft-protocol.md). This
page explains what each chain holds and how the references between them work. The rules that make
the references valid are on [Chain Rules](chain-rules.md). The ZIP defines the objects in
[Trailing Finality Certificates](../../zips/draft-shieldedlabs-crosslink-finality.md#trailing-finality-certificates)
and [Block Format](../../zips/draft-shieldedlabs-crosslink-finality.md#fat-pointer).

## What each chain holds

All ledger state lives on the proof-of-work chain: balances, bonds and the rosters derived from
them. The BFT chain finalizes and holds no state of its own. Every payout, burn and slash is
computed from what the proof-of-work chain can observe about the BFT chain, and the only window it
has is the fat pointer in each block.

A TFC finalizes one proof-of-work block, its snapshot. It carries exactly $\sigma$ proof-of-work
headers, the confirmations that lie above the snapshot, and names the parent of the first of them
as its snapshot. The snapshot is therefore buried under $\sigma$ blocks in the proposer's view by
construction, and the finalizers never finalize a block that proof of work has not already buried.

For example, with $\sigma = 4$, a proposer whose best chain has its tip at height 100 carries the
headers at heights 97, 98, 99 and 100. The snapshot is the block at height 96. A finalizer whose
best chain contains that block and reaches height 100 or above votes for the proposal; one whose tip
is at height 99 does not yet.

The carried headers are the proposer's view at proposal time, and proof of work may orphan them
later. A validator needs the snapshot and its ancestry, since that is the block the TFC finalizes,
and does not need the blocks behind the carried headers. The headers still earn their place. They
let a validator check the work and the difficulty of the tail before it fetches any block, they let
a proposer propose its own best chain at once without guessing which blocks the validators hold,
and they lower the time from proposal to decision. They are written without their fat pointers, so
a TFC does not grow with the signatures of older TFCs.

Each TFC names its parent, so the TFCs form the BFT chain, counted from the genesis TFC at BFT
height 0. A TFC's hash identifies it, and the hash covers every field, so a vote for a TFC is a
vote for exactly what it holds. [Activation](activation.md) describes the genesis TFC.

## The fat pointer

A proof-of-work block cites the newest TFC it knows through its fat pointer, carried outside the
block header. The fat pointer holds three things: the hash of the TFC, its BFT height and the round
of Tenderlink that decided it, and the signatures of the finalizers whose precommits decided
it. A TFC with a valid fat pointer and a decided parent is decided, and a block that cites it
commits the work that follows to that decision.

The reference goes by hash because it cannot go by value. A TFC carries proof-of-work headers, so a
block that contained its TFC would contain headers of blocks that contain it in turn. A TFC also
cannot hold the signatures that decided it, since they are signatures over the TFC. The fat pointer
therefore has them beside the hash of the TFC they prove.

The block carries the hash, the height, the round and the list of signers beside its header, which is
a Zcash header, and the signatures travel beside the block. Three details keep the change small for
the rest of the network:

- The block hash is the hash of the header, as in Zcash. One proof of work has one block hash,
  whatever fat pointer accompanies it, and the block a child names as its parent, and the block a
  TFC names as its snapshot, is identified the same way.
- Mining hardware sees the same input as for Zcash.
- The block commitments field binds what the block carries of the fat pointer, so a header cannot be
  paired with a different one. A light client that checks header commitments can therefore trust the
  TFC and the signers a server shows it.

See [Block Format](../../zips/draft-shieldedlabs-crosslink-finality.md#block-header-encoding) for
the encoding and the commitment.

## Validation across the chains

Each chain depends on the other, so validation has a serial dependency in both directions.

- A proof-of-work block that cites a TFC the node has not received cannot be accepted until the TFC
  arrives. A node resolves the citation only against the decided TFCs it holds, and a decided TFC
  is final in its own context, so every TFC a node accepts is final.
- A finalizer cannot vote on a proposal until it holds the proposal's snapshot and that block's
  ancestry.

The dependencies are well-founded. Judging the TFC at BFT height $h$ needs the roster for that
height, which is read from the bonds at the snapshot of the TFC at height $h - 1$, and the
proof-of-work chain up to that snapshot. Judging those proof-of-work blocks needs the TFCs their fat
pointers cite, all of which were decided before them. A node that processes decisions in BFT height
order, each after the proof-of-work blocks up to its snapshot, meets every dependency.

### Not yet determinable

Besides valid and invalid, a TFC or a block can be not yet determinable: the node lacks data that a
rule needs, and no rule it can already evaluate refuses the item. A peer can cite a hash for which
nothing exists, so waiting is never an obligation. The node holds the item, neither accepting nor
refusing it, and judges again when the data arrives, and it may drop such an item without prejudice.
Once the data is held the outcome is final for good, because the data is fixed by the bytes of the
blocks.

The order of checks bounds what an adversary can cost a validator. The rules that read only the
bytes of a TFC come first, including the proof of work of each carried header, which costs one hash
and one Equihash verification and needs no block. Then the headers are linked to a chain the
validator holds. Only after that does the validator fetch a block it does not hold, and the headers
it fetches for carry valid work by then. Signatures of a fat pointer are checked after every rule
that can defer, so a block that waits is not verified again each time. The ZIP specifies this in
[Determinability](../../zips/draft-shieldedlabs-crosslink-finality.md#determinability) and
[Validity of trailing finality certificates](../../zips/draft-shieldedlabs-crosslink-finality.md#validity-of-trailing-finality-certificates).
