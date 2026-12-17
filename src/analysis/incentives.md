# Incentives

This part asks whether the players of Crosslink are paid, or pushed, to do what the protocol needs of them. It is an analysis of the design and does not specify it: the rules are in the [Staking](../zips/draft-shieldedlabs-crosslink-staking.md) ZIP, explained in the [Staking](../design/staking.md) design chapter.

## Assumptions

- Players are rational and play a scored game. This replaces assumptions such as an honest majority with a closer model of financial incentives.
- Incentives are in-band: the protocol pays them, withholds them or locks them. Penalties include opportunity costs, such as funds locked until finality resumes.
- Payoffs are nominal `ZEC`. Behavior that has no financial motive is real and important, and is left out.
- The market is much larger than the protocol. The analysis does not predict prices, macroeconomics, trading strategies or attack profits.

Some incentives are direct: a miner finds a block and is paid for it. Others are indirect: a staker who fails to notice that the finalizer it backs is offline pays only when more than a third of the stake is offline, finality stalls, and its withdrawal waits. Indirect incentives are a spectrum, and they are less reliable the further they are from the player's own act. How indirect a mechanism can be and still count as a design mechanism is open.

## Pages

- [Penalty for Failure to Defend](incentives/penalty-for-failure-to-defend.md) is the main framework for quantitative comparison of Crosslink's security with other protocols.
- [Participant Behaviors](incentives/participant-behaviors.md) lists, for each role of [The Five Component Model](five-component-model.md), the moves available in each scenario and who is paid.
- [Incentive Estimates](incentives/incentive-estimates.md) puts rough `ZEC` amounts, uncertainty and directness on those moves.
- [Finality and Incentives](incentives/finality-and-incentives.md) explains which effects of staking wait for finality and why.

## Open work

TODO: Compare Zcash's incentives under pure proof of work with Crosslink's, and write the incentives of each of the five components.

TODO: Give a quantitative comparison of small design alternatives within this model.
