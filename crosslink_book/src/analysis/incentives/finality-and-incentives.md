# Finality and Incentives

Crosslink ties some proof-of-stake effects to finality and leaves others free of it, and the split is chosen for its incentives.

- **Income does not wait for finality.** Every block pays its whole issuance to miners, bonds and the rewards roster, whatever the state of finality. A stall in finality therefore changes nobody's income, and a coalition cannot gain income by causing one.
- **Deposits do not wait for finality.** A new bond earns from the block that creates it.
- **The voting roster follows finality.** The roster for each BFT height is read from the snapshot of the previous certificate, so a stall freezes it.
- **Withdrawals wait for finality.** A bond can be withdrawn only when a finalized block lies after its unbond, so a rollback can never undo an unbond that a withdrawal rests on, and a stall holds back every exit begun after finality last advanced. See [Withdrawal finality](../../zips/draft-shieldedlabs-crosslink-staking.md#withdrawal-finality).

Together these answer the worry that finalizers who can halt finality could hold back other people's new deposits so that their own share is not diluted. Because deposits earn at once and rewards follow the chain, halting finality does not stop the dilution. It freezes the roster and delays the halting coalition's own exits, and nothing else. [Participant Behaviors](participant-behaviors.md) works through each scenario, and [Rewards](../../design/staking/rewards.md) explains the issuance rule.

TODO: Compare the trade-offs of other incentive designs quantitatively, since many hard-to-predict scenarios and effects remain.
