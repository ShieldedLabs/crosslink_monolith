# Glossary

<div class="draft-bar"><strong><span class="yellow">Unofficial draft.</span> <span class="red">WORK IN PROGRESS.</span></strong></div>
<div class="draft-notice">
<p>Like the <a href="./zips.html">ZIP drafts</a>, this list is maintained automatically, largely by AI coding agents, as Crosslink develops, and changes often. It is not an official statement or commitment by Shielded Labs.</p>
</div>

Crosslink's terms, as the [ZIP drafts](zips.md) use them. "Code" gives the name the
reference implementation uses where it differs; it appears nowhere else in the book's prose.
[Writing the ZIPs](editing/zips.md#terms) says how this list is kept.

**Activation height (of a slash fork rule).** The height of the proof-of-work block at which a slash fork rule burns bonds. Defined in [Slash Forks § Terminology](zips/draft-shieldedlabs-crosslink-slash-forks.md#terminology).

**Activation stages ($h_0$, $h_1$, $h_2$).** The activation height of Crosslink's network upgrade, from which its rules apply ($h_0$), and two heights at offsets from it: the one whose stake selects the first roster ($h_1$), and the one above which blocks may carry a fat pointer ($h_2$). Defined in [Trailing Finality § Activation stages](zips/draft-shieldedlabs-crosslink-finality.md#activation-stages). Code: `activation_height`, `roster_height`, `finality_height`.

**Assured Finality.** For all honest nodes at all times, their local finalities lie on one chain: one is an ancestor of the other or they are equal. Defined in [Trailing Finality § Security properties](zips/draft-shieldedlabs-crosslink-finality.md#security-properties).

**Base family, BFT family.** The two families of NewNet messages: the base family carries everything that does not depend on the BFT protocol, and the BFT family carries the messages of the finalizers' protocol. Defined in [Network Protocol § Terminology](zips/draft-shieldedlabs-crosslink-networking.md#terminology).

**BFT chain.** The chain of trailing finality certificates that finalizers decide with Tenderlink. Defined in [Trailing Finality § Overview](zips/draft-shieldedlabs-crosslink-finality.md#overview).

**BFT-final snapshot.** The snapshot of the newest trailing finality certificate a node knows to be decided. Defined in [Trailing Finality § BFT finality](zips/draft-shieldedlabs-crosslink-finality.md#bft-finality). Code: `bft_final_snapshot`.

**BFT frame.** A BFT-family message that carries votes, and with them a proposal, certificates or both. Defined in [Network Protocol § Terminology](zips/draft-shieldedlabs-crosslink-networking.md#terminology).

**BFT height.** A trailing finality certificate's position in the BFT chain, counted from 0. Defined in [Trailing Finality § Trailing finality certificates](zips/draft-shieldedlabs-crosslink-finality.md#trailing-finality-certificates). Code: `BftHeight`.

**Bond.** An amount locked and delegated to one finalizer, adding to its voting power and earning staking rewards. Defined in [Staking § Bond records](zips/draft-shieldedlabs-crosslink-staking.md#bond-records). Code: `Bond`.

**Bond key.** The key whose signature authorizes staking actions on a bond. Defined in [Staking § Bond keys](zips/draft-shieldedlabs-crosslink-staking.md#bond-keys). Code: `BondKey`.

**Bond salt.** A random value in the terms of a bond's creation that keeps two otherwise identical bonds from deriving the same bond key. Defined in [Staking § Terminology](zips/draft-shieldedlabs-crosslink-staking.md#terminology).

**Bond state.** Where a bond is in its life: active or unbonding. Defined in [Staking § Bond states](zips/draft-shieldedlabs-crosslink-staking.md#bond-states). Code: `BondStatus`.

**Bond viewing key.** A key derived from the secret that an account's bond keys derive from, which recognises the account's bonds on the chain by their detection tags and cannot sign for them. Defined in [Staking § Bond keys](zips/draft-shieldedlabs-crosslink-staking.md#bond-keys). Code: `BondViewingKey`.

**Burn set.** The bonds that a slash fork rule burns. Defined in [Slash Forks § Burning bonds](zips/draft-shieldedlabs-crosslink-slash-forks.md#burning-bonds).

**Candidate ($\mathsf{candidate}(H)$).** For a proof-of-work block $H$ with a fat pointer, the lower of the snapshot of the TFC it names and the block $\sigma$ below $H$. Defined in [Trailing Finality § Local finality](zips/draft-shieldedlabs-crosslink-finality.md#local-finality).

**Certificate proof.** A proof that each fat pointer of a list, from the first on, has a precommit quorum by the signers its bitmap names, checked without the signatures. Defined in [Network Protocol § Proofs of certificates](zips/draft-shieldedlabs-crosslink-networking.md#proofs-of-certificates).

**Co-signature.** A second signature on a vote or proposal, by a newer hot key of its signer than the roster names; a finalizer whose decided chain carries that newer key counts the vote or proposal only with it. Defined in [BFT Protocol § Finalizer discovery and connections](zips/draft-shieldedlabs-crosslink-bft-protocol.md#finalizer-discovery-and-connections). Code: `CoSig`, `cosig`.

**Cold key.** A finalizer's long-lived identity key, under a hash-based signature scheme; it signs hot-key certificates only. Defined in [Trailing Finality § Finalizer keys and signatures](zips/draft-shieldedlabs-crosslink-finality.md#finalizer-keys-and-signatures).

**Confirmation depth ($\sigma$).** The number of proof-of-work headers a trailing finality certificate carries above its snapshot. Defined in [Trailing Finality § Snapshots and confirmation depth](zips/draft-shieldedlabs-crosslink-finality.md#snapshots-and-confirmation-depth). Code: `bc_confirmation_depth_sigma`.

**Crosslink finality.** The finality Crosslink provides: accountable, because the chain holds the finalizers' signed votes; irreversible within the protocol, so that undoing a final block takes a change of software by users; objectively verifiable from a node's own block history; and globally consistent, so that all nodes with enough valid blocks agree on what is final. See [Security Properties](concepts/security-properties.md).

**Crosslink test network.** The test network that runs Crosslink, separate from Zcash's Testnet. Defined in [Trailing Finality § Terminology](zips/draft-shieldedlabs-crosslink-finality.md#terminology).

**Decided TFC.** A TFC with a valid fat pointer whose parent is decided; the genesis TFC is decided by construction. Defined in [Trailing Finality § Terminology](zips/draft-shieldedlabs-crosslink-finality.md#terminology).

**Detection tag.** A keyed hash, under the holder's bond viewing key, of a new bond's key and the terms of its creation, which a create or a conversion carries so that the holder can recognise the bond. Defined in [Staking § Bond keys](zips/draft-shieldedlabs-crosslink-staking.md#bond-keys). Code: `BondTag`.

**Equivocation.** Signing two conflicting messages. Defined in [BFT Protocol § Equivocation](zips/draft-shieldedlabs-crosslink-bft-protocol.md#equivocation).

**Extension rule.** The TFC a proof-of-work block's fat pointer names is at least as late in the BFT chain as the one its parent names. Defined in [Trailing Finality § Validity of proof-of-work blocks](zips/draft-shieldedlabs-crosslink-finality.md#validity-of-proof-of-work-blocks).

**Fat pointer.** The name of a trailing finality certificate in a proof-of-work block, with the finalizer signatures that decided it, which travel beside the block. Defined in [Trailing Finality § Fat pointer](zips/draft-shieldedlabs-crosslink-finality.md#fat-pointer). Code: `FatPointerToTFC`.

**Fat-pointer history.** The list of the fat pointers that the blocks of a proof-of-work branch carry, or that the TFCs of the BFT chain carry, committed to by the root of a Merkle tree. Defined in [Trailing Finality § Fat-pointer histories](zips/draft-shieldedlabs-crosslink-finality.md#fat-pointer-histories). Code: `History`, in `fat_pointer_history`.

**Final Agreement.** An assumption about the BFT protocol: any two decided TFCs that honest nodes have held lie on one chain. Defined in [Trailing Finality § Model and assumptions](zips/draft-shieldedlabs-crosslink-finality.md#the-bft-subprotocol).

**Finalization safety hazard.** The record a node makes when the candidate of its new best chain conflicts with its local finality, which can happen only if the assumptions of Assured Finality have failed. Defined in [Trailing Finality § Security properties](zips/draft-shieldedlabs-crosslink-finality.md#security-properties).

**Finalizer.** A participant that votes in Tenderlink, with voting power equal to the stake delegated to it. Defined in [Staking § Finalizers](zips/draft-shieldedlabs-crosslink-staking.md#finalizers). Code: validator, in `tenderlink`.

**Finalizer address.** What a bond names its finalizer by: the hash `K` of the finalizer's cold key and its intent secret `r`, from which a chain derives the finalizer's identity, written in Bech32m under `zfin`, `zfintest` or `zfinregtest`. Defined in [Staking § Finalizers](zips/draft-shieldedlabs-crosslink-staking.md#finalizers). Code: `FinalizerAddress`.

**Finalizer commission.** The share of staking rewards paid to roster finalizers. Defined in [Staking § Finalizer commission](zips/draft-shieldedlabs-crosslink-staking.md#finalizer-commission). Code: `FINALIZER_COMMISSION_DIVISOR`.

**Finalizer hello.** The BFT-family message by which a node shows a peer that it holds a voting key. Defined in [Network Protocol § Terminology](zips/draft-shieldedlabs-crosslink-networking.md#terminology).

**Finalizer rewards.** A finalizer's ledger balance of earned commission, which a staking action turns into a bond. Defined in [Staking § Finalizer rewards](zips/draft-shieldedlabs-crosslink-staking.md#finalizer-rewards). Code: bank.

**Finalizer's last conversion.** The transaction that last converted the finalizer's rewards into a bond. Defined in [Staking § Terminology](zips/draft-shieldedlabs-crosslink-staking.md#terminology). Code: `last_conversion`.

**Guided repair.** Recovery of missing proposals or decisions by requesting evidence from peers. Defined in [BFT Protocol § Liveness over a lossy network](zips/draft-shieldedlabs-crosslink-bft-protocol.md#liveness-over-a-lossy-network).

**Hello.** The base-family message a node sends once on each connection to tell its protocol version and capabilities. Defined in [Network Protocol § Hello](zips/draft-shieldedlabs-crosslink-networking.md#hello).

**Honest at time $t$.** A node is honest at time $t$ if it has followed the protocol up to and including $t$; a node that an adversary cuts off from the network is not honest. Defined in [Trailing Finality § Terminology](zips/draft-shieldedlabs-crosslink-finality.md#terminology).

**Hot key.** A finalizer's voting key, under the same hash-based signature scheme as its cold key. Defined in [Trailing Finality § Finalizer keys and signatures](zips/draft-shieldedlabs-crosslink-finality.md#finalizer-keys-and-signatures). Code: `HotKeys`, `hot_key`.

**Hot-key certificate.** A cold key's signed statement that a hot key of a given version is its finalizer's, published as a staking action. Each must raise the version in force, and rosters name the new key from the first snapshot at or after the block that publishes it. Defined in [Trailing Finality § Hot keys](zips/draft-shieldedlabs-crosslink-finality.md#hot-keys). Code: `HotKeyCertificate`, `PublishHotKey`.

**Key rotation.** The replacement of a finalizer's hot key by a hot-key certificate of a higher key version, in force in the first roster whose snapshot holds the certificate. Defined in [Trailing Finality § Finalizer keys and signatures](zips/draft-shieldedlabs-crosslink-finality.md#finalizer-keys-and-signatures).

**Key version.** The version a hot-key certificate gives its hot key; it must be greater than the version in force, and versions may skip. Defined in [Trailing Finality § Finalizer keys and signatures](zips/draft-shieldedlabs-crosslink-finality.md#finalizer-keys-and-signatures). Code: `key_version`.

**Last Final Snapshot rule.** The snapshot of the certificate a proof-of-work block's fat pointer names is an ancestor of that block. Defined in [Trailing Finality § Validity of proof-of-work blocks](zips/draft-shieldedlabs-crosslink-finality.md#validity-of-proof-of-work-blocks).

**Linearity rule.** Each trailing finality certificate's snapshot is a descendant of its parent certificate's snapshot, never the same block, unless the parent is the genesis certificate. Defined in [Trailing Finality § Validity of trailing finality certificates](zips/draft-shieldedlabs-crosslink-finality.md#validity-of-trailing-finality-certificates).

**Local finality ($\mathsf{fin}$).** The block a node treats as final; it moves only forward, along the node's best chain. Defined in [Trailing Finality § Local finality](zips/draft-shieldedlabs-crosslink-finality.md#local-finality). Code: `fin`.

**Local fin-depth.** The property that a node's local finality always lay at or below the block $\sigma$ from the tip of one of its own earlier best chains. Defined in [Trailing Finality § Security argument](zips/draft-shieldedlabs-crosslink-finality.md#security-argument).

**Local finalization linearity.** A node's local finality never rolls back. Defined in [Trailing Finality § Security properties](zips/draft-shieldedlabs-crosslink-finality.md#security-properties).

**Lock, valid value.** A lock is a value and a round, held by a finalizer that has precommitted the value in that round; a valid value is held by a finalizer that has seen a prevote certificate for it. Defined in [BFT Protocol § Terminology](zips/draft-shieldedlabs-crosslink-bft-protocol.md#terminology).

**NewNet.** The peer-to-peer protocol Crosslink nodes run on top of STP, carrying blocks, transactions, TFC sync and BFT messages. Defined in [Network Protocol § NewNet](zips/draft-shieldedlabs-crosslink-networking.md#newnet). Code: `new_network`.

**Nil.** A vote for no value. Defined in [BFT Protocol § Terminology](zips/draft-shieldedlabs-crosslink-bft-protocol.md#terminology).

**Not yet determinable.** The third outcome of judging a TFC or a proof-of-work block, beside valid and invalid: this node lacks data that a rule needs, and no rule it can already evaluate refuses the item. Defined in [Trailing Finality § Validity of trailing finality certificates](zips/draft-shieldedlabs-crosslink-finality.md#validity-of-trailing-finality-certificates).

**One-third bound.** An assumption about the BFT protocol: for every BFT height, fewer than one third of the voting units are ever cast non-honestly. Defined in [Trailing Finality § Model and assumptions](zips/draft-shieldedlabs-crosslink-finality.md#the-bft-subprotocol).

**Precommit certificate.** For a round and a value, the precommits for that value in that round by distinct roster members that together are a quorum; it decides the value. Defined in [BFT Protocol § Terminology](zips/draft-shieldedlabs-crosslink-bft-protocol.md#terminology).

**Precommit quorum.** For a TFC, valid precommits for it in one round by roster members that together hold more than two thirds of the roster's stake. Defined in [Network Protocol § Terminology](zips/draft-shieldedlabs-crosslink-networking.md#terminology).

**Prefix Agreement.** An assumption about proof of work: honest nodes agree, whenever they look, on their confirmed prefixes, those pruned by $\sigma$ blocks. Defined in [Trailing Finality § Model and assumptions](zips/draft-shieldedlabs-crosslink-finality.md#the-proof-of-work-subprotocol).

**Prefix Consistency.** An assumption about proof of work: a node's chain pruned by $\sigma$ blocks is a prefix of every honest node's later best chain. Defined in [Trailing Finality § Model and assumptions](zips/draft-shieldedlabs-crosslink-finality.md#the-proof-of-work-subprotocol).

**Prevote certificate.** For a round and a value, the prevotes for that value in that round by distinct roster members that together are a quorum. Defined in [BFT Protocol § Terminology](zips/draft-shieldedlabs-crosslink-bft-protocol.md#terminology).

**Proof of chain work.** A sample of a chain's blocks, with the paths that tie each to the history tree roots in a tip's header, from which a peer's claim about the total work of its chain is checked. Defined in [Network Protocol § Proofs of chain work](zips/draft-shieldedlabs-crosslink-networking.md#proofs-of-chain-work).

**Proposer.** The finalizer chosen to propose the certificate for one round of Tenderlink. Defined in [BFT Protocol § Proposer selection](zips/draft-shieldedlabs-crosslink-bft-protocol.md#proposer-selection).

**Quorum.** Votes from finalizers holding more than two thirds of the roster's voting power. Defined in [BFT Protocol § Terminology](zips/draft-shieldedlabs-crosslink-bft-protocol.md#terminology).

**Redelegate, unbond, withdraw.** The staking actions that move an active bond to another finalizer, start its exit so that it becomes unbonding, and take an unbonding bond's value back into the holder's ordinary funds. Defined in [Staking § Staking actions](zips/draft-shieldedlabs-crosslink-staking.md#staking-actions).

**Round.** One attempt, at a BFT height, to decide a TFC, in three steps: propose, prevote and precommit. Defined in [BFT Protocol § Rounds and steps](zips/draft-shieldedlabs-crosslink-bft-protocol.md#rounds-and-steps).

**Round entry vote.** A signed message in which a finalizer says it has entered a round. Defined in [BFT Protocol § Round entry votes](zips/draft-shieldedlabs-crosslink-bft-protocol.md#round-entry-votes).

**Round-jump certificate.** For a round, signed votes of any kind from that round or later, by distinct roster members that together have witness weight. Defined in [BFT Protocol § Terminology](zips/draft-shieldedlabs-crosslink-bft-protocol.md#terminology).

**Round-skip certificate.** For a round, the precommits of that round for any values or nil, by distinct roster members that together are a quorum. Defined in [BFT Protocol § Terminology](zips/draft-shieldedlabs-crosslink-bft-protocol.md#terminology).

**Roster.** The finalizers whose votes count at a BFT height, with their stake: the largest by stake, up to a fixed number. Also called the voting roster, beside the rewards roster that splits the finalizer commission of a block. Defined in [Staking § Rosters](zips/draft-shieldedlabs-crosslink-staking.md#rosters). Code: `VotingRoster`, `active_roster_max_n`.

**Share pool.** The one pool whose shares hold the worth of every active bond and of the finalizer rewards of the rewards roster; a block's bond pool is one addition to its total, and a holder's value is its shares' worth rounded down. Defined in [Staking § Share pool](zips/draft-shieldedlabs-crosslink-staking.md#share-pool). Code: `SharePool`, in `bond-accel`.

**Signer bitmap.** The part of a fat pointer that names its signers: 16 bytes, one bit for each of 128 roster positions, set at each signer's position. Defined in [Trailing Finality § Fat pointer](zips/draft-shieldedlabs-crosslink-finality.md#fat-pointer). Code: `Certificate::signer_bitmap`.

**Slash fork.** A hard fork that users adopt by configuring their nodes: it terminates named finalizers, removes them from the voting roster and burns the bonds delegated to them. Defined in [Slash Forks § Terminology](zips/draft-shieldedlabs-crosslink-slash-forks.md#terminology).

**Slash fork activation height.** The greatest activation height among the slash fork rules in force at a TFC; a proof-of-work block below it may not name that TFC. Defined in [Trailing Finality § Trailing finality certificates](zips/draft-shieldedlabs-crosslink-finality.md#trailing-finality-certificates). Code: `do_not_include_until_bc_height`.

**Slash fork rule.** One slash fork: its activation height, its BFT height or none, and the finalizers it terminates. Defined in [Slash Forks § Slash fork rules](zips/draft-shieldedlabs-crosslink-slash-forks.md#slash-fork-rules). Code: `SlashForkConfig`.

**Slash fork set.** The slash fork rules in force for a chain, in canonical order. Defined in [Slash Forks § Slash fork rules](zips/draft-shieldedlabs-crosslink-slash-forks.md#slash-fork-rules).

**Slash window.** The heights from $A - W$ up to but not including $A$, for a slash fork rule with activation height $A$ and $W = 2P - D$; the bonds delegated to a terminated finalizer at the end of a block of it are burned. Defined in [Slash Forks § Burning bonds](zips/draft-shieldedlabs-crosslink-slash-forks.md#burning-bonds).

**Snapshot.** The proof-of-work block a trailing finality certificate finalizes: the parent of the first header it carries. Defined in [Trailing Finality § Snapshots and confirmation depth](zips/draft-shieldedlabs-crosslink-finality.md#snapshots-and-confirmation-depth). Code: `snapshot_block_hash`.

**Sticky fork choice.** A node applies Zcash fork choice only to eligible chains that contain the node's local finality. Defined in [Trailing Finality § Best chain](zips/draft-shieldedlabs-crosslink-finality.md#best-chain).

**Staker.** A holder of a bond, who delegates its stake to a finalizer and may redelegate or exit it. Also "delegator". See [The Five Component Model](concepts/five-component-model.md#stakers).

**Staking action.** The part of a transaction that creates, unbonds, withdraws or redelegates a bond, converts finalizer rewards into a bond, or publishes a hot-key certificate. Defined in [Staking § Staking actions](zips/draft-shieldedlabs-crosslink-staking.md#staking-actions). Code: `StakingAction`.

**Staking action delay.** The blocks that must pass between a bond's creation and its unbond, and between its unbond and its withdrawal: one more than a staking day's length, so the later action falls on a later staking day. Defined in [Staking § Staking days](zips/draft-shieldedlabs-crosslink-staking.md#staking-days). Code: `STAKING_ACTION_DELAY`.

**Staking day.** The window at the start of each staking period in which bonds can be created, unbonded and withdrawn. Defined in [Staking § Staking days](zips/draft-shieldedlabs-crosslink-staking.md#staking-days). Code: `STAKING_DAY_WINDOW`.

**Staking period.** The fixed number of blocks from one staking day to the next. Defined in [Staking § Staking days](zips/draft-shieldedlabs-crosslink-staking.md#staking-days). Code: `STAKING_PERIOD`.

**Staking pools.** The chain value pools that hold the value of active bonds, of unbonding bonds and of finalizer rewards. Defined in [Staking § Terminology](zips/draft-shieldedlabs-crosslink-staking.md#terminology).

**Staking subsidy.** The part of a block's subsidy that is issued to staking. Defined in [Staking § Terminology](zips/draft-shieldedlabs-crosslink-staking.md#terminology).

**STP.** Shielded Transport Protocol: the encrypted transport over which Crosslink nodes and finalizers talk. Defined in [Network Protocol § Transport](zips/draft-shieldedlabs-crosslink-networking.md#transport). Code: `shielded_transport_pigeon`.

**Tail Confirmation rule.** The headers a trailing finality certificate carries are $\sigma$ consecutive proof-of-work headers, each with valid proof of work, the deepest naming as its parent a block the validator holds. Defined in [Trailing Finality § Validity of trailing finality certificates](zips/draft-shieldedlabs-crosslink-finality.md#validity-of-trailing-finality-certificates).

**Tenderlink.** Crosslink's BFT protocol: a variant of Tendermint, heavily inspired by it, in which each node's memory stays bounded. Defined in [BFT Protocol § Terminology](zips/draft-shieldedlabs-crosslink-bft-protocol.md#terminology).

**Terminated finalizer.** A finalizer named by a slash fork rule. Defined in [Slash Forks § Terminology](zips/draft-shieldedlabs-crosslink-slash-forks.md#terminology).

**Trailing finality certificate (TFC).** A block of the BFT chain. Decided by the finalizers, it finalizes one snapshot. Defined in [Trailing Finality § Trailing finality certificates](zips/draft-shieldedlabs-crosslink-finality.md#trailing-finality-certificates). Code: `TFC`, `BftBlock`.

**Vote namespace.** A 32-byte value derived from the slash fork rules in force at a BFT height, appended to the signed bytes of a prevote or precommit when it is not zero and bound inside the signed bytes of a proposal and a round entry vote, so that a vote cast under one slash fork set does not count under another. Defined in [Slash Forks § Vote namespace](zips/draft-shieldedlabs-crosslink-slash-forks.md#vote-namespace). Code: `VoteNamespace`.

**Voting rule.** The condition, depending on a finalizer's own best chain, under which an honest finalizer votes for a valid TFC; it is not part of validity. Also called honest voting. Defined in [Trailing Finality § Voting on trailing finality certificates](zips/draft-shieldedlabs-crosslink-finality.md#voting-on-trailing-finality-certificates).
