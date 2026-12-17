# Goals and Scope

Crosslink makes a Zcash block final once finalizers holding a supermajority of stake have signed for it, and keeps proof of work as the way blocks are produced and the chain is chosen. This page says what the combination is for, what it asks of users, and what it leaves out.

## Why add proof-of-stake finality

Proof of work gives only probabilistic finality: the deeper a block, the less likely a reorganization removes it, and no depth makes removal impossible. Every exchange, merchant and bridge picks its own depth by guesswork. A finality layer replaces that guess with one rule that every node enforces.

- **Finality protects users and services.** A finalized transaction cannot be rolled back, which protects users from being robbed by a rollback, makes bridges safer and cheaper to run, and lets centralized and decentralized exchanges shorten and unify their [deposit times](https://zechub.wiki/using-zcash/custodial-exchanges) around one protocol-provided answer.
- **Stake adds a different kind of security.** The value at stake, which gives defenders a reason to protect users, accumulates instead of being spent. For the same security budget Zcash is more secure, and it stays secure as the issuance of new coin shrinks, which strengthens the assurance that the 21 million supply cap holds.
- **Stake draws in more participants.** Proof of work favors large operations, and almost all hash power ends up with a few miners. Finalizing has less economy of scale, and delegating almost none: a small delegator earns roughly the same reward at roughly the same risk as a large one. More holders then receive newly issued ZEC directly, which widens the set of users with a stake in the network.
- **Stake shifts some pressure from sellers to buyers.** Miners sell what they earn, and finalizers must hold ZEC to stake it.

## Why keep proof of work

- **Proof of work is a different and complementary kind of security.** It demands a recurring expenditure that cannot be reused or recovered, so an attacker cannot reuse resources across attacks, whether simultaneous or successive. Crosslink recovers from a large attack better than pure proof of stake does.
- **Proof of work gives excellent liveness, availability and censorship resistance**, which complements the censorship resistance that comes from encrypting transactions end to end.
- **Mining lets people earn ZEC without owning any**, and miners stay active participants and recipients of issuance beside the stakers.

The two systems are arranged so that the first never depends on the second staying alive. If the BFT chain stalls, blocks, rewards and transactions continue, and local finality waits where it is. See [Crosslink in Brief](crosslink-in-brief.md).

## What users should get

- Exchanges, bridges and other services rely on Zcash finality instead of enforcing delays of their own, so a user sees the same finality across services.
- A casual user delegates ZEC from a mobile wallet and earns rewards, having learned only a few new concepts. Delegating does not let the finalizer take the funds, and does not link the user's action to their network address, their other holdings or their other transactions. [Bonds](../design/staking/bonds.md) explains how.
- Rewards compound for a user who leaves stake and earnings staked, with no action by the wallet.
- A skilled user runs a finalizer and earns rewards, and can collect records of finalizers' behavior and performance.

Activating Crosslink retains as much as possible of Zcash's safety, security, privacy and availability.

## What Crosslink does not attempt

Some goals cannot be reached without giving up those above, and the design leaves them out.

- It does not raise Zcash's bandwidth or lower its latency.
- It does not provide cross-chain interoperation, such as the Inter-Blockchain Communication protocol (IBC) or the Cross-Chain Interoperability Protocol (CCIP).
- It does not support a number of finalizers large enough for every user who wants to run one to do so: the voting roster is bounded (see [Finalizers and Rosters](../design/staking/finalizers-and-rosters.md)).
- It does not support casual users running finalizers; running one takes expertise, and casual users delegate instead.
- It is not the primary provider of censorship resistance, which comes from end-to-end encryption, or of counterfeiting resistance, which comes from proofs and turnstiles. The consensus mechanism exists mainly to prevent double-spending, multi-spending and rollback.
- It does not change Zcash governance.
