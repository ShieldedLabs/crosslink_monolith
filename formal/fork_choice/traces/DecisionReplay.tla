--------------------------- MODULE DecisionReplay ---------------------------
EXTENDS DecisionIndependence, Sequences, Naturals
CONSTANT Rows
VARIABLE row

Init == row = 1
Next == IF row = Len(Rows) THEN UNCHANGED row ELSE row' = row + 1

ObservedDecision ==
    LET r == Rows[row]
    IN DecisionOnly(r.bestBefore, r.finBefore, r.bestAfter, r.finAfter)
=============================================================================
