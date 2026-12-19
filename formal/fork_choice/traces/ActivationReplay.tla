------------------------- MODULE ActivationReplay -------------------------
EXTENDS InitialFinality, Sequences
CONSTANT Rows
VARIABLE row

Init == row = 1
Next == IF row = Len(Rows) THEN UNCHANGED row ELSE row' = row + 1

\* Check genesis as well. The trace must begin before activation.
ObservedL3 ==
    LET r == Rows[row]
        previous == IF row = 1 THEN "-" ELSE Rows[row - 1].fin
    IN InitialFinality(r.height, r.h2, r.atH1, previous, r.fin)
============================================================================
