-------------------------- MODULE RosterReplay --------------------------
EXTENDS Roster, Naturals
CONSTANT Rows
VARIABLE row

Init == row = 1
Next == IF row = Len(Rows) THEN UNCHANGED row ELSE row' = row + 1
Spec == Init /\ [][Next]_row

\* Every row came from an admitted decision with a held stake aggregate.
ObservedS2Roster ==
    LET r == Rows[row]
        aggregates == [s \in {r.snapshot} |-> r.source]
    IN RosterSource(r.snapshot, aggregates, r.previous, TRUE, r.selected)
===========================================================================
