# Bond Actions and States

**FIXMEs:**

- Does finality need to appear on this state diagram?
- xxx

```mermaid
graph TD

  Liquid_ZEC -->|"Create Bond"| Staked_Bond

  Staked_Bond -->|"Withdraw Bond"| Unstaked_Bond

  Staked_Bond -->|"Redelegate Bond"| Staked_Bond

  Unstaked_Bond -->|"Release"| Liquid_ZEC
  
  Finalizer_Commissions_Bucket -->|"Convert Rewards"| Staked_Bond

  %% Define PoW block style with dark blue border and oval shape
  classDef pow fill:#fff,stroke:#01579b,stroke-width:3px,color:#000
  %% Define alternative PoW block style with orange fill for caution
  classDef powAlt fill:#ffcc80,stroke:#01579b,stroke-width:3px,color:#000
```

## Consensus Rule Restrictions

Here we list consensus rule restrictions for transactions containing the following actions _in addition_ to rules which apply to all transactions.

Here we assume a set of "cryptography widget guarantees" are already verified and don't specify them. (XXX: Specify these somewhere!)

Assumption: "contextual" txn verification has access to a subset of "most recently finalized state" (at least it's PoW height), as well as a subset of "most recent unfinalized state".

### `Create Bond` action 

- No txn inputs can be present except those from a "set of acceptable shielded pools" (XXX: Define "acceptable shielded pools" as a protocol constant)
- The block height must be a `staking day` block height
- The bond amount must be a power of 10 of ZATOSHI

### `Redelegate Bond` action 

- Must refer to an existing `Staked_Bond`

Nuance / Subtle: This does _not_ have a staking day blockheight restriction.

### `Withdraw Bond` action 

- Always names the bond transaction it spends, which must be a `Staked_Bond` at least the staking action delay after the bond's last action.
- The block height must be a `staking day` block height.
- The amount must not exceed the bond's value.
- The transaction carries the payout as an Ironwood bundle with outputs enabled and spends disabled, and has no transparent, Sprout, Sapling or Orchard parts. Its value balance takes the amount from the unbonded pool; the fee is the amount minus the outputs' total.
- The whole bond value moves from the bonded pool to the unbonded pool, and the bond becomes `Unstaked_Bond`.
- The bundle's note commitments are not added to the Ironwood note commitment tree in the withdraw's block T. They are appended at the release block R, before the commitments of R's own transactions, so no anchor reaches the notes before R.
- R is the first block h with h at least T plus one staking period and, from FeaturenetUpgrade4, the finalized height of h's chain (from the tip's own TFC pointer) at least T + 1. Every due withdrawal is released in withdraw order.
- At R the outputs' total moves from the unbonded pool to the Ironwood pool, and the bond becomes withdrawn. A bond burned by slashing while unbonding never releases.
- The part of the bond's value above the amount stays in the unbonded pool.

### `Convert Rewards` action 

- Must refer to an existing `finalizer commissions bucket` which is at least one staking cycle old

Nuance / Subtle: This does _not_ have a staking day blockheight restriction.
