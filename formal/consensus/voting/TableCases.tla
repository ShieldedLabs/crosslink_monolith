----------------------------- MODULE TableCases -----------------------------
EXTENDS Voting

\* Seat 1 sends two votes, possibly conflicting. Seats 2 and 3 each send one.
\* 0 is nil. A previous vote at seat 1 may be the receiving node's own vote.
VARIABLES weights, previous, local, phase, values
Init ==
    /\ weights \in {<<1,1,1>>, <<3,1,1>>, <<1,1,2>>, <<1,2,3>>}
    /\ previous \in {0, 1, 2, 3}
    /\ local \in BOOLEAN
    /\ phase \in {"V", "C"}
    /\ values \in [1..3 -> 0..2]
Next == UNCHANGED <<weights, previous, local, phase, values>>

Vote(i, v) == [signer |-> i, round |-> 1, phase |-> phase, value |-> v]
Last == (values[1] + 1) % 3
Frame == <<Vote(1, values[1]), Vote(2, values[2]), Vote(3, values[3]), Vote(1, Last)>>
Before == IF previous = 3 THEN <<>> ELSE <<Vote(1, previous)>>
Own == IF local THEN Before ELSE <<>>

\* Independently count the two potentially qualifying groups. If both
\* qualify, the last replacement wins. No remote group overrides a local vote.
Wins(v) ==
    LET power == weights[1] + (IF values[2] = v THEN weights[2] ELSE 0)
                           + (IF values[3] = v THEN weights[3] ELSE 0)
    IN power >= (2 * (weights[1] + weights[2] + weights[3])) \div 3 + 1

Kept ==
    IF local /\ previous # 3 THEN previous
    ELSE IF Wins(Last) THEN Last
    ELSE IF Wins(values[1]) \/ previous = 3 THEN values[1]
    ELSE previous

CorrectTable ==
    /\ \A v \in {values[1], Last} :
           Quorum(weights, Signers({u \in Ballots(Frame) : u.value = v})) = Wins(v)
    /\ \A v \in 0..2 :
           VoteTable(weights, Before, Own, Frame, 1, <<Vote(1,v), Frame[2], Frame[3]>>) = (v = Kept)

\* P-071. Challenge the transition and the bound independently. Appending
\* another row for any occupied slot must fail, even if the value matches.
\* The extra signer beyond the roster cannot add a slot either.
\* The same signer may still vote in the other phase.
BoundedTable ==
    LET table == <<Vote(1, Kept), Frame[2], Frame[3]>>
        other == [table[1] EXCEPT !.phase = IF phase = "V" THEN "C" ELSE "V"]
        both == Append(table, other)
    IN /\ VoteTableBound(weights, table)
       /\ \A i \in 1..(Len(weights) + 1), v \in 0..2 :
              LET extra == Append(table, Vote(i, v))
              IN /\ ~VoteTable(weights, Before, Own, Frame, 1, extra)
                 /\ ~VoteTableBound(weights, extra)
       /\ VoteTable(weights, Before, Own, Append(Frame, other), 1, both)
       /\ VoteTableBound(weights, both)
=============================================================================
