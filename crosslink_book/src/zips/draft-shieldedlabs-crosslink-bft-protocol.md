<div class="draft-bar"><strong><span class="yellow">Unofficial draft.</span> <span class="red">WORK IN PROGRESS.</span> <span class="yellow">Not a proposal.</span></strong></div>
<div class="draft-notice">
<p>This page is written and rewritten automatically, largely by AI coding agents, as Crosslink develops. It changes often and may be incomplete, out of date or wrong. It has not been submitted to the Zcash ZIP process or reviewed by the ZIP Editors, and it is not an official statement or commitment by Shielded Labs. Do not rely on it.</p>
</div>

    ZIP: Unassigned
    Title: Crosslink: BFT Protocol
    Owners: Shielded Labs
    Status: Draft
    Category: Consensus
    Created: 2026-12-12
    License: MIT


# Terminology

The key words "MUST", "MUST NOT", "SHOULD" and "MAY" in this ZIP are to be interpreted as described
in BCP 14 [^BCP14] when, and only when, they appear in all capitals.

The term "network upgrade" in this ZIP is to be interpreted as described in ZIP 200. [^zip-0200]

The character § is used when referring to sections of the Zcash Protocol Specification. [^protocol]

The term "Mainnet" in this ZIP is to be interpreted as described in § 3.12 ‘Mainnet and Testnet’.
[^protocol-networks]

The term "Crosslink test network" in this ZIP is to be interpreted as defined in Crosslink: Trailing
Finality [^crosslink-finality].

The terms "trailing finality certificate (TFC)", "BFT height", "snapshot", "confirmation depth"
($\sigma$), "fat pointer", "cold key" and "hot key" in this ZIP are to be interpreted as defined in
Crosslink: Trailing Finality [^crosslink-finality].

The terms "finalizer", "stake" and "voting roster" in this ZIP are to be interpreted as defined in
Crosslink: Staking [^crosslink-staking]. The voting power of a finalizer is its stake at the
snapshot that fixes the voting roster of the BFT height.

The term "vote namespace" in this ZIP is to be interpreted as defined in Crosslink: Slash Forks
[^crosslink-slash-forks].

Tenderlink
: The BFT protocol that this ZIP specifies. It is a variant of Tendermint [^tendermint], heavily
  inspired by it.

Round
: One attempt, at a BFT height, to decide a TFC. Rounds are numbered from 0 and are less than
  $2^{31}$.

Step
: A round has three steps: propose, prevote and precommit.

Proposer
: The finalizer whose turn it is to propose in a round.

Value
: A TFC proposed in a round. It is named by its TFC hash, the value hash. The all-zero hash is the
  hash of no value and stands for nil; no TFC has it as its hash, and a proposal that names it is
  refused.

Nil
: A vote for no value.

Lock, valid value
: A lock is a value and a round, held by a finalizer that has precommitted the value in that round.
  A valid value is a value and a round, held by a finalizer that has seen a prevote certificate for
  the value in that round.

Quorum, witness weight
: A set of finalizers is a quorum if its voting power $w$ satisfies $3w > 2S$, where $S$ is the
  total voting power of the voting roster; it has witness weight if $3w > S$. Both comparisons are
  strict, in integers.

Prevote certificate, precommit certificate
: For a round and a value, the prevotes (respectively precommits) for that value in that round by
  distinct members of the voting roster that together are a quorum.

Round-skip certificate
: For a round, the precommits of that round, for any values or nil, by distinct roster members that
  together are a quorum.

Round-jump certificate
: For a round, signed votes of any kind, each of round at least that round, by distinct roster
  members that together have witness weight.

Round entry vote
: A message in which a finalizer says it has entered a round.

