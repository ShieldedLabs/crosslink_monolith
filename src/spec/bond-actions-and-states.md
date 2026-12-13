# Bond Actions and States

Here we list the staking actions, the bond states they move a bond between, and the consensus rules each action adds to the rules for all transactions. [Delegation bonds](../crosslink-design-overview-20260914/12-delegation-bonds.md) gives the reasons.

```mermaid
graph TD

  Shielded_Funds["Shielded funds"] -->|"Create"| Active
  Lockbox -->|"Convert rewards"| Active
  Active -->|"Retarget"| Active
  Active -->|"Unbond"| Unbonding
  Unbonding -->|"Withdraw, once the unbond is final"| Withdrawn
  Withdrawn -.->|"value paid out"| Shielded_Funds
  Active -->|"Slash fork"| Burned
  Unbonding -->|"Slash fork"| Burned
```

A bond is active, unbonding, withdrawn or burned. An active bond is delegated to its target finalizer and earns rewards. An unbonding bond earns nothing and waits to be withdrawn. Withdrawn and burned are final: a slash fork burns bonds delegated to the finalizers it names (section 16), and no action acts on a withdrawn or burned bond.

## Consensus rules

The rules below assume that the bond key, finalizer and shielded signatures and proofs verify. (XXX: Specify these somewhere!)

Contextual rules read the chain that the block extends: its bonds, its value pools and what it has finalized. The staking action delay is one block longer than a staking day.

### Every staking action

- A transaction carries at most one staking action, and a coinbase transaction carries none.
- No staking action is valid before staking begins at network activation (section 8).
- An action on an existing bond is signed with its bond key, and names the bond's current transaction: the one that created the bond or last acted on it.
- A finalizer is named by its finalizer address, whose consent signature must verify.
- Once a block unbonds or withdraws a bond, no later action in that block may act on the bond.

### Create

- Funds come only from acceptable shielded pools. (XXX: Define the acceptable shielded pools as a protocol constant. Consensus does not check this rule.)
- The block is in a staking day.
- The amount is a power of ten zats.
- No bond, in any state, has the new bond's key.

### Retarget

- The bond is active.
- The action names the bond's current target finalizer as the finalizer it moves from.

Nuance / Subtle: Retarget has no staking day restriction. It moves no value into or out of the staking pools, and stake must be able to leave a finalizer at any time.

### Unbond

- The bond is active, and was created at least the staking action delay earlier.
- The block is in a staking day.
- The action names no amount. The bond's value is fixed at what it has accrued when the unbond lands, and the chain moves that value from the bonded value pool to the unbonded value pool.

### Withdraw

- The bond is unbonding, and was unbonded at least the staking action delay earlier. The withdraw therefore falls on a later staking day than the unbond.
- The block is in a staking day.
- The amount equals the bond's value as the unbond fixed it.
- The chain that the block extends has finalized a block after the unbond's block. A chain that has finalized nothing holds every withdrawal.
- The value leaves the unbonded value pool and is paid into acceptable shielded pools. (XXX: The same acceptable shielded pools as Create. Consensus does not check this rule.)

#### Alternatives considered for withdrawal finality

The finality rule above is provisional choice B. The alternatives:

- A: No finality condition. A stall then lets stake behind a stalled roster leave before users can slash it.
- C: The chain has finalized a block more than N staking periods after the unbond. An unbond late in a staking day can then miss the next staking day and wait a further staking period.
- D: The chain has finalized the first block of the staking period after the unbond's, so every unbond in a staking day becomes withdrawable from the same point in the next.

### Convert rewards

- The finalizer's signature authorizes the conversion.
- The amount is not zero, and is at most the finalizer's lockbox balance after the block's earlier conversions.
- The amount leaves the lockbox and becomes a new active bond.

Nuance / Subtle: Convert rewards has no staking day restriction, and its amount need not be a power of ten zats. It only relabels value already at stake.
