# Finality & Incentives

The incentivization design of Crosslink follows this general principle:

> Changing the roster used in BFT and withdrawing funds require a finality update to take effect. Rewards, and the staking actions that change them, follow the proof-of-work chain block by block.

## PoS Action Validity Restricitons

The [Bond Actions and States](../spec/bond-actions-and-states.md) chapter includes transaction validity restrictions aimed at supporting this general principle.

## Future Work

We need a way to compare trade-offs around incentive design, because it seems like there are always many possible hard-to-predict scenarios and impacts.

Address this concern:

- if deposits can occur at any time regardless of finality, but withdrawals require finality updates, what concerns or drawbacks should we analyze about this?
