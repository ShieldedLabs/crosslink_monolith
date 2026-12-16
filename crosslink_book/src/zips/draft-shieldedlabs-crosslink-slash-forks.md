<div class="draft-bar"><strong><span class="yellow">Unofficial draft.</span> <span class="red">WORK IN PROGRESS.</span> <span class="yellow">Not a proposal.</span></strong></div>
<div class="draft-notice">
<p>This page is written and rewritten automatically, largely by AI coding agents, as Crosslink develops. It changes often and may be incomplete, out of date or wrong. It has not been submitted to the Zcash ZIP process or reviewed by the ZIP Editors, and it is not an official statement or commitment by Shielded Labs. Do not rely on it.</p>
</div>

    ZIP: Unassigned
    Title: Crosslink: Slash Forks
    Owners: Shielded Labs
    Status: Draft
    Category: Consensus
    Created: 2026-12-16
    License: MIT


# Terminology

The key words "MUST", "MUST NOT", "SHOULD", "SHOULD NOT", and "MAY" in this ZIP are to be
interpreted as described in BCP 14 [^BCP14] when, and only when, they appear in all capitals.

The term "network upgrade" in this ZIP is to be interpreted as described in ZIP 200. [^zip-0200]

The character § is used when referring to sections of the Zcash Protocol Specification. [^protocol]

The terms "Mainnet" and "Testnet" in this ZIP are to be interpreted as described in § 3.12 ‘Mainnet
and Testnet’. [^protocol-networks]

The term "Crosslink test network" in this ZIP is to be interpreted as defined in Crosslink: Trailing
Finality [^crosslink-finality].

The terms "trailing finality certificate (TFC)", "BFT height", "snapshot", "fat pointer", "cold key"
and "slash fork activation height" in this ZIP are to be interpreted as defined in Crosslink:
Trailing Finality [^crosslink-finality]. A finalizer key is a cold key.

The terms "round", "quorum" and "round entry vote" in this ZIP are to be interpreted as defined in
Crosslink: Bounded Tendermint [^crosslink-bounded-tendermint].

The terms "finalizer", "finalizer address", "bond", "bond state", "lockbox", "staking action",
"voting roster", "rewards roster", "staking period", "staking day" and "staking action delay" in
this ZIP are to be interpreted as defined in Crosslink: Staking [^crosslink-staking].

This ZIP introduces these terms.

Slash fork
: A hard fork that users adopt by configuring their nodes. It terminates named finalizers, removes
  them from the voting roster from a BFT height, and burns the bonds delegated to them at a
  proof-of-work height.

Slash fork rule
: One slash fork: its activation height, its BFT height or none, and the finalizers it terminates.

Slash fork set
: The slash fork rules in force for a chain, in canonical order.

Terminated finalizer
: A finalizer named by a slash fork rule.

Activation height
: The height of the proof-of-work block at which a slash fork rule burns bonds. A TFC's slash fork
  activation height is the greatest activation height among the rules in force at it.

Slash window
: The heights from $A - W$ up to but not including $A$, for a rule with activation height $A$. The
  bonds delegated to a terminated finalizer at the end of a block of the slash window are burned.

Burn set
: The bonds that a slash fork rule burns.

Vote namespace
: A 32-byte value derived from the slash fork rules in force at a BFT height, which is bound into
  what a finalizer signs, so that votes under different slash fork sets do not count for each other.


# Abstract

Crosslink has no automatic slashing. When users judge that finalizers have failed, they adopt a
slash fork: a hard fork, named in the configuration of their nodes, that terminates those
finalizers, removes them from the voting roster and burns the bonds delegated to them. This ZIP
specifies the slash fork rule, which holds an activation height, a BFT height and a set of
terminated finalizers, and the checks that make a set of rules valid. It specifies the vote
namespace, a hash of the rules in force that is bound into every vote, so that votes cast under
different slash fork sets never count for each other. It specifies how TFCs carry the rules and the
slash fork activation height that holds new TFCs back from the proof-of-work chain until the fork
activates, how terminated finalizers leave the voting roster, and the exact computation of the bonds
that burn, which covers every bond delegated to a terminated finalizer in a window before
activation. It also describes how nodes that adopt different slash fork sets diverge and reconverge.
The result gives users a bounded and predictable way to hold finalizers to account, and every node
with the same set computes the same voting roster and bond states. A rule names finalizers by
identities that are already public and burns whole bonds, whose targets are already public chain
state, so a slash fork reveals nothing about delegators.


# Motivation

Finality is only worth having if failing at it has a price. A finalizer that signs conflicting
decisions, or that goes silent and stalls finality, harms every user, and a protocol with no penalty
offers no reason to avoid doing so. In a Tendermint-style protocol the usual penalty is automatic
slashing of bonded stake.

Crosslink cannot make that penalty automatic. Finalizers decide by votes that the proof-of-work
chain does not see in full; two proof-of-work chains may validly disagree about which votes
happened; and whether a finalizer is "well behaved" is not a precise property. A stall cannot be
proven permanent from inside the protocol, since a finalizer that returns a minute later has not, in
hindsight, stalled for ever. Judging negligence, as opposed to a provable double signature, needs
the judgement of the people who hold the coin.

A slash fork gives users that judgement as a protocol feature, so that it is bounded and
predictable. It supplies:

- a way to remove finalizers that no longer vote, so that the rest can reach a quorum again;
- a way to burn the stake that backed them, so that backing a failing finalizer costs the staker;
- a mechanism with few enough choices that users converge on the same fork without negotiation; and
- a deterministic result, so that all nodes that adopt the same slash fork set compute the same
  voting roster and the same bond states.

The intended outcome is deterrence. If misbehaviour is visible early, delegators retarget their
bonds away before the slash window opens, and the threat of the burn moves stake without a fork ever
being needed.


# Privacy Implications

