<a id="section-12"></a>

## 12. DELEGATION BONDS

Delegation of stake from anyone (including finalizers themselves) to a finalizer is a primitive construct, and the way essentially all stake is assigned.

### Creating a bond

A user spends shielded funds in a transaction carrying a staking action. "Create delegation bond" specifies:

- an amount, which must be a power of ten zats;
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

### Exiting: unbond, then withdraw

Exiting a bond takes two staking actions, each in its own transaction, on two different staking days (section 13). [Bond Actions and States](../spec/bond-actions-and-states.md) gives the full rules for each.

1. **Unbond.** The bond stops being delegated and stops earning rewards, so its value is fixed at what it has accrued when the unbond lands. The chain computes that value from its own ledger state and moves it from the bonded value pool to the unbonded value pool. The unbond names no amount.
2. **Withdraw.** On a later staking day, once the staking action delay has passed since the unbond and the chain has finalized the unbond's block, the withdraw pays the bond's value into a shielded pool through ordinary shielded outputs. It names that value, which must equal the value the unbond fixed.

<details>
<summary><strong>Rationale</strong>: why the exit waits</summary>

The wait keeps stake slashable for as long as a slash may still need it. A slash fork burns the bonds delegated to the slashed finalizers at any time in a window before its activation block (section 16). The staking action delay is one block longer than a staking day, so a withdraw falls on a later staking day than its unbond, and a bond still delegated when the slash window opens cannot be withdrawn before the activation block.

The finality condition carries this through finality stalls. A bond whose unbond the chain has not finalized cannot be withdrawn, so a stall holds back every exit begun after finality last advanced, and the stake behind a stalled roster stays slashable while users decide what to do about it. A withdraw also never rests on an unbond that a rollback could undo.

Staking days batch exits with all other staking activity, so an exit's timing says less about who made it (section 13).

</details>

<details>
<summary><strong>Rationale</strong>: why the withdraw names an amount and the unbond does not</summary>

A shielded output commits to its value: the note commitment, the proof and the transaction's value balance all fix the amount when the transaction is built. The withdraw pays into a shielded pool, so it has to name the amount. Because the unbond has already fixed the bond's value, the owner's wallet reads it from the chain and builds the withdraw to match exactly.

The unbond moves value only between the chain's own staking pools, which the chain tracks itself, so it needs no amount. Nor could it name one exactly: a bond earns rewards in every block until its unbond lands, so its value depends on which block that is.

The amount is therefore a consequence of paying into a shielded pool, not a reason for two transactions. A payout built after the unbond lands, by anyone, can name the exact value. Only a payout proved before the unbond lands, inside a single exit transaction, needs an amount that nobody can know yet; the next rationale covers what that costs.

</details>

<details>
<summary><strong>Rationale</strong>: why exiting is not a single transaction</summary>

A single transaction that ends a bond and pays it into a shielded pool, with the payout spendable only after the wait above, would be simpler for owners and wallets. No such design keeps every property we want of an exit:

- **P1, Tree.** After each block, each shielded pool's note commitment tree is the tree after the previous block with the commitments of that block's own transactions' outputs appended, in transaction order. Light-wallet servers, wallet scanners, explorers and indexers all rely on this, and the Zcash protocol makes no exception to it.
- **P2, One transaction.** The owner exits by sending a single transaction.
- **P3, Finality.** The payout cannot be spent until the whole wait has passed, finality included.
- **P4, Pool neutrality.** The protocol sets aside no block space for staking transactions ahead of the transactions of other pools.
- **P5, Shielded payout.** The payout lands in a shielded pool.
- **P6, Locality.** An exit affects only its own bond and payout. No other user's funds become unspendable, and no bond is delegated without its bond key's signature.
- **P7, Miner neutrality.** Block producers build and prove nothing they did not choose to include, and carry nothing they are not paid for.
- **P8, Bounded blocks.** What a block must carry and check has a fixed bound, however long finality has stalled.

The difficulty lies in when a shielded note becomes spendable. A spend proves its note's membership in a tree whose root is the final root of some earlier block, so a note is spendable from the first block whose final tree contains its commitment. Shielded pools have no maturity rule: [ZIP 213](https://zips.z.cash/zip-0213) declined one for shielded coinbase outputs, because singling out those notes in the tree would complicate the consensus rules. Call the exit's own block T and the first block in which the payout may be spent R. The payout's commitment cannot enter the tree at T, which leaves four kinds of design:

1. The commitment enters the tree at R, though no transaction in R creates it. This gives up P1.
2. A transaction in R creates the payout. Somebody must provide it: the owner, giving up P2; the miner of R, giving up P7; or the chain, from a transaction prepared earlier, which gives up P3, P4, P7 or P8 depending on when R falls and who prepared it.
3. The payout is not a shielded note. This gives up P5.
4. Every shielded spend waits for finality. This gives up P6.

A design whose payout the owner proves before T is mined also meets the amount problem from the previous rationale. The payout either names the value the bond would have if the exit landed in the next block, and expires if it does not, so the wallet rebuilds and re-proves it for every block it misses; or it names a lower bound, and the rest of the bond's value is burned.

