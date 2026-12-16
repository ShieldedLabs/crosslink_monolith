<a id="section-14"></a>

## 14. REWARDS

<details>
<summary><strong>Rationale</strong>: design stance</summary>

Every PoW block pays the staking reward, so staking feels like mining: put money in and earn. Stakers are rewarded for the mechanism as a whole — never for particular finalizer or miner behaviour. Destruction of funds is reserved for the case where users identify a staker as having aided or been totally negligent in an attack, via a slash fork (Part V).

</details>

### Proposed issuance split

Of post-dev-fund issuance (ignoring the initial 20% deduction):

- 50% — miner subsidy
- 50% — staking rewards (finalizers and stakers)

Within the 50% staking share, the split is 90/10:

- 90% — to bonds, pro rata by size against total stake
- 10% — to active finalizers, pro rata by their stake

The 90% includes finalizers staking to themselves. Rewards come from a fixed pool; there is no guaranteed percentage yield.

### Bonds always earn

A bond accrues reward whether or not its finalizer is on the active roster.

<details>
<summary><strong>Rationale</strong>: anti-centralization</summary>

Backing an up-and-coming finalizer costs nothing — deliberate anti-centralization.

</details>

<details>
<summary><strong>Other details</strong>: open question on the 10% denominator</summary>

Open: is delegating to a non-active finalizer a "vote of no confidence" in the active roster, such that finalizer commission should shrink — i.e. should the 10% denominator be active-roster stake or total stake? ("Vote of no confidence" versus "pay for infrastructure".)

</details>

### Finalizer lockboxes (bank accounts)

The 10% goes into a per-finalizer lockbox balance on the ledger. A staking action turns lockbox balance into a bond. The lockbox itself also behaves as a virtual bond delegated to its finalizer, so it accrues from both sources: from the 90% like any bond (per total), and from the 10% (per total, or per active-roster member on each new block — open). Ordinary bonds accrue only from the 90%.

<details>
<summary><strong>Implementation detail</strong>: acceleration for lockboxes</summary>

Because the active roster is bounded, lockboxes should not need the acceleration structure of section 15, though computing "active" as well as "total" stake is a small addition that is needed for Tenderlink anyway.

</details>
