# Glossary

<div class="draft-bar"><strong><span class="yellow">Unofficial draft.</span> <span class="red">WORK IN PROGRESS.</span></strong></div>
<div class="draft-notice">
<p>Like the <a href="./zips.html">ZIP drafts</a>, this list is maintained automatically, largely by AI coding agents, as Crosslink develops, and changes often. It is not an official statement or commitment by Shielded Labs.</p>
</div>

Crosslink's terms, as the [ZIP drafts](./zips.md) use them. "Code" gives the name the
reference implementation uses where it differs; it appears nowhere else in the book's prose.
[Writing the ZIPs](./editing/zips.md#terms) says how this list is kept.

**Activation stages ($h_0$, $h_1$, $h_2$).** The heights from which staking actions are valid ($h_0$), whose stake selects the first roster ($h_1$), and above which blocks may carry a fat pointer ($h_2$). Defined in [Trailing Finality § Activation stages](./zips/draft-shieldedlabs-crosslink-finality.md#activation-stages). Code: `staking_height`, `roster_height`, `activation_height`.

**BFT chain.** The chain of trailing finality certificates that finalizers decide with bounded Tendermint. Defined in [Trailing Finality § Overview](./zips/draft-shieldedlabs-crosslink-finality.md#overview).

**BFT-final snapshot.** The snapshot of the newest trailing finality certificate a node knows to be decided. Defined in [Trailing Finality § BFT finality](./zips/draft-shieldedlabs-crosslink-finality.md#bft-finality). Code: `bft_final_snapshot`.

**BFT height.** A trailing finality certificate's position in the BFT chain, counted from 0. Defined in [Trailing Finality § Trailing finality certificates](./zips/draft-shieldedlabs-crosslink-finality.md#trailing-finality-certificates). Code: `BftHeight`.

**Bond.** An amount locked and delegated to one finalizer, adding to its voting power and earning staking rewards. Also "delegation bond". Defined in [Staking § Delegation bonds](./zips/draft-shieldedlabs-crosslink-staking.md#delegation-bonds). Code: `DelegationBond`.

**Bond key.** The key whose signature authorizes staking actions on a bond. Defined in [Staking § Bond keys](./zips/draft-shieldedlabs-crosslink-staking.md#bond-keys). Code: `BondKey`.

**Bond state.** Where a bond is in its life: active, unbonding, withdrawn or burned. Defined in [Staking § Bond states](./zips/draft-shieldedlabs-crosslink-staking.md#bond-states). Code: `BondStatus`.

**Bounded Tendermint.** Crosslink's BFT protocol: a variant of Tendermint in which each node's memory stays bounded. Defined in [Bounded Tendermint § Overview](./zips/draft-shieldedlabs-crosslink-bounded-tendermint.md#overview). Code: `tenderlink`, whose bounded engine is named D28.

**Confirmation depth ($\sigma$).** The number of proof-of-work headers a trailing finality certificate carries above its snapshot. Defined in [Trailing Finality § Snapshots and confirmation depth](./zips/draft-shieldedlabs-crosslink-finality.md#snapshots-and-confirmation-depth). Code: `bc_confirmation_depth_sigma`.

**Fat pointer.** The field of a proof-of-work block header that names a trailing finality certificate and carries the finalizer signatures that decided it. Defined in [Trailing Finality § Fat pointer](./zips/draft-shieldedlabs-crosslink-finality.md#fat-pointer). Code: `FatPointerToTFC`.

**Finalizer.** A participant that votes in bounded Tendermint, with voting power equal to the stake delegated to it. Defined in [Staking § Finalizers](./zips/draft-shieldedlabs-crosslink-staking.md#finalizers). Code: validator, in `tenderlink`.

**Finalizer address.** A finalizer's public key with its signature consenting to act as a finalizer; bonds are delegated to it. Defined in [Trailing Finality § Finalizer keys and signatures](./zips/draft-shieldedlabs-crosslink-finality.md#finalizer-keys-and-signatures). Code: `FinalizerAddress`.

**Finalizer commission.** The share of staking rewards paid to roster finalizers rather than to bonds. Defined in [Staking § Finalizer commission](./zips/draft-shieldedlabs-crosslink-staking.md#finalizer-commission). Code: `FINALIZER_COMMISSION_DIVISOR`.

**Inclusion Depth rule.** A proof-of-work block may name a trailing finality certificate only if it lies at least $\sigma + 1$ blocks above that certificate's snapshot. Defined in [Trailing Finality § Validity of proof-of-work blocks](./zips/draft-shieldedlabs-crosslink-finality.md#validity-of-proof-of-work-blocks).

**Last Final Snapshot rule.** The snapshot of the certificate a proof-of-work block's fat pointer names is an ancestor of that block. Defined in [Trailing Finality § Validity of proof-of-work blocks](./zips/draft-shieldedlabs-crosslink-finality.md#validity-of-proof-of-work-blocks).

**Linearity rule.** Each trailing finality certificate's snapshot is its parent certificate's snapshot or a descendant of it. Defined in [Trailing Finality § Validity of trailing finality certificates](./zips/draft-shieldedlabs-crosslink-finality.md#validity-of-trailing-finality-certificates).

**Local finality ($\mathsf{fin}$).** The block a node treats as final; it moves only forward, along the node's best chain. Defined in [Trailing Finality § Local finality](./zips/draft-shieldedlabs-crosslink-finality.md#local-finality). Code: `fin`.

**Lockbox.** A finalizer's ledger balance of earned commission, which a staking action turns into a bond. Defined in [Staking § Finalizer lockboxes](./zips/draft-shieldedlabs-crosslink-staking.md#finalizer-lockboxes). Code: bank.

**Proposer.** The finalizer chosen, weighted by stake, to propose the certificate for one round of bounded Tendermint. Defined in [Bounded Tendermint § Proposer selection](./zips/draft-shieldedlabs-crosslink-bounded-tendermint.md#proposer-selection).

**Roster.** The finalizers whose votes count at a BFT height, with their stake: the largest by stake, up to a fixed number. Defined in [Staking § Rosters](./zips/draft-shieldedlabs-crosslink-staking.md#rosters). Code: `VotingRoster`, `active_roster_max_n`.

**Slash fork.** A rule set users adopt that terminates named finalizers from a given height and burns the bonds delegated to them. Defined in [Staking § Slash forks](./zips/draft-shieldedlabs-crosslink-staking.md#slash-forks). Code: `SlashForkConfig`.

**Snapshot.** The proof-of-work block a trailing finality certificate finalizes: the parent of the first header it carries. Defined in [Trailing Finality § Snapshots and confirmation depth](./zips/draft-shieldedlabs-crosslink-finality.md#snapshots-and-confirmation-depth). Code: `snapshot_block_hash`.

**Staking action.** The part of a transaction that creates, unbonds, withdraws or retargets a bond, or turns lockbox balance into a bond. Defined in [Staking § Staking actions](./zips/draft-shieldedlabs-crosslink-staking.md#staking-actions). Code: `StakingAction`.

**Staking action delay.** The blocks that must pass between a bond's creation and its unbond, and between its unbond and its withdrawal: one more than a staking day's length, so the later action falls on a later staking day. Defined in [Staking § Staking days](./zips/draft-shieldedlabs-crosslink-staking.md#staking-days). Code: `STAKING_ACTION_DELAY`.

**Staking day.** The window at the start of each staking period in which bonds can be created, unbonded and withdrawn. Defined in [Staking § Staking days](./zips/draft-shieldedlabs-crosslink-staking.md#staking-days). Code: `STAKING_DAY_WINDOW`.

**Staking period.** The fixed number of blocks from one staking day to the next. Defined in [Staking § Staking days](./zips/draft-shieldedlabs-crosslink-staking.md#staking-days). Code: `STAKING_PERIOD`.

**STP.** Shielded Transport Protocol: the encrypted transport over which Crosslink nodes and finalizers talk. Defined in [Network Protocol § Transport](./zips/draft-shieldedlabs-crosslink-networking.md#transport). Code: `shielded_transport_pigeon`.

**Tail Confirmation rule.** The headers a trailing finality certificate carries are the $\sigma$-block tail of a valid proof-of-work chain. Defined in [Trailing Finality § Validity of trailing finality certificates](./zips/draft-shieldedlabs-crosslink-finality.md#validity-of-trailing-finality-certificates).
**Trailing finality certificate (TFC).** A block of the BFT chain. Decided by the finalizers, it finalizes one snapshot. Defined in [Trailing Finality § Trailing finality certificates](./zips/draft-shieldedlabs-crosslink-finality.md#trailing-finality-certificates). Code: `TFC`, `BftBlock`.

**Vote namespace.** Bytes appended to each vote before signing, so that a vote cast under one set of slash forks does not count under another. Defined in [Bounded Tendermint § Votes](./zips/draft-shieldedlabs-crosslink-bounded-tendermint.md#votes). Code: `VoteNamespace`.