- A slash fork rule names finalizers by their public identities, which are already public, and
  carries the finalizer addresses that they published. It reveals nothing about delegators.
- The set of burned bonds is public, since every bond's target is part of chain state, and a
  retarget names the finalizer it leaves. A burn does not link a bond to its holder: a bond is
  controlled by its own key, as specified under bond keys in Crosslink: Staking
  [^crosslink-staking-bond-keys].
- A bond that retargets away from a terminated finalizer inside the slash window is burned all the
  same. The retarget is visible on chain either way, so the burn reveals nothing that it did not.
- A node that follows a slash fork set shows its peers which fork its operator chose, by the votes
  it accepts and the TFCs it serves, and nothing else about the operator.


# Requirements

- A slash fork is a decision of users. No consensus rule, finalizer, miner or default configuration
  triggers one.
- Every node that adopts the same slash fork set computes the same voting roster at every BFT height
  and the same bond states at every proof-of-work block.
- Votes cast under one slash fork set are never counted under another, so adoption by only some
  nodes cannot cause an accidental fork whose two sides count each other's votes.
- A slash fork activates at one agreed proof-of-work height, so that proof-of-work is not disrupted
  while nodes switch.
- The voting roster after a slash fork is a function of finalized chain state and the slash fork set
  alone. It does not depend on proof-of-work data that chains may disagree about.
- Staking actions that have landed in the proof-of-work chain are respected, except that bonds
  delegated to terminated finalizers in the slash window are burned.
- Stake that a slash fork targets cannot leave before its activation, and a delegator cannot avoid
  the burn by acting after the slash fork is known.
- A slash fork has few degrees of freedom: an activation height, a BFT height, and a set of
  finalizers.
- Burning is of whole bonds and whole lockbox balances only.
- A rule cannot name a key that no finalizer minted an address for, so that a mistyped key cannot
  burn the bonds of an unrelated finalizer.


# Non-requirements

- Detecting or proving misbehaviour. Which finalizers to terminate is a user decision, aided by
  tools that inform but do not decide.
- Automatic punishment of any vote, equivocation, stall or delay.
- Partial or tunable slashing.
- A default slash fork schedule, or any in-protocol norm for when a slash fork is legitimate.
- Recovery of burned value. Burned value never returns to a holder.
- Rewarding or penalizing individual votes.
- Agreement between nodes that adopt different slash fork sets. They split, and which side is the
  canonical chain is a decision of users.
- A message by which nodes announce a slash fork to each other.


# Specification

## Slash fork rules

### Notation

- $P ⦂ \mathbb{N}$ is the staking period and $D ⦂ \mathbb{N}$ the staking day window:
  $P = \mathsf{STAKING\_PERIOD}$ and $D = \mathsf{STAKING\_DAY\_WINDOW}$, as specified under staking
  days in Crosslink: Staking [^crosslink-staking-staking-days]. $\delta ⦂ \mathbb{N} := D + 1$ is
  the staking action delay.
