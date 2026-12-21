------------------------------ MODULE Voting ------------------------------
EXTENDS Naturals, Sequences, FiniteSets

\* # Tenderlink. Strict thresholds, round synchronization and equivocation
\* Positions in the ordered roster start at one. V and C denote prevote and
\* precommit. E denotes round entry. The input is the ordered sequence of
\* authenticated votes admitted from ONE ordinary frame at the active height.
\* Rule 11 uses votes from this frame only. A prior frame cannot top up a jump.

RECURSIVE Power(_, _)
Power(weights, members) ==
    IF members = {} THEN 0
    ELSE LET i == CHOOSE m \in members : TRUE
         IN weights[i] + Power(weights, members \ {i})

Quorum(weights, members) ==
    3 * Power(weights, members) > 2 * Power(weights, DOMAIN weights)

Witness(weights, members) ==
    3 * Power(weights, members) > Power(weights, DOMAIN weights)

Ballots(seq) == {seq[i] : i \in DOMAIN seq}
Signers(votes) == {v.signer : v \in votes}

\* ## Rule 11. Take the highest supported round, excluding self
\* Only rounds named by a vote can be the greatest supported round.
Support(frame, me, target) ==
    Signers({v \in Ballots(frame) : v.round >= target /\ v.signer # me})

WeightedPacketJump(weights, me, current, frame, target) ==
    LET rounds == {v.round : v \in Ballots(frame)}
        possible == {r \in rounds : r > current /\ Witness(weights, Support(frame, me, r))}
    IN /\ target \in possible \cup {current}
       /\ \A r \in possible : target >= r

JumpCertificate(weights, me, frame, target, proof) ==
    LET votes == Ballots(proof)
    IN /\ votes \subseteq Ballots(frame)
       /\ Cardinality(Signers(votes)) = Len(proof)
       /\ \A v \in votes : v.round >= target /\ v.signer # me
       /\ Witness(weights, Signers(votes))

\* ## Equivocation. One vote per signer per phase at the resulting round
\* A new round starts with blank rows. Keep a signed local vote. For other
\* rows, hold the first vote unless a matching quorum in this frame allows
\* replacement. Apply replacements in frame order, even for a nil value.
Column(seq, i, phase, r) ==
    SelectSeq(seq, LAMBDA v : v.signer = i /\ v.phase = phase /\ v.round = r)

Supported(weights, frame, v) ==
    Quorum(weights, Signers({u \in Ballots(frame) :
        u.round = v.round /\ u.phase = v.phase /\ u.value = v.value}))

ExpectedColumn(weights, before, own, frame, i, phase, r) ==
    LET prior == Column(before, i, phase, r)
        local == Column(own, i, phase, r)
        incoming == Column(frame, i, phase, r)
        repairs == SelectSeq(incoming, LAMBDA v : Supported(weights, frame, v))
    IN IF local # <<>> THEN local
       ELSE IF repairs # <<>> THEN <<repairs[Len(repairs)]>>
       ELSE IF prior # <<>> THEN prior
       ELSE IF incoming # <<>> THEN <<Head(incoming)>>
       ELSE <<>>

VoteTable(weights, before, own, frame, r, after) ==
    /\ \A v \in Ballots(after) :
           v.signer \in DOMAIN weights /\ v.round = r /\ v.phase \in {"V", "C"}
    /\ \A i \in DOMAIN weights, phase \in {"V", "C"} :
           Column(after, i, phase, r) = ExpectedColumn(weights, before, own, frame, i, phase, r)

\* P-071. Each active table has at most one prevote and one precommit per
\* roster member. Compare the number of distinct slots with the original
\* row count so even two byte-identical votes in one slot fail the check.
VoteTableBound(weights, table) ==
    /\ \A v \in Ballots(table) : v.signer \in DOMAIN weights /\ v.phase \in {"V", "C"}
    /\ Cardinality({<<v.signer, v.phase>> : v \in Ballots(table)}) = Len(table)
=============================================================================
