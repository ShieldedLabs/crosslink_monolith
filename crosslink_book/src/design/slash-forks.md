# Slash Forks

Crosslink has no automatic slashing. When users judge that finalizers have failed, they punish them with a slash fork: a hard fork that each user adopts by naming the failed finalizers in the configuration of their node. The fork removes those finalizers from voting and burns the bonds delegated to them. The rules are specified in the [Slash Forks ZIP](../zips/draft-shieldedlabs-crosslink-slash-forks.md).

## Why users decide

Finality is worth having only if failing at it has a price, and in a Tendermint-style protocol that price is usually automatic slashing. Crosslink cannot make it automatic. Finalizers decide by votes that the proof-of-work chain does not see in full, two valid proof-of-work chains can disagree about which votes happened, and "well behaved" is not a precise property. A stall cannot be proven permanent from inside the protocol, since a finalizer that comes back a minute later has not, in hindsight, stalled for ever. An automatic rule could cover provable double signing, but not the stalls and censorship that matter most for liveness, and it could punish an honest finalizer for a network partition or a software bug. The judgement is left to the people who bear the loss, helped by tools that inform them but cannot decide for them. See [Why users decide](../zips/draft-shieldedlabs-crosslink-slash-forks.md#why-users-decide).

This is the last step of the accountability chain described in [The Five Component Model](../concepts/five-component-model.md). Finalizers prevent rollbacks, and stakers hold finalizers accountable by moving their bonds. Users, collectively, hold stakers accountable: if stakers fail in that duty, users can disempower and punish them with an emergency user-led hard fork. A slash fork is that power used in a structured way, with a tested implementation and few inputs, and not as an ad hoc code change made under time pressure.

The design is a stick held in reserve. If misbehaviour is visible early, delegators redelegate their bonds away before the burn window opens, and the finalizer loses its stake to the threat and not to a fork. A delegator who stays on a failed finalizer accepts the risk. This works only if delegators expect users to adopt a fork, so the norm has to be known in advance and adopting a fork has to be cheap.

## When a slash fork is legitimate

Crosslink asks the Zcash community to agree in advance on a norm for emergency user-led hard forks, so that there is less confusion and debate when one is called for. The protocol does not enforce the norm; its force comes from the community upholding it.

- A fork answers failures of layer-1 security: a failure to prevent rollback or double spending, to keep the network live, or to preserve censorship resistance, including would-be miners, finalizers or stakers being systematically kept from taking part.
- A fork does not answer application-layer failures such as wallet bugs, bridge exploits, custodial failures or user mistakes, and it is never a way to reverse thefts or make users whole.
- Holding a large share of hash power, finalization power or stake is not a violation. A fork must not disadvantage anyone solely for being large, and it is not a means to settle governance disputes, monetary policy or ordinary protocol changes.
- A fork is narrow: it addresses only the failure, avoids collateral change, and preserves the state of honest users.

Whether a case in which nothing has stalled but permanently absent finalizers keep the voting share near two thirds falls within the norm is open; the ZIP records it as a `TODO`.

## What a slash fork changes

A slash fork rule has three parts: an activation height on the proof-of-work chain, a BFT height, and the set of finalizers it terminates. It has no amount to tune, because a fraction is a parameter users would disagree about, and no free-form code change, because the space of possible edits is too large for users to agree on and exposes edge cases that corrupt state. With so few choices, users who see the same failure converge on the same rule without negotiating. The operator names each finalizer by its signed finalizer address, so a mistyped key cannot burn the bonds of an unrelated finalizer. See [Why a small rule](../zips/draft-shieldedlabs-crosslink-slash-forks.md#why-a-small-rule).

A node with no rules in its configuration is not on a slash fork, and every slash fork is a hard fork: nothing in consensus, no finalizer and no miner triggers one. The rules take effect in two places.

- On the BFT chain, from the rule's BFT height, the terminated finalizers leave the voting roster. The finalizers ranked just below the cut take their places, and the quorum is computed on the reduced roster, so the remaining finalizers can reach two thirds again. A terminated finalizer remains a finalizer: if stake delegated to it after the burn ranks high enough, it returns to the roster. See [Excluding terminated finalizers](../zips/draft-shieldedlabs-crosslink-slash-forks.md#excluding-terminated-finalizers).
- On the proof-of-work chain, at the activation height, the bonds delegated to the terminated finalizers are burned, along with their finalizer rewards. See [Burning bonds](../zips/draft-shieldedlabs-crosslink-slash-forks.md#burning-bonds).

The voting roster after a slash is a function of the finalized snapshot of the previous certificate and the rules alone. It cannot depend on staking actions up to the proof-of-work tip, or on the highest certificate the proof-of-work chain points at, because Tenderlink assumes every finalizer has the same roster and different chains may validly disagree about recent proof-of-work. See [Rationale for the voting roster and the vote namespace](../zips/draft-shieldedlabs-crosslink-slash-forks.md#rationale-for-the-voting-roster-and-the-vote-namespace).

## What burns

Most staking actions already on the chain are unrelated to any terminated finalizer. Reclaiming them would be unjust, would need extra machinery, and in a long stall would look like a very large reorganization. A slash fork therefore respects them, and burns only the bonds whose keys were delegated to a terminated finalizer in a window of 13 days before the activation height, together with the finalizer's own rewards. Burned value goes to Zcash's NSM Value Balance, which later block subsidies reissue slowly, so nobody gains directly by causing a burn.

The window exists because of how bonds leave. If only the bonds delegated at the activation height burned, a delegator who saw misbehaviour coming could unbond, wait out the staking action delay, withdraw and be gone before the burn. The window is the shortest one in which no bond that was delegated can have withdrawn by the activation height, and every activation height is a multiple of the staking period so that one length serves every rule. A bond that redelegates away from the terminated finalizer inside the window still burns, so stake cannot hop to a safe finalizer at the last moment, while a redelegate before the window costs nothing and is a delegator's own act of accountability. See [The slash window](../zips/draft-shieldedlabs-crosslink-slash-forks.md#the-slash-window).

The finalizer's rewards burn too. Otherwise a terminated finalizer could convert its accumulated commission into a fresh bond after the activation height, keep its stake and its way back onto the roster, and only its delegators would be punished. See [Rationale for the burn](../zips/draft-shieldedlabs-crosslink-slash-forks.md#rationale-for-the-burn).

For example, let finalizer T be terminated at activation height A.

- A bond delegated to T throughout the window burns.
- A bond unbonded from T inside the window burns, because its earliest withdrawal falls after A.
- A bond redelegated from T to another finalizer inside the window burns, and so does one redelegated onto T.
- A bond that left T before the window opened does not burn, and neither does one created on T at or after A.

The [worked example](../zips/draft-shieldedlabs-crosslink-slash-forks.md#worked-example) in the ZIP follows eight such bonds with block heights.

## Bridging the fork

A slash fork has to move BFT and proof-of-work at different moments without disturbing either. After a stall, proof-of-work blocks keep naming the last certificate decided before the stall. Once enough finalizers adopt the fork, the reduced roster produces new certificates, and these must not reach proof-of-work before the activation height, or part of the network would follow a chain the rest does not yet accept.

Each trailing finality certificate therefore carries the slash fork rules that take effect at its BFT height and a slash fork activation height, and a proof-of-work block may name a certificate only if the block is at or above that height. The activation height never decreases along the BFT chain and rises only in a certificate that carries rules, so a proposer cannot hold back every later certificate without a rule that every honest node has adopted. Between its BFT height and the activation height the BFT layer keeps deciding certificates under the new roster, while proof-of-work carries on as before; from the activation height proof-of-work blocks name the new certificates. See [Slash forks in trailing finality certificates](../zips/draft-shieldedlabs-crosslink-slash-forks.md#slash-forks-in-trailing-finality-certificates) and the [Rationale for the slash fork activation height](../zips/draft-shieldedlabs-crosslink-slash-forks.md#rationale-for-the-slash-fork-activation-height).

## Keeping the two sides apart

Votes are signed together with a namespace, a hash of every slash fork rule in force at their BFT height. A node on a different set of rules sees only votes it cannot verify, so the two sides split cleanly at the BFT height and cannot be led across the fork by a mix of the two sets of votes. The namespace covers every rule in force and not only the newest, so a node that has missed an earlier rule cannot take part in a later one. See [Vote namespace](../zips/draft-shieldedlabs-crosslink-slash-forks.md#vote-namespace).

## Adopting a fork

Operators adopt a rule by adding it to their configuration, and a node must carry every rule in force on the chain it follows, including past ones, because the votes it checks are signed under a namespace that covers them all. Three choices keep adoption safe. See [Adopting a slash fork](../zips/draft-shieldedlabs-crosslink-slash-forks.md#adopting-a-slash-fork).

- The BFT height lies above that of every certificate that a proof-of-work block names, since a certificate decided without the rule is invalid from the rule's BFT height up.
- The activation height lies beyond the newest block the chain has finalized, and far enough ahead that users, miners and finalizers can adopt the rule first.
- The rule does not terminate every finalizer on the roster at its BFT height, because no certificate can be decided with an empty roster.

If adoption is incomplete the chain splits. Below the BFT height both sides agree. At it, the nodes that adopted the rule decide a certificate the others reject, and two BFT chains form. From the activation height the bond states differ, and the proof-of-work chain splits when a miner builds on a block that the other side rejects. A node that later adopts the rule reconverges with the fork, losing nothing if it decided no certificate at the BFT height or above, which is the case in the stall a slash fork answers. The protocol does not decide which chain is canonical: a fork that most users, miners and finalizers adopt behaves like a network upgrade, and one that few adopt leaves two chains with no clear successor. That is the intended pressure. A fork needs the agreement of essentially every node, so its design pushes users toward few choices and an early, visible case. See [Divergence and reconvergence](../zips/draft-shieldedlabs-crosslink-slash-forks.md#divergence-and-reconvergence).

## Scenarios

- **Outright stall.** BFT stops, and the offline participants are identifiable. The information every node has stays consistent, so this is the easy case, though an operator may be in the next case without knowing it.
- **Flaky stall.** BFT stalls, resumes and stalls again; this is a gradient, not a category. Certificates can be decided between the choice of a BFT height and the adoption of the rule. Those at or above the BFT height are invalid under the rule, and if proof-of-work blocks name any of them, operators choose a rule with a higher BFT height and adopt that one.
- **Spring cleaning.** Nothing stalls, but the stake-weighted share of finalizers that actually vote drifts toward two thirds because some are permanently gone. The fork then acts as a deadline by which stakers must move, more than as a punishment.

## Open questions

The ZIP's [Open issues](../zips/draft-shieldedlabs-crosslink-slash-forks.md#open-issues) record what is undecided: how the BFT chain recovers when a fork leaves the roster of its BFT height empty, how nodes announce an intended fork to their peers before it activates, and whether a spring clean falls within the norm above.