| Design | How the payout becomes spendable at R | Gives up |
|---|---|---|
| Two transactions | The owner sends a withdraw | P2 |
| Deferred note commitments | T carries the payout's outputs and proof; the chain appends their commitments at R | P1; P8 unless releases per block are capped |
| Carried release | T carries a complete release transaction; the chain applies a copy of it once the wait has passed | P8, or P4 if block space is set aside |
| Carried release at a fixed time | The same, exactly one staking period after T | P3 |
| Return to staking | A carried release whose finality has not arrived returns its bond to active | P6 |
| Miner-built payout | The miner of R builds and proves the payout | P7; P8 after a stall |
| Prebuilt release | Any node proves the release during the wait and broadcasts it for R | P7; P8 or P4 after a stall |
| Chain-created payout | Every node constructs the payout note at R | P1 |
| Locked transparent payout | T pays a transparent output that cannot be spent before R | P5, and P2 to shield it |
| Finalized anchors | Every shielded spend uses an anchor the chain has finalized | P6 |

**Two transactions** (chosen). The owner sends the withdraw as an ordinary transaction once it is valid. This gives up P2 and nothing else. After a stall, the withdraws that waited for finality become valid together, but as ordinary transactions they compete for block space and fees like any others, and no block has to carry them.

**Deferred note commitments.** The exit transaction at T carries the payout's shielded outputs and their proof, built by the owner's wallet. Nodes leave the outputs' commitments out of the tree at T and append them at R, ahead of the commitments of R's own transactions; since anchors are final roots of whole blocks, the payout cannot be spent before R. Consensus stays sound, because every node appends the same commitments at the same block. P1 fails, though, and every tool that derives a pool's tree from block transactions has to treat the release as a special case. Light-wallet servers must put T's outputs into R's compact block. Wallet scanners, which check each block's tree growth against the outputs they receive, must accept outputs from an earlier block's transaction. One transaction's outputs belong to two heights, mempool views show outputs that will not join the tree for a staking period, and the payout's confirmations count from R, not from its transaction's block. A ZIP would have to justify all of this against [ZIP 0](https://zips.z.cash/zip-0000)'s requirement that a proposal not complicate the protocol unduly, with ZIP 213 as precedent against it. The design also meets the amount problem. Finally, after a long stall the releases that waited for finality all come due at once, with no bound on their number, so keeping P8 needs a cap on releases per block. The cap bounds computation, not block space, so P4 holds, but it spreads payouts over days after finality returns.

**Carried release.** The exit transaction at T carries a complete second transaction, built and proved by the owner's wallet, that pays the bond's value into a shielded pool. At R the chain applies an exact copy of it as one of R's transactions, so R's tree holds its outputs in transaction order and P1 holds. If R waits for finality, a stall holds back the releases of every staking day it lasts, and when finality returns they all come due together. Postponing an unready release to a later staking day does not help, since releases from different days then land on the same height. Because a miner must include every release that is due, their number per block is either unbounded, which gives up P8, or capped by setting aside part of each block for them, which gives up P4: the size of that share is a judgement of how much staking matters next to every other pool, and after a long stall it crowds out other transactions for weeks. The design also meets the amount problem.

**Carried release at a fixed time.** The same, with R exactly one staking period after T whether or not finality has reached T. Each block's releases are then the exits mined one staking period earlier, so one block's contents bound them and nothing piles up. This gives up P3. Without the finality condition, this design would keep every property, at the cost of the amount problem and of the space its releases take in R ahead of R's own transactions; the finality condition is what rules it out.

**Return to staking.** A carried release whose finality has not arrived by R returns its bond to active instead. Releases then never pile up, but the bond is delegated again without its owner's consent, to the finalizer the owner was leaving, during a stall, when that finalizer is most likely at fault, and the bond is exposed to its slash. This gives up P6. Parking the bond until its owner acts again needs a second transaction instead, and gives up P2.

**Miner-built payout.** The exit names a shielded address, and the miner of R builds and proves an output paying the bond's exact value to it, as a miner builds a shielded coinbase output under ZIP 213. This avoids the amount problem, but it puts proving on the critical path of every block template, a cost that is a likely reason few mining pools use shielded coinbase, and it favours miners who can prove quickly. It gives up P7, and P8 when releases pile up after a stall.

**Prebuilt release.** Once T is mined the bond's value is known, so any node can build and prove the release during the wait and broadcast it for R. Its fee would be fixed a staking period before the fee market prices R's block space, so the release must be free and miners must carry it unpaid. This gives up P7, and P8 or P4 after a stall, as with the carried release.

**Chain-created payout.** Every node constructs the payout note itself at R, deriving its commitment and encryption from data every node can reproduce, so no proof is needed. The commitments then enter the tree with no transaction in R that creates them, which gives up P1, and consensus takes on note construction, which shielded protocols otherwise leave to wallets.

**Locked transparent payout.** The exit pays a transparent output that cannot be spent before R, as a transparent coinbase output cannot be spent for 100 blocks. This gives up P5. Moving the payout into a shielded pool then takes a second transaction, so it gives up P2 as well: it is a two-step exit by another name.

**Finalized anchors.** Every shielded spend must use an anchor the chain has finalized, so no note, the payout included, can be spent until its block is final. This gives up P6: during a stall, every user's newly received shielded funds freeze, a stalled mode for spending, which Crosslink deliberately does without. It also gives the payout finality but not the rest of the wait, which would still need a rule of its own.

Only two designs give up a single property: two transactions give up P2, and deferred note commitments with a cap on releases per block give up P1. Crosslink uses two transactions. P1 is an invariant that the whole Zcash ecosystem's tooling relies on, and giving it up would make Crosslink's staking ZIP change the shielded pools' tree model for everyone. P2 costs the owner one more transaction, which a wallet can send by itself once it becomes valid.

</details>
