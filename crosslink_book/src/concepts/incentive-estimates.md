# First-Order Incentive Estimates

This chapter puts rough `ZEC` amounts on the choices listed in [Participant Behaviors by Scenario](./participant-behaviors.md). For each choice it asks three questions:

1. **How much?** What does the player gain or lose inside the protocol, in `ZEC` or `ZEC` per unit of time?
2. **How uncertain?** Is the result fixed by the rules, or does it depend on chance or on other people?
3. **How direct?** Does the player's own choice settle the result, or is it only one contribution among many?

**Status:** This is a first draft. The amounts are first-order: each choice is considered alone, with everyone else's behavior held fixed. The assumptions and scenario names are those of the previous chapter.

## What Counts as In-Band

An incentive is _in-band_ if the protocol itself pays it, withholds it, or locks it. Three kinds appear:

| Kind | Unit | Example |
|---|---|---|
| Income | `ZEC` per block or per day | Staking returns, or losing them during a _Stall_ |
| Principal | `ZEC`, once | A bond burned by a slash fork |
| Locked funds | `ZEC` × days | A bond that cannot be withdrawn until finality resumes |

The first two match the "rate" and "gauge" types in [Penalty for Failure to Defend](./penalty-for-failure-to-defend.md), and they cannot simply be added together. Locked funds are not lost, and the protocol sets no price for waiting. We therefore report the amount and the time, and do not convert them to a loss.

Operating costs such as energy and servers are paid outside the protocol, so they are named but not estimated.

## Reference Values

