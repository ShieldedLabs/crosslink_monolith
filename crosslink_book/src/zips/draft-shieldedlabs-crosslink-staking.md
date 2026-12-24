<div class="draft-bar"><strong><span class="yellow">Unofficial draft.</span> <span class="red">WORK IN PROGRESS.</span> <span class="yellow">Not a proposal.</span></strong></div>
<div class="draft-notice">
<p>This page is written and rewritten automatically, largely by AI coding agents, as Crosslink develops. It changes often and may be incomplete, out of date or wrong. It has not been submitted to the Zcash ZIP process or reviewed by the ZIP Editors, and it is not an official statement or commitment by Shielded Labs. Do not rely on it.</p>
</div>

    ZIP: Unassigned
    Title: Crosslink: Staking
    Owners: Shielded Labs
    Status: Draft
    Category: Consensus / Wallet
    Created: 2026-12-12
    License: MIT


# Terminology

The key words "MUST", "MUST NOT", "SHOULD" and "MAY" in this ZIP are to be interpreted as described
in BCP 14 [^BCP14] when, and only when, they appear in all capitals.

The term "network upgrade" in this ZIP is to be interpreted as described in ZIP 200. [^zip-0200]

The character § is used when referring to sections of the Zcash Protocol Specification. [^protocol]

The terms "Mainnet" and "Testnet" are to be interpreted as described in § 3.12 ‘Mainnet and
Testnet’. [^protocol-networks]

The term "Crosslink test network" in this ZIP is to be interpreted as defined in Crosslink: Trailing
Finality. [^crosslink-finality]

The terms "trailing finality certificate (TFC)", "BFT height", "snapshot", "fat pointer", "local
finality", "BFT-final snapshot", "cold key", "hot key", "hot-key certificate", "key version" and "activation stages"
($h_0$, $h_1$ and $h_2$) in this ZIP are to be interpreted as defined in Crosslink: Trailing
Finality. [^crosslink-finality]

The terms "slash fork", "terminated finalizer" and "slash window" ($W$) in this ZIP are to be
interpreted as defined in Crosslink: Slash Forks. [^crosslink-slash-forks]

The protocol in which finalizers vote, Tenderlink, is specified in Crosslink: BFT
Protocol. [^crosslink-bft-protocol]

