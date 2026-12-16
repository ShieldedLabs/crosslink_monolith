# The Five Component Model

Crosslink has five components. Each is responsible for preventing certain attacks, or for holding another component accountable. The model gives a coarse way to ask which security property survives when an attacker controls a given share of each component.

## Wallets

A wallet protects a user's funds and lets the user send and receive them safely.

When receiving, a wallet verifies that the incoming funds total a specific amount, are safe against rollbacks, and can be spent again. A wallet that prioritizes privacy also makes sure incoming funds become shielded, so that the user does not leak information on chain by accident.

When sending, a wallet discloses only what the user asks it to disclose and what the transaction needs. Zcash encrypts everything it can for the transaction type, and privacy is also a protection against censorship, since a censor must either identify specific transactions or censor blindly and less effectively. Some disclosure is unavoidable.

- Some transactions always disclose information: the recipient learns the amount, the timing and the memo, and the sender knows the recipient's address.
- Some transactions disclose information to specific parties or to the public in order to be transparent, such as coin voting, bridges, exchanges, turnstile migrations, transparent addresses kept for compatibility, and staking actions that create, retarget, unbond or withdraw [delegation bonds](../design/staking/bonds.md).
- Some information leaks even when no transaction requires it, mostly by correlation with activity off chain. A recipient often knows something about its relationship with the sender and may learn the sender's IP address, so if the recipient colludes with an attacker, encryption alone cannot prevent censorship.

A wallet also protects its user from censorship that uses information leaked at the network level, by using network-level protections such as Tor or Nym.

## Miners

Miners include transactions and advance the chain. This gives liveness and a second kind of censorship resistance, beside the one that wallets give by encrypting transactions. Miners cannot violate finality unilaterally, even with more than half the hash power, because the finalizers ensure finality whatever the miners do. A majority of the hash power can violate censorship resistance, except where a wallet's encryption provides it.

## Finalizers

Finalizers ensure finality: they prevent rollback attacks. They cannot unilaterally compromise liveness or censorship resistance, even with more than two thirds of the stake-weighted votes, because miners ensure those. They cannot execute a rollback attack either, though they can prevent one. More than one third of the stake-weighted votes is enough to stall finality, which violates liveness of finality.

## Stakers

Stakers hold finalizers accountable. They detect misbehaviour, and they punish it by retargeting their [delegation bonds](../design/staking/bonds.md) from ill-behaved finalizers to well-behaved ones.

## Users

Users, collectively, hold stakers accountable. If stakers fail in that duty, users can disempower and punish them with an emergency user-led hard fork. Crosslink specifies one such mechanism, the [slash fork](../design/slash-forks.md), and the same page describes the norm for when an emergency hard fork is legitimate.

## Attacker resource scenarios

- A collusion of more than half the hash power and more than two thirds of the stake-weighted votes can violate finality, execute rollback attacks and make the chain unavailable.
- Stakers need censorship resistance to create, retarget, unbond and withdraw bonds, so they need it to hold finalizers accountable. An attacker that controls more than half the hash power can censor, and so can prevent stakers from holding finalizers accountable.
- An attacker with some hash power but at most half of it cannot censor completely in a proof-of-work chain, but can delay transactions. What properties hold against such an attacker is not yet analysed.

TODO: Analyse a collusion that controls more than two thirds of the stake and less than half of the hash power.