| Symbol | Meaning | Value used | Basis |
|---|---|---|---|
| | Block spacing | 25 seconds, or 3,456 blocks per day | [ZIP 218](https://zips.z.cash/zip-0218) |
| | Block subsidy | 0.5208 `ZEC` | [ZIP 218](https://zips.z.cash/zip-0218). It halves at the next halving. |
| | Dev fund | 20% | [ZIP 1016](https://zips.z.cash/zip-1016) |
| | Transaction fee | 0.00002 `ZEC`, of which the miner keeps 40% | Minimum in [ZIP 2009](https://zips.z.cash/zip-2009), and [ZIP 235](https://zips.z.cash/zip-0235) |
| `S` | Total bonded stake | 2,000,000 `ZEC` | Illustrative |
| `b` | One staker's bond | 100 `ZEC` | Illustrative |
| `w` | One finalizer's share of active-roster stake | 5% | Illustrative |
| `h` | One miner's share of hashpower | 1% | Illustrative |

We also assume that all bonded stake is on the active roster, and that finalizer commission is shared in proportion to stake. The second point is [not settled](./participant-behaviors.md#rules-that-are-not-settled).

## Income by Scenario

With the [proposed issuance split](./participant-behaviors.md#who-gets-paid-and-when), the reference values give these totals for each role as a whole:

| Recipient | Per paying block | Per day, if every block pays |
|---|---|---|
| Miner subsidy | 0.2000 `ZEC` | 691.2 `ZEC` |
| Miner bounty | 0.0167 `ZEC` | 57.6 `ZEC` |
| Bonds | 0.1800 `ZEC` | 622.1 `ZEC` |
| Finalizers | 0.0200 `ZEC` | 69.1 `ZEC` |

| Scenario | Miners, per day | Bonds, per day | Finalizers, per day | Burned, per day |
|---|---|---|---|---|
| **Steady** and **Thin Quorum** | 748.8 `ZEC` | 622.1 `ZEC` | 69.1 `ZEC` | 0 |
| **Stall**, **Catch-Up**, and **Withheld Pointer** | 691.2 `ZEC` | 0 | 0 | 748.8 `ZEC` |

The overlays do not change these totals by themselves. They change who receives the income, or whether the chain it was paid on survives.

### Even _Steady_ Does Not Pay Every Block

A block pays only if it cites a new certificate. If the next PoW block arrives before finalizers have decided a certificate and miners have picked it up, that block goes unpaid. Block arrival is random, so if this takes `t` seconds, the share of blocks that pay is roughly `e^(-t/25)`:

| Time from a block to its certificate reaching miners | Share of blocks that pay |
|---|---|
| 1 second | 96% |
| 2 seconds | 92% |
| 5 seconds | 82% |
| 10 seconds | 67% |

The amounts in this chapter assume that every block pays, so they are upper bounds. Multiply the finality-dependent ones by this share for a better estimate.

## Uncertainty

| Label | Meaning |
|---|---|
| **Certain** | The rules fix the result once the scenario is known. |
| **Random** | The result depends on chance with known odds, such as finding a block. |
| **Strategic** | The result depends on what other players choose. |
| **Unknown** | The result depends on human judgment or coordination, and we have no basis for odds. |

## Directness

| Label | Meaning |
|---|---|
| **Direct** | The player's own choice settles their result, apart from chance. |
| **Threshold** | The result changes only if enough players choose the same way. Each one's choice usually makes no difference, and occasionally makes all of it. |
| **Social** | The result depends on people coordinating outside the protocol. |
| **None** | Nothing the player does in this role changes their own result. |

Uncertainty and directness are separate questions. A miner who publishes a new block at once has a direct effect on their reward, even though chance decides whether they find one. A finalizer who skips a voting round has only a threshold effect, because finality continues if enough others vote and fails if they do not.

### Estimating a Threshold Incentive

For threshold choices, a rough expected value is:

> expected incentive = amount at stake × chance that this player's choice decides the result

The second factor is the _pivot chance_. It is close to 1 for a direct choice and close to 0 for a small player in a large group, so it can serve as a numeric measure of directness.

For finality, a player is pivotal if voting stake is above 2/3 with them and not above 2/3 without them. Suppose we know only that voting stake is somewhere between 2/3 and all of it, with every value equally likely. Then the pivot chance is three times the player's share of stake:

| Player | Share of stake | Pivot chance |
|---|---|---|
| Finalizer with `w` = 5% | 5% | 15% |
| Bond of 1,000 `ZEC` | 0.05% | 0.15% |
| Bond of 100 `ZEC` | 0.005% | 0.015% |

The "equally likely" assumption is only a placeholder. In _Steady_ the true chance is lower, because voting stake is well above 2/3. In _Thin Quorum_ it is higher, and it is near 1 for any finalizer larger than the remaining margin.

## Estimates by Role

Each row compares one choice with its alternative. A positive amount means the protocol rewards the first choice. "Length unknown" means the rate is known, but nobody can say how long the scenario will last.

### Miners

| Choice | Scenario | Estimate | Uncertainty | Directness |
|---|---|---|---|---|
| `mine` rather than `leave` | _Steady_ | +0.2167 `ZEC` per block won, plus fees. At `h` = 1%, about 7.5 `ZEC` per day. | Random: about 35 blocks per day, give or take 6 | Direct |
| Publish a new block at once rather than delay | Any | Each second of delay puts about 0.009 `ZEC` more at risk. After 10 seconds, there is a 33% chance that someone has found a rival block. | Random. Strategic for large miners, who can sometimes gain by withholding blocks. | Direct |
| `extend-best` rather than a `private-branch` replacing `k` blocks | _Unfinalized Rollback_ | A failed attempt loses about `k` × 0.2167 `ZEC`. | Random: for a minority miner, the chance of success falls quickly as `k` grows | Direct |
| `cite-newest` rather than `cite-stale` | _Steady_ | +0.0167 `ZEC` per block won. It also preserves 0.2000 `ZEC` for stakers and finalizers. | Certain once the block is won | Direct |
| `cite-newest` rather than `cite-stale` | _Catch-Up_ | 0 | Certain | None, until the gap closes |
| Join a majority that will `cite-stale` and `orphan` | _Withheld Pointer_ | -0.0167 `ZEC` per block won. Orphaning rivals may win the coalition more blocks and offset this. | Strategic | Threshold: needs over 1/2 of hashpower |
| `include-by-fee` rather than `exclude-targets` | _Censorship_ | +0.000008 `ZEC` per minimum-fee transaction | Certain | Direct |
| Include a target that a majority will `orphan` | _Censorship_ | +0.000008 `ZEC` in fees, against the 0.2167 `ZEC` block. It pays only if the chance of being orphaned is below about 1 in 27,000. | Strategic | Direct |
| No choice available | _Stall_ | -0.0167 `ZEC` per block won | Length unknown | None |
| `adopt` rather than `decline` | _Pending Slash Fork_ | All income earned on whichever chain loses support | Unknown | Social |

### Finalizers

| Choice | Scenario | Estimate | Uncertainty | Directness |
|---|---|---|---|---|
| `vote` rather than `withhold`, for one round | _Steady_ | At most one payout: 0.0010 `ZEC` of commission at `w` = 5%, plus 0.0009 `ZEC` per 10,000 `ZEC` of its own bonds | Strategic | Threshold, with a pivot chance near 0 |
| `withhold` rather than `vote` | _Steady_ | Saves running costs, which are paid outside the protocol | Certain | Direct |
| `vote` rather than `withhold`, for as long as it matters | _Thin Quorum_, _Stall_ | 3.5 `ZEC` per day of commission at `w` = 5%, plus 3.1 `ZEC` per day per 10,000 `ZEC` of its own bonds | Strategic, length unknown | Threshold, with a pivot chance up to 1 |
| As above | _Stall_ | The finalizer's own bonds and commission are also locked until finality resumes | Strategic, length unknown | Threshold |
| Propose rather than `no-proposal` | _Steady_ | At most one payout, as in the first row | Random: depends on whether another proposal succeeds before the next block | Direct |
| `propose-near-tip` rather than `propose-step` | _Catch-Up_ | 3.5 `ZEC` per day for the time saved. A one-day _Stall_ leaves 3,456 blocks, or about 86 steps at the prototype's limit of 40 blocks. If steps take seconds, the time saved is minutes. | Strategic: depends on others agreeing | Threshold |
| `split` rather than `single` | _Steady_ | 0 if commission is proportional to stake. If it is shared equally among 100 finalizers, each extra active identity earns 0.69 `ZEC` per day. | Certain once the rule is settled | Direct |
| Honest voting rather than `equivocate` | _Finality Conflict_ | No in-band gain from equivocating. All of the finalizer's own bonds are at risk of being burned. | Unknown | Social |

### Stakers

| Choice | Scenario | Estimate | Uncertainty | Directness |
|---|---|---|---|---|
| `create` rather than `stay-out` | _Steady_ | +0.031 `ZEC` per day on a 100 `ZEC` bond, or 11.4% per year. The yearly rate would be 22.7% with 1,000,000 `ZEC` staked in total, and 4.5% with 5,000,000. | Strategic: falls as others stake | Direct |
| `unbond` rather than `hold` | _Steady_ | Gives up 0.031 `ZEC` per day, and frees 100 `ZEC` on a later staking day | Certain | Direct |
| `pick-diligent` and `monitor` rather than not | _Steady_ | No difference in income | Certain | None |
| `pick-diligent` rather than `pick-careless` | Before a _Pending Slash Fork_ | The whole 100 `ZEC` if the chosen finalizer is slashed. Each percentage point of yearly slash risk costs 1 `ZEC` per year on average, or about 9% of the yearly return. | Unknown | Direct for the choice, Social for whether a slash happens |
| `retarget` to a voting finalizer rather than `stay` | _Thin Quorum_ | Preventing a one-week _Stall_ saves this bond 0.22 `ZEC`. Multiplied by a 0.015% pivot chance, that is 0.00003 `ZEC`, about the size of a transaction fee. | Strategic | Threshold |
| No choice available | _Stall_ | -0.031 `ZEC` per day of lost returns | Length unknown | None |
| No choice available | _Stall_ | A missed withdrawal locks 100 `ZEC` for at least 7 days, because it must wait for the next staking day | Length unknown | None |
| `retarget` before the burn window opens rather than `stay` | _Pending Slash Fork_ | +100 `ZEC` if the fork activates and succeeds | Unknown | Direct for the choice, Social for whether a slash happens |

### Wallets

| Choice | Scenario | Estimate | Uncertainty | Directness |
|---|---|---|---|---|
| Any choice | Any | 0 | Certain | None |
| `default-one`, pointing at a finalizer the wallet maker also runs | _Steady_ | +6.9 `ZEC` per day of commission if the wallet steers 10% of all stake | Strategic: depends on users keeping the default | Direct |

The second row is really a coalition of a wallet and a finalizer. It is listed because it is the only in-band income we found that a wallet maker can earn from a wallet choice.

### Users

| Choice | Scenario | Estimate | Uncertainty | Directness |
|---|---|---|---|---|
| Send a transaction | Any | -0.00002 `ZEC` at the minimum fee | Certain | Direct |
| `wait-final` rather than `accept-confirmed` | _Steady_ | Locks the payment for about 2 minutes or more, with the prototype's `σ` = 4 | Random: block timing | Direct |
| `wait-final` rather than `accept-confirmed` | _Stall_ | Locks the payment until finality resumes | Length unknown | Direct |
| `accept-confirmed` rather than `wait-final` | _Unfinalized Rollback_ | Up to the whole payment is lost | Strategic | Direct for the choice, None for whether a rollback happens |
| `adopt` rather than `decline` | _Pending Slash Fork_ | No protocol income. Funds received on a chain that loses support may be worthless. | Unknown | Social |

## What the Estimates Suggest

As in the previous chapter, these are hypotheses to test rather than results.

1. **Production is rewarded directly, and oversight is not.** Publishing blocks, citing certificates, and bonding stake all pay directly. Voting and retargeting, which keep finality running, are threshold incentives.
2. **Threshold incentives grow with the square of size.** Both the amount at stake and the pivot chance grow with the player's stake. Preventing a one-week _Stall_ is worth about 0.003 `ZEC` to a 1,000 `ZEC` bond, 0.00003 `ZEC` to a 100 `ZEC` bond, and 0.0000003 `ZEC` to a 10 `ZEC` bond. Small stakers gain less than a transaction fee by retargeting.
3. **A finalizer's reason to vote appears late.** In _Steady_, the saving from being absent is direct and certain, while the loss is a threshold effect with a pivot chance near 0. The balance reverses in _Thin Quorum_, but only for finalizers large enough to be pivotal.
4. **Censorship is almost free in-band.** Leaving out a minimum-fee transaction costs a miner about 1/27,000 of a block's income.
5. **Faster certificates are worth real money.** If certificates take 2 seconds to reach miners, about 58 `ZEC` per day is burned even in _Steady_.
6. **Most of the cost of a _Stall_ falls on players who cannot end it.** Bonds lose 622 of the 749 `ZEC` burned per day, and the frozen roster leaves stakers with no staking action that helps.

These estimates also suggest one answer to the question in the [Incentives Model](./incentives-model.md) about how indirect is too indirect. A mechanism could count as reliable only if the amount at stake, multiplied by the pivot chance, is larger than the cost of acting. By that test, retargeting by a 100 `ZEC` bond is borderline.

## Limits of These Estimates

- **Several inputs are guesses.** Total stake, finalizer sizes, and the time to decide a certificate are not known yet. Returns per bond are inversely proportional to total stake.
- **The pivot chance is the weakest number here.** It assumes every level of voting stake is equally likely. It also ignores correlated failures, such as many finalizers sharing a hosting provider or a software bug.
- **Everyone else is held fixed.** Over time, stakers may leave an absent finalizer, miners may respond to lower income, and stake may flow in or out as returns change. None of this is included.
- **Waiting has no price.** Locked funds are reported as an amount and a time. The real cost depends on what the owner needed the funds for.
- **Commission sharing is assumed to be proportional to stake.** If it is equal per finalizer, every commission figure for `w` = 5% changes.
- **Income halves at the next halving**, along with every income figure here. Compounding and the later reissue of burned `ZEC` are ignored.
- **The reference values assume Crosslink launches on today's rules.** A change to block spacing, the dev fund, or fees would change the results.
