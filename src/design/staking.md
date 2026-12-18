# Staking

Finality needs voters whose votes mean something. In Crosslink they are finalizers, and a finalizer's voting power is the stake that holders delegate to it. A holder who stakes locks an amount of ZEC in a bond, delegates the bond to a finalizer that has agreed to act as one, and earns a share of every block's issuance for as long as the bond stays active. The holder does not run a node, and the key that controls the bond is not linked on chain to the funds that created it.

Three ideas hold the design together.

- **Stake is delegated in bonds.** A bond has a fixed amount at creation, a target finalizer and its own key. Its value grows by rewards, which every node computes to the zatoshi, because bond values decide voting power and voting power decides which certificates are valid.
- **Stake stays slashable for a while after a holder leaves.** Exits are batched into recurring staking days, take two of them, and wait for finality, so that a slash fork has time to burn a bond before its value leaves.
- **Everyone is paid in every block.** After Zcash's funding streams, every block's subsidy is split three ways: 50% to the miner, 45% to bonds in proportion to value, and 5% to finalizers as commission in proportion to stake. Nobody is paid or punished for an individual vote, and finality does not change anyone's income.

## Where to read next

| Page | What it explains | Where the rules are |
|---|---|---|
| [Finalizers and Rosters](./staking/finalizers-and-rosters.md) | How a finalizer opts in, what its stake is, and how the voting roster and the rewards roster are chosen | [Finalizers](../zips/draft-shieldedlabs-crosslink-staking.md#finalizers) and [Rosters](../zips/draft-shieldedlabs-crosslink-staking.md#rosters) |
| [Bonds](./staking/bonds.md) | The life of a bond, its five actions, the staking calendar and why an exit takes two transactions | [Bonds](../zips/draft-shieldedlabs-crosslink-staking.md#bonds), [Staking actions](../zips/draft-shieldedlabs-crosslink-staking.md#staking-actions) and [Withdrawal finality](../zips/draft-shieldedlabs-crosslink-staking.md#withdrawal-finality) |
| [Rewards](./staking/rewards.md) | How each block's issuance is split, credited and accounted for | [Rewards](../zips/draft-shieldedlabs-crosslink-staking.md#rewards) |

The Staking ZIP also specifies the transaction encoding and digests of staking actions, the fees, the wallet behaviour that lets a wallet recover its bonds from a seed, and the information a node gives a wallet. The design pages do not repeat those. How bonds burn is the subject of [Slash Forks](./slash-forks.md), and the incentives that follow from the reward rules are argued in the [Incentives Model](../concepts/incentives-model.md).
