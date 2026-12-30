# BFT Protocol

Finalizers agree on one trailing finality certificate (TFC) for each BFT height by running Tenderlink, a variant of Tendermint with votes weighted by stake. This page explains how a height is decided and why the protocol is shaped as it is. The rules themselves are in the [BFT Protocol ZIP](../zips/draft-shieldedlabs-crosslink-bft-protocol.md).

## What the finalizers decide

Proof of work orders transactions. The BFT protocol decides only which snapshots of the proof-of-work chain are final, so the value a height decides is a TFC: a snapshot of the proof-of-work chain, given as a short run of block headers (see [Chain Rules](./trailing-finality/chain-rules.md)). Each height is decided on its own. Once the previous height is decided, its first round starts as soon as the proof-of-work chain holds a new snapshot to decide, and it ends with a decision that any node can check from signatures alone, without having taken part.

Tendermint fits this job. It is a leader-based protocol for a small known set of voters. Its safety needs no assumption about timing, its liveness needs only that the network is eventually well behaved, and a decision is a single quorum of signed precommits, which fits in the fat pointer of a proof-of-work block.

Tenderlink keeps Tendermint's rules for proposing, voting, locking and deciding, and with them its safety argument. It adds what Crosslink needs. Votes are weighted by stake. A finalizer counts the votes of its current round only, so its memory stays bounded. A proposer that proposes an earlier value again sends the votes that justify it, and every finalizer announces each round it enters. A finalizer that lacks the blocks to judge a proposal can judge it later. And a finalizer records what it is about to sign before it signs. The sections below explain each of these.

<details>
<summary>Alternatives and questions: why Tenderlink</summary>

- **Why not use an existing BFT framework?** Shielded Labs worked with existing frameworks first, and judged that a small protocol and codebase of its own suits Crosslink better.
- **Why not a newer protocol that overlaps heights?** Such protocols gain speed by starting one decision before the last is finished. Crosslink decides at most one TFC for each new proof-of-work snapshot, which is slow enough that the gain is not needed.
- **Why keep only the current round's votes?** Tendermint as published keeps votes from every round, so a faulty finalizer could fill a node's memory with votes for far-off rounds. The cost of the bound is that a repeated proposal has to carry its evidence.
- **Is Tenderlink meant for other projects?** It is built for Crosslink, and Crosslink's needs decide what goes into it. The code is open source, so others may use it.

</details>

## Who votes, and how much a vote counts

The voters at a height are the finalizers of its voting roster, the finalizers with the most stake, up to a fixed number (see [Finalizers and Rosters](./staking/finalizers-and-rosters.md)). A finalizer's voting power is its stake, so the share of voting power an attacker holds equals the stake it puts at risk. Counting finalizers instead would let a holder who splits its stake vote once for every piece.

Two thresholds do all the work. A quorum is more than two thirds of the voting power, and a witness set is more than one third. Any two quorums overlap in more than a third of the power, so they share a finalizer that is honest as long as the faulty finalizers hold less than a third. And the faulty finalizers alone can never form a witness set. The thresholds are strict, because stake is not a count of the form 3f + 1 and a threshold of exactly two thirds could let a few equivocators bring two values to a quorum.

## A round

Each height runs in rounds, and each round has a proposer, then a prevote step, then a precommit step.

