# Participant Behaviors by Scenario

This page lists what each participant in [The Five Component Model](../five-component-model.md) can do in each scenario they can encounter. It is raw material for a more rigorous incentives model: it names the players, the states of the system, the moves, and who gets paid. It does not claim which moves are rational or which outcomes are stable. [Limits of the inventory](#limits-of-the-inventory) lists where it is weak.

## Choosing the granularity

Two rules decide what gets its own entry:

- Two **behaviors** are separate only if they can lead to different scenarios, or if they pay somebody differently.
- Two **scenarios** are separate only if some role has different moves available, or gets a different result from the same move.

For example, a finalizer whose server crashed and a finalizer who refuses to vote are the same behavior in this model, because the rest of the system sees and pays the same thing. A finality stall and miners refusing to cite finality are different scenarios, because retargeting a bond changes the roster in one and not in the other.

## Simplifying assumptions

1. **Scores are nominal `ZEC`.** This follows [Incentives](../incentives.md). Price effects, outside positions, and attack profits are excluded.
2. **Each role is a separate player.** Someone who mines, stakes, and runs a finalizer is modeled as a coalition of three players.
3. **Players differ only by size.** A miner has a share of hashpower and a finalizer has a share of voting-roster stake. What matters is whether a player or coalition crosses a threshold: 1/2 of hashpower, or 1/3 or 2/3 of voting-roster stake.
4. **Invalid messages count as silence.** Nodes reject a block or proposal that breaks consensus rules, so producing one is the same as producing nothing.
5. **Everyone sees the same public data promptly**, except during a network partition, which is part of the _Unfinalized Rollback_ scenario.
6. **Votes are not provable.** Nodes agree that a certificate was decided, but not on exactly who voted for it (see [Bounded Tendermint](../../design/bounded-tendermint.md)). No move can depend on proving that a finalizer did not vote.
7. **No side payments.** Bribes, commission kickbacks, and similar deals are excluded.
8. **The rules are those of the [Design](../../design.md) and the ZIPs.** In particular, a bond can be withdrawn only once its unbond is final ([withdrawal finality](../../zips/draft-shieldedlabs-crosslink-staking.md#withdrawal-finality)).

## Who gets paid, and when

The direct payoffs below all come from the issuance rule in [Rewards](../../design/staking/rewards.md). Every proof-of-work block pays its whole issuance, whatever the state of finality.

| Recipient | Share of issuance after dev fund | Paid in |
|---|---|---|
| Miner subsidy | 50% | Every block |
| Bonds, pro rata by size | 45% (90% of the staking half) | Every block |
| Rewards-roster finalizers, pro rata by stake | 5% (10% of the staking half) | Every block |

A bond earns whether or not its finalizer is on the rewards roster. Transaction fees are handled as in Zcash today and do not depend on finality.

## Scenarios

The system is always in exactly one _base scenario_, which describes how finality is progressing. Any number of _overlays_ can apply on top of it.

### Base scenarios

| Scenario | Defining condition | Does the roster update? |
|---|---|---|
| **Steady** | Certificates are decided and cited promptly, and voting stake is comfortably above 2/3. | Yes |
| **Thin Quorum** | As _Steady_, but losing one more sizable finalizer would stop finality. | Yes |
| **Stall** | 1/3 or more of voting-roster stake is not voting, so no new certificates are decided. | No, it is frozen at the last certificate |
| **Catch-Up** | New certificates are decided, but they finalize blocks far behind the tip. | Yes, following the lagging certificates |
| **Withheld Pointer** | Certificates are decided promptly, but a hashpower majority keeps them from being cited. | Yes, because the roster follows certificates rather than citations |

The roster column follows from [Finality and Ledger State](../../design/trailing-finality/finality-and-ledger-state.md): the roster for each BFT height is read from the block finalized by the previous certificate.

```mermaid
graph TD
    Steady(["Steady"]):::output
    Thin(["Thin Quorum"]):::compute
    Stall(["Stall"]):::storage
    CatchUp(["Catch-Up"]):::compute
    Withheld(["Withheld Pointer"]):::storage

    Steady -->|"some finalizers stop voting"| Thin
    Thin -->|"they return, or stakers retarget"| Steady
    Thin -->|"one more stops voting"| Stall
    Steady -->|"1/3 or more stop at once"| Stall
    Stall -->|"voters return, or a slash fork removes them"| CatchUp
    CatchUp -->|"gap to the tip closes"| Steady
    CatchUp -->|"voters drop out again"| Stall
    Steady -->|"hashpower majority stops citing"| Withheld
    Withheld -->|"a prompt certificate is cited"| Steady

    %% Styles defined in mermaid-common-styles.js and mermaid-styles.md
    classDef compute fill:#fff3e0,stroke:#e65100,stroke-width:2px,color:#000
    classDef output fill:#e8f5e9,stroke:#1b5e20,stroke-width:3px,color:#000
    classDef storage fill:#fce4ec,stroke:#880e4f,stroke-width:2px,color:#000
```

Green means finality is progressing with margin to spare. Orange means finality is progressing, but with thin support or far behind the tip. Pink means finality is not progressing on the proof-of-work chain. Income is the same in every scenario.

### Overlays

| Overlay | Defining condition |
|---|---|
| **Censorship** | A hashpower majority keeps chosen transactions out of the chain. |
| **Unfinalized Rollback** | A heavier branch replaces blocks that were not yet final, because of an attack or a healed network partition. |
| **Finality Conflict** | Two groups of nodes hold finalized blocks on incompatible branches. This is the failure Crosslink exists to prevent. |
| **Pending Slash Fork** | A [slash fork](../../design/slash-forks.md) rule naming finalizers and an activation height is circulating, and has not yet activated. |

### The staking calendar

Staking days are not a scenario. They limit when some staker moves are available: creating, unbonding, and withdrawing a bond are possible only on a staking day, while retargeting is always possible (see [Bonds](../../design/staking/bonds.md)).

## How to read the role sections

Each role below has two tables. The first names the role's choices, with the option the design hopes for listed first. The second walks through the scenarios and says which choices matter there and what they lead to. "Directly" always refers to the payouts in [Who gets paid, and when](#who-gets-paid-and-when). Every other incentive is indirect.

## Wallets

**Player:** whoever ships the wallet and runs any servers it depends on. **Direct payoff:** none. A wallet only gains or loses users and reputation.

| Choice | Options |
|---|---|
| Settlement display | `show-final`: treat incoming funds as settled only once final. `show-confirmed`: treat them as settled after some proof-of-work confirmations. |
| Finalizer guidance | `rank`: show finalizer performance and encourage spreading stake. `list`: list finalizers without performance data. `default-one`: steer most users to one finalizer. |
| Alerts | `alert`: tell users about absent finalizers, stalls, and slash exposure. `silent`: do not. |
| Broadcast | `private`: use network privacy such as Tor or Nym, and several peers. `single-server`: send everything through one server. |
| Slash forks | `ask`: let the user choose. `decide`: ship the wallet maker's choice. `ignore`: ship no support. |

| Scenario | What the choices mean here |
|---|---|
| **Steady** | Every choice is made here in advance, when users cannot see the difference between a careful wallet and a careless one. |
| **Thin Quorum** | `alert` can prompt stakers to leave absent finalizers while that still helps. A `default-one` wallet can move a lot of stake by changing its default. `silent` has no visible cost yet. |
| **Stall** | `show-final` wallets show new funds as pending for as long as the stall lasts. `show-confirmed` wallets keep working and pass the rollback risk to their users. The longer the stall, the stronger the pull from the first to the second. |
| **Catch-Up** | As in _Stall_, until finality reaches the user's transactions. A wallet may also announce recovery too early. |
| **Withheld Pointer** | Looks like _Stall_ to a user. `alert` is useful only if the wallet can report that certificates exist but are not being cited. |
| **Censorship** | `private` hides who sent a transaction and can route around a censoring peer. It cannot hide that a transaction is a staking action. With `single-server`, that server can also censor the user. |
| **Unfinalized Rollback** | `show-final` wallets never showed the lost funds as settled. `show-confirmed` wallets must reverse a balance the user relied on. Either kind can rebroadcast dropped transactions, or not. |
| **Finality Conflict** | Stop and warn, or keep showing whichever branch the wallet's server follows. |
| **Pending Slash Fork** | `ask`, `decide`, or `ignore` takes effect. `alert` matters most to holders of bonds on the named finalizers. |

## Miners

**Player:** whoever chooses block contents, which is often a pool operator. **Direct payoff:** the 50% subsidy and fees in every block they win. **Cost:** energy and hardware, whether or not they win.

| Choice | Options |
|---|---|
| Participation | `mine`, or `leave`: switch off or mine something else. |
| Branch | `extend-best`: build on the best chain and publish at once. `private-branch`: withhold blocks or build a rival branch. |
| Finality pointer | `cite-newest`: cite the newest certificate. `cite-stale`: repeat the parent block's certificate. |
| Transactions | `include-by-fee`. `exclude-targets`: leave out chosen transactions. `exclude-all`: mine empty blocks. |
| Other miners' blocks | `accept`. `orphan`: refuse to build on blocks that break the miner's own policy. This is reliably effective only for a hashpower majority. |
| Slash forks | `adopt`, or `decline`: whether to mine under the new rules from the activation height. |

| Scenario | What the choices mean here |
|---|---|
| **Steady** | `cite-stale` and `cite-newest` pay the miner and everyone else the same, so the protocol gives a miner no direct reason to cite the newest certificate. TODO: Say what keeps miners citing the newest certificate. `private-branch` works as in pure proof of work, except that nodes refuse any branch that forks below their finalized block. |
| **Thin Quorum** | The same moves and payoffs as _Steady_. |
| **Stall** | There is nothing new to cite, and no income changes. The finalized block stays where it is, so `private-branch` can reach further back the longer the stall lasts. |
| **Catch-Up** | Citing changes no income, so the miner is directly indifferent to it. |
| **Withheld Pointer** | This is `cite-stale` plus `orphan` by a hashpower majority. It costs them nothing directly. Minority miners can `cite-newest` and risk losing the whole block, or go along. |
| **Censorship** | This is `exclude-targets` plus `orphan` by a hashpower majority, at a cost to them of the excluded fees. Minority miners can include a target and risk losing the block, or comply. Once a transaction is final, it can no longer be orphaned. If the majority uses `exclude-all` instead, the chain stops being usable for everyone, which is much easier to notice. |
| **Unfinalized Rollback** | The attacker publishes a `private-branch`. Other miners switch to the heavier branch and lose their rewards on the old one. In a partition, each side simply mines the branch it sees. |
| **Finality Conflict** | Each miner's node stays on its own branch unless the operator intervenes. Rewards are worth something only on a branch that survives. |
| **Pending Slash Fork** | `adopt` or `decline`. Choosing the losing side means mining a chain with few users. |

## Finalizers

**Player:** whoever controls a finalizer's keys. **Direct payoff:** a share of the 5% commission, in proportion to stake, while on the rewards roster, plus ordinary returns on their own bonds, in every block. **Cost:** running the node. Nothing in the protocol reduces one finalizer's pay for being absent.

| Choice | Options |
|---|---|
| Voting | `vote` after fully checking each proposal. `vote-blind`: vote without checking. `withhold`: do not vote, for any reason, including being offline. `veto`: withhold only from proposals that would finalize certain transactions. `equivocate`: sign conflicting votes. |
| Proposing, when it is their turn | `propose-near-tip`: finalize as much as possible at once. `propose-step`: finalize a smaller, older range. `no-proposal`. |
| Identity | `single`: run one finalizer. `split`: spread stake over several. `exit`: shut down permanently, with or without notice. |
| Slash forks | `adopt`, or `decline`: which set of rules to sign votes under. |

Moving commission out of the finalizer's lockbox and into a bond is treated as a staker move.

| Scenario | What the choices mean here |
|---|---|
| **Steady** | `withhold` and `vote-blind` save costs and lose no income, as long as enough others vote properly. `no-proposal` delays the next certificate until another finalizer's turn. `split` earns the same total commission as `single`, because commission follows stake. |
| **Thin Quorum** | Each sizable finalizer is now pivotal. If it starts to `withhold`, it stalls finality for everyone, but its own income does not change. Its reasons to vote lie outside income: the stake at risk of a slash fork and the value of finality to its holdings. This is also where a threat to `withhold` gains leverage. |
| **Stall** | Those not voting can return or stay away. Income is the same for everyone. If those still voting give up, more finalizers must return before finality resumes. A coalition holding 1/3 or more can also cause this scenario on purpose, as an attack or as a precaution while a suspected exploit is investigated. |
| **Catch-Up** | `propose-near-tip` restores finality sooner, which releases waiting withdrawals sooner. `propose-step` is easier for others to agree on, because they are more likely to already share the older blocks. |
| **Withheld Pointer** | Voting continues, and pay does not change. Finalizers have no move inside the protocol that makes miners cite a certificate. |
| **Censorship** | Voting as usual is the defense, since a finalized transaction cannot be orphaned. In the other direction, a coalition of 1/3 or more can `veto`, but this produces a _Stall_ rather than quiet censorship, because finality cannot skip a block. |
| **Unfinalized Rollback** | In a partition, a side with 2/3 or less of the stake stalls. If one side has more, it keeps finalizing, and its nodes will refuse the other side's branch when the partition heals. |
| **Finality Conflict** | This requires a large coalition to `equivocate`, together with a deep proof-of-work fork. Afterward, each finalizer signs on one branch or on both. |
| **Pending Slash Fork** | A named finalizer can return, which may defuse the fork, or stay away, or `exit`. The others `adopt` or `decline`. Once the named finalizers are removed from the voting roster, the rest need 2/3 of a smaller total. |

## Stakers

**Player:** whoever holds a bond's key. **Direct payoff:** a share of the 45%, in proportion to bond size, in every block. This is the same whichever finalizer the bond targets, even one that is off the rewards roster or absent. **Risk:** principal can be lost only through a slash fork.

| Choice | Options |
|---|---|
| Entry | `create` a bond, or `stay-out`. |
| Target | `pick-diligent`: choose on evidence of performance. `pick-careless`: choose by default, brand, or chance. `self-delegate`: choose a finalizer they run. |
| Attention | `monitor` the chosen finalizer, or `ignore` it. |
| Adjustment | `retarget` to another finalizer at any time, or `stay`. |
| Exit | `unbond` on one staking day and `withdraw` on a later one, or `hold`. |

Stakers also choose a slash fork, which is covered under [Users](#users).

| Scenario | What the choices mean here |
|---|---|
| **Steady** | `pick-careless` and `ignore` cost nothing directly. |
| **Thin Quorum** | Moving a bond from an absent finalizer to a working one helps everyone and pays the mover nothing extra. This is the last scenario in which `retarget` can prevent a _Stall_. |
| **Stall** | The roster is frozen, so `retarget` cannot restart finality. It can still limit slash exposure if done early enough. `create` earns at once and adds no votes until finality resumes. `unbond` is accepted, but `withdraw` works only for bonds whose unbond was already final. |
| **Catch-Up** | Waiting staking actions take effect as the blocks containing them become final, possibly many at once. |
| **Withheld Pointer** | `retarget` does change the roster, but finalizers are not at fault. Staking income is unchanged, and `withdraw` is blocked, since withdrawal finality reads the certificates that the chain cites. |
| **Censorship** | Staking actions are recognizable on chain, so they can be targeted. Stakers may be unable to `retarget` or `unbond`, and so stay exposed to a slash they tried to avoid. |
| **Unfinalized Rollback** | A staking action can be undone and need resubmitting. A `create`, `unbond`, or `withdraw` may then miss its staking day. |
| **Finality Conflict** | The same bond exists on both branches and may be handled differently on each. |
| **Pending Slash Fork** | The burn covers every bond delegated to a named finalizer at the end of any block in a window before the activation height, about five days on the Crosslink test network, which is the shortest window in which no such bond can have withdrawn by then. `retarget` therefore helps only if it happens before that window opens, and a bond that left earlier by unbond and withdrawal is not burned. |

## Users

**Player:** anyone who holds or transacts in `ZEC` without acting in another role. This includes exchanges and bridges as well as individuals. **Direct payoff:** none from the protocol. Users bear delays and rollback losses.

| Choice | Options |
|---|---|
| Settlement | `wait-final`: rely on funds only once final. `accept-confirmed`: rely on proof-of-work confirmations. `pause`: stop accepting funds. |
| Verification | `run-node`, or `trust-service`: rely on someone else's node. |
| Slash forks | `adopt`, `decline`, or `wait-and-see`. |
| Holding | `hold` or `sell`. |

| Scenario | What the choices mean here |
|---|---|
| **Steady** | `accept-confirmed` is faster, and `wait-final` is safer. Users of `trust-service` inherit someone else's choice. |
| **Thin Quorum** | The same as _Steady_. Few users will notice, though this is when public pressure on stakers would do the most good. |
| **Stall** | `wait-final` has the same effect as `pause`. `accept-confirmed` users carry on with growing rollback exposure, so the two groups drift apart. Users may start to propose and debate a slash fork. |
| **Catch-Up** | The backlog settles as finality advances. Users decide whether to drop any slash fork drafted during the stall. |
| **Withheld Pointer** | The same settlement choices as _Stall_. A slash fork does not help, because it punishes finalizers and the cause is miners. |
| **Censorship** | Shield the transaction, raise the fee, or wait for a miner who does not censor. Beyond that, the remaining option is an [emergency hard fork](../../design/slash-forks.md#when-a-slash-fork-is-legitimate). |
| **Unfinalized Rollback** | `accept-confirmed` users can lose funds they relied on, and `wait-final` users cannot. A double-spending attacker is also a user, colluding with miners. |
| **Finality Conflict** | Choose a branch or `pause`. Agreeing on one branch has to happen outside the protocol. |
| **Pending Slash Fork** | `adopt`, `decline`, or `wait-and-see`. Each user does best on the side most others choose, so early public commitments carry extra weight. |

## What the inventory suggests

These observations follow from the tables above. They are hypotheses for the model to test, not results.

1. **Choosing a good finalizer has no direct reward.** A bond earns the same whichever finalizer it targets. Stakers hold finalizers accountable only to protect the shared income stream and to avoid a slash fork.
2. **Retargeting can prevent a _Stall_ but cannot end one.** The roster is frozen during a _Stall_, so the only ways out are for enough voters to return or for a slash fork to remove the absent ones.
3. **Citing finality is unpaid for miners.** A miner's income is the same whether it cites the newest certificate, an old one or none, so the protocol neither rewards nor penalizes either. TODO: Say what keeps finality advancing on the proof-of-work chain.
4. **A _Stall_ changes no one's income.** Its cost is delay. The voting roster freezes, withdrawals of bonds whose unbond is not yet final wait, and users who wait for finality wait.
5. **Halting finality to keep out new deposits does not work.** Rewards follow the chain, and a new bond earns from the block that creates it, so a coalition that halts finality is diluted just the same. [Finality and Incentives](finality-and-incentives.md) states the principle behind this.
6. **Wallets and users have no direct payoff, yet several scenarios depend on them.** This bears on the open question in [Incentives](../incentives.md) about how indirect an incentive can be and still count as a design mechanism.

## Limits of the inventory

### Scenario boundaries

- **A _Stall_ has no exact start.** Slow finality is a series of short stalls, and the [slash fork](../../design/slash-forks.md#scenarios) page calls a flaky stall "a gradient, not a category". A model needs a cutoff, such as a number of consecutive blocks without a new certificate.
- **A _Thin Quorum_ cannot be measured exactly.** Nodes may hold different subsets of the votes behind a certificate. One missing signature proves nothing, while a long absence is only suggestive. What counts as a "sizable" finalizer also depends on how stake is distributed.
- **_Withheld Pointer_ is a matter of degree.** A minority miner who does not cite finality only makes the pointer lag in their own blocks. We treat that as _Steady_ with later citations.
- **Overlays are described one at a time.** Three combinations seem most worth studying:
  - _Stall_ with _Unfinalized Rollback_, because the most history is exposed.
  - _Stall_ with _Pending Slash Fork_, because this is the expected path to a slash.
  - _Censorship_ with _Pending Slash Fork_, because stakers may be kept from leaving before the burn.
- **Some outcomes cannot be scored.** After a _Finality Conflict_ or a contested slash fork there are two ledgers, each with its own `ZEC`. Comparing them needs market values, which assumption 1 excludes.
- **Roles act on different time scales.** Miners act every block and finalizers every voting round. Most staker moves come once per staking period, which is 10,368 blocks, or three days, on the Crosslink test network. Slash forks take as long as people need to coordinate. A model has to choose a time step or nest several.

### Players

- **A wallet is software more than a player.** A first model could treat wallet choices as fixed settings that limit what stakers and users do, then vary the settings to see which ones matter.
- **Users are not uniform.** An exchange and a casual holder differ in what they can lose, whether they run a node, and how much their slash fork choice influences others. They may need to be two roles.
- **Roles overlap.** A finalizer with a large bond of its own has more to lose than one relying on delegated stake. A custodian may stake customer funds, so that the party choosing is not the party at risk.
- **Mining pools are collapsed into one player.** Pool operators choose block contents, while the owners of the hardware choose the pool. This resembles the relationship between finalizers and stakers, and it is not modeled.
- **Intent is hidden.** An outage, an attack, and a precautionary halt all look like `withhold` and pay the same. Users deciding on a slash fork have to guess which one they are seeing, so that decision needs a model with beliefs rather than full information.

### Rules that are open

The payoffs above depend on these choices, which the design has not settled.

| Rule | What is unclear | Behaviors affected |
|---|---|---|
| Size of catch-up steps | Proposers could finalize near the tip or in steps. | `propose-near-tip` and `propose-step` |
| Stake needed for a _Finality Conflict_ | The Five Component Model says more than 2/3. In standard BFT analysis, 1/3 can be enough if the honest voters are split. | `equivocate` |
| Staking actions after a chain split | Whether an action signed for one branch is also valid on the other is not specified. | Every staker move in _Finality Conflict_ and after a contested slash fork |

### Behaviors left out

- **Deals between players**, such as bribing miners to censor, or finalizers sharing commission to attract stake. These could change several conclusions, since many of the direct incentives above are small or zero.
- **Profit from outside the protocol**, such as double-spending an exchange, stealing from a bridge, or shorting `ZEC`. This is usually the reason for an attack.
- **Stolen or compromised stake.** An attacker using stake they do not own has nothing to lose in a slash.
- **Stake that helps finalize its own exit.** A coalition can vote to finalize its own `unbond` actions and then misbehave.
- **Network-level attacks**, such as withholding block data, citing certificates that do not exist, or knocking finalizers offline.
- **Abuse of slash forks**, such as false accusations or using the threat of a slash as leverage.
- **Entry, exit, and concentration over time.** The choices to `mine` or `leave`, `create` or `stay-out`, and `hold` or `sell` are named above but not worked out per scenario, because they respond to expected income over long periods. The inventory also does not cover how finalizers compete for the last places on the rewards roster.
- **Privacy costs of staking**, and any special behavior around Crosslink's activation.