- $W ⦂ \mathbb{N} := 2P - D$ is the slash window length (see [Constants](#constants)).
- $E_b$ is the chain state at the end of proof-of-work block $b$, after its staking actions and its
  rewards.
- A bond is delegated to a finalizer in a state if it is active with that finalizer as its target.
  An unbonding bond keeps its target for the record and is not delegated (see the bond states of
  Crosslink: Staking [^crosslink-staking-bond-states]).

### Rules and valid sets

A slash fork rule is a triple $r = (A, \beta, F)$.

- $A ⦂ \mathbb{N}$ is its activation height, a proof-of-work height.
- $\beta ⦂ \mathbb{N} \cup \{\infty\}$ is its BFT height, or $\infty$ for a rule that acts on the
  proof-of-work chain only.
- $F$ is its set of terminated finalizers, each given by a finalizer address.

A rule is in force on the BFT chain from BFT height $\beta$, and on the proof-of-work chain from
proof-of-work height $A$.

A slash fork set is a sequence of rules $r_i = (A_i, \beta_i, F_i)$ for $i = 1, \ldots, n$. It is
valid only if all of the following hold.

- **SF1.** For every $i$, $A_i > 0$ and $A_i$ is a multiple of $P$.
- **SF2.** For every $i$, $F_i$ is non-empty, has at most $\mathsf{MAX\_TERMINATED}$ members, and no
  two of its addresses hold the same finalizer key, whatever their signatures.
- **SF3.** $A_1 < A_2 < \cdots < A_n$.
- **SF4.** For $i < j$ with $\beta_i \ne \infty$ and $\beta_j \ne \infty$, $\beta_i \le \beta_j$.
- **SF5.** For every $i$, the addresses of $F_i$ are ordered by ascending finalizer key, the keys
  compared as byte strings, first byte first.
- **SF6.** Every address in every $F_i$ satisfies the finalizer address rules of Crosslink: Staking
  [^crosslink-staking-finalizers]: its signature verifies and its key is not a small-order point.
- **SF7.** For every BFT height $h ⦂ \mathbb{N}$, at most 255 rules have $\beta_i = h$.

The order of SF3 is the canonical order.

The rules of a set are an unordered collection: two configurations that list the same rules in
different orders are the same set, and a node puts the rules and the addresses of each rule into the
order of SF3 and SF5 before it uses them. Two rules are equal when every field is equal. A node
whose slash fork set is not valid MUST refuse to start.

A rule is encoded as follows, in the form it takes in a TFC and in the vote namespace. All integers
are little-endian.

| Field | Size (bytes) | Type | Meaning |
|---|---|---|---|
| Activation height | 8 | unsigned integer | $A$. |
| BFT height | 8 | unsigned integer | $\beta$, or $2^{64} - 1$ for $\infty$. |
| Terminated finalizer count | 4 | unsigned integer | $\lvert F \rvert$, from 1 to $\mathsf{MAX\_TERMINATED}$. |
| Terminated finalizers | 96 each | finalizer address | Each address as 32 bytes of finalizer key followed by 64 bytes of signature, in the order of SF5. |

A decoder MUST refuse a count above $\mathsf{MAX\_TERMINATED}$ before it reads the addresses. A
finalizer address in a rule is the address of Crosslink: Staking [^crosslink-staking-finalizers],
which the finalizer signed to consent to act as one, so the node verifies the signature of every
address it reads. The key in the address is the finalizer's public identity, as specified under
finalizer keys and signatures in Crosslink: Trailing Finality
[^crosslink-finality-finalizer-keys-and-signatures]. An operator writes a finalizer in a
configuration as the text form of its finalizer address.

TODO: What are the size and form of a finalizer address in a rule under post-quantum finalizer identities, and, if signatures by a cold key are randomised or stateful, should the encoding that the vote namespace and a TFC commit to hold the key alone, so that two valid addresses of one finalizer name the same rule?

Software MAY include rules already in force on the chain it follows. A configured rule and an
included rule that are equal are one rule.

### Constants

| Constant | Value |
|---|---|
| $\mathsf{SLASH\_WINDOW} ⦂ \mathbb{N}$ | $2P - D$. Crosslink test network: 17,280 blocks (five days at 25-second blocks). Mainnet: $2P - D$ for the Mainnet staking calendar. |
| $\mathsf{MAX\_TERMINATED} ⦂ \mathbb{N}$ | Crosslink test network: 4,096. Mainnet: no more than a TFC of the maximum size can carry. |

Below, $W = \mathsf{SLASH\_WINDOW}$.

## Vote namespace

For BFT height $h ⦂ \mathbb{N}$, let $I(h)$ be the subsequence of the slash fork set, in canonical
order, of the rules with $\beta_i \le h$. A rule with $\beta_i = h$ is in $I(h)$, and a
proof-of-work-only rule is in no $I(h)$. $I(h)$ is a subsequence and not a prefix, since a
proof-of-work-only rule can lie between rules that are in it.

- **VN1.** $\nu(h)$ is $0^{32}$ if $I(h)$ is empty.
- **VN2.** Otherwise $\nu(h)$ is the unkeyed BLAKE3 hash [^BLAKE3], 32 bytes, of the encodings of
  the rules of $I(h)$ in canonical order, concatenated with no separator and no count.
- **VN3.** The signed bytes of a prevote or a precommit at height $h$ are followed by $\nu(h)$ if
  $\nu(h) \ne 0^{32}$, and are signed alone otherwise.
- **VN4.** A proposal and a round entry vote at height $h$ hold $\nu(h)$ as a field of the bytes
  that are hashed and signed, as specified under messages in Crosslink: Bounded Tendermint
  [^crosslink-bounded-tendermint-messages], and they hold $0^{32}$ when $\nu(h) = 0^{32}$.
- **VN5.** A signature at height $h$ counts only if it verifies under $\nu(h)$ by VN3 or VN4,
  including the signatures of a fat pointer to a TFC at height $h$.

$\nu(h)$ depends on every rule with a BFT height at most $h$, so a vote at any later height carries
every earlier rule in its namespace. A node whose $I(h)$ differs from another's counts none of the
other's votes at $h$ or after. The namespace is computed for every height from the slash fork set
and is never stored or sent.

For example, let the set hold $r_1$ with $\beta = 10$, $r_2$ proof-of-work-only, and $r_3$ with
$\beta = 12$, in that canonical order. Then $I(9)$ is empty and $\nu(9) = 0^{32}$;
$I(10) = I(11) = (r_1)$; and $I(12) = I(13) = (r_1, r_3)$. $\nu(10)$ is the BLAKE3 hash of the
encoding of $r_1$, and $\nu(12)$ is that of the encoding of $r_1$ followed by that of $r_3$.

### Security of the vote namespace

A signature binds the namespace by its hash, so a vote under one slash fork set is a vote under
another only with a collision in BLAKE3. Within one height the three kinds of signed message cannot
be mistaken for each other whichever namespace they carry: a vote is 76 bytes, or 108 with a
namespace, and a proposal and a round entry vote are each signed as a 32-byte digest with a tag of
their own. The signed bytes under post-quantum hot keys are as specified under votes in Crosslink:
Bounded Tendermint [^crosslink-bounded-tendermint-votes].

## Slash forks in trailing finality certificates

Let $S_h$ be the rules of the slash fork set with $\beta_i = h$, in canonical order. For a TFC $B$
let $\mathrm{sfah}(B)$ be its slash fork activation height, and for the genesis TFC let
$\mathrm{sfah}$ of its parent be $0$. The encoding of the TFC's tail, a one-byte rule count, the
rules, then the slash fork activation height as 8 bytes little-endian, is specified under the
encoding of a trailing finality certificate in Crosslink: Trailing Finality
[^crosslink-finality-encoding-of-a-trailing-finality-certificate]. The rules of $S_0$ are carried by
the genesis TFC, which every node derives from its own slash fork set.

A TFC $B$ at BFT height $h$ with parent $B^-$ is valid only if all of the following hold.

- **TF1.** $B$ carries exactly the rules $S_h$, byte for byte and in canonical order.
- **TF2.** If $S_h$ is non-empty, $\mathrm{sfah}(B) = \max\{A_i : r_i \in S_h\}$ and
  $\mathrm{sfah}(B) \ge \mathrm{sfah}(B^-)$.
- **TF3.** If $S_h$ is empty, $\mathrm{sfah}(B) = \mathrm{sfah}(B^-)$.
- **TF4.** A proof-of-work block at height $p ⦂ \mathbb{N}$ names $B$ only if
  $p \ge \mathrm{sfah}(B)$.

TF4 is the proof-of-work block rule specified under the validity of proof-of-work blocks in
Crosslink: Trailing Finality [^crosslink-finality-validity-of-proof-of-work-blocks]. A block that
breaks it is invalid for good, since neither $p$ nor $\mathrm{sfah}(B)$ can change. A fat pointer to
$B$ commits to every TFC below $B$ and so to every rule carried in them, and the greatest slash fork
activation height governs.

By TF2 and TF3 the slash fork activation height never decreases along the BFT chain, and rises only
in a TFC that carries rules. A set that satisfies SF3 and SF4 gives
$\mathrm{sfah}(B) \ge \mathrm{sfah}(B^-)$ at every height, since a later rule with a BFT height has
a later activation height; a TFC that carries a rule with an activation height below its parent's
slash fork activation height is invalid all the same.

The rules of $S_h$ take effect on the BFT chain with the TFC at $h$. Between BFT height $\beta$ and
activation height $A$ the BFT layer MAY decide TFCs under the new namespace, since the voting roster
has fewer finalizers. Those TFCs do not reach the proof-of-work chain before $A$ by TF4, so
proof-of-work blocks before $A$ keep naming the last TFC decided before $\beta$. From $A$
proof-of-work blocks MAY name the new TFCs.

For example, let $r = (A = 72{,}576, \beta = 500, F = \{T\})$ be the only rule. The TFC at height
500 carries $r$ and has $\mathrm{sfah} = 72{,}576$. The TFCs at heights 501 and above carry no rule
and have $\mathrm{sfah} = 72{,}576$. A proof-of-work block at height 72,575 that names the TFC at
height 501 is invalid, and one at height 72,576 is valid. A later rule $r' = (93{,}312, 800, F')$ is
carried by the TFC at height 800, whose $\mathrm{sfah}$ is 93,312.

## Excluding terminated finalizers

For BFT height $h \ge 1$, let $s(h) ⦂ \mathbb{N}$ be the proof-of-work height of the snapshot of the
TFC at height $h - 1$. The genesis TFC is decided without votes, so no roster is computed for height
0. Define

$$X(h) = \bigcup \{ F_i : \beta_i \le h \text{ and } A_i > s(h) \}.$$

- **EX1.** The voting roster for $h$ is computed as specified under the voting roster in Crosslink:
  Staking [^crosslink-staking-voting-roster], with the finalizers whose keys are in $X(h)$ removed
  from the stakes before the finalizers are ordered and the first $\mathsf{ROSTER\_SIZE}$ taken.
- **EX2.** The quorum at $h$ is computed on the roster after EX1, as specified in Crosslink: Bounded
  Tendermint [^crosslink-bounded-tendermint].
- **EX3.** The rewards roster is not changed by $X(h)$.
- **EX4.** From the first height $h$ with $s(h) \ge A_i$, the finalizers of $F_i$ are ranked like
  any other finalizer, by the stake they hold at the snapshot.

Finalizers below the cut take the places of the removed ones. The condition $\beta_i \le h$ is
inclusive, so the finalizers that a rule terminates are already out of the roster that votes on the
TFC that carries the rule. The condition $A_i > s(h)$ ends the exclusion at the snapshot and not at
the proof-of-work tip: once the snapshot of the previous TFC reaches $A_i$, its state includes the
burn of block $A_i$, and the terminated finalizers have lost the stake of their burned bonds. A
terminated finalizer remains a finalizer: a bond created for it at or after $A_i$ is not burned, and
it re-enters the roster by EX4 if that stake ranks. A proof-of-work-only rule never excludes. Two
nodes with the same slash fork set and the same decided TFCs compute the same $X(h)$, since $s(h)$
is finalized data.

For example, let $\mathsf{ROSTER\_SIZE} = 3$ and the stakes at the snapshot be $F_1$ 50, $F_2$ 30,
$F_3$ 20 and $F_4$ 10. With no rule the roster is $(F_1, F_2, F_3)$ with total 100, and a quorum
needs more than two thirds, so $F_1 + F_2$ (80) and $F_1 + F_3$ (70) are quorums and $F_2 + F_3$
(50) is not. A rule terminates $F_1$ with $\beta = h$. At height $h$ the roster is $(F_2, F_3, F_4)$
with total 60, and a quorum needs more than 40: $F_2 + F_3$ (50) is one, and $F_2 + F_4$ (40) is
not, since $3 \cdot 40 = 120$ does not exceed $2 \cdot 60$. Once the snapshot reaches $A$ and the
burn has removed the bonds of $F_1$, the roster stays $(F_2, F_3, F_4)$ unless $F_1$ holds new
stake.

A bond created for a terminated finalizer before its rule's activation height is burned at that
height, and one created at or after it is not. A voting roster that is empty after EX1, or whose
stake is zero, has no quorum, and no TFC is decided at that height (see the fat pointer of
Crosslink: Trailing Finality [^crosslink-finality-fat-pointer]). The roster of height $h$ is fixed
by the snapshot of the TFC at $h - 1$, so that height cannot be decided later by staking to another
finalizer.

A terminated finalizer's lockbox is burned with its bonds (BB4), so that a lockbox balance, which
counts in the finalizer's stake (see the finalizer lockboxes of Crosslink: Staking
[^crosslink-staking-finalizer-lockboxes]), neither keeps it on the voting roster once the exclusion
ends nor lets it take the value out by a conversion.