The staking period $P ⦂ \mathbb{N} = \mathsf{STAKING\_PERIOD}$, the staking day window
$D ⦂ \mathbb{N} = \mathsf{STAKING\_DAY\_WINDOW}$ and the staking action delay
$\delta ⦂ \mathbb{N} = \mathsf{STAKING\_ACTION\_DELAY} = D + 1$ are specified under [Staking
days](#staking-days).

Finalizer
: A participant that votes in Tenderlink. Its voting power is the stake delegated to it.

Finalizer address
: The hash of a finalizer's cold key together with an intent secret that only the finalizer's cold
  seed gives, from which a chain derives the finalizer's identity. A bond is delegated to a
  finalizer through one.

Stake
: A finalizer's stake is the sum of the values of the active bonds delegated to it, plus its
  finalizer rewards.

Bond
: An amount of ZEC locked and delegated to one finalizer, earning staking rewards, controlled by a
  bond key.

Bond key
: The key whose signature authorizes every staking action on a bond. It identifies the bond.

Bond salt
: A random value in the terms of a bond's creation that keeps two otherwise identical bonds from
  deriving the same bond key.

Bond state
: Where a bond is in its life: active, unbonding, withdrawn or burned.

Bond's current transaction
: The transaction that created the bond, or the last transaction that acted on it.

Finalizer's last conversion
: The transaction that last converted the finalizer's rewards into a bond.

Staking action
: The part of a transaction that creates, redelegates, unbonds or withdraws a bond, or converts
  finalizer rewards into a bond.

Voting roster
: The finalizers whose votes count at a BFT height, with their stake.

Rewards roster
: The finalizers that share the finalizer commission of a block.

Staking period, staking day
: The staking period is the fixed number of blocks from the start of one staking day to the start of
  the next. A staking day is the window of $D$ blocks at the start of each staking period in which
  bonds can be created, unbonded and withdrawn.

Staking action delay
: The number of blocks, $\delta = D + 1$, that must pass between a bond's creation and its unbond,
  and between its unbond and its withdrawal.

Staking subsidy
: The part of a block's subsidy that is issued to staking.

Finalizer commission
: The share of the staking subsidy paid to roster finalizers.

Finalizer rewards
: A finalizer's ledger balance of earned commission, which a staking action turns into a bond.

Staking pools
: The chain value pools that hold the value of active bonds (the delegated pool), of unbonding bonds
  (the undelegated pool) and of finalizer rewards (the finalizer rewards pool).


# Abstract

Crosslink's finalizers vote with the stake that holders delegate to them. This ZIP specifies how
they delegate it and what it pays. A holder locks an amount of ZEC in a bond, controlled by a key of
its own, and delegates it to a finalizer that has consented to act as one. Staking actions, carried
in bundles of version 7 transactions, create a bond, move it to another finalizer, unbond it and
withdraw it. Creating, unbonding and withdrawing happen only on recurring staking
days, and an exit takes two of them and waits for finality, so that a slash fork has time to burn a
bond before its value leaves. From the bonds, every node computes the voting roster, which decides
who votes at each BFT height, and the rewards roster, which decides who is paid commission. Each
block's staking subsidy is divided among the bonds and the finalizers by exact integer arithmetic,
so that every node agrees on every bond's value to the zatoshi, and accounting rules keep the ZEC
supply whole. The ZIP also specifies how wallets stake and how they recover their bonds from a seed.
The burning of bonds by slash forks is specified in Crosslink: Slash Forks [^crosslink-slash-forks].
Bonds have fixed amounts and unlinked keys, and staking transactions use only the Ironwood pool, but
the stake delegated to each finalizer and the value of a bond at withdrawal are public.


# Motivation

Finality needs a set of voters whose votes mean something. Delegating stake to finalizers makes a
finalizer's weight depend on the stake its delegators entrust to it, and rewards give holders a
reason to delegate. Without stake behind the votes, a finality certificate would show only that some
keys signed.

Staking must also work for ordinary holders. A holder delegates without running a node, keeps the
key to the bond apart from the funds that created it, and can take the stake back. The protocol
therefore needs a precise life cycle for a bond: how it begins, how it moves from one finalizer to
another, how it ends, and what the chain does with its value in between.

Rewards must be computable by every node to the zatoshi, because bond values decide voting weight
and voting weight decides which certificates are valid. Every node has to agree on every bond's
value at every block, so the arithmetic of the issuance split, the distribution and the rounding is
part of the protocol, not of wallets or nodes.

The voting roster of a BFT height has to be fixed before the height begins and must not depend on
anything a node has merely seen, so that every node checks the same certificate against the same
voters. It is therefore computed from the stakes at a block that an earlier decision finalized.

Finally, stake that is meant to stay at risk for finality needs a calendar. The staking calendar
batches creation, unbonding and withdrawal into recurring windows, and holds an exit back long
enough that a slash fork has time to reach the bonds it targets.


# Privacy Implications

- Bond amounts at creation are powers of ten of a zatoshi, so a bond cannot be recognised by its
  size.
- A bond is controlled by its own key, not linked on chain to the holder's other bonds or funds. The
  key is derived with a salt, so bonds of identical terms are unlinked.
- The total stake delegated to each finalizer, finalizer addresses and finalizer rewards are public,
  because voting weight and commission are computed from them.
- Creating, unbonding and withdrawing happen only on staking days, which batches them and removes
  timing information that could link the actions to a person.
- A staking transaction takes and pays value only in the Ironwood pool, so its funding and its
  payout stay inside one shielded pool; the staking action itself is public.
- A withdrawal's amount, the bond's value, is public, and the unbond that fixed that value names the
  same bond key, so an observer can pair the two actions.
- A bond's value grows with rewards, so a bond's value reveals roughly how long it has been active.
- A redelegate publishes the bond key together with the two finalizers, so it links to the bond's
  creation, unbond and withdrawal, and shows which finalizer the holder moved stake away from and
  to. It reveals nothing about the holder's other bonds.
- A conversion publishes a bond key beside the finalizer whose rewards fund it, so the new bond is
  known to belong to that finalizer's operator.


# Requirements

- Every node computes the same voting roster, the same rewards roster and the same value for each
  bond at each block.
- The validity of a staking action depends on the chain it extends alone.
- Staking actions keep the ZEC supply accounted for: value moves between shielded pools and the
  staking pools only by the rules below, and every block's issuance is accounted for.
- No one but the holder of a bond key can create an action on that bond, or alter or replay one.
- A bond cannot be delegated to a finalizer that has not consented.
- A holder can create, redelegate and withdraw a bond without revealing which other bonds or funds
  are theirs.
- A wallet restored from its seed alone can find its bonds from the chain.
- The staking calendar keeps stake that a slash fork targets from leaving before the slash fork's
  activation (see the burning of bonds [^crosslink-slash-forks-burning-bonds]).
- A stall in finality holds back the exit of stake that was still bonded when finality last
  advanced, and freezes the voting roster.


# Non-requirements

- Automatic punishment of finalizer behaviour.
- Partial or tunable burning of a bond.
- Splitting or merging bonds.
- Rewarding or penalizing any individual vote.
- A guaranteed yield: rewards come from a fixed share of each block's subsidy and are divided among
  whatever stake exists.
- Attestations of who runs a finalizer. Users judge that outside the protocol.
- Exiting a bond in a single transaction.
- A limit on staking actions per block beyond the block size.


# Specification

## Finalizers

A finalizer is identified by its identity, which is derived from its cold key, as specified in the
finalizer keys and signatures [^crosslink-finality-finalizer-keys-and-signatures]. A bond is
delegated to a finalizer through its finalizer address. The identity commits to the address's
intent secret, which only the finalizer's cold seed gives, so nobody else can make an address for
an existing identity.

A finalizer address is 48 bytes: the 32-byte hash $K$ of the finalizer's cold key, then its 16-byte
intent secret $r$. On a chain whose genesis block hash is $g$, the address names the identity
derived from $g$, $K$ and the commitment to $r$. Its work stamp is BLAKE3's key derivation
[^BLAKE3], under the context string `Crosslink zfin v2`, of $g$, $K$ and $r$ in that order; the
stamp passes if its first 20 bits are zero.

The text form for humans is the version byte `0x02`, then $K$, then $r$, encoded in Bech32m as
ZIP 316 [^zip-0316] extends it beyond 90 characters, with the human-readable part `zfin` on Mainnet,
`zfintest` on the Crosslink test network and `zfinregtest` on Regtest. Software that reads the text
form MUST refuse it unless the checksum is valid, the human-readable part is that of its network,
the version byte is `0x02`, the payload is 49 bytes and the work stamp passes on its chain.

TODO: Encoding of a finalizer address.

- **FA1.** The work stamp of a finalizer address MUST pass on the chain.

A staking action that carries a finalizer address is valid only if the address meets FA1, and it
names the identity that the address names on the chain.

There is no registry of finalizers. A key is a finalizer at a block if it is the target of at least
one active bond or has non-zero finalizer rewards in the chain state at that block; it stops being
one when neither holds. A finalizer with no stake is nowhere in a roster.

A finalizer's stake at a block is the sum of the values of the active bonds delegated to it, plus
its finalizer rewards, in the chain state at the end of that block, after the block's staking
actions and after the block's rewards. Unbonding, withdrawn and burned bonds do not count. A
finalizer's voting power at a BFT height is its stake at the snapshot that selects the roster for
that height. Percentages of finalizers are stake-weighted: every threshold in the protocol is a
fraction of stake.

No finalizer is rewarded or penalized for individual votes. Every roster finalizer is paid by stake
on every block (see [Finalizer commission](#finalizer-commission)); the protocol does not read vote
sets, since peers need not agree on exactly which votes were cast.

## Rosters

Two rosters are computed from the chain: the voting roster, which decides who votes in Tenderlink,
and the rewards roster, which decides who is paid the finalizer commission. Both order
finalizers by stake, largest first, with ties going to the larger finalizer key, and both take at
most $\mathsf{ROSTER\_SIZE}$ finalizers.

For a block $B$, $\mathsf{stake}_B(f) ⦂ \mathbb{N}$ is the stake of finalizer $f$ at the end of $B$,
as defined under [Finalizers](#finalizers). The finalizer order $\succ_B$ ranks $f$ before $g$ iff
$\mathsf{stake}_B(f) > \mathsf{stake}_B(g)$, or the stakes are equal and the key of $f$, read as a
256-bit unsigned integer in big-endian byte order, is larger than the key of $g$. This order is
total, since keys are distinct.

### Voting roster

For BFT height $n \ge 1$, let $B_n$ be the snapshot of the TFC at height $n - 1$; for $n = 1$ that
is the snapshot of the genesis TFC, the block at $h_1$ (see the BFT genesis
[^crosslink-finality-bft-genesis]).

- **VR1.** The stakes of height $n$ are $\mathsf{stake}_{B_n}$ over the finalizers that have stake
  at $B_n$. If none has, they are the stakes of height $n - 1$, carried forward unchanged. If none
  has and $n = 1$, there is no voting roster of height 1 and the BFT chain does not start.
- **VR2.** Let $\mathsf{Q}_n$ be the finalizers with positive stake in VR1 that no removal below
  removes.
- **VR3.** The voting roster of height $n$ is the first
  $\min(\mathsf{ROSTER\_SIZE}, |\mathsf{Q}_n|)$ elements of $\mathsf{Q}_n$ sorted by $\succ_{B_n}$.
- **VR4.** The roster of height $n$ is fixed by the TFC at $n - 1$: no later bond, redelegate,
  unbond or burn changes it.
- **VR5.** If $\mathsf{Q}_n$ is empty, the roster is empty and has no quorum: apart from the genesis
  TFC, no certificate is valid at height $n$ and the height never decides.

The removals are:

- A finalizer that a slash fork terminates is left out from the BFT height at which that slash fork
  takes effect, until the slash fork's activation height is finalized (see the exclusion of
  terminated finalizers [^crosslink-slash-forks-excluding-terminated-finalizers]).
- A finalizer is counted only if its cold key has a hot key in force, as specified in the finalizer
  keys and signatures [^crosslink-finality-finalizer-keys-and-signatures].
- A finalizer is counted only if it is among the first $2 \cdot \mathsf{ROSTER\_SIZE}$, by
  $\succ_{B_n}$, of the finalizers with stake and a hot key in force at $B_n$.

Finalizers past the first $\mathsf{ROSTER\_SIZE}$ are inactive: they vote nowhere and are not in the
roster that certificates are checked against. The roster is a pure function of the finalized chain
at the snapshot together with the slash fork rules in force, so every node that agrees on the
snapshot agrees on the roster, wherever the snapshot lies relative to the node's local finality. A
snapshot therefore needs the hot keys of only those first $2 \cdot \mathsf{ROSTER\_SIZE}$
finalizers. While the slash forks in force at a height leave out at most $\mathsf{ROSTER\_SIZE}$ of
them, the removal by rank leaves out no finalizer that would otherwise take a seat; slash forks that
leave out more can leave the roster with fewer than $\mathsf{ROSTER\_SIZE}$ members while other
finalizers qualify.

Since the roster of a height is read from the TFC below it, a stall of the BFT chain freezes the
roster: it changes only when a TFC is decided. Stake that moves during a stall affects the rewards
roster, not the voting roster.

Edge cases:

- Fewer than $\mathsf{ROSTER\_SIZE}$ finalizers qualify: the roster holds all of them. No seat is
  filled with a zero-stake finalizer, and no quorum threshold is scaled to $\mathsf{ROSTER\_SIZE}$;
  every threshold is a fraction of the stake the roster holds.
- A tie at the cutoff: the larger key keeps the seat, and the smaller key is inactive.
- Every stake is zero at the snapshot: VR1 carries the previous stakes forward, so the chain keeps
  running across a period in which every bond is unbonded.
- A finalizer enters the roster at the first BFT height whose snapshot shows it among the top
  $\mathsf{ROSTER\_SIZE}$, and leaves at the first whose snapshot does not. A roster can change by
  any number of seats from one BFT height to the next.

For example, let $\mathsf{ROSTER\_SIZE} = 2$ and let the stakes at $B_n$ be $A$: 50, $B$: 30, $C$:
28. The roster is $(A, B)$. Had a bond of value 5 redelegated from $B$ to $C$ in the block $B_n$,
    the stakes at $B_n$ would be 50, 25 and 33, and the roster $(A, C)$. Had the redelegate landed
    in the next block, the stakes at $B_n$ would not show it, and the roster would be $(A, B)$. If
    $B$ and $C$ both held 30, the one with the larger key would take the second seat.

### Rewards roster

The rewards roster of a block $B$ is computed as the voting roster is, with these differences:

1. The stakes are those of the chain state at $B$ after the staking actions of $B$ and before the
   rewards of $B$. They do not wait for a snapshot.
2. No finalizer is removed: the rewards roster depends on no hot keys and on no slash fork
   termination, and no stakes are carried forward.
3. The size limit is the same $\mathsf{ROSTER\_SIZE}$.

A finalizer in the rewards roster that is not in the voting roster is paid commission without
voting, and the reverse. A new finalizer's bonds earn from the first block in which they exist (see
[Rewards](#rewards)), but it is paid commission only once its stake is among the top
$\mathsf{ROSTER\_SIZE}$ of the chain state.

## Bonds

### Bond records

A bond has a value in zatoshi, is delegated to one finalizer, and is controlled by its bond key.
Bonds are atomic: redelegate, unbond and withdraw act on the whole bond. The total value delegated
to each finalizer is public, since voting power is computed from it.

A bond's value starts as the amount it was created with and grows with the rewards it earns (see
[Distribution to bonds](#distribution-to-bonds)). The value of every bond is a function of the chain
alone: no transaction states it, except that a withdrawal repeats the value that the unbond fixed.

A bond's record is kept for the life of the chain, in every state, and a bond key is never reused.
The record holds:

| Field | Meaning |
|---|---|
| bond key | The identity of the bond; the record's index. |
| state | Active, unbonding, withdrawn or burned. |
| target finalizer | The finalizer the bond is delegated to; the last one it named. |
| value | In zatoshi. Fixed when the bond leaves the active state. |
| creation height | The height of the block that created the bond. |
| unbond height | The height of the block that unbonded it, once it has. |
| withdrawal height | The height of the block that withdrew it, once it has. |
| current transaction | The identifier of the transaction that created the bond or last acted on it. |

Effects of each event on a bond and on the staking pools.

| Event | State | Delegated pool | Undelegated pool | Finalizer rewards pool |
|---|---|---|---|---|
| Create | none to active | plus the amount | | |
| Convert finalizer reward | none to active | plus the amount | | minus the amount |
| Redelegate | stays active | | | |
| Unbond | active to unbonding | minus the value | plus the value | |
| Withdraw | unbonding to withdrawn | | minus the value | |
| Reward | stays active | plus the share | | plus the commission |
| Burn | active or unbonding to burned | minus the value, if active | minus the value, if unbonding | |

A burned bond's value moves to the NSM Value Balance [^zip-0237]. The value of a withdrawn bond is
paid out through the withdrawing transaction's balance. A create takes its amount from the
transaction's balance; a conversion takes it from the finalizer rewards pool.

### Bond states

A bond is in one of four states.

- Active: delegated to its target finalizer and earning rewards. A bond is active when created.
- Unbonding: not delegated and not earning. Its value is fixed at what it had when the unbond
  landed.
- Withdrawn: its value has been paid out. No action acts on it.
- Burned: a slash fork has destroyed it. No action acts on it.

An unbond moves a bond from active to unbonding, and a withdrawal moves it from unbonding to
withdrawn. A slash fork moves an active or unbonding bond to burned. A redelegate leaves an active
bond active.

An active bond's value is in the delegated pool. An unbonding bond's value is in the undelegated
pool. A withdrawn bond's value has left the staking pools into a shielded pool, and a burned bond's
value has left them into the NSM Value Balance.

An unbonding bond keeps its target finalizer for the record, but is not delegated to it and does not
count in its stake.

### Bond keys

A bond key is an Ed25519 public key, 32 bytes. A bond key MUST be a valid encoding of an Ed25519
public key and MUST NOT be small-order (see [Finalizers](#finalizers)), since anyone could then act
on the bond. Every staking action carries the bond key's signature, 64 bytes, over the transaction's
signature hash (see [Transaction digests](#transaction-digests)), verified by the rules of ZIP 215
[^zip-0215].

A wallet derives each bond key from a secret held for the account and from the terms of the bond's
creation: the target finalizer, the amount, and a random 32-byte bond salt that the creating action
publishes. The derivation makes the key a function of those inputs, so that one account can create
identical bonds that nobody can link, and a wallet restored from its seed finds its bonds by reading
the creating actions from the chain, re-deriving the key from each and testing whether it matches
the published key. A bond created by converting finalizer rewards derives its key the same way, with
the finalizer in the role of the target and the converted amount in the role of the amount.

The derivation hashes the account's bond secret, the 32-byte finalizer key, the amount as 8 bytes
little-endian and the salt, under a fixed context string, and uses the 32-byte result as an Ed25519
signing key seed. The account's bond secret is derived from the wallet's seed (32 to 252 bytes) and
the account number (below $2^{31}$). The terms hashed are those of the bond's creating action: after
a redelegate, a wallet still derives the key from the finalizer the creating action named.

TODO: Is the account's bond secret derived from the seed and account number by a registered ZIP 32 derivation [^zip-0032] or by a BLAKE3 key derivation, under which ZIP number, and what are the final context strings? The two give different keys, so the choice is fixed before a network carries real bonds.

## Staking actions

A transaction carries at most one staking action, and a coinbase transaction carries none. There are
six kinds. The bond's current transaction is the transaction that created the bond or last acted on
it.

A staking action $a$ in the transaction $T$ of the block at height $n$ is judged in the state
$\Sigma$ after the transactions of that block before $T$, in block order. In $\Sigma$:
$\mathsf{bond}(k)$ is the record of bond key $k$, or $\bot$ if none;
$\mathsf{bond}(k).\mathsf{state} \in \{\mathsf{Active}, \mathsf{Unbonding}, \mathsf{Withdrawn}, \mathsf{Burned}\}$;
$.\mathsf{target}$, $.\mathsf{value}$, $.\mathsf{created}$, $.\mathsf{unbonded}$ and $.\mathsf{tx}$
are its target finalizer, value, creation height, unbond height and current transaction; $\ell(f)$
is the finalizer rewards of finalizer $f$; $\mathsf{last}(f)$ is the identifier of the last
conversion of $f$, or 32 zero bytes if $f$ has none. $\mathsf{day}(n)$ holds iff $n \bmod P < D$.
$\mathsf{FA}(x)$ holds iff the finalizer address $x$ meets FA1. $\mathsf{SIG}(a)$ holds iff the bond
signature of $a$ verifies over the signature hash of $T$ (see [Transaction
digests](#transaction-digests)) under the bond key $k$ of $a$. $\mathsf{MAX\_MONEY}$ is the maximum
amount of money of Zcash.

General rules, for every staking action $a$ with bond key $k$:

- **G1.** $n \ge h_0$, specified in the activation stages [^crosslink-finality-activation-stages].
  This holds for all six kinds.
- **G2.** $T$ is a version 7 transaction and is not a coinbase transaction.
- **G3.** $k$ is a valid bond key and $\mathsf{SIG}(a)$.
- **G4.** $\mathsf{FA}(x)$ for every finalizer address $x$ in $a$.
- **G5.** For a redelegate, unbond or withdraw, the transaction named in $a$ is
  $\mathsf{bond}(k).\mathsf{tx}$; afterwards $\mathsf{bond}(k).\mathsf{tx} = T$. A transaction is
  named once, so no action is included twice, and a redelegate from one finalizer to another and
  back cannot replay the first.
- **G6.** The amount in $a$, if any, is at most $\mathsf{MAX\_MONEY}$.
- **G7.** If an earlier transaction of the block unbonded or withdrew $k$, $a$ does not act on $k$.
- **G8.** $T$ is exempt from the rule of the Zcash Protocol Specification [^protocol-txnconsensus]
  that a transaction has at least one input and at least one output: an action can stand alone.
- **G9.** $T$ takes value only from the Ironwood pool and pays value only to it, besides the fee, as
  specified under [Staking from wallets](#staking-from-wallets).

A transaction that breaks a rule makes its block invalid. A block template SHOULD leave out actions
that its block would be rejected for, judged in block order, so that one rejected action does not
hold back the actions after it that are valid without it.

Every rule is judged against the chain state after the earlier transactions of the same block, in
block order. Where this section says an action "is valid", it means in that state. A block may hold
any number of staking actions, within the block size limit.

Value moves through the transaction's value balance, as for any transaction: a create takes its
amount out of the transaction's inputs and puts it in the delegated pool, and a withdraw adds its
amount to the transaction's inputs, taken from the undelegated pool, to be paid out by the
transaction's outputs. An unbond, a redelegate and a conversion add or remove nothing from the
transaction's balance.

### Create

Rules, in addition to G1 to G4 and G6 to G9:

- **CR1.** $\mathsf{day}(n)$.
- **CR2.** The amount is $10^j$ for some integer $j \ge 0$, so at least one zatoshi.
- **CR3.** $\mathsf{bond}(k) = \bot$.
- **CR4.** $\mathsf{FA}$ of the target finalizer address.

Effects: the amount moves from the transaction's inputs into the delegated pool. The new bond is
active, targets the finalizer named by the action, has the amount as its value, and has this
transaction as its current transaction. It earns from the same block's rewards (see
[Rewards](#rewards)).

### Redelegate

Rules, in addition to G1 to G9:

- **RD1.** $\mathsf{bond}(k).\mathsf{state} = \mathsf{Active}$.
- **RD2.** The finalizer moved from is $\mathsf{bond}(k).\mathsf{target}$.
- **RD3.** $\mathsf{FA}$ of both finalizer addresses.
- **RD4.** There is no staking day or delay condition.

Effects: the bond targets the finalizer it moves to. Its value, state and creation height do not
change. The stakes of both finalizers change from this block on, and the rewards roster and the
rewards of this block see the change; a snapshot taken at this block or later sees it.

The finalizer a bond moves to may be one that is outside both rosters, or one that no bond has
targeted before: RD3 is the only rule on it. The bond earns from the bond pool in either case. It
adds to the stake of that finalizer, and the finalizer enters the voting roster at the first BFT
height whose snapshot shows it among the top $\mathsf{ROSTER\_SIZE}$.

The action names both finalizers so that the target of every bond at any earlier block can be
recovered by playing redelegates backwards, with no other record. Slash forks rely on this (see the
burning of bonds [^crosslink-slash-forks-burning-bonds]).

A create or redelegate to a finalizer that a slash fork has terminated is valid under these rules;
the finalizer stays out of the voting roster while terminated (see the exclusion of terminated
finalizers [^crosslink-slash-forks-excluding-terminated-finalizers]), and a later slash fork can
burn the bond.

### Unbond

Rules, in addition to G1 to G9:

- **UB1.** $\mathsf{bond}(k).\mathsf{state} = \mathsf{Active}$.
- **UB2.** $n \ge \mathsf{bond}(k).\mathsf{created} + \delta$.
- **UB3.** $\mathsf{day}(n)$.

Effects: the action names no amount. The bond's value at that point of the block, which includes the
rewards of every earlier block, is fixed; that value moves from the delegated pool to the
undelegated pool. The bond becomes unbonding, the block's height is recorded as its unbond height,
and the bond earns nothing from this block's rewards or any later one. It no longer counts in its
finalizer's stake from this block on.

The staking action delay counts from the bond's creation, not from any redelegate, so a redelegate
followed by an unbond is valid in one block. Since a bond created in the block cannot meet UB2, it
cannot be unbonded in that block.

### Withdraw

Rules, in addition to G1 to G9:

- **WD1.** $\mathsf{bond}(k).\mathsf{state} = \mathsf{Unbonding}$.
- **WD2.** $n \ge \mathsf{bond}(k).\mathsf{unbonded} + \delta$.
- **WD3.** $\mathsf{day}(n)$.
- **WD4.** The amount equals $\mathsf{bond}(k).\mathsf{value}$.
- **WD5.** The chain the block extends satisfies the withdrawal finality rule (see [Withdrawal
  finality](#withdrawal-finality)).

Because the delay is longer than a staking day, WD2 and WD3 put the withdrawal on a later staking
day than the unbond.

Effects: the value leaves the undelegated pool and enters the transaction's balance, which the
transaction's own outputs and fee then account for, as for any transaction. The bond becomes
withdrawn and no action acts on it again.

### Convert finalizer reward

Rules, in addition to G1, G2, G3, G6, G8 and G9:

- **CV1.** The finalizer signature verifies over the conversion message for
  $(f, k, \text{amount}, \text{last conversion})$ under the hot key that $f$ last published, as the chain the block extends holds it after the
  hot-key certificates earlier in the block. A hot key that $f$ has replaced authorizes nothing.
- **CV2.** $0 < \text{amount} \le \ell(f)$ in $\Sigma$. The block's own commission is paid after its
  transactions and never funds them.
- **CV3.** $\mathsf{bond}(k) = \bot$.
- **CV4.** There is no staking day condition.
- **CV5.** The last conversion named in the action is $\mathsf{last}(f)$; afterwards
  $\mathsf{last}(f) = T$. A transaction is named once, so an authorization funds at most one bond,
  and at most one of the authorizations that $f$ has signed naming one last conversion can be used.

The finalizer signs without the transaction that will carry the conversion, but has to know its own
last conversion. That is kept for the life of the chain: neither spending all of the finalizer's
rewards nor a burn clears it.

Effects: the amount leaves the finalizer's rewards and the finalizer rewards pool, and becomes a new
active bond targeting that finalizer, with the amount as its value, which need not be a power of
ten, and this transaction as its current transaction. The finalizer's stake does not change: the
amount counts in the stake as finalizer rewards before the action and as a bond after it.

A redelegate does not reset the staking action delay.

### Publish hot key

The action carries a hot-key certificate (finalizer keys and signatures
[^crosslink-finality-finalizer-keys-and-signatures]) and names no bond: it has no bond key and no
bond signature, and any transaction may carry it. The certificate names the identity derived from
the network's genesis block hash, the hash of its cold key and its intent commitment.

Rules, in addition to G1, G2, G8 and G9:

- **PK1.** The certificate names the network's genesis block, its hot key is a BLINCS key, and its
  cold signature verifies under its cold key.
- **PK2.** Its key version is greater than that of the hot key in force for its identity in
  $\Sigma$, if there is one.
- **PK3.** There is no staking day condition.
- **PK4.** Its identity $f$ is a finalizer in $\Sigma$: some $k$ has
  $\mathsf{bond}(k).\mathsf{state} = \mathsf{Active}$ and $\mathsf{bond}(k).\mathsf{target} = f$,
  or $\ell(f) > 0$.

Effects: the certificate's hot key and key version are in force for its identity from this block
on. The voting roster of a BFT height whose snapshot is this block or a descendant of it names that
hot key, until a later certificate replaces it.

### Transaction encoding

A staking action is carried in a version 7 transaction [^zip-0248], as a bundle of its own. Each
staking pool has one bundle type, and a bundle type belongs to one staking pool: staking pools that
become one pool have one bundle type. The staking bundles have bundle variant 0.

| Bundle type | Staking pool | Staking actions |
|---|---|---|
| 7 | delegated | create, redelegate, publish hot key |
| 8 | undelegated | unbond, withdraw |
| 9 | finalizer rewards | convert finalizer reward |

TODO: The bundle types 7, 8 and 9 are provisional until the ZIP editors assign them (`BundleType::STAKED_POOL` and the two after it).

A transaction MUST NOT carry a bundle, or a value pool delta, of these types in a block below the
Crosslink upgrade, nor a bundle of another variant of them, nor more than one staking bundle.

The value pool deltas of the staking bundle types MUST be exactly those that the action gives, with
$v$ the amount in the action. As in every version 7 transaction, a positive delta is what a pool pays
into the transaction, and a delta of zero has no entry.

| Action | Delegated pool | Undelegated pool | Finalizer rewards pool |
|---|---|---|---|
| Create | $-v$ | | |
| Withdraw | | $+v$ | |
| Convert finalizer reward | $-v$ | | $+v$ |
| Unbond, redelegate, publish hot key | | | |

TODO: Whether an unbond, which moves a bond's value from the delegated to the undelegated pool, states that movement in the value pool deltas (`StakingAction::value_pool_deltas`).

The effecting data of a staking bundle is one kind byte and the body of that kind, with nothing after
it. All integers are little-endian. The kinds are 1: create, 5: convert finalizer reward, 6: unbond,
7: withdraw, 8: redelegate and 9: publish hot key. A bundle whose kind byte is any other, or belongs
to another bundle type, is invalid. The kinds 6, 7 and 8 act on an existing bond, and the body of
each ends with the 32-byte identifier of the bond's current transaction.

The authorizing data of a staking bundle is the bond key's signature:

| Bytes | Name | Type | Meaning |
|---|---|---|---|
| 2 | sighash information | byte[2] | 1, the length of the sighash information, then 0, the sighash variant. |
| 64 | bond signature | byte[64] | The bond key's signature over the signature hash. |

A bundle that publishes a hot key has no authorizing data, since no bond key signs it. Every other
staking bundle MUST have it. Sighash variant 0 is the only one defined, with no associated data.

Create (kind 1):

| Bytes | Name | Type | Meaning |
|---|---|---|---|
| 32 | bond key | byte[32] | The new bond's Ed25519 public key. |
| 32 | bond salt | byte[32] | The random salt in the bond key derivation. |
| 48 | target finalizer address | byte[48] | The finalizer's cold key hash $K$, then its intent secret $r$. |
| 8 | amount | u64 | The amount in zatoshi. |

Convert finalizer reward (kind 5):

| Bytes | Name | Type | Meaning |
|---|---|---|---|
| 32 | bond key | byte[32] | The new bond's Ed25519 public key. |
| 32 | bond salt | byte[32] | The random salt in the bond key derivation. |
| 32 | finalizer | byte[32] | The identity of the finalizer whose rewards are converted, and the new bond's target. |
| 8 | amount | u64 | The amount in zatoshi. |
| 32 | last conversion | byte[32] | The identifier of the finalizer's last conversion, or zeros if it has none. |
| 1 + n | finalizer signature | tagged signature | A scheme tag, then the $n$-byte signature of that scheme by the finalizer's hot key over the conversion message. |

The conversion message is the 32-byte hash of the network's genesis block, the 32-byte finalizer
identity, the 32-byte bond key, the 8-byte amount and the 32-byte last conversion, signed under the
context string `Crosslink/reward-conversion/v1`.

TODO: The scheme tags and the signature length each gives (`librustzcash/zcash_primitives/src/bft/scheme.rs`).

Unbond (kind 6):

| Bytes | Name | Type | Meaning |
|---|---|---|---|
| 32 | bond key | byte[32] | The bond's key. |
| 32 | current transaction | byte[32] | The identifier of the bond's current transaction. |

Withdraw (kind 7):

| Bytes | Name | Type | Meaning |
|---|---|---|---|
| 32 | bond key | byte[32] | The bond's key. |
| 8 | amount | u64 | The bond's value as the unbond fixed it, in zatoshi. |
| 32 | current transaction | byte[32] | The identifier of the bond's current transaction. |

Redelegate (kind 8):

| Bytes | Name | Type | Meaning |
|---|---|---|---|
| 32 | bond key | byte[32] | The bond's key. |
| 48 | from finalizer address | byte[48] | The bond's current target. |
| 48 | to finalizer address | byte[48] | The new target. |
| 32 | current transaction | byte[32] | The identifier of the bond's current transaction. |

Publish hot key (kind 9), the certificate:

| Bytes | Name | Type | Meaning |
|---|---|---|---|
| 1 | format | byte | 1. |
| 32 | chain | byte[32] | The hash of the network's genesis block. |
| 8 | key version | u64 | The hot key's version. |
| 1 + n | hot key | tagged public key | A scheme tag, then the $n$-byte hot public key of that scheme. |
| 1 + n | cold key | tagged public key | A scheme tag, then the $n$-byte cold public key of that scheme. |
| 32 | intent commitment | byte[32] | The commitment to the finalizer's intent secret. |
| 1 + n | cold signature | tagged signature | A scheme tag, then the $n$-byte signature of that scheme by the cold key, under the context string `Crosslink/hot-key-cert/v1`, over every byte of the certificate before it. |

TODO: Encoding of the finalizer's signature in the conversion under post-quantum finalizer keys.

### Transaction digests

The digests are those of ZIP 248 [^zip-0248]. This section gives what that ZIP leaves to each bundle
type, and is the same for the three staking bundle types, since ZIP 248 hashes the bundle type beside
each of them.

- The effects digest of a staking bundle is the BLAKE2b-256 hash, personalized with the 16 ASCII
  bytes `ZTxIdStakingH_v7`, of its effecting data. The transaction identifier commits to it. A bond
  signature is authorizing data, so the identifier excludes it, and it can sign a hash of the
  identifier. The finalizer's signature in a conversion is effecting data, since it does not sign the
  signature hash.
- The authorizing digest of a staking bundle is the BLAKE2b-256 hash, personalized with the 16 ASCII
  bytes `ZTxAuthStakeH_v7`, of its authorizing data. The authorizing data commitment therefore
  commits to the bond signature, so that a relayed block cannot carry a different one.
- The signature hash that a bond key signs is the variant 0 signature digest for the staking bundle's
  type and variant, with an empty signature context. It commits to the whole action through the
  transaction identifier.

### Staking days

A staking day is the first $D$ blocks of each staking period. A block is in a staking day when its
height modulo $P$ is less than $D$. The staking action delay is $\delta = D + 1$ blocks.

| Constant | Value |
|---|---|
| $P = \mathsf{STAKING\_PERIOD}$ | 24,192 blocks (seven days at 25-second blocks). |
| $D = \mathsf{STAKING\_DAY\_WINDOW}$ | 3,456 blocks (one day at 25-second blocks). |
| $\delta = \mathsf{STAKING\_ACTION\_DELAY}$ | $D + 1$ |
| $\mathsf{ROSTER\_SIZE} ⦂ \mathbb{N}$ | Mainnet: TODO. Crosslink test network: 12. |

A network's calendar MUST have $0 < D \le P$ and $\delta > D$. The first block that may carry a
staking action, $h_0$, and the activation height of every slash fork MUST be multiples of $P$, so
that each opens a staking day and no residue of $P$ needs a special case. The burning of bonds
depends on the calendar (see the burning of bonds [^crosslink-slash-forks-burning-bonds]): because
the delay is longer than a staking day, a withdrawal always falls on a later staking day than the
unbond that precedes it, and a bond cannot be unbonded and withdrawn within one staking day.

The roster size for a network is at most the number of signatures that a fat pointer can carry.

### Withdrawal finality

Rule WD5 reads: a withdrawal of a bond unbonded at height $u$ is valid only if, for the tip $T$ of
the chain the block extends, $T$ has a non-null fat pointer and
$\mathsf{height}(\mathsf{candidate}(T)) > u$, where $\mathsf{candidate}$ is as specified in local
finality [^crosslink-finality-local-finality]. The finality is that of the chain the block extends,
judged by the newest TFC on that chain, and not the local finality of the node doing the checking. A
chain that has finalized nothing holds every withdrawal.

A withdrawal therefore never rests on an unbond that a rollback of the chain could undo, and a stall
in finality holds back every exit begun after finality last advanced.

### Boundaries and sequences

#### Staking day boundaries

The last block of a staking day has height $kP + D - 1$ and the first block after it $kP + D$, which
is not in a staking day. A create at the last block of a day is valid; an unbond of that bond is
valid at the first height at least $kP + D - 1 + \delta = kP + 2D$ that is in a staking day. When
$P \ge 2D$, as here, that height is $(k+1)P$, the start of the next staking day,
whenever the create was anywhere in day $k$: the earliest unbond of every bond created in a staking
day is the next staking day, and likewise the earliest withdrawal of every bond unbonded in a
staking day.

For example, on the test network, with $P = 24{,}192$, $D = 3{,}456$ and $\delta = 3{,}457$, a bond
is created at height 48,388 (staking day 2, which starts at $h_0 = 48{,}384$). Its earliest unbond
is at $48{,}388 + 3{,}457 = 51{,}845$, which is outside a staking day, so the first valid height is
72,576, the start of day 3. Unbonded at 72,576, its earliest withdrawal is
$72{,}576 + 3{,}457 = 76{,}033$, which is again outside a staking day, so the first valid height is
96,768, provided the chain it extends meets WD5.

#### Activation boundary

No staking action of any kind is valid below $h_0$, which starts a staking day. From $h_0$ a
redelegate and a conversion are valid at any height, but a conversion needs finalizer rewards, which
exist only after a block has paid commission.

The first roster is selected by the stake at $h_1$. The issuance split applies from $h_2$, the
height at which the BFT chain starts: the block at $h_2$ and every later block pays the staking
subsidy, and the miner subsidy is the remainder. A block below $h_2$ has no staking subsidy, so a
coinbase transaction there claims the whole remaining subsidy. Bonds created from $h_0$ earn from
$h_2$. The staking pools, the finalizer rewards and every bond record are empty before $h_0$.

#### Sequences within one block

Applied in block order:

| Earlier action | Later action on the same bond | Valid? |
|---|---|---|
| create or conversion | redelegate | yes, naming the creating transaction |
| create or conversion | unbond | no: the delay is not met |
| create | create with the same key | no |
| redelegate | redelegate | yes, if the second moves from the first's target and names the first's transaction |
| redelegate | unbond | yes, if the delay is met |
| unbond | any | no |
| withdraw | any | no |
| conversion | conversion of the same finalizer's rewards | yes, if it names the earlier one, up to the balance that one leaves |

The rewards of the block, paid after all its staking actions, go to a bond created in the block, and
not to one unbonded or withdrawn in it.

Order of state updates in a block: the burns of a slash fork whose activation height is the block,
then the staking actions in block order, then the rewards and commission of the block (see
[Rewards](#rewards)).

#### Reorganizations

A staking action's validity depends only on the chain it extends, so a reorganization that removes a
block removes its actions: created bonds disappear, unbonded bonds are active again with the value
they had, redelegated bonds return to the finalizer they were redelegated from, converted finalizer
rewards return to the finalizer, and the rewards of the block are taken back. The actions of the
replacing blocks are then judged afresh. A reorganization across a staking day boundary can
therefore replace an unbond that fell on one staking day with one on the next, or none; a withdrawal
on the new branch is valid only if that branch's own newest TFC meets WD5. A node's local finality
never lies on the replaced part of the chain.

### Fees

The fee rule is Zcash's ZIP 317 [^zip-0317], which is relay and mining policy and not a consensus
rule. This ZIP extends ZIP 317's logical actions by one: a staking action counts as one logical
action, added to those of the transaction's other components.

The fee is paid from the transaction's balance, as for any transaction. A withdrawal adds its value
to the balance and can pay its own fee out of it; a create takes its amount from the balance. An
unbond, a redelegate and a conversion add no value, so the transaction's Ironwood spends carry their
fee (G9).

## Rewards

The block subsidy schedule, the halvings and the funding streams are Zcash's [^protocol-subsidies]
[^zip-1015] [^zip-1016] and are not specified here. This section specifies only how what is left
after them is divided, and how the shares are credited.

### Notation

For a block at height $n$:

- $S(n) ⦂ \mathbb{N}$ is the block subsidy of the Zcash protocol, in zatoshi.
- $F(n) ⦂ \mathbb{N}$ is the sum of everything that Zcash takes from $S(n)$ before the miner, that
  is, the funding stream outputs and any deferred or lockbox contribution, in zatoshi.
- $R(n) ⦂ \mathbb{N} = S(n) - F(n)$ is the remaining subsidy.
- $\mathsf{Act}_n$ is the set of active bonds in the state that the staking actions of the block
  leave (see [Order of updates](#order-of-updates)), each bond $b$ with value $v_b$ in zatoshi, and
  $\ell_f$ is the finalizer rewards of finalizer $f$ in the same state, zero if it has none.
- $s_f = \sum_{b \in \mathsf{Act}_n,\ \text{target}(b) = f} v_b + \ell_f$ is the stake of finalizer
  $f$ in the same state.
- $\mathcal{R}_n$ is the rewards roster of the block (see [Rewards roster](#rewards-roster)).
- $Y(n) ⦂ \mathbb{N}$, $M(n) ⦂ \mathbb{N}$, $C(n) ⦂ \mathbb{N}$ and $B(n) ⦂ \mathbb{N}$ are the
  staking subsidy, the miner subsidy, the finalizer pool and the bond pool of the block, defined by
  Rule I1.
- $\Omega ⦂ \mathbb{N}$ is the total weight of the bond pool participants (Rule D3) and
  $\tau ⦂ \mathbb{N}$ is the total stake of the rewards roster (Rule CM1).

All divisions in this section are integer divisions, $\lfloor x / y \rfloor$, evaluated exactly: an
implementation MUST use arithmetic wide enough that a product of two amounts does not overflow.

| Constant | Value |
|---|---|
| $\mathsf{STAKING\_SUBSIDY\_DIVISOR} ⦂ \mathbb{N}$ | 2 on every network. |
| $\mathsf{COMMISSION\_DIVISOR} ⦂ \mathbb{N}$ | 10 on every network. |

### Order of updates

The state changes of a block at or above $h_0$ are applied in this order. Every rule of this ZIP
that speaks of "the state" at a point of a block means the state at that point.

1. **O1.** If the block's height is the activation height of a slash fork, the bonds and finalizer
   rewards it burns are burned (the burning of bonds [^crosslink-slash-forks-burning-bonds]).
2. **O2.** The staking actions of the block's transactions are applied one by one, in block order,
   each judged in the state the earlier ones leave. A coinbase transaction carries none.
3. **O3.** From $h_2$, the rewards are computed from the state that O2 leaves, in one step: the
   rewards roster, the pools of Rule I1, every bond pool share and every commission share. No share
   is computed from a state that another share of the block has changed.
4. **O4.** The shares are credited together: each bond's value and each finalizer's rewards rise by
   their shares, and the staking pools rise as the [Accounting](#accounting) invariants say.
5. **O5.** The stakes at the end of the block, after O4, are the stakes that a snapshot at this
   block selects a voting roster from (see [Finalizers](#finalizers)).

The rewards roster and the stakes of the shares are those after O2 and before O4. A bond that O2
creates takes part in O3; a bond that O2 unbonds, withdraws or redelegates takes part as its state
after O2 says.

### Issuance split

**Rule I1.** From the height $h_2$ (see [Activation boundary](#activation-boundary)), every block divides $R(n)$:
$$Y(n) = \left\lfloor \frac{R(n)}{\mathsf{STAKING\_SUBSIDY\_DIVISOR}} \right\rfloor, \quad M(n) = R(n) - Y(n), \quad C(n) = \left\lfloor \frac{Y(n)}{\mathsf{COMMISSION\_DIVISOR}} \right\rfloor, \quad B(n) = Y(n) - C(n).$$
$Y$ is the staking subsidy, $M$ the miner subsidy, $C$ the finalizer pool and $B$ the bond pool. Below $h_2$, $Y(n) = 0$ and $M(n) = R(n)$.

**Rule I2.** The coinbase transaction of the block is judged by Zcash's rules for coinbase
transactions [^protocol-coinbasetransactions] [^zip-0236] [^zip-0248], with one more lockbox deposit
where $Y(n) > 0$: its coinbase bundle MUST state a deposit of exactly $Y(n)$ to the lockbox
identifier 2, after the deposits that Zcash requires. The stated block subsidy is $S(n)$, so the
transaction's outputs leave $M(n)$ and the transaction fees that Zcash lets a miner claim
[^zip-0235] for the miner. No lockbox holds the deposit of $Y(n)$: the rules below credit it to the
staking pools.

**Rule I3.** Every block pays $Y(n)$ whatever the state of finality: no vote, certificate or
finality gap enters $Y$, $B$ or $C$.

**Rule I4.** The part of $Y(n)$ not credited under the rules below is never issued, given to the
miner, or carried forward.

TODO: What a block from $h_2$ does with $Y(n)$ when nothing is at stake: the node stops there (GitHub issue #547, a chain whose roster is empty).

TODO: The lockbox identifier 2 is provisional until the ZIP editors assign one (`LockboxId::STAKING`).

The miner takes the larger half when $R(n)$ is odd. Transaction fees are not part of $R(n)$ and are
not shared.

### Distribution to bonds

The rewards roster $\mathcal{R}_n$ is the one defined in [Rewards roster](#rewards-roster). Keys
compare as byte strings, the first byte most significant, as 256-bit big-endian integers do.

**Rule D1 (state).** The shares are computed from the state after O2 of [Order of
updates](#order-of-updates), before any share of the block is credited.

**Rule D2 (participants).** The bond pool participants are
$\Pi_n = \mathsf{Act}_n \cup \{\ell_f : f \in \mathcal{R}_n,\ \ell_f > 0\}$, each finalizer's
rewards counting as one bond delegated to it.

**Rule D3 (weights).** The weight $w_i$ of a participant is its value, and
$\Omega = \sum_{i \in \Pi_n} w_i$.

**Rule D4 (shares).** If $\Omega = 0$ the bond pool is not issued. Otherwise each participant $i$ is credited
$$g_i = \left\lfloor \frac{w_i \cdot B(n)}{\Omega} \right\rfloor,$$
a bond's value or a finalizer's rewards rising by $g_i$.

**Rule D5 (remainder).** The remainder $\rho = B(n) - \sum_{i \in \Pi_n} g_i < |\Pi_n|$ is credited,
in addition, to the participant of greatest weight. Ties go to a bond over finalizer rewards, then
to the smaller key (the bond key or the finalizer key).

**Rule D6 (who earns).** A bond earns whether or not its finalizer is in a roster. An unbonding,
withdrawn or burned bond earns nothing. A bond created or converted in the block takes part at its
creation value, so a bond earns from the block that creates it; a bond unbonded in the block does
not take part, and keeps the value it had before the block's shares. The rewards of a finalizer
outside the rewards roster earn nothing from the bond pool.

Every participant has a positive weight: a bond is created with a positive amount, and finalizer
rewards take part only when positive. They are one participant per finalizer, whatever the number of
bonds that finalizer has.

### Finalizer commission

**Rule CM1 (denominator).** $\tau = \sum_{f \in \mathcal{R}_n} s_f$, with the stakes of Rule D1
taken before any share is credited. If $\tau = 0$, which includes an empty rewards roster, the
finalizer pool is not issued.

**Rule CM2 (shares).** Each $f \in \mathcal{R}_n$ is credited, in its finalizer rewards,
$$c_f = \left\lfloor \frac{s_f \cdot C(n)}{\tau} \right\rfloor.$$

**Rule CM3 (remainder).** $\rho' = C(n) - \sum_{f \in \mathcal{R}_n} c_f$ is credited, in addition,
to the first finalizer of $\mathcal{R}_n$, the one with the most stake and, among equal stakes, the
larger key.

A finalizer in the rewards roster is credited from both pools: its finalizer rewards earn from the
bond pool as a participant (Rule D2) and receive its share $c_f$ of the finalizer pool. The ties of
Rule D5 and Rule CM3 differ: the bond pool's remainder goes to the smaller key, the finalizer pool's
to the larger.

The denominator is the rewards roster's stake and not that of all finalizers, so bonds delegated
outside the roster do not dilute commission. A finalizer's commission depends on its stake, not on
how many finalizers share it, so splitting a stake changes nothing.

### Finalizer rewards

Finalizer rewards are a ledger balance per finalizer, in zatoshi, zero until first credited. The
balance is credited as above, spent only by a staking action that converts it into a bond, and
burned by a slash fork that terminates its finalizer (the burning of bonds
[^crosslink-slash-forks-burning-bonds]). The balance is staked: it counts in its finalizer's stake
and, while the finalizer is in the rewards roster, earns from the bond pool as a bond does. Since
the balance is not a bond, it has no key: the finalizer authorizes each conversion with its own
signature.

Nothing but the credits of a block, a conversion and a burn changes the balance: no transaction pays
into it, and none pays out of it except by converting it into a bond. The value therefore leaves the
staking pools only through a bond's withdrawal, or is burned.

### Accounting

Every node computes the same value for every bond and every finalizer's rewards at every block. A
bond's value changes only by its creation amount, the shares credited to it, and its being paid out
or burned. Let $g^{\mathrm{bond}}(n)$ be the sum of the shares credited to bonds in block $n$, and
$g^{\mathrm{fin}}(n)$ the sum credited to finalizer rewards, both the bond pool shares and the
commission. These invariants hold after every block:

1. $g^{\mathrm{bond}}(n) + g^{\mathrm{fin}}(n) \le Y(n)$, with equality when both pools have a
   recipient. Both pools have a recipient unless there is no active bond and no finalizer of the
   rewards roster has finalizer rewards ($\Omega = 0$, so $B(n)$ is not issued), or the rewards
   roster has no stake ($\tau = 0$, so $C(n)$ is not issued). The unissued part of $Y(n)$ is not
   part of the supply.
2. The delegated pool equals the sum of the values of the active bonds. A block raises it by
   $g^{\mathrm{bond}}(n)$ and by the amounts of its creations and conversions, and lowers it by the
   values of its unbonds and of the active bonds it burns.
3. The undelegated pool equals the sum of the values of the unbonding bonds. It rises by the values
   of the block's unbonds and falls by the amounts of its withdrawals and the values of the unbonding
   bonds it burns.
4. The finalizer rewards pool equals the sum of all finalizer rewards. A block raises it by
   $g^{\mathrm{fin}}(n)$ and lowers it by the amounts of its conversions and the finalizer rewards it
   burns.
5. The block that burns value adds all of it to the NSM Value Balance [^zip-0237]. The addition
   follows every other change of the block to that balance, and the block subsidy of the burning block
   itself is computed without it.
6. Every other movement of value between a shielded pool and a staking pool is a create (into the
   delegated pool) or a withdrawal (out of the undelegated pool), by the transaction's value
   balance.

The supply issued by block $n$ is therefore $M(n) + F(n)$ as Zcash defines the funding streams, plus
$g^{\mathrm{bond}}(n) + g^{\mathrm{fin}}(n)$, and the miner's fees move value between transactions
and the coinbase as for any block.

A node MAY compute a bond's value lazily, when it is queried or when the bond is unbonded, if the
result equals the value that a block-by-block computation gives.

A reorganization restores every bond, every finalizer's rewards and every pool to the values of the
new chain at each height: no reward, burn or action of a removed block persists across it, and the
actions and rewards of the replacing blocks are computed afresh.

A bond's value at the end of a block is its creation amount plus the sum of its shares over the
blocks from its creation to the block before its unbond, so two nodes that agree on the chain agree
on every value to the zatoshi.

### Worked example

Let $\mathsf{ROSTER\_SIZE} = 2$ and $R(n) = 1{,}000{,}000{,}001$ zatoshi. Then
$Y = 500{,}000{,}000$, $M = 500{,}000{,}001$, $C = 50{,}000{,}000$ and $B = 450{,}000{,}000$.

After the block's staking actions the state is:

| Holder | Target | Value (zatoshi) |
|---|---|---|
| Bond 1 (smaller key) | $X$ | 10,000,000,000 |
| Bond 2 | $X$ | 10,000,000,000 |
| Bond 3 | $Y'$ | 1,000,000,000 |
| Bond 4 | $Z$ | 1,000,000,000 |
| Finalizer rewards of $X$ | | 300,000,000 |

The stakes are $s_X = 20{,}300{,}000{,}000$, $s_{Y'} = s_Z = 1{,}000{,}000{,}000$. $Z$ has the
larger key, so the rewards roster is $(X, Z)$ and $Y'$ is outside it.

Bond pool, with $\Omega = 22{,}300{,}000{,}000$: bonds 1 and 2 are credited 201,793,721 each, bonds
3 and 4 are credited 20,179,372 each, and the finalizer rewards of $X$ are credited 6,053,811. These
sum to 449,999,997, so $\rho = 3$. Bonds 1 and 2 tie for greatest weight, bonds precede finalizer
rewards, and bond 1 has the smaller key: bond 1 is credited 3 more, 201,793,724. Bond 3 earns
although $Y'$ is outside the roster.

Finalizer pool, with $\tau = 21{,}300{,}000{,}000$: $c_X = 47{,}652{,}582$ and
$c_Z = 2{,}347{,}417$, which sum to 49,999,999, so $\rho' = 1$ and $X$ is credited 1 more,
47,652,583.

After the block, the finalizer rewards of $X$ are
$300{,}000{,}000 + 6{,}053{,}811 + 47{,}652{,}583 = 353{,}706{,}394$ and those of $Z$ are 2,347,417.
The delegated pool rose by 443,946,189 and the finalizer rewards pool by 56,053,811; together
500,000,000 $= Y$.

Edge cases, with the same $\mathsf{ROSTER\_SIZE}$:

- $R(n) = 3$: $Y = 1$, $M = 2$, $C = 0$, $B = 1$. The finalizer pool is empty and every $c_f$ is 0.
  The one zatoshi of the bond pool goes to the participant of greatest weight, since every other
  share rounds to 0.
- No active bond and no finalizer rewards: $\Omega = 0$, $B(n)$ is not issued, and the finalizer
  pool is not issued either, since $\tau = 0$. The block's $Y(n)$ is not part of the supply, and the
  miner does not receive it.
- One active bond and no finalizer rewards: the bond is credited the whole of $B(n)$, however small
  it is, and its finalizer, alone in the rewards roster, is credited the whole of $C(n)$ as its
  first finalizer rewards.
- A bond created in the block with value $10^8$ and a bond unbonded in the block: the first takes
  part with weight $10^8$, the second does not take part.

## Slashing

Bonds can be burned by a slash fork. The rules of slash forks are in Crosslink: Slash Forks
[^crosslink-slash-forks]. Which bonds burn is specified under the burning of bonds
[^crosslink-slash-forks-burning-bonds], how votes are kept apart under the vote namespace
[^crosslink-slash-forks-vote-namespace], what a TFC carries under the slash forks in trailing
finality certificates [^crosslink-slash-forks-slash-forks-in-trailing-finality-certificates], how
terminated finalizers leave the roster under their exclusion
[^crosslink-slash-forks-excluding-terminated-finalizers], and how a node comes to follow a slash
fork under its adoption [^crosslink-slash-forks-adopting-a-slash-fork].

The staking calendar above is built for them: the staking action delay, the staking day, and
withdrawal finality are what keep a bond slashable for as long as a slash fork might need it.

A burn happens at the start of the block, before its staking actions (step O1 of [Order of
updates](#order-of-updates)). A burned bond and burned finalizer rewards leave the stakes of the
block, the rewards roster and every later snapshot, and their value moves to the NSM Value Balance
(see [Accounting](#accounting)).

## Staking from wallets

A wallet derives its bond keys as above and builds the staking transactions.

### Pools

A transaction that carries a staking action takes value only from the Ironwood pool and pays value
only to the Ironwood pool, besides the transaction fee: a node MUST reject a block that holds a
transaction with a staking action and any transparent, Sprout, Sapling or Orchard input, output or
action. A create is funded by Ironwood spends, and a withdrawal is paid out by Ironwood outputs.

### Wallet behaviour

A wallet SHOULD proceed as follows.

- To create a bond, choose a power-of-ten amount, a target finalizer address, and a fresh random
  salt, derive the bond key, and build a create in a transaction that funds the amount, to be mined
  in a staking day. If the bond key is already in use, pick a new salt.
- To redelegate, name the finalizer the bond currently targets, read from the chain, as the one to
  move from, and the finalizer to move to.
- To unbond, wait until the bond is at least $\mathsf{STAKING\_ACTION\_DELAY}$ blocks old and a
  staking day is open.
- To withdraw, read the bond's value, as the unbond fixed it, from the chain, build a withdrawal
  that names exactly that value, and send it once the delay since the unbond has passed and the
  chain has a BFT-final block above the unbond (see [Withdrawal finality](#withdrawal-finality)).
- To convert finalizer rewards, the finalizer's current hot key signs the conversion message for the
  network, the finalizer, a bond key, an amount and the finalizer's last conversion, and a wallet
  sends it with the bond key's own signature.
- Name in each action the bond's current transaction, which the wallet reads from the chain after
  each action it sends. A second action on the bond in the same block names the first action's
  transaction, as the sequences under [Boundaries and sequences](#boundaries-and-sequences) allow.
- A wallet restored from its seed finds its bonds by testing the bond key of each create and
  conversion on the chain against its own derivation, and then reads each bond's record.
- Show a bond's value as the chain's value, which grows each block. A withdrawal names the value
  that the unbond fixed.

A wallet can build a transaction that a block template then leaves out because its action is no
longer valid; it SHOULD read the bond's record from the chain again before it sends an action.

### What a node tells a wallet

A node that serves wallets SHOULD return, for a bond key, the bond's record (state, target
finalizer, value, creation height, unbond height, withdrawal height and current transaction), for a
finalizer, its finalizer rewards and its last conversion, and for a block, the voting roster and the rewards roster with
their stakes. A wallet needs nothing else of the staking state, since every other quantity follows
from the rules above.

TODO: Names and encodings of the node methods that return a bond's record, a finalizer's rewards and the rosters.


## Changes to ZIP 248 [^zip-0248]

TODO: Specify as changes to ZIP 248 the rows that the staking bundle types add to its registry of bundle types, and the row that the staking subsidy's deposit adds to its registry of lockbox identifiers.

## Changes to the Zcash Protocol Specification

TODO: Specify, in the form "In § 7.8 ‘Calculating Block Subsidy, Funding Streams, Lockbox Disbursement, and Founders' Reward’ [^protocol-subsidies]: replace ... with:", the staking subsidy that the coinbase transaction deposits (Rule I2, with § 3.11 ‘Coinbase Transactions’ [^protocol-coinbasetransactions]) and the exemption of G8 from § 7.1.2 ‘Transaction Consensus Rules’ [^protocol-txnconsensus].

## Applicability

These rules apply to Mainnet and to the Crosslink test network alike. The values that differ between
the two networks are in the tables under Transaction encoding and Staking days.


# Rationale

## Rationale for bond amounts and bond keys

Bond amounts are powers of ten so that bonds cannot be recognised by size, and the value then grows
by rewards, which every node computes. A bond is held by its own key so that it can be operated
anonymously, decoupled from the funds that created it. Deriving the key with a salt gives bonds of
identical terms distinct, unlinked keys, and carrying the salt in the action lets a wallet recover
its bonds from the chain.

## Rationale for finalizer addresses

A finalizer address carries the intent secret, which only the finalizer's cold seed gives, so that
stake can be delegated to an existing identity only through an address its finalizer handed out.
The work stamp catches all but about one in $2^{20}$ of the corruptions that no checksum covers, in
blocks, RPC and storage, and every address made for another chain, since the chain is hashed in. It
proves work, not a key: anyone can grind a stamp for a made-up $K$, and stake delegated to it earns
and can be unbonded, but holds no seat, as no cold key hashes to that $K$.

## Rationale for naming the current transaction

A bond names its current transaction in every action on it, in the manner of a spent output. A
transaction that spends no input has nothing in the chain to mark it as used, so without this a
redelegate from one finalizer to another and back would make the first redelegate valid again. A
sequence number in the bond's record would close it too, but naming the transaction needs no field
in the record.

## Rationale for naming the last conversion

A conversion spends part of a balance, and a balance has no identifier that a transaction could name
as spent. The finalizer's last conversion serves as one: the conversions of a finalizer form a
chain, each usable once and only after the one before it. A finalizer therefore has one usable
authorization at a time, and signs its conversions one after another.

## Rationale for the rosters

The roster has a fixed cap so that a round of Tenderlink has a bounded number of parties.
The voting roster is chosen from the snapshot of the previous TFC so that it depends only on
finalized chain state, and the rewards roster from the state of the block so that commission follows
stake without waiting for a TFC. The two rosters differ because they serve different ends: votes
need a roster that every node can fix before the BFT height starts, while commission follows the
stake of the block that pays it. Because the voting roster changes only with a new TFC, a stall in
finality freezes it.

## Rationale for Ironwood-only staking transactions

A staking transaction touches only the Ironwood pool, besides its fee, so that the value a staking
action moves in or out is the only link between it and the rest of the holder's funds, and so that
all staking transactions share one anonymity set instead of splitting by the pool that funded them.

## Rationale for staking days

Staking days batch creation, unbond and withdrawal with all other staking activity, which removes
timing information that could link an action to a person. The delay puts an unbond and its
withdrawal on different staking days, so that a bond delegated when a slash fork's burn window opens
is still slashable when the slash activates (see the burning of bonds
[^crosslink-slash-forks-burning-bonds]).

Redelegate has no staking day because it moves no value into or out of the staking pools, and a
holder must be able to move stake away from a finalizer at any time. Conversion is exempt because it
only relabels value already at stake.

## Rationale for withdrawal finality

A withdrawal waits for finality so that a stall holds back every exit begun after finality last
advanced, and the stake behind a stalled roster stays slashable while users decide what to do. A
withdrawal also never rests on an unbond that a rollback could undo.

## Rationale for unbond and withdraw amounts

An unbond names no amount, because a bond earns in every block until the unbond lands, so its value
depends on which block that is. A withdrawal pays into a shielded pool, whose outputs commit to
their value when the transaction is built, so a withdrawal names the exact value that the unbond
fixed.

## Reward design

The staking subsidy is paid in every block, so that staking resembles mining: put money in and earn.
Stakers are rewarded for the mechanism as a whole, never for particular finalizer or miner
behaviour. The distribution comes from a fixed pool, so there is no guaranteed yield: the more
stake, the less each bond earns. Determinism beats precision, since every node must agree exactly on
the value produced for each recipient, so divisions are integer divisions with a fixed rule for each
remainder, and the rounding of the half-and-tenth splits favours the miner and the bond pool, the
larger parts.

The split in half is a fixed share of what remains after the funding streams, so that Crosslink
leaves Zcash's issuance schedule and its funding streams untouched and only divides the miner's
side. The tenth is the price of running a finalizer: it pays for infrastructure and is shared by
stake, so that a finalizer's income follows the trust delegated to it.

Commission is credited to a balance on the ledger, so that finalizers need no transaction to be paid
and a conversion into a bond can be authorized offline. Finalizer rewards earn from the bond pool as
a bond does so that commission left there does not fall behind. Only those of rewards roster
finalizers earn, since the bound on their number keeps the number of participants in the
distribution of a block independent of the number of finalizers that have ever received commission.

The distribution is computed after the block's staking actions, on the state those actions leave,
because a bond's value is a function of the chain at every block and an action takes effect at the
block that carries it. It is computed before the shares of the same block are credited, so that no
participant's weight depends on its own share. A bond earns from the block that creates it, so that
waiting a block for a better share gains nothing and the rule needs no special case for the creating
block: the shares are a function of the state the actions leave, and nothing else.

A burned value goes to the NSM Value Balance because that balance is where Zcash puts value removed
from circulation, and it is reissued through the block subsidies of later blocks. No holder,
finalizer or miner is paid by a burn, and each staking pool holds exactly what its bonds or finalizer
rewards account for.

## Incentive analysis

The analysis assumes rational players in a scored game with nominal ZEC payoffs: costs outside the
protocol, such as hardware and energy, and prices are left out. Roles are separate players. What
each role earns in a block of subsidy $R$:

| Role | Share of $R(n)$ |
|---|---|
| Miner | $1/2$, plus fees, in every block |
| Bonds | $0.45$ in every block, in proportion to value |
| Rewards roster finalizers | $0.05$ in every block, in proportion to stake |

For illustration, at $R \approx 0.42$ ZEC per 25-second block and 2,000,000 ZEC bonded, the bond
pool is about 0.19 ZEC per block and 650 ZEC per day, about 12 percent a year on a bond. A finalizer
with 5 percent of the rewards roster's stake earns about 3.6 ZEC a day in commission, and a bond's
yield varies inversely with the total bonded.

**Income does not depend on finality.** Because every block pays, a stall in finality, the
withholding of certificates by a majority of the hash power, or a long catch-up changes nobody's
income. What a stall costs a staker is access: withdrawals of bonds whose unbond has not been
finalized wait (see [Withdrawal finality](#withdrawal-finality)). A finalizer that stops voting does
not lose commission, and a coalition cannot gain income by stalling. An attack that stalls finality
therefore buys the attacker no change in the split, and the only price it pays is that of its own
locked stake.

**No finalizer is paid for voting, and none is punished for not voting.** Peers do not agree on
exactly which votes were cast, so the protocol cannot score a vote. A finalizer's reasons to vote
are the stake at risk of a slash fork, the value of finality to its own holdings and its delegators'
willingness to leave. In a round where voting stake is well above two thirds, one finalizer's vote
is rarely decisive, and the saving from staying silent is direct. The incentive to vote is a
threshold incentive: it is strong only when the finalizer's stake can decide whether a quorum is
reached, which makes it strongest for the largest finalizers, who are also the ones whose absence a
slash fork can answer.

Delegators carry the other side: moving a bond to a finalizer that is present is the only act of a
small holder that can help finality, and is worth little to any one bond. The design therefore
relies on slash forks and on delegators' attention for the cases where the direct incentive fails.

**Backing a finalizer is free of cost, and choosing a good one is not paid.** A bond earns the same
whichever finalizer it targets, even one outside the rewards roster, so backing a new finalizer
costs a holder nothing and large finalizers cannot hold delegators by threatening them with lower
yield. Choosing well is protected by the slash fork alone: it burns the bonds of a terminated
finalizer, which is the only way a delegator's principal is at risk. The cost of this design is that
choosing a good finalizer gets no income signal.

**Commission is proportional to stake.** Splitting one stake over many finalizers leaves the sum of
the commission unchanged, so there is nothing to gain by running more identities to collect more
shares, and a finalizer's commission follows the stake it holds. The denominator is the rewards
roster's stake, so delegators who prefer a finalizer outside the roster do not shrink the commission
paid to those who run the network; that choice is not a vote of no confidence that cuts the
commission. A finalizer that holds its own bonds earns commission on its whole stake and the bond
yield on its bonds. The 10 percent edge this gives a finalizer over a pure delegator is the margin
that pays for operating it.

**The rewards roster is a contest for places.** Finalizers outside the first $\mathsf{ROSTER\_SIZE}$
by stake earn no commission. A finalizer near the cutoff gains from each bond delegated to it, and a
bond that moves from an absent finalizer to a working one raises the working finalizer's rank at no
cost to the bond.

**Halting finality does not prevent dilution.** Rewards are computed from the chain, not from
finalized state, and bond creation does not wait for finality. A coalition that halts finality to
keep new bonds from diluting its share cannot do so: the new bonds earn at once. It would only
freeze the voting roster, hold back its own exits and earn the same split as before.

**Miners cannot capture the staking subsidy and gain nothing by acting against finality.** The
coinbase transaction deposits the staking subsidy, so no miner can claim it, and a miner's share is the
same whether its block cites a new certificate, an old one or, at $h_2$ and below, none. Censoring
staking actions costs a miner the fees it forgoes and nothing in the split; staking actions are
recognisable on chain, and a hash power majority can delay them. Only an emergency fork of the users
answers that, not an incentive.

**Exit and the burn window.** An exit takes two staking days and a finality condition, so that a
holder who sees a slash fork coming cannot leave in time unless it unbonded before the window
opened. The cost of waiting is the income an unbonding bond forgoes: a bond earns in every block
before its unbond lands and in none after.

Further analysis, such as the attack profits and the interaction of slash forks with censorship,
depends on judgements of users outside the protocol and is not part of it.

No automatic punishment, and no reward for individual votes, because peers do not agree on exact
vote sets, so the protocol cannot judge them. See the slash fork rules
[^crosslink-slash-forks-slash-fork-rules] for how misbehaviour is answered.


# Deployment

This ZIP is deployed with the network upgrade that activates Crosslink, as specified in Crosslink:
Trailing Finality [^crosslink-finality-network-upgrade]. The staking actions and the issuance split
activate with it, from the heights $h_0$ and $h_2$ of the activation stages
[^crosslink-finality-activation-stages]. Version 7 transactions [^zip-0248] are Zcash's own and MUST
be active before it. This ZIP requires Crosslink: Trailing
Finality [^crosslink-finality] and Crosslink: Slash Forks [^crosslink-slash-forks].

TODO: Name the network upgrade and its ZIP.

TODO: Which value of the roster size does Mainnet take?


# Reference implementation

TODO: Link the reference implementation.

# Open issues

TODO: How does a wallet that is not running withdraw a bond, or send a staking action meant for a staking day, without a person present and without relying on the operating system to wake it?

TODO: Should a redelegate be limited by the staking day or the action delay, given that a holder can move a bond between finalizers in every block?

TODO: Should a staking action have a minimum fee that consensus enforces, given that an unbond, redelegate or conversion adds no value and the Ironwood bundle pays its fee (GitHub issue #515)?


# References

[^BCP14]: [Information on BCP 14 — "RFC 2119: Key words for use in RFCs to Indicate Requirement Levels" and "RFC 8174: Ambiguity of Uppercase vs Lowercase in RFC 2119 Key Words"](https://www.rfc-editor.org/info/bcp14)

[^protocol]: [Zcash Protocol Specification, Version 2026.9.1 [NU7] or later](https://zips.z.cash/protocol/protocol.pdf)

[^protocol-networks]: [Zcash Protocol Specification, Version 2026.9.1 [NU7]. Section 3.12: Mainnet and Testnet](https://zips.z.cash/protocol/protocol.pdf#networks)

[^protocol-coinbasetransactions]: [Zcash Protocol Specification, Version 2026.9.1 [NU7]. Section 3.11: Coinbase Transactions](https://zips.z.cash/protocol/protocol.pdf#coinbasetransactions)

[^protocol-txnconsensus]: [Zcash Protocol Specification, Version 2026.9.1 [NU7]. Section 7.1.2: Transaction Consensus Rules](https://zips.z.cash/protocol/protocol.pdf#txnconsensus)

[^protocol-subsidies]: [Zcash Protocol Specification, Version 2026.9.1 [NU7]. Section 7.8: Calculating Block Subsidy, Funding Streams, Lockbox Disbursement, and Founders' Reward](https://zips.z.cash/protocol/protocol.pdf#subsidies)

[^zip-0032]: [ZIP 32: Shielded Hierarchical Deterministic Wallets](https://zips.z.cash/zip-0032)

[^zip-0200]: [ZIP 200: Network Upgrade Mechanism](https://zips.z.cash/zip-0200)

[^zip-0215]: [ZIP 215: Explicitly Defining and Modifying Ed25519 Validation Rules](https://zips.z.cash/zip-0215)

[^zip-0235]: [ZIP 235: Remove 60% of Transaction Fees From Circulation](https://zips.z.cash/zip-0235)

[^zip-0236]: [ZIP 236: Blocks should balance exactly](https://zips.z.cash/zip-0236)

[^zip-0237]: [ZIP 237: Network Sustainability Mechanism: Halving-Preserving Issuance](https://zips.z.cash/zip-0237)

[^zip-0248]: [ZIP 248: Extensible Transaction Format](https://zips.z.cash/zip-0248)

[^zip-0316]: [ZIP 316: Unified Addresses and Unified Viewing Keys](https://zips.z.cash/zip-0316)

[^zip-0317]: [ZIP 317: Proportional Transfer Fee Mechanism](https://zips.z.cash/zip-0317)

[^zip-1015]: [ZIP 1015: Block Subsidy Allocation for Non-Direct Development Funding](https://zips.z.cash/zip-1015)

[^zip-1016]: [ZIP 1016: Community and Coinholder Funding Model](https://zips.z.cash/zip-1016)

[^BLAKE3]: [BLAKE3: one function, fast everywhere](https://github.com/BLAKE3-team/BLAKE3-specs/blob/master/blake3.pdf)

[^crosslink-finality]: [Draft ZIP: Crosslink: Trailing Finality](draft-shieldedlabs-crosslink-finality.md)

[^crosslink-finality-finalizer-keys-and-signatures]: [Draft ZIP: Crosslink: Trailing Finality, section "Finalizer keys and signatures"](draft-shieldedlabs-crosslink-finality.md#finalizer-keys-and-signatures)

[^crosslink-finality-bft-genesis]: [Draft ZIP: Crosslink: Trailing Finality, section "BFT genesis"](draft-shieldedlabs-crosslink-finality.md#bft-genesis)

[^crosslink-finality-activation-stages]: [Draft ZIP: Crosslink: Trailing Finality, section "Activation stages"](draft-shieldedlabs-crosslink-finality.md#activation-stages)

[^crosslink-finality-local-finality]: [Draft ZIP: Crosslink: Trailing Finality, section "Local finality"](draft-shieldedlabs-crosslink-finality.md#local-finality)

[^crosslink-finality-network-upgrade]: [Draft ZIP: Crosslink: Trailing Finality, section "Network upgrade"](draft-shieldedlabs-crosslink-finality.md#network-upgrade)

[^crosslink-slash-forks]: [Draft ZIP: Crosslink: Slash Forks](draft-shieldedlabs-crosslink-slash-forks.md)

[^crosslink-slash-forks-slash-fork-rules]: [Draft ZIP: Crosslink: Slash Forks, section "Slash fork rules"](draft-shieldedlabs-crosslink-slash-forks.md#slash-fork-rules)

[^crosslink-slash-forks-vote-namespace]: [Draft ZIP: Crosslink: Slash Forks, section "Vote namespace"](draft-shieldedlabs-crosslink-slash-forks.md#vote-namespace)

[^crosslink-slash-forks-slash-forks-in-trailing-finality-certificates]: [Draft ZIP: Crosslink: Slash Forks, section "Slash forks in trailing finality certificates"](draft-shieldedlabs-crosslink-slash-forks.md#slash-forks-in-trailing-finality-certificates)

[^crosslink-slash-forks-excluding-terminated-finalizers]: [Draft ZIP: Crosslink: Slash Forks, section "Excluding terminated finalizers"](draft-shieldedlabs-crosslink-slash-forks.md#excluding-terminated-finalizers)

[^crosslink-slash-forks-burning-bonds]: [Draft ZIP: Crosslink: Slash Forks, section "Burning bonds"](draft-shieldedlabs-crosslink-slash-forks.md#burning-bonds)

[^crosslink-slash-forks-adopting-a-slash-fork]: [Draft ZIP: Crosslink: Slash Forks, section "Adopting a slash fork"](draft-shieldedlabs-crosslink-slash-forks.md#adopting-a-slash-fork)

[^crosslink-bft-protocol]: [Draft ZIP: Crosslink: BFT Protocol](draft-shieldedlabs-crosslink-bft-protocol.md)