Voting rule
: The condition under which an honest finalizer votes for a value that is valid; see [Validity and
  the voting rule](#validity-and-the-voting-rule).

Equivocation
: Signing two conflicting messages; see [Equivocation](#equivocation).


# Abstract

Crosslink finalizers must agree on one trailing finality certificate (TFC) for each BFT height, in a
way that any node can check from signatures alone. This ZIP specifies how they do it: Tenderlink,
a variant of Tendermint with votes weighted by stake, run by the finalizers of the voting roster of
the height.
It specifies the state a finalizer keeps; the rules of the propose, prevote and precommit steps;
locking, round changes and round synchronisation; proposer selection; the signed bytes and wire
encodings of proposals and votes; decisions and the fat pointer built from them; equivocation; the
durable records a finalizer writes before it signs; and how finalizers find each other. It also
specifies how Crosslink's notion of a valid TFC, which can depend on proof-of-work blocks a
finalizer has not yet seen, and its voting rule, which depends on what the finalizer has seen, fit
Tendermint's assumptions without changing its safety argument. Proposals, votes and their signers
are public, and a finalizer's network address can reveal its physical location; nothing here touches
shielded transactions.


# Motivation

Crosslink needs the finalizers to agree on one TFC per BFT height, with a decision that any node can
check from signatures alone, without having taken part. Tendermint gives that. It is a leader-based
protocol whose safety needs no timing assumption, whose liveness needs only partial synchrony, and
whose decision is a single quorum of signed precommits, which fits in the fat pointer of a
proof-of-work block.

The finalizers are a small, known set, chosen by stake, and changing only at BFT height boundaries.
That is the setting classical BFT protocols are built for, and Tendermint has a short, widely
studied specification. Weighting each finalizer's vote by its stake ties the cost of attacking
finality to the stake that must be put at risk.

Ordering transactions is left to proof of work. The BFT protocol decides only which snapshots of the
proof-of-work chain are final, so each value is a handful of proof-of-work block headers.

Tendermint was written for a validity predicate that every correct process evaluates the same way at
every time. Crosslink's validity depends on proof-of-work blocks a finalizer may not hold yet, and
its honest voting rule depends on what the finalizer has seen. This ZIP says how both fit the
protocol without changing its safety argument.


# Privacy Implications

Proposals, votes and their signers are public. Which finalizers voted for what, in which round, is
visible to any node that sees the messages, and a finalizer's network address is learned by the
peers it connects to. A finalizer that wants its address hidden from the public network can connect
to the network through a relay it controls; see [Finalizer discovery and
connections](#finalizer-discovery-and-connections). A finalizer's address can reveal its physical
location, and the protocol does not hide it.

Nothing in the protocol touches shielded transactions.


# Requirements

- Safety: no two different TFCs are decided at one BFT height while finalizers holding strictly less
  than one third of the voting power are faulty.
- Liveness: each BFT height is eventually decided once the network is synchronous for long enough,
  while finalizers holding more than two thirds of the voting power are honest and online, and the
  proof-of-work chain they follow stays stable to depth $\sigma$.
- A decision is checkable by any node from a precommit certificate, with no other input than the
  voting roster of that height and its vote namespace.
- A finalizer that restarts never signs two conflicting messages.
- A finalizer's voting power is its stake.
- No vote or proposal depends on a clock agreed between finalizers. Local timers only delay.
- A finalizer that has missed messages can learn from later messages which round the others are in.


# Non-requirements

- Deciding the order of transactions. Proof of work does that.
- Progress while a third or more of the voting power is offline.
- Safety while a third or more of the voting power is faulty. Crosslink's other layers bound the
  harm of that case; see Crosslink: Slash Forks [^crosslink-slash-forks].
- Hiding finalizers' identities or addresses.
- Fairness of proposer selection beyond what the rule below gives.
- Punishing equivocation by a rule of the protocol.


# Specification

## Overview

The finalizers of the voting roster for a BFT height run Tenderlink to decide one TFC for that
height. Each BFT height is decided on its own: after the previous height is decided, a finalizer
starts its first round as soon as its best chain holds a snapshot the height could decide. The genesis TFC, at BFT height 0, is decided without votes; the first height with votes is 1.
A height whose voting roster is empty has no quorum and is never decided.

The rules are those of Algorithm 1 of [^tendermint], with these differences, each given below:

- thresholds are in voting power (quorum; and for round synchronisation, witness weight);
- a value is valid, and a finalizer votes for it, as under [Validity and the voting
  rule](#validity-and-the-voting-rule);
- a finalizer counts prevotes and precommits of its current round only, so the votes it holds are
  bounded;
- a proposal that re-proposes a value from an earlier round carries the prevote certificate that
  justifies it;
- finalizers announce each round they enter with a round entry vote;
- the proposers of a height are drawn in proportion to stake, in one order that repeats;
- the signed bytes of messages are as set out below; and
- a finalizer writes its intent to durable storage before signing.

## Notation and state

The voting roster of BFT height $h$ is an ordered list of $n \ge 1$ finalizers $F_0, \dots, F_{n-1}$
in the order of the voting roster [^crosslink-staking-voting-roster] (by stake, largest first, ties
to the larger key), each with a hot key $K_i$ and a positive integer voting power
$p_i ⦂ \mathbb{N}$. $n ⦂ \mathbb{N}$ and $S ⦂ \mathbb{N} := \sum_i p_i$, and $3S < 2^{64}$. A node
not on the roster signs nothing. $\mathsf{quorum}(X)$ holds when $3 \sum_{i \in X} p_i > 2S$, and
$\mathsf{witness}(X)$ when $3 \sum_{i \in X} p_i > S$.

A finalizer holds, for the BFT height it works on:

| Variable | Meaning |
|---|---|
| $h ⦂ \mathbb{N}$ | the BFT height |
| $r ⦂ \mathbb{N}$ | the current round, $0 \le r < 2^{31}$ |
| $\mathit{step} \in \{\mathsf{propose}, \mathsf{prevote}, \mathsf{precommit}\}$ | the current step |
| $\mathit{lockedValue}$, $\mathit{lockedRound}$ | the lock; $\mathit{lockedRound} = -1$ if none |
| $\mathit{validValue}$, $\mathit{validRound}$, $\mathit{validCert}$ | the valid value, its round and its prevote certificate; $\mathit{validRound} = -1$ if none |
| $\mathit{proposal}$ | the accepted proposal of round $r$, if any |
| $\mathit{PV}[i]$, $\mathit{PC}[i]$ | the prevote and the precommit of round $r$ counted for $F_i$, if any |
| $\mathit{own}$ | the finalizer's own round entry vote, prevote and precommit of round $r$ |
| timers | the propose, prevote and precommit timers of round $r$ |

Two predicates are used. $\mathsf{valid}(v)$ and $\mathsf{votes}(v)$ are the answers to the two
questions of [Validity and the voting rule](#validity-and-the-voting-rule).
$\mathsf{pw}(\mathit{kind}, \mathit{id})$ is the set of members with a counted vote of that kind for
$\mathit{id}$ in round $r$ ($\mathit{id}$ may be nil; "any" stands for every $\mathit{id}$). The
finalizer also holds the decided TFC of every earlier height. A finalizer ignores messages of other
heights. It counts prevotes and precommits only in the current round, and holds a proposal only of
the current round; votes of other rounds serve rule 11 only. A vote or proposal whose round is
$2^{31}$ or more is invalid.

## Proposer selection

Each height draws one order $\pi_0, \dots, \pi_{n-1}$ of the whole roster by voting power, without
replacement, and repeats it every $n$ rounds: the proposer of round $r$ at height $h$ is $F_j$ with
$$j = \pi_{r \bmod n}.$$

Draw $k$, for $0 \le k < n$, is as follows.

1. $x_k ⦂ \mathbb{N}$ is the first 16 bytes, as a little-endian integer, of the BLAKE3 hash of, in
   order: the 22 ASCII bytes `tenderlink/proposer/v1`; the 32-byte vote namespace of $h$; $h$ in 8
   bytes; and $k$ in 8 bytes, both little-endian.
2. $R_k$ is the set of seats not drawn yet, $S_k := \sum_{i \in R_k} p_i$ the voting power left, and
   $$t_k := \lfloor x_k \cdot S_k / 2^{128} \rfloor.$$
   The product is computed in full; it needs 192 bits.
3. The seats of $R_k$ are taken in ascending order of finalizer identity, compared as byte strings.
   $\pi_k$ is the first seat at which the sum of the voting powers so far exceeds $t_k$.

Each finalizer therefore proposes once in every $n$ consecutive rounds, and proposes round 0 of a
height with a chance of its share of the voting power, within $2^{-128}$. For $n = 4$, if the draws
of a height give $\pi = (2, 3, 0, 1)$, its rounds 0 to 3 are proposed by $F_2, F_3, F_0, F_1$, and so
are its rounds 4 to 7.

## Messages

All integers are little-endian. Every round is below $2^{31}$.

### Votes

A prevote or precommit names $h$, a round and a value hash or nil. A vote for a value whose hash is
all zero is invalid. Its vote digest is the 32-byte output of BLAKE3 in key derivation mode, with
the context string `crosslink_zkp_epoch 2026-12-18 identity v1`, over these 76 bytes:

| Field | Size (bytes) | Type | Meaning |
|---|---|---|---|
| Vote namespace | 32 | bytes | The namespace of $h$. |
| Value hash | 32 | bytes | The value voted for, or 32 zero bytes for nil. |
| BFT height | 8 | unsigned integer | $h$. |
| Round and kind | 4 | unsigned integer | Bits 0 to 30: the round. Bit 31: 1 for a precommit, 0 for a prevote. |

The signature is a hot signature by the signer's hot key (finalizer keys and signatures
[^crosslink-finality-finalizer-keys-and-signatures]), with no context string, over the 32-byte
BLAKE3 hash of the signer's 32-byte finalizer identity, keyed with the vote digest. Two finalizers
may hold the same hot key, and each signature is still the vote of the one finalizer it names.
Prevotes and precommits differ only in the kind bit, so a precommit certificate counts only votes
with that bit set.

### Proposals

A proposal carries $h$, the round, the value (a canonical TFC of height $h$, whose TFC hash is the
value hash, followed by its parent signatures, together at most
$\mathsf{MAX\_PROPOSAL\_SIZE} ⦂ \mathbb{N}$ bytes), the valid
round $v < $ round or none, the proposer's roster position and a signature by the proposer's hot
key. A proposal with a valid round is accompanied by the prevote certificate for the value in that
round. The signature is a hot signature, under the context string `Crosslink/BFT/proposal/v1`, over
the 32-byte BLAKE3 hash of these fields in order:

| Field | Size (bytes) | Type | Meaning |
|---|---|---|---|
| Proposal tag | 16 | bytes | Separates proposals from other messages. |
| Round commitment | 32 | bytes | The hash defined below. |
| Vote namespace | 32 | bytes | The namespace of $h$. |
| BFT height | 8 | unsigned integer | $h$. |
| Round | 8 | unsigned integer | The round. |
| Has valid round | 1 | unsigned integer | 1 if the valid round is not none, else 0. |
| Valid round | 8 | unsigned integer | The valid round, or 0 if none. |
| Value hash prefix | 28 | bytes | The first 28 bytes of the value hash. |
| Value hash | 32 | bytes | The value hash. |
| Proposer position | 4 | unsigned integer | The proposer's roster position. |

The namespace is bound inside the hashed bytes, so no namespace is appended to the signature.

The round commitment is the BLAKE3 hash of, in order: a tag; the vote namespace; for each roster
member in roster order, its identity (32 bytes), its hot key with its scheme tag, its key version
(8 bytes) and its voting power (8 bytes);
$\mathsf{MAX\_PROPOSAL\_SIZE}$, the retransmission period, then the propose, prevote and precommit
timeouts and the propose, prevote and precommit increments (each 8 bytes, the periods in
milliseconds). Because the commitment is signed into proposals and round entry votes, every
finalizer of a height uses the same values for all of these. They are fixed per network, as under
[Values per network](#values-per-network); a finalizer with other values has its proposals and entry
votes rejected. All finalizers of a height MUST share the voting roster, the vote namespace and the
round commitment, since a signature made under any other does not count.

A proposal is accepted if its height is $h$, its round is the current round, its proposer position
is that of the proposer of its round, its signature verifies, the value is canonical (it decodes as
a TFC of height $h$ and the parent signatures that the TFC has the digest of, and encodes back to
the same bytes), within the size limit and has the value hash, and its valid round is below its round. A finalizer holds at most one accepted proposal for a
round: the first. A different proposal of that round replaces it only when the finalizer counts a
quorum of prevotes, or a quorum of precommits, for the new proposal's value and counts neither for
the old one's.

TODO: The values of the proposal tag, the round commitment tag and the round entry tag.

TODO: The proposal's signed bytes under the post-quantum hot keys.

### Round entry votes

A finalizer that starts a round, round 0 included, signs a round entry vote. It is a hot signature,
under the context string `Crosslink/BFT/enter/v1`, with no namespace appended, over these 133 bytes:

| Field | Size (bytes) | Type | Meaning |
|---|---|---|---|
| Round entry tag | 16 | bytes | Separates round entry votes. |
| Round commitment | 32 | bytes | As for proposals. |
| Vote namespace | 32 | bytes | The namespace of $h$. |
| BFT height | 8 | unsigned integer | $h$. |
| Round | 8 | unsigned integer | The round. |
| Kind | 1 | unsigned integer | 0. |
| Signer position | 4 | unsigned integer | The signer's roster position. |
| Value digest | 32 | bytes | The BLAKE3 hash of one zero byte. |

A round entry vote counts only in rule 11. A finalizer SHOULD send, with its entry vote for a round
reached by rule 10 or 11, the certificate that justified it, so a node that holds nothing else
learns which round to join.

TODO: The round entry vote under the post-quantum hot keys.

### Wire encoding

These records carry the messages above between finalizers, on the live channel of the network
protocol (the BFT messages of Crosslink: Network Protocol [^crosslink-networking-bft-messages]).
Each starts with a tag byte with its highest bit set, then a version byte, 2. Integers are
little-endian. An optional field is a presence byte, 0 or 1, then the value, all zero bytes when
absent. A receiver refuses a record with a presence byte other than 0 or 1, a nonzero absent value,
an unknown tag, a count over its bound, or trailing bytes, and acts on no part of it.

A *vote record* carries a round entry vote, prevote or precommit, with its signatures:

| Field | Size (bytes) | Type | Meaning |
|---|---|---|---|
| BFT height | 8 | unsigned integer | $h$. |
| Round | 8 | unsigned integer | The round. |
| Kind | 1 | unsigned integer | 0 round entry, 1 prevote, 2 precommit. |
| Value hash | 33 | optional hash | The value; absent for nil and for a round entry vote. |
| Signer position | 4 | unsigned integer | The signer's roster position. |
| Signature | $1 + n$ | tagged signature | As above for the kind: a scheme tag, then the $n$-byte signature of that scheme. |
| Co-signature | 1, or 9 and $1 + n$ | optional key version and tagged signature | The version of a newer hot key of the signer and that key's signature over the same bytes, under the signature's context string followed by `/cosign`. |

A *header record* carries a proposal without its value: BFT height (8), round (8), valid round
(optional, 9), value hash (32), proposer position (4), then its signature and co-signature as in a
vote record.

A *certificate descriptor* (42 bytes) says what a group of vote records proves: a kind byte (1), a
round (8), a value hash (32) and a vote kind byte (1). Kind 0 is a prevote certificate for the value
in the round, 1 a precommit certificate for it (a decision), 2 a round-skip certificate for the
round, 3 a round-jump certificate for the round, and 4 a plain set of the votes of the vote kind
byte in the round, which proves nothing alone. Fields a kind does not use are zero.

A *frame* (tag 0xB2) carries BFT messages:

| Field | Size (bytes) | Type | Meaning |
|---|---|---|---|
| Tag, version | 2 | bytes | 0xB2, 2. |
| Request | 9 | optional integer | The sequence of the status that asked for this frame, if any. |
| Message | 1 | unsigned integer | 0 ordinary, 1 decision. |
| Vote | 1, or 1 and a vote record | optional vote record | The vote the frame is about. |
| Proposal | 1, or 1, a header record, 8 and the value | optional header record, length (8), value bytes | A proposal with its whole value. |
| Group count | 8 | unsigned integer | At most $n + 1$. |
| Groups | each 50 and its vote records | descriptor, vote count (8), vote records | Distinct signers, each vote matching the descriptor; at most $n + 1$ votes in the frame, the vote included. |

A decision frame holds a proposal and one precommit certificate for its value in its round. A node
SHOULD send a vote with the evidence that justifies it: a precommit for a value, with the proposal
and the prevote certificate of its round; a prevote, or a precommit for nil, with the prevotes of
the round it holds; an entry vote, with the certificate that justified entering. A node MAY obtain
the bytes of a value by other means that deliver the same bytes; this ZIP does not specify them.

A finalizer SHOULD also send its peers a *status* (tag 0xB1, 176 bytes): a sequence number (8,
increasing; a receiver drops one no newer than the newest it took), a request (optional, 9), the
round commitment (32), height (8), round (8), step (1: 0 not started, 1 propose, 2 prevote, 3
precommit, 4 decided), the value hash of its accepted proposal (optional, 33), its valid round and
that value hash (optional, 41), whether it counts a quorum of prevotes of any value (1), whether
its proposal is justified (1), and whose prevotes (16) and whose precommits (16) of the round it
holds, each a bitmap in which bit $i \bmod 8$ of byte $\lfloor i/8 \rfloor$ stands for roster
position $i$. A status is a hint and never evidence. A peer chooses the largest gap the status
shows, in order of priority from decision to round, prevote certificate, proposal and votes. The
votes gap is any vote of the round that the peer holds and the status lacks, whoever signed it, so
votes reach finalizers that have no connection to their signer.
For a valid request from an authenticated peer within the service limits, a peer that retains
the evidence MUST serve a complete response for the requested gap. It schedules responses
within bounded per-peer and total budgets with recurring service for each eligible peer.
A receiver applies the same checks to requested and unsolicited frames. It MUST accept
a relevant, fully verified late response within its resource limits.

If the evidence is unavailable, the peer sends a small, rate-limited indication when the
protocol supports it. The indication is an untrusted hint. It MUST NOT stop retries or
suppress requests to other sources.

TODO: The tags, version and context strings of the status, the frame and the hello are not final; see [Finalizer discovery and connections](#finalizer-discovery-and-connections).

## Validity and the voting rule

$\mathsf{valid}(v)$ is validity as defined by the validity of trailing finality certificates
[^crosslink-finality-validity-of-trailing-finality-certificates]:
the same question for every validator. A finalizer's finding is valid or invalid; a value that
needs a block the finalizer lacks is invalid for now. Only a finding of valid is final. A finding of
invalid is not: the finalizer asks again, at its own pace, until the round ends. So a value can pass
from invalid to valid, and never from valid to anything else.
While in the propose step, a finalizer awaiting its first finding for a proposal follows rule 6
if either timer expires. An invalid finding in that step causes an immediate nil prevote.
A later valid finding can still enable the finalizer to lock on, adopt or decide the value.

$\mathsf{votes}(v)$ is the voting rule for trailing finality certificates
[^crosslink-finality-voting-on-trailing-finality-certificates]. It depends on the finalizer's own
best chain, is not part of validity, and is not final. A finalizer asks it before every prevote,
precommit and adoption of a valid value for a value, and before it proposes its valid value again. It
never asks it for nil or of a decision, and keeps no answer. While it answers no, the finalizer acts as if the messages that call for the vote
had not yet arrived: it casts no vote for the value, and the step's timeout casts nil.

A finalizer sends at most one prevote and one precommit per round and never takes either back.
Each non-nil vote names the value of the proposal the finalizer holds at the time it casts that
vote. If the proposal is replaced between the prevote and the precommit, the two votes may name
different values.

## Rounds and steps

Each rule applies when its condition holds, at most once per round. "Counts" is as under
[Equivocation](#equivocation). A *quorum of any* is
$\mathsf{quorum}(\mathsf{pw}(\mathit{kind}, \mathrm{any}))$. "Signs" ends with the write of
[Persistence before signing](#persistence-before-signing). A finalizer signs at most one prevote and
one precommit per round, and none after reaching the precommit step, other than the resends of
[Liveness over a lossy network](#liveness-over-a-lossy-network).

**0. Height start.** Once the previous height is decided and the roster is known, the finalizer takes
up the height: $\mathit{lockedRound}, \mathit{validRound} \gets -1$. It starts round 0 once the block
$\sigma$ deep in its best chain is higher than the snapshot of the last decided TFC, at once if it
already is. Until then it signs nothing at the height; it still decides by rule 12, and it keeps the
proposal, prevotes and precommits of round 0 it receives, which count when the round starts. Once
started, a round 0 stays started if the best chain changes.

**1. Round start.** $r \gets r_{\mathrm{new}}$; $\mathit{step} \gets \mathsf{propose}$; sign and
send the round entry vote; start the propose timer; if proposer, propose by rule 2. A round
after round 0 starts with no proposal and no counted votes; the lock and the valid value stay.

**2. Proposal.** If $\mathit{validRound} \ge 0$ and $\mathsf{votes}(\mathit{validValue})$, the
proposer sends $\langle\mathsf{PROPOSAL}, h, r, \mathit{validValue}, \mathit{validRound}\rangle$ with
$\mathit{validCert}$. Otherwise it sends a new TFC with valid round none, built as
Crosslink: Trailing Finality [^crosslink-finality] says an honest proposer builds one; if it can
build none it proposes nothing. While it has nothing to send, it asks $\mathsf{votes}$ again and sends
the valid value on a yes. Its lock and its valid value stay either way. The proposal it settles on is
its only one for the round, and it writes that choice to durable storage as under
[Persistence before signing](#persistence-before-signing) before it signs. With periodic repair it SHOULD resend the proposal to a
finalizer whose round entry vote for $r$ it receives.

**3. Prevote, new proposal.** On a proposal $\langle h, r, v, -1\rangle$ from the proposer, while
$\mathit{step} = \mathsf{propose}$: prevote nil if $\neg\mathsf{valid}(v)$ or
($\mathit{lockedRound} \ne -1 \wedge \mathit{lockedValue} \ne v$); else prevote $v$ if
$\mathsf{votes}(v)$; else wait.

**4. Prevote, re-proposal.** On a proposal $\langle h, r, v, \mathit{vr}\rangle$ with
$0 \le \mathit{vr} < r$ and the prevote certificate for $v$ in round $\mathit{vr}$, while
$\mathit{step} = \mathsf{propose}$: prevote nil if $\neg\mathsf{valid}(v)$ or
$\mathit{lockedRound} > \mathit{vr} \wedge \mathit{lockedValue} \ne v$; else prevote $v$ if
$\mathsf{votes}(v)$; else wait. A re-proposal that is valid but has no certificate is not voted for.

**5. Prevote timer.** If $\mathit{step} \in \{\mathsf{propose}, \mathsf{prevote}\}$ and a quorum of
any prevotes is counted, start the prevote timer, once per step.

**6. Prevote nil on expiry.** If $\mathit{step} = \mathsf{propose}$ and the propose timer or the
prevote timer expires, prevote nil.

**7. Precommit on a prevote certificate.** On the proposal of round $r$ with value $v$ and a quorum
of prevotes for $v$ counted, while $\mathit{step} \in \{\mathsf{prevote}, \mathsf{precommit}\}$,
$\mathsf{valid}(v)$, $\mathsf{votes}(v)$ and $\mathit{validRound} \ne r$:
$\mathit{validValue}, \mathit{validRound}, \mathit{validCert} \gets v, r,$ the certificate; and if
$\mathit{step} = \mathsf{prevote}$, $\mathit{lockedValue}, \mathit{lockedRound} \gets v, r$ and
precommit $v$. This holds even if the finalizer prevoted nil in the round.

**8. Precommit nil.** While $\mathit{step} = \mathsf{prevote}$: on a quorum of nil prevotes, or on
expiry of the prevote timer, precommit nil.

**9. Precommit timer.** On a quorum of any precommits, in any step, start the precommit timer, once.

**10. Next round.** When the precommit timer has expired and a quorum of any precommits is counted,
start round $r + 1$; the quorum is its round-skip certificate.

**11. Round synchronisation.** For each ordinary frame received at height $h$, let $t_i$ be the
highest round among the validly signed round entry votes, prevotes and precommits in that frame
from $F_i$, excluding the receiving finalizer itself. If some $r' > r$ has
$\mathsf{witness}(\{i : t_i \ge r'\})$, start the greatest such $r'$ at once, in any step. The
votes in that frame form its round-jump certificate. Votes received in separate frames need not be
combined for this rule.

**12. Decision.** See [Decisions](#decisions). It applies in any step and round.

A round is left by a decision, by rule 10 or by rule 11.

### Timeouts

The propose, prevote and precommit timers of round $r$ last
$T_{\mathrm{propose}}(r) = \mathsf{PROPOSE\_TIMEOUT} + r \cdot \mathsf{PROPOSE\_INCREMENT}$, and
likewise $T_{\mathrm{prevote}}(r)$, $T_{\mathrm{precommit}}(r)$, in the finalizer's time online.
Each increment MUST be positive, so the timers grow without bound, and propose increment $>$
precommit increment $>$ prevote increment. Timers of a passed round, height or step are dropped.

TODO: The Mainnet timeouts.

### Liveness over a lossy network

A finalizer sends its own round entry vote, prevote and precommit of the current round again at the
retransmission period, until it leaves the round, to each peer whose status does not show that it
holds the vote. A resend uses identical bytes.
For proposals and decisions a finalizer MAY use either periodic repair or *Guided repair*,
in which peers request missing evidence. With periodic repair the proposer resends its
proposal during the round and a decided finalizer resends its decision until its peers
decide or it starts the next height. Both modes MUST serve eligible requests. A finalizer
retains the evidence needed for repair until it starts the next height. Historical service
MUST cover the evidence before live service retires it.

While evidence is needed, a requester rotates among eligible peers and doubles the retry
delay up to a cap. Starting a round clears the retry delays. A heartbeat, unrelated status or partial reply MUST NOT restart the
retry schedule or discharge the request, except that a reply of votes alone ends a request, and the
requester asks again for the votes it still lacks. Within its storage limits the requester retains
verified parts and actively requests a missing value body. Before voting for a value,
deciding it or counting its repair as complete, it MUST finish all validation required
for that action. An acknowledgement alone gives no credit.

Finite delivery after stabilization assumes a reachable honest source with the evidence,
recurring admission and service for requests and responses, eventual receipt on repeated
transmission, and eventual verification and processing. Under these assumptions each
needed exchange finishes in finite time. The bound depends on the service and network
conditions. Measurements distinguish sending a request, receiving a response, verifying
it and processing it.

## Decisions

A finalizer decides $v$ at height $h$ when it holds a proposal of some round $\rho$ with value $v$,
$\mathsf{valid}(v)$, and a precommit certificate for $v$ in round $\rho$: from precommits it counts
in round $\rho$, or from a decision message. It does not ask $\mathsf{votes}$. If $v$ is invalid
when the certificate completes, the finalizer asks again and decides on the first finding of
valid; an earlier finding of invalid never stops a decision. The TFC for $h$ is $v$. The finalizer then signs nothing at $h$, clears its lock and valid
value, and starts $h + 1$.

A node that took no part decides from a decision message: the proposal is accepted as in
[Proposals](#proposals) (of any round), the precommits are signed under the namespace of $h$ by
distinct roster members whose power is a quorum, and $v$ is valid; while $v$ is invalid the node
asks again and takes no position.

The fat pointer of the TFC is built from the precommit certificate: the TFC hash, $h$, $\rho$ and
the certificate's signatures in roster order, with a bitmap that names their signers by roster
position; see the fat pointer [^crosslink-finality-fat-pointer] for the encoding. It MUST NOT have
more signatures than the roster has members. Nodes may hold different quorums of one round's precommits and so build different,
valid fat pointers for one TFC.

## Equivocation

A finalizer equivocates when it signs two different prevotes, or two different precommits (nil
differs from any value), for one height and round. A proposer equivocates when it signs two
proposals of one height and round differing in value or valid round. Two such messages are evidence
any node can check from the roster and namespace of the height.

A finalizer counts, for each member, one prevote and one precommit per round: the first it holds. It
replaces it with a different vote of that member only when it holds, in one message, a quorum of
votes of that kind and round for the new vote's value that includes it. It never replaces its own
vote this way. Terminating a finalizer is a decision of users, by a slash fork
[^crosslink-slash-forks], which evidence can inform.

## Persistence before signing

Before it signs a message, a finalizer MUST durably write, and confirm the write reached the disk
of, the message it will sign, the lock, the valid value and its certificate, the round, the step and
the proposal of the round; and it MUST write the signed message before sending it. After a restart
it resumes from those records and signs the same message again, which is the same signature, never
another. It signs nothing at a height or round below the one it last wrote, unless its slash fork
set [^crosslink-slash-forks] has changed since and gives that height a vote namespace under which it
has signed nothing there, and it signs at a new height or round only after writing that it entered
it. A finalizer's storage MUST NOT be used by two running processes, and a key signs from one node
only.

A finalizer that has lost records of heights it may have signed at signs nothing at a height of
which it holds no record, up to the highest height its remaining records, or a chain loaded into it,
reach, and signs again once its decided chain passes that height. It learns decided TFCs from any
peer that holds them.

TODO: What does a finalizer that has lost every record do before it may sign again, since it cannot know the highest height it signed at?

## Finalizer discovery and connections

BFT messages travel on the live channel of the network protocol's connections; see the BFT messages
of Crosslink: Network Protocol [^crosslink-networking-bft-messages]. Peers are found as for any node
(the peer addresses and discovery of Crosslink: Network Protocol
[^crosslink-networking-peer-addresses-and-discovery]): from configured initial peers and the address
lists nodes exchange. No message attests a finalizer's address for a third party; a node learns that
an address is a finalizer's only by connecting and receiving a hello.

A peer is known as the finalizer $F_i$ when it sends a *hello* on a connection proving that it holds
$K_i$:

| Field | Size (bytes) | Type | Meaning |
|---|---|---|---|
| Tag, version | 2 | bytes | 0xB0, 2. |
| Finalizer identity | 32 | bytes | The identity of the sender. |
| Hot key | $1 + n$ | tagged public key | The sender's hot key: a scheme tag, then the $n$-byte public key of that scheme. |
| Signature | $1 + n$ | tagged signature | By that key, under the context string `Crosslink/BFT/hello/v1`, over the 32-byte BLAKE3 key derivation, under a context string, of the connection's 64-byte handshake hash (the transport of Crosslink: Network Protocol [^crosslink-networking-transport]) followed by the identity. |

A receiver ignores a hello whose signature does not verify, whose identity is its own, or whose
identity differs from the one the connection already proved, and ignores every BFT message from a
connection that has not proved the identity and hot key of a member of the voting roster. When
several connections prove the same roster member, it uses the one with the lexicographically
smallest handshake hash and ignores BFT messages on the others. A finalizer sends its hello on each
new connection and again from time to time. It sends BFT messages to proved roster peers, SHOULD
hold connections to as many roster members as it can, and counts a vote whose signature verifies,
whichever proved roster peer sent it on its selected connection, except as follows.

A finalizer whose decided chain below a BFT height carries, for a roster member, a hot key of a
higher key version than the roster names (the hot key in force at the newest proof-of-work block
whose header that chain carries) leaves out each vote of that height by the member that has no
valid co-signature by that newest key, as if it had not arrived. A group of votes stands as a
certificate only if it holds a quorum without the votes left out. The finalizer leaves out a
proposal of that height without such a co-signature by its proposer in the same way, and neither
installs, relays nor votes on it. Neither applies to a precommit certificate for a value or to the
proposal of a decision frame. A finalizer co-signs its votes and proposals with the newest hot key
of its own that its decided chain carries, while the roster names an older one. A finalizer that
wants its address hidden from the public network SHOULD connect to the network through a relay it
controls.

TODO: The context string of the hello signature.

## Values per network

| Constant | Crosslink test network | Mainnet |
|---|---|---|
| $\mathsf{MAX\_PROPOSAL\_SIZE} ⦂ \mathbb{N}$ | 1,048,576 bytes | TODO |
| $\mathsf{PROPOSE\_TIMEOUT} ⦂ \mathbb{N}$, $\mathsf{PROPOSE\_INCREMENT} ⦂ \mathbb{N}$ | 5,000 ms, 900 ms | TODO |
| $\mathsf{PREVOTE\_TIMEOUT} ⦂ \mathbb{N}$, $\mathsf{PREVOTE\_INCREMENT} ⦂ \mathbb{N}$ | 1,000 ms, 300 ms | TODO |
| $\mathsf{PRECOMMIT\_TIMEOUT} ⦂ \mathbb{N}$, $\mathsf{PRECOMMIT\_INCREMENT} ⦂ \mathbb{N}$ | 1,500 ms, 600 ms | TODO |
| Retransmission period | 500 ms | TODO |

The size of the voting roster is $\mathsf{ROSTER\_SIZE}$ of Crosslink: Staking [^crosslink-staking].

## Bounded state

TODO

## Applicability

These rules apply on Mainnet and on the Crosslink test network. Only the values of [Values per
network](#values-per-network) differ, and those for Mainnet are still to be set.


# Rationale

## Rationale for the protocol and its weights

One quorum of precommits decides a height and fits in a fat pointer; safety needs no synchrony.
Tendermint's specification is short and has a proof [^tendermint], and independent implementations
exist. Crosslink decides at most one TFC per new proof-of-work snapshot, slow enough that protocols
that overlap heights or finalize many blocks per message are not needed.

Counting finalizers would let a party that splits its stake vote once per finalizer, and give a
finalizer with almost no stake the same say as one with a great deal. Weighting by stake makes the
share of voting power an attacker holds equal to the stake it puts at risk.

Two quorums of more than $2S/3$ overlap in more than $S/3$ of the power, so they share an honest
finalizer while the faulty power $F < S/3$; a quorum is reachable while $F < S/3$, since the honest
power exceeds $2S/3$. The usual $2f + 1$ of $3f + 1$ assumes a total of that form; weighted by stake
the total is arbitrary, and a threshold of at least two thirds would let $f$ equivocators bring two
values to a quorum on a total that is not of that form. The strict form closes that gap. Witness
weight, more than $S/3$, is the least that faulty finalizers alone cannot reach while $F < S/3$.

Every finalizer computes the proposer of any round from the height, its roster and its vote
namespace. Round 0 goes to a finalizer in proportion to its stake, so a staker that splits its stake
across several seats proposes round 0 no more often. Turns even out over the later rounds of a
height, and after $n$ rounds every member has had one, whatever its stake: the share of TFCs a
finalizer proposes follows its stake as far as heights are decided in their first rounds. Drawing
without replacement, and repeating the order, gives every member a turn in any $n$ consecutive
rounds; the termination argument relies on that bound from an arbitrary round, which a fresh order
for each $n$ rounds would double.

A proposer chooses which snapshot its TFC finalizes, and so, within limits, the stakes the next
height draws from. The point is therefore the hash scaled by the stake left, and the seats lie in
identity order, so that a small change of stakes moves every point and every seat's share by the same
small fraction. A remainder modulo the stake left would give an unrelated draw after a change of one
unit, and seats laid out by stake would exchange places when two near-equal stakes cross. The draw
takes no other input a proposer can choose; the hash of the parent TFC would be one.

A height's first round waits for a snapshot to decide. Without one, every finalizer would time out
round after round until the next proof-of-work block, signing three votes in each, and the height
would usually be decided in a later round, where turns are further from the stakes. The wait holds back
no vote for a value: the voting rule asks for a snapshot at least $\sigma$ deep in the finalizer's best
chain, and validity for one above the last decided TFC's, so a finalizer that could vote for a
proposal has already started. Finalizers that see a block at different moments start round 0 at
different moments, by about the time a block takes to spread, and a late one receives the votes and
the proposal again under [Liveness over a lossy network](#liveness-over-a-lossy-network). A proposer
gains nothing by claiming to have no snapshot: its round times out, as when it is silent.

Anyone who knows a height's roster can compute its order in advance. A staker can therefore choose an
identity whose place in the draw favours it at a few heights it picks; over many heights its share of
round 0 returns to its share of the stake.

## Rationale for the safety and liveness arguments

Agreement is the argument of [^tendermint]: a value decided in round $\rho$ was precommitted, so
locked, by a quorum; a different value can reach a prevote certificate in a later round only if a
member of the first quorum prevoted it against its lock, which rule 4 allows only for a re-proposal
with a prevote certificate of round at least $\rho$. The proof uses quorum overlap, locks and
signatures, not timing. If two values are decided at one height, the overlap of their precommit
certificates, more than $S/3$ of the power, signed two precommits of a round or prevoted against its
lock in a later round; the certificates are the evidence, so safety is accountable [^tendermint]. A
slash fork is the response; see Crosslink: Slash Forks [^crosslink-slash-forks]. The only change to
the argument is that a re-proposal carries its certificate, since a finalizer holds the votes of the
current round only. Evidence of equivocation can be checked by any node, but a rule that burned
stake on it would let a bug, a duplicated key or a bad release destroy bonds with no human
judgement, so termination is left to a slash fork.

For liveness, assume partial synchrony, with the unknown stabilisation time of [^tendermint]. Timers
grow without bound, so from some round they outlast any message delay. Rule 10 stops a round before
a quorum of precommits has been seen, and rule 11 brings finalizers behind a round that more than a
third of the power has reached, an honest finalizer being among that third. An honest
proposer has a turn within $n$ rounds; if its proposal reaches all in time and every honest finalizer's
$\mathsf{valid}$ and $\mathsf{votes}$ answers are yes, the honest power, more than two thirds,
prevotes and precommits it and it is decided. Locks do not block this: a proposer holding a valid
value re-proposes it with its certificate, since its own $\mathsf{votes}$ answer is among those that
are yes.

What Crosslink adds to the assumptions is that honest finalizers' answers become yes: they hold the
proposer's headers and the snapshot lies on their best chains $\sigma$ deep, which holds while no
proof-of-work reorganization deeper than $\sigma$ occurs. A proposer proposes only when its headers
satisfy Linearity, which can wait on one proof-of-work block, so a height can wait for proof of work
and for no other cause. A finalizer that lacks a block when the proposal arrives prevotes nil at
once, however long the timers have grown, so liveness also assumes that the blocks the validity
question reads reach the honest finalizers before, or soon after, the proposal; waiting in the
propose step until the question is determined, or the timer ends, would restore the paper's argument
and is safe by the same reasoning.

## Rationale for validity and the voting rule

Tendermint's proof takes $\mathsf{valid}$ as a fixed function of the value. Here it is a function of
the value, the previous TFC and the headers, which every finalizer computes alike once it holds the
blocks the value needs. A finalizer without a block cannot yet judge, then judges. That is how
Tendermint already treats a message not yet received. A value that cannot be accepted yet gives a
nil prevote at once, as for an invalid value, so a finalizer missing a block does not hold up the
round; and rules 7 and 12 test validity when they fire, so a finalizer that could not accept the
value earlier can later lock on or decide it. A finding of valid never reverses, so no honest
finalizer holds a lock on, or decides, a value that is later not valid. Safety does not use
validity, only quorums and locks, and voting nil where a vote for a value was possible, or voting
later, cannot cause two decisions; liveness uses that an honest proposer's value becomes valid for
every honest finalizer once the blocks arrive.

Whether a snapshot is deep on a finalizer's own chain differs between finalizers and over time. In
validity it would make a decision depend on which node judges, and a finding kept from before a
reorganization would let a precommit through that the finalizer's chain no longer supports. As a
voting rule it only restricts what an honest finalizer signs, like a message it has not received, so
Tendermint's safety is unaffected. It is asked before every prevote, precommit and valid-value
adoption because a snapshot can leave a best chain between the messages. It is not asked of a
decision, which any node accepts on its certificate. A proposer asks it of its valid value because a
snapshot can leave every best chain after a prevote certificate forms: if each proposer still offered
that value, no other value would be proposed and the height would not decide. A fresh proposal in its
place is one that rule 3 already governs, so locks bind the votes on it as on any other. The cost is liveness: a height whose proposals
keep landing off the best chains of more than a third of the power does not decide.

## Rationale for the messages

A finalizer holds the votes of the current round only, so it cannot judge a valid round from memory;
the certificate on a re-proposal lets it, without trusting the proposer. Likewise, over a lossy
network a finalizer that missed a round change learns of it from the round entry vote that justifies
it; this is rule 55 of [^tendermint] with the evidence attached. A finalizer replaces a counted vote
only on a quorum that includes the new one, so a certificate that has formed is buildable by every
node that sees it.

A vote is 76 bytes, so a precommit certificate is a few hundred bytes plus signatures, small enough
for every proof-of-work block. A string fixed per height, the vote namespace, separates votes cast
under different rules, such as on either side of a slash fork, without changing the vote's format;
see Crosslink: Slash Forks [^crosslink-slash-forks].

Proposals and round entry votes sign over the whole configuration of the height, timeouts included,
so a finalizer that runs other parameters, even liveness-only ones, is visibly not in the same
protocol and cannot be mistaken for a faulty member. The price is that the timeouts and the
retransmission period are network parameters and not local settings. Votes do not bind it, so that a
fat pointer stays checkable from the roster and the namespace alone.

## Rationale for persistence before signing

A finalizer that loses the record of a message it signed can sign a conflicting one after a restart,
which to every other node is equivocation. Writing the intent first, and signing the same bytes
again on restart, makes a restart safe at the cost of one synchronous write per message; a
deterministic signature makes the repeat identical. A finalizer that has lost its records cannot
tell what it signed, so it stays silent up to where it can prove it has not, rather than guess.


# Deployment

This ZIP is deployed with the network upgrade that activates Crosslink [^crosslink-finality]. It
requires Crosslink: Trailing Finality [^crosslink-finality], for the TFCs that finalizers decide and
the BFT genesis [^crosslink-finality-bft-genesis]; Crosslink: Staking [^crosslink-staking], for the
voting roster; Crosslink: Slash Forks [^crosslink-slash-forks], for the vote namespace of each
height; and Crosslink: Network Protocol [^crosslink-networking], for the transport of its messages.
The protocol runs from the start of the BFT chain. All finalizers of a height share the voting
roster, the vote namespace and the round commitment, since a signature made under any other does not
count.

TODO: Name the network upgrade and its ZIP.


# Reference implementation

TODO: Link the reference implementation.

TODO: Check bounded complete service, the handoff to historical repair and support for
the evidence-unavailable indication in Tenderlink.

TODO: A re-proposal that cannot be accepted yet is voted nil before its prevote certificate arrives.


# Open issues

TODO: Choose capability negotiation with timeout fallback for older peers or activation
at a height, possibly with a scheduled upgrade, for the evidence-unavailable indication.
Specify how existing sessions and outstanding requests cross activation.

TODO: What a finalizer with lost storage does.

TODO: The proposal bytes under post-quantum hot keys.


# References

[^BCP14]: [Information on BCP 14 — "RFC 2119: Key words for use in RFCs to Indicate Requirement Levels" and "RFC 8174: Ambiguity of Uppercase vs Lowercase in RFC 2119 Key Words"](https://www.rfc-editor.org/info/bcp14)

[^protocol]: [Zcash Protocol Specification, Version 2026.9.1 [NU7] or later](https://zips.z.cash/protocol/protocol.pdf)

[^protocol-networks]: [Zcash Protocol Specification, Version 2026.9.1 [NU7]. Section 3.12: Mainnet and Testnet](https://zips.z.cash/protocol/protocol.pdf#networks)

[^zip-0200]: [ZIP 200: Network Upgrade Mechanism](https://zips.z.cash/zip-0200)

[^tendermint]: [E. Buchman, J. Kwon, Z. Milosevic. "The latest gossip on BFT consensus"](https://arxiv.org/abs/1807.04938)

[^crosslink-finality]: [Draft ZIP: Crosslink: Trailing Finality](draft-shieldedlabs-crosslink-finality.md)

[^crosslink-finality-bft-genesis]: [Draft ZIP: Crosslink: Trailing Finality, section "BFT genesis"](draft-shieldedlabs-crosslink-finality.md#bft-genesis)

[^crosslink-finality-fat-pointer]: [Draft ZIP: Crosslink: Trailing Finality, section "Fat pointer"](draft-shieldedlabs-crosslink-finality.md#fat-pointer)

[^crosslink-finality-finalizer-keys-and-signatures]: [Draft ZIP: Crosslink: Trailing Finality, section "Finalizer keys and signatures"](draft-shieldedlabs-crosslink-finality.md#finalizer-keys-and-signatures)

[^crosslink-finality-validity-of-trailing-finality-certificates]: [Draft ZIP: Crosslink: Trailing Finality, section "Validity of trailing finality certificates"](draft-shieldedlabs-crosslink-finality.md#validity-of-trailing-finality-certificates)

[^crosslink-finality-voting-on-trailing-finality-certificates]: [Draft ZIP: Crosslink: Trailing Finality, section "Voting on trailing finality certificates"](draft-shieldedlabs-crosslink-finality.md#voting-on-trailing-finality-certificates)

[^crosslink-staking]: [Draft ZIP: Crosslink: Staking](draft-shieldedlabs-crosslink-staking.md)

[^crosslink-staking-voting-roster]: [Draft ZIP: Crosslink: Staking, section "Voting roster"](draft-shieldedlabs-crosslink-staking.md#voting-roster)

[^crosslink-slash-forks]: [Draft ZIP: Crosslink: Slash Forks](draft-shieldedlabs-crosslink-slash-forks.md)

[^crosslink-networking]: [Draft ZIP: Crosslink: Network Protocol](draft-shieldedlabs-crosslink-networking.md)

[^crosslink-networking-bft-messages]: [Draft ZIP: Crosslink: Network Protocol, section "BFT messages"](draft-shieldedlabs-crosslink-networking.md#bft-messages)

[^crosslink-networking-peer-addresses-and-discovery]: [Draft ZIP: Crosslink: Network Protocol, section "Peer addresses and discovery"](draft-shieldedlabs-crosslink-networking.md#peer-addresses-and-discovery)

[^crosslink-networking-transport]: [Draft ZIP: Crosslink: Network Protocol, section "Transport"](draft-shieldedlabs-crosslink-networking.md#transport)