## Burning bonds

Let $r = (A, \beta, F)$ be a rule in the slash fork set. The slash window is the heights
$[A - W, A)$, and its interior is the heights $b$ with $A - W < b < A$ and $b \ge 1$.

- **BB1.** After the staking actions and rewards of block $A - 1$ and before the staking actions of
  block $A$, the node computes the burn set $S(r)$ by the steps below, from $E_{A-1}$ and the
  staking actions of the blocks of the interior. A rule burns at its activation height whether or
  not it has a BFT height.
- **BB2.** Every bond in $S(r)$ becomes burned, with the value it has in $E_{A-1}$, and a bond
  already burned stays burned.
- **BB3.** The staking actions and rewards of block $A$ see the bonds of $S(r)$ as burned.
- **BB4.** At the same point, the lockbox balance of every finalizer in $F$ is burned: it becomes
  zero.
- **BB5.** In block $A$ and every later block, a conversion of the lockbox balance of a finalizer in
  $F$ is invalid.
- **BB6.** A burn moves no value between pools: the value of a burned bond or lockbox balance stays
  counted in the pool that held it, and nothing pays it out (see the accounting of Crosslink:
  Staking [^crosslink-staking-accounting]).

Steps to compute $S(r)$:

1. Let $S = \emptyset$.
2. For every bond in $E_{A-1}$ that is active with its target in $F$: add it to $S$.
3. For every bond in $E_{A-1}$ that is unbonding with its target in $F$, with its unbond in a block
   at height $u$: if $A - W < u < A$, add it to $S$.