1. **Propose.** The round's proposer sends a TFC it has built, or a value it was locked on in an earlier round. Each height draws an order of the whole roster in proportion to stake and repeats it, so a finalizer's chance to propose first is its share of the stake, every finalizer proposes once in every full turn of the roster, and an honest proposer always comes up within a bounded number of rounds (see [Proposer selection](../zips/draft-shieldedlabs-crosslink-bft-protocol.md#proposer-selection)).
2. **Prevote.** Each finalizer votes for the proposal if it is valid and the finalizer is willing to vote for it, and votes nil otherwise. A finalizer votes for at most one value in a round.
3. **Precommit.** A finalizer that sees a quorum of prevotes for the proposal precommits it, and locks on it. A finalizer that sees a quorum of nil prevotes, or whose prevote timer runs out, precommits nil.

A quorum of precommits for a value in a round decides it. The ZIP's [Rounds and steps](../zips/draft-shieldedlabs-crosslink-bft-protocol.md#rounds-and-steps) section lists every rule.

For example, take four finalizers of equal stake, with F0 the proposer. F0 proposes a TFC, F0, F1 and F2 prevote for it, and F3, whose proof-of-work chain lacks a block the TFC needs, prevotes nil. Three of four is a quorum, so F0, F1 and F2 precommit and lock on the value. Their three precommits are a quorum of precommits, and the height is decided, whatever F3 did.

## Locks keep a decision from being undone

A finalizer that precommits a value locks on it, and in later rounds prevotes only that value or a re-proposal that comes with proof that a quorum prevoted something newer. A value decided in one round was precommitted, and so locked, by a quorum, and a quorum overlaps every other quorum in a finalizer that stays locked. A different value therefore cannot gather a quorum in a later round unless a member of the first quorum broke its lock. This is Tendermint's own agreement argument, and it uses quorum overlap, locks and signatures, not timing.

One change follows from keeping only the votes of the current round: a proposer that re-proposes a value from an earlier round sends the prevote certificate that justifies it, so that every finalizer can check the claim.

## When a round fails

A proposer may be offline, slow or faulty, and a finalizer cannot tell which. Three timers, for proposing, prevoting and precommitting, bound how long a finalizer waits in each step, and each grows with the round number, so that from some round on the timers outlast any message delay and a round with an honest proposer goes through. Once a quorum of precommits has arrived without agreeing on a value, and the precommit timer has run out, the finalizer starts the next round.

A finalizer that has missed messages catches up without a clock agreed between finalizers. Each finalizer announces every round it enters with a signed round entry vote, and a finalizer that holds votes from a witness set of finalizers in a later round joins that round at once, since at least one of them is honest. A finalizer sends its own votes again until it leaves the round, because the network may lose a message.

## Validity and the voting rule

Tendermint was written for a validity test that every correct process answers the same way at every time. Crosslink's test does not behave like that, in two ways, and the protocol takes each into account without changing Tendermint's safety argument.

- **Validity depends on blocks a finalizer may not have yet.** A TFC is valid if the headers it names form a proper snapshot (see [Chain Rules](./trailing-finality/chain-rules.md)), and a finalizer can judge that only when it holds the blocks the question needs. A value is therefore valid, invalid, or not yet determinable. A finding of valid or invalid is final. A value that is not yet determinable is judged again as blocks arrive, and may become valid or invalid, but never changes after that. A finalizer that cannot accept a proposal yet prevotes nil, and may still lock on, adopt or decide the value later if it proves valid.
- **The voting rule depends on what the finalizer has seen.** Beyond valid, an honest finalizer votes for a TFC only if it fits the finalizer's own best chain (see [Fork Choice and Local Finality](./trailing-finality/fork-choice.md)). This answer is not final and is never recorded. While it is no, the finalizer behaves as if the votes had not arrived yet, and the step's timer casts nil. A decision does not ask it: a quorum has already voted.

The ZIP defines both under [Validity and the voting rule](../zips/draft-shieldedlabs-crosslink-bft-protocol.md#validity-and-the-voting-rule), and Trailing Finality defines the questions themselves: [validity](../zips/draft-shieldedlabs-crosslink-finality.md#validity-of-trailing-finality-certificates) and [voting](../zips/draft-shieldedlabs-crosslink-finality.md#voting-on-trailing-finality-certificates).

A height can therefore wait for proof of work and for no other cause: a proposer proposes only when its headers satisfy the chain rules, which can wait on one proof-of-work block. Liveness assumes the blocks a proposal needs reach the honest finalizers soon after the proposal does, and that the proof-of-work chain they follow stays stable to the confirmation depth.

## Deciding, and what a decision leaves

When a finalizer holds a proposal and a quorum of precommits for it in one round, it decides the TFC for that height, drops its lock and starts the next height. A node that took no part decides the same way from a decision message: a proposal, and precommits of distinct roster members that make a quorum. The [fat pointer](../zips/draft-shieldedlabs-crosslink-finality.md#fat-pointer) of the TFC is built from that certificate.

The outcome is agreed, but the exact set of signatures is not. Peers hold different quorums of the same round's precommits and build different, equally valid fat pointers for one TFC. This shapes the rest of Crosslink: nothing may depend on who voted for what. No finalizer is paid for a vote or punished for a missing one, and no rule burns stake for what a vote set shows (see [Rewards](./staking/rewards.md) and [Slash Forks](./slash-forks.md)).

## Equivocation and restarts

A finalizer equivocates when it signs two different prevotes or two different precommits in one round, or when a proposer signs two different proposals for one round. Any node can check two such messages against the roster of the height, so they are evidence. The protocol does not punish on it, because a rule that burned stake automatically would let a software bug, a duplicated key or a bad release destroy bonds with no human judgement. Users decide whether to terminate a finalizer, by a slash fork, which equivocation evidence can inform.

The risk the protocol does guard against is accidental. A finalizer writes to durable storage, and confirms the write reached the disk, before it signs any message, so that after a crash or restart it signs the same message again rather than a different one. A finalizer that has lost records of heights it may have signed at stays silent until its chain has passed them, and a key signs from one node only.

## Messages and finding finalizers

Proposals, votes, round entry votes and the statuses that tell a peer where a finalizer is travel as signed messages on the live channel of the network, described in [Network Protocol](./network-protocol.md). A finalizer proves it holds a roster key to each peer with a signed hello, and sends its votes to the peers that proved they hold roster keys. A status is only a hint: it lets a peer send the one missing piece, and since every vote and certificate in a message is checked on its own, a false status costs only bandwidth.

Proposals, votes and their signers are public. A finalizer's network address can reveal where it runs, and a finalizer that wants to hide its address can connect through a relay it controls.

## What is open

The voting roster's size, the timeouts and the proposal size limit for Mainnet are not yet chosen, and the signed bytes of messages under post-quantum finalizer keys are not yet specified. The TODO lines in the ZIP list them.
