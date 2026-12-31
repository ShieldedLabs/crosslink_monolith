------------------------- MODULE HandoverReplay -------------------------
EXTENDS HandoverRule
CONSTANT Rows
VARIABLE pos
Start == pos = 1
Advance == IF pos = Len(Rows) THEN UNCHANGED pos ELSE pos' = pos + 1
ObservedHandover ==
    LET r == Rows[pos]
    IN /\ Len(Rows) = Target
       /\ Admissible(pos - 1, r.height, r.source)
       /\ r.reopenedHeight = r.height
       /\ r.reopenedId = r.decisionId
       /\ \A i \in 1..(pos-1) : Rows[i].decisionId # r.decisionId
=======================================================================