4. For every retarget in a block of the interior whose finalizer to move from is in $F$, add the
   retargeted bond, whatever its state.
5. Return $S$.

A bond that is withdrawn in $E_{A-1}$ is not added by steps 2 and 3, and no bond of $S(r)$ is
withdrawn ([W1](#rationale-for-the-slash-window)). A bond that is already burned stays burned. Rules
are processed in canonical order, each at its own activation height, and a bond burned by one is
skipped by the next.

$S(r)$ is the set of bonds that were delegated to a finalizer in $F$ at the end of some block of
$[A - W, A)$, together with the bonds that a retarget in a block of the interior moved from a
finalizer in $F$. The second set reaches bonds that no block end shows on a finalizer in $F$: a bond
created on $T \in F$ and retargeted away in one block, or retargeted onto $T$ and away from it in
one block, is added by step 4.

A burned bond earns nothing, and no staking action acts on it. Its whole value is burned. The stake
of every finalizer at a snapshot of height $A$ or more excludes it.

A node MAY cache the delegations of the interior, as long as $S(r)$ is the same. A retarget names
the finalizer it leaves, so the delegations of the interior are recoverable from the blocks and
$E_{A-1}$ with no other record.

### Reorganizations

$S(r)$ is a function of the chain that ends at block $A - 1$. A node computes it from the chain it
evaluates, and a reorganization that changes any block from $A - W + 1$ to $A - 1$, or any block
before them, gives the new chain its own $S(r)$ and its own burned states; no burn of the old chain
persists. A reorganization above $A$ does not change $S(r)$.

TODO: What becomes of finalizer commission credited after block $A$ to the lockbox of a finalizer in $F$, which BB5 leaves unconvertible, which counts in its stake and which EX3 leaves earning from the bond pool?

### Worked example

On the Crosslink test network, $P = 10{,}368$, $D = 3{,}456$, $\delta = 3{,}457$ and $W = 17{,}280$.
Let $T$ be terminated and $A = 7P = 72{,}576$. The window is $[55{,}296, 72{,}576)$ and its interior
is 55,297 to 72,575. Staking day 5 is 51,840 to 55,295, day 6 is 62,208 to 65,663, and day 7 begins
at $A$.

| Bond | History | Burned | Why |
|---|---|---|---|
| B1 | Active on $T$ since before the window. | Yes | Active on $T$ in $E_{A-1}$. |
| B2 | On $T$, unbonded at 62,300. | Yes | Unbond in the interior. Its earliest withdrawal is at $62{,}300 + 3{,}457 = 65{,}757$, outside a staking day, so the next chance is block 72,576, after the burn. |
| B3 | On $T$, retargeted to $U$ at 60,000. | Yes | A retarget from $T$ in the interior. |
| B4 | On $T$, retargeted to $U$ at 55,296. | No | Block 55,296 is $A - W$, not in the interior, and the bond is on $U$ at its end. |
| B5 | On $U$, retargeted to $T$ at 70,000. | Yes | Active on $T$ in $E_{A-1}$. |
| B6 | On $T$, unbonded at 55,295. | No | Unbonding at the end of 55,296, so not delegated to $T$ in the window. It withdraws from 62,208, before $A$. |
| B7 | On $U$ throughout. | No | Never on $T$. |
| B8 | Created on $T$ in block 72,576. | No | Created after the burn. |

### Staking actions near the window

- A retarget is valid in any block and does not reset the staking action delay. A delegator who
  retargets away from $T$ before the window opens is not burned. A retarget away inside the window
  is burned (B3), and so is a retarget onto $T$ (B5).
- A staking action in block $A$ or later that names a burned bond is invalid, and so is a block that
  contains one.
- A withdrawal needs a BFT-final block after its unbond (see withdrawal finality in Crosslink:
  Staking [^crosslink-staking-withdrawal-finality]). A stall in finality holds back every exit begun
  after finality last advanced, so it does not let a bond leave early.
- A bond that two rules would burn is burned by the one with the lower activation height.

## Adopting a slash fork

An operator adopts a slash fork by adding a rule to the node's configuration. No rule is in force by
default, and every slash fork is a hard fork.

- **AD1.** A node MUST be configured with every rule in force on the chain it follows, including
  rules that took effect in the past, because votes are signed under a namespace that covers all of
  them.
- **AD2.** A rule with a BFT height MUST name a BFT height above the highest BFT height already
  decided on the chain it forks from. A TFC decided below it was signed under a namespace that does
  not include the rule.
- **AD3.** A rule's activation height SHOULD exceed the height of the newest proof-of-work block
  that the chain it forks from has finalized, and SHOULD lie far enough ahead that users, miners and
  finalizers can adopt it first.
- **AD4.** A node reads its slash fork set at start. A node that adopts a rule whose activation
  height its chain has already passed MUST recompute the bond states from block $A - 1$ before it
  follows the chain.
- **AD5.** A rule SHOULD NOT terminate every finalizer of the voting roster of its BFT height, since
  no TFC can be decided at a height whose voting roster is empty.
- **AD6.** A node SHOULD NOT take the votes and TFCs of a peer that fail under its own slash fork
  set as evidence of equivocation or other misbehaviour by that peer's finalizer, since they may be
  valid under another set.

### Divergence and reconvergence

Let a node $N_0$ have a slash fork set $\mathcal{S}_0$, and a node $N_1$ have
$\mathcal{S}_1 = \mathcal{S}_0 \cup \{r\}$ with $r = (A, \beta, F)$.

1. Below BFT height $\beta$ the namespaces and voting rosters agree, and both nodes accept the same
   TFCs.
2. At $\beta$, $N_1$ proposes and votes for a TFC that carries $r$, under a namespace $N_0$ does not
   compute. $N_0$ finds that TFC invalid by TF1 and cannot verify its votes. Two BFT chains form
   from $\beta$, each decided by the finalizers that follow it.
3. Below $A$ the two nodes share the proof-of-work chain, except that a block that names a TFC of
   the other chain is not valid for a node that cannot verify its signatures.
4. From $A$ the bond states differ, since $N_1$ has burned the bonds of $S(r)$. A block whose
   validity depends on those states, such as one with a staking action on a burned bond, is valid
   for one node only, and the proof-of-work chain splits when a miner builds on a block that the
   other side rejects.

$N_0$ reconverges with $N_1$ when its operator adopts $r$. This loses nothing if $N_0$ decided no
TFC at a height of $\beta$ or above, which is what the stall that a slash fork answers gives. If it
did, those TFCs are invalid under $\mathcal{S}_1$ and the node discards the BFT chain from $\beta$;
AD2 is there to prevent this.

In a flaky stall, where BFT stalls, resumes and stalls again, TFCs can be decided between the choice
of $\beta$ and the adoption of the rule. Those TFCs at $\beta$ or above are invalid under the rule,
so the operators choose a rule with a higher BFT height and adopt that one; the protocol does not
choose for them.

On the proof-of-work side the node's blocks from $A$ are judged again under the burned states, and
one that is invalid is dropped with its descendants. A node never moves its local finality back, so
a node that has treated a block at or above $A$ as final under $\mathcal{S}_0$, and finds it invalid
under $\mathcal{S}_1$, cannot follow the new chain; AD3 is there to prevent this.

Two sets that differ in several rules diverge at the least $\beta$ and the least $A$ among the rules
in which they differ, and agree below those. A set that differs only in a proof-of-work-only rule
changes no namespace and diverges at that rule's $A$ in bond states, and in voting rosters from the
first BFT height whose snapshot reaches $A$.

The protocol does not decide which chain is canonical. A slash fork that most users, miners and
finalizers adopt behaves like a network upgrade, and one that few adopt leaves two chains with no
clear successor.

## Applicability

All of these rules apply to Mainnet and to the Crosslink test network, with the value of each
constant that the Constants table gives for that network.


# Rationale

## Rationale for the validity checks of a slash fork set

SF1 makes block $A_i$ the first block of a staking day, and for $A_i = P$ the slash window then
reaches back to the first block. SF3 allows no two rules at one activation height, whatever their
other parts. SF4 skips proof-of-work-only rules, so one of them between two rules with BFT heights
does not hide a decrease between those two, and it allows several rules to share one BFT height. SF6
makes a rule name only keys for which a finalizer minted an address, so a mistyped key is refused
when the rule is read. SF7 is the limit of the one-byte rule count of a TFC.

## Rationale for social slashing

The protocol cannot agree on vote sets: two proof-of-work chains can both be valid and cite
different TFCs, and the votes of a finalizer are not all visible on chain. "Well behaved" is not a
precise property, and a stall cannot be proven permanent. Any automatic rule would punish some
honest finalizer for a network partition or a bug in its software, and would have to be trusted
never to misfire against a majority. A fork that users choose leaves the judgement to the people who
bear the loss, and keeps the rest of the protocol free of a rule it cannot state exactly. Crosslink
2 [^tfl-book] accepts slashing fees as a risk to delegators and requires that finalizers have no
discretionary control over delegated funds; a burn pays no one, so nobody gains by causing one.

## Rationale for the five-component model

The system has five components, each responsible for preventing certain attacks or for holding
others accountable. Wallets protect a user's funds and privacy. Miners include transactions and
advance the chain, which gives liveness and censorship resistance. Finalizers prevent rollbacks, and
a third of the stake is enough to stall them. Stakers hold finalizers accountable by retargeting
bonds away from ill-behaved ones. Users, collectively, hold stakers accountable: if stakers fail in
that duty, users can disempower and punish them with an emergency user-led hard fork, as the Steem
community did.

A slash fork is that power used in a structured way, with a tested implementation and few inputs,
and not as an ad hoc code change made under time pressure. The model also shows a limit. Stakers
need censorship resistance to create, retarget, unbond and withdraw, so a majority of hash power
that censors staking actions can stop stakers from doing their part, and a slash fork then needs the
miners' agreement on which chain to extend.

## Rationale for configuring a slash fork

Two aims pull apart: users should have real control, so that the decision is not centralised; and it
should be easy for everyone to make the same decision, because divergent decisions make several hard
forks. A free-form change to the software offers too large a space to reach agreement on, exposes
edge cases that corrupt state or let an action on the proof-of-work side make the BFT decisions
meaningless, and excludes people who do not write code. A rule with an activation height, a BFT
height and a list of finalizers has few enough choices that users can converge on it.

## Rationale for signed addresses

A bare key can be mistyped into the key of a finalizer that did nothing wrong, and the burn would
then fall on its delegators. An address carries the finalizer's own signature, so a rule can name
only a key that a finalizer minted an address for; this is the same capability that stops a bond
from being delegated to a mistyped key. The signatures ride in the rule that the TFC and the
namespace commit to, so every node checks the same addresses.

## Rationale for burning whole bonds

A partial or tunable slash adds a parameter every user must agree on, and a fraction is a point on
which users will disagree. A whole bond is burned or it is not; the choice is reduced to which
finalizers to terminate, and to when.

## Rationale for burning the lockbox

A finalizer earns commission into its lockbox. If the lockbox survived, a terminated finalizer could
convert it into a fresh bond after $A$, outside the burn set, and keep both its stake and the means
to return to the roster, so only its delegators would be punished. BB4 and BB5 make the burn fall on
the finalizer's own earnings as well.

## Rationale for the slash window

If only bonds delegated to a terminated finalizer at block $A$ were burned, a delegator who saw
misbehaviour coming could unbond, wait out the staking action delay, withdraw and retarget before
$A$ and lose nothing, and the burn would fall on those who did not watch. Burning every bond
delegated at the end of any block in the window removes that exit. W1 shows that $W$ is the shortest
window that leaves no bond able to withdraw before $A$. A longer window would burn bonds that left
in time, for reasons that may have no bearing on the failure. Bonds that retargeted away inside the
window are burned, so stake cannot hop to a safe finalizer at the last moment, and a retarget before
the window is a delegator's own act of accountability that costs nothing.

Let $\delta = D + 1$, so $\delta > D$ as the staking calendar requires.

- **W1.** A bond active at the end of a block $x \ge A - W$ is withdrawn at a block $w \ge A$.

Proof for $D < P$. Since $A$ is a multiple of $P$, $A - W = A - 2P + D$ is the first block after a
staking day, the next staking day begins at $A - P$ and the one after at $A$. The bond unbonds at
some $u > x$ in a staking day, so $u \ge A - P$. It withdraws at $w \ge u + \delta > u + D$, in a
staking day. If $u \le A - P + D - 1$ then $w > A - P + D - 1$ is past the staking day that began at
$A - P$, so $w \ge A$; if $u \ge A$ then $w > A$. For $D = P$,
$w \ge x + 1 + \delta \ge A - P + 2 + P > A$.

So no bond of $S(r)$ is withdrawn when the burn runs, and BB3 sees them all. The window is no longer
than needed. For $D < P$, a bond active at the end of block $A - W - 1$ can unbond in that block,
the last of a staking day, and withdraw at the first staking-day block at or after
$A - W - 1 + \delta$, which is below $A$.

## Rationale for the threat as the incentive

A burn is the fallback. The intended dynamic is that misbehaviour is obvious early, honest
delegators retarget before the window opens, and the finalizer loses its stake to the threat and not
to the fork. A finalizer whose delegators leave has little left to vote with, and a delegator who
stays on a failed finalizer accepts the risk. The deterrent rests on delegators expecting that users
will adopt a fork, so it needs the norm to be known in advance and adoption to be cheap. This is why
a rule has few inputs and why a window of about five days at 25-second blocks gives delegators time
to read a proposal and act.

## Rationale for respecting landed staking actions

Most staking actions that landed on chain are unrelated to any terminated finalizer. Reclaiming them
would be unjust and would need extra machinery, and in a long stall, ignoring them would look like a
very large reorganization.

## Rationale for a voting roster that is a function of finalized state

Bounded Tendermint assumes every finalizer has the same voting roster. Chains may validly disagree
about recent proof-of-work, so the roster after a slash cannot depend on staking actions up to the
activation tip, nor on the highest TFC the proof-of-work chain points at, which chains may disagree
on. The roster is a function of the snapshot of the previous TFC and the slash fork set, which both
sides compute, and the exclusion ends at the snapshot for the same reason.

## Rationale for the vote namespace

Without a namespace, a finalizer on the old set and one on the new set would count each other's
votes, and a node could be led across the fork by a combination of the two. With one, a node on a
different slash fork set sees only votes it cannot verify, and the two sides split cleanly. The
namespace covers every rule in force at a height, and not only the one that took effect, so that a
node that has missed a past rule cannot take part in a later one.

## Rationale for the slash fork activation height

Proof-of-work must not be disturbed while nodes switch. After a stall, proof-of-work blocks keep
naming the last old TFC. Once enough finalizers adopt the fork, the reduced set produces new TFCs,
and these must not enter proof-of-work before the activation height, or part of the network would
follow a chain the rest does not yet accept. The slash fork activation height holds the TFCs back
until $A$. It does not decrease, and rises only in a TFC that carries rules, so one proposer cannot
raise it without a rule that every honest node has also adopted; a proposer that could raise it
freely could make every later TFC unusable by proof-of-work.

## Rationale for activation heights at multiples of the staking period

W1 depends on block $A - W$ falling just after a staking day. Any other height would need a
different window for each rule.

## Rationale for the scenarios

In an outright stall, BFT stops with identifiable offline participants and available information
stays consistent; this is the clean case. In a flaky stall, BFT stalls, resumes and stalls again, a
gradient and not a category, and TFCs may be decided between the creation of a slash fork rule and
its adoption; AD2 and the divergence rules above cover it. In a spring clean, no stall occurs, but
the stake-weighted share of finalizers that actually vote drifts toward two thirds because some are
permanently gone; a slash fork then acts as a deadline by which stakers move, more than as a
punishment.

## Rationale for the legitimate uses of a slash fork

A proposed norm limits emergency user-led hard forks to failures of layer-1 security properties:
finality, liveness and censorship resistance. A large share of stake or hash power is not itself a
failure, and a slash fork does not exist to resolve disputes or to disadvantage participants for
being large. The norm is a social agreement and the protocol does not enforce it.

## Rationale for not slashing automatically

An automatic rule, such as burning a double-signing finalizer on proof, would work for equivocation
but not for stalls or censorship, which are the failures that matter for liveness.


# Deployment

This ZIP is deployed with the network upgrade that activates Crosslink, which Crosslink: Trailing
Finality specifies [^crosslink-finality]. It requires that ZIP, Crosslink: Staking
[^crosslink-staking] and Crosslink: Bounded Tendermint [^crosslink-bounded-tendermint]. A network
starts with no slash fork rule in force, and the rules of this ZIP are part of Crosslink from its
activation. Software may include rules that users have already adopted, so that a node started later
follows the same chain without restating them. A TFC version that Crosslink: Trailing Finality
assigns [^crosslink-finality-encoding-of-a-trailing-finality-certificate] carries the encoding of a
rule with finalizer addresses.

TODO: Name the network upgrade and its ZIP.


# Reference implementation

TODO: Link the reference implementation.

TODO: Zebra Crosslink writes finalizer keys in rules and TFCs, 32 bytes each, and accepts bare keys in configuration beside signed addresses (GitHub issue #440).

TODO: A slash fork burns bonds only: a terminated finalizer keeps its lockbox and may convert it, where BB4 and BB5 say otherwise (GitHub issue #297).

TODO: The namespace hashes a marker of an upgrade of the quorum rule at heights after that upgrade, which is specific to the Crosslink test network.

TODO: Post-quantum finalizer identities in a rule are not implemented.


# Open issues

TODO: What restores the BFT chain when a slash fork leaves the voting roster of its BFT height empty (GitHub issue #547)?

TODO: How do nodes communicate an intended slash fork to their peers before it activates (GitHub issue #159)?

TODO: Does a spring clean fall within the norm for emergency user-led hard forks?


# References

[^BCP14]: [Information on BCP 14 — "RFC 2119: Key words for use in RFCs to Indicate Requirement Levels" and "RFC 8174: Ambiguity of Uppercase vs Lowercase in RFC 2119 Key Words"](https://www.rfc-editor.org/info/bcp14)

[^protocol]: [Zcash Protocol Specification, Version 2026.9.1 [NU7] or later](https://zips.z.cash/protocol/protocol.pdf)

[^protocol-networks]: [Zcash Protocol Specification, Version 2026.9.1 [NU7]. Section 3.12: Mainnet and Testnet](https://zips.z.cash/protocol/protocol.pdf#networks)

[^zip-0200]: [ZIP 200: Network Upgrade Mechanism](https://zips.z.cash/zip-0200)

[^BLAKE3]: [BLAKE3: one function, fast everywhere](https://github.com/BLAKE3-team/BLAKE3-specs/blob/master/blake3.pdf)

[^tfl-book]: [The Trailing Finality Layer Book: Crosslink 2](https://github.com/zodl-inc/tfl-book)

[^crosslink-finality]: [Draft ZIP: Crosslink: Trailing Finality](draft-shieldedlabs-crosslink-finality.md)

[^crosslink-finality-encoding-of-a-trailing-finality-certificate]: [Draft ZIP: Crosslink: Trailing Finality, section "Encoding of a trailing finality certificate"](draft-shieldedlabs-crosslink-finality.md#encoding-of-a-trailing-finality-certificate)

[^crosslink-finality-fat-pointer]: [Draft ZIP: Crosslink: Trailing Finality, section "Fat pointer"](draft-shieldedlabs-crosslink-finality.md#fat-pointer)

[^crosslink-finality-finalizer-keys-and-signatures]: [Draft ZIP: Crosslink: Trailing Finality, section "Finalizer keys and signatures"](draft-shieldedlabs-crosslink-finality.md#finalizer-keys-and-signatures)

[^crosslink-finality-validity-of-proof-of-work-blocks]: [Draft ZIP: Crosslink: Trailing Finality, section "Validity of proof-of-work blocks"](draft-shieldedlabs-crosslink-finality.md#validity-of-proof-of-work-blocks)

[^crosslink-bounded-tendermint]: [Draft ZIP: Crosslink: Bounded Tendermint](draft-shieldedlabs-crosslink-bounded-tendermint.md)

[^crosslink-bounded-tendermint-messages]: [Draft ZIP: Crosslink: Bounded Tendermint, section "Messages"](draft-shieldedlabs-crosslink-bounded-tendermint.md#messages)

[^crosslink-bounded-tendermint-votes]: [Draft ZIP: Crosslink: Bounded Tendermint, section "Votes"](draft-shieldedlabs-crosslink-bounded-tendermint.md#votes)

[^crosslink-staking]: [Draft ZIP: Crosslink: Staking](draft-shieldedlabs-crosslink-staking.md)

[^crosslink-staking-accounting]: [Draft ZIP: Crosslink: Staking, section "Accounting"](draft-shieldedlabs-crosslink-staking.md#accounting)

[^crosslink-staking-bond-keys]: [Draft ZIP: Crosslink: Staking, section "Bond keys"](draft-shieldedlabs-crosslink-staking.md#bond-keys)

[^crosslink-staking-bond-states]: [Draft ZIP: Crosslink: Staking, section "Bond states"](draft-shieldedlabs-crosslink-staking.md#bond-states)

[^crosslink-staking-finalizer-lockboxes]: [Draft ZIP: Crosslink: Staking, section "Finalizer lockboxes"](draft-shieldedlabs-crosslink-staking.md#finalizer-lockboxes)

[^crosslink-staking-finalizers]: [Draft ZIP: Crosslink: Staking, section "Finalizers"](draft-shieldedlabs-crosslink-staking.md#finalizers)

[^crosslink-staking-staking-days]: [Draft ZIP: Crosslink: Staking, section "Staking days"](draft-shieldedlabs-crosslink-staking.md#staking-days)

[^crosslink-staking-voting-roster]: [Draft ZIP: Crosslink: Staking, section "Voting roster"](draft-shieldedlabs-crosslink-staking.md#voting-roster)

[^crosslink-staking-withdrawal-finality]: [Draft ZIP: Crosslink: Staking, section "Withdrawal finality"](draft-shieldedlabs-crosslink-staking.md#withdrawal-finality)
