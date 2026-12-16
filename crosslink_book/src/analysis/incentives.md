# Incentives Model (OUTLINE)

- Incentives Assumptions
  - Relax stronger assumptions such as "honest majority" in favor of "rational players in a scored game" to approximate financial incentives.
  - Rewards & Penalties
    - Penalties include "in-band" opportunity costs
    - [Penalty for Failure to Defend](incentives/penalty-for-failure-to-defend.md) (aka PFD) is our major quantitative evaluation method.
      - **Question:** Are there other quantitative analysis methods from literature search?
  - Direct vs Indirect
    - Direct example: a miner finds a solution, broadcasts it, and it "wins" (ie is finalized) - miner receives direct reward
    - Indirect example: a staker fails to notice their endorsed finalizer is not online, and it turns out > 1/3 stake is offline, and BFT stalls. Indirectly, the staker incurs an opportunity cost of being unable to withdraw funds (even though they "accrue on the books" in the interrim). 
    - **Question:** Indirect is obviously a spectrum and the incentives-linkage becomes less and less reliable as a mechanism. How do we decide on an "indirectness" threshold for acceptability as a design mechanism?
  - Limitations
    - Non-financial-incentives behaviors are real / important, yet excluded.
    - Nominal vs Real Scoring
      - Nominal for now, though Real Matters
    - The Market is Much Larger than The Protocol
      - The analysis cannot reasonably predict extrinsic real incentives, macro-economics, micro-trading maneuvers, attack profits, etc...
- Incentives in Zcash
  - **Goal:** It would be awesome if we could do some quantitative analysis for any given small-scale design alternatives within the incentives model here. Examples:
    - [How should we prevent withdrawal of an "unbonding bond" until the unbond is final?
 (#11)](https://github.com/ShieldedLabs/crosslink_book/issues/11)
    - [Should rewards be calculated based on finalized roster weights only or unfinalized (current PoW) roster weights (#189)](https://github.com/ShieldedLabs/crosslink_book/issues/189) 
    - [Specify in the book current behavior of "finalization catch-up choice" (big leaps or incremental updates) (#196)](https://github.com/ShieldedLabs/crosslink_book/issues/196) 
    - [Explain the finality-gated withdrawal options as a Claude artifact (#211)](https://github.com/ShieldedLabs/crosslink_book/issues/211)
  - Baseline: Incentives in PoW Zcash
  - Crosslink (one entry per component in [The Five Component Model](five-component-model.md))
    - The possible behaviors of each role are inventoried in [Participant Behaviors by Scenario](incentives/participant-behaviors.md).
    - Rough `ZEC` amounts, uncertainty, and directness for those behaviors are in [First-Order Incentive Estimates](incentives/incentive-estimates.md).
    - Wallet incentives
    - Miner incentives
    - Finalizer incentives
    - Staker / Guardian incentives
    - Other User incentives

## TODO

- [ ] Nate to review [Mechanism Design Audit](history/2025-12-11-mech-design.md).
