<a id="section-12"></a>

## 12. DELEGATION BONDS

Delegation of stake from anyone (including finalizers themselves) to a finalizer is a primitive construct, and the way essentially all stake is assigned.

### Creating a bond

A user spends shielded funds in a transaction carrying a staking action. "Create delegation bond" specifies:

- an amount, which must be a power of ten ZEC;
- a target finalizer, via its consent capability.

The result is a bond: a free-floating note controlled by an Ed25519 key. Holding the key is holding the bond. The key is derived from the create action plus a salt.

The total staked to each finalizer is public.

<details>
<summary><strong>Rationale</strong>: privacy properties of bonds</summary>

The power-of-ten amount is privacy quantization, so bonds cannot be fingerprinted by size.

Because holding the key is holding the bond, it can be operated anonymously, decoupled from the funds that created it. Deriving the key with a salt means repeated identical delegations yield distinct, untangled bonds.

The privacy trade-off: bonds are anonymous, but the total staked to each finalizer is public. That total is what voting weight is computed from, so it has to be.

</details>

### Bonds are atomic

Bonds cannot be split; retarget, unbond and withdraw act on the whole bond.

### Retargeting

A bond can be retargeted at any time. The transaction records both old and new target, so from the bond state at time t the retargets can be played backwards to recover the mapping at any earlier time.

<details>
<summary><strong>Rationale</strong>: why retargets record the old target</summary>

Slashing depends on this.

</details>

### Withdrawing: unbond, then withdraw

Two actions on two different staking days (section 13), so exiting spans successive staking periods.

1. Unbond. Value depends on which block it lands in; once landed, the bond has a fixed numeric value.
2. Withdraw. The transaction must state that value explicitly and match the chain exactly, or it is invalid.

<details>
<summary><strong>Rationale</strong>: why two steps</summary>

Two reasons. Accounting clarity: before funds re-enter ordinary Zcash transaction land their amount must be an explicit number, not implicit ledger state. Security: the enforced delay is what puts stake genuinely at risk — if an attack is discovered there is time to slash before the funds escape into the shielded pool.

</details>
