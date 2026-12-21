------------------------ MODULE HoldingsReplay ------------------------
EXTENDS Finality
CONSTANT Rows
VARIABLE pair

\* Refuse unmatched evidence instead of passing the implication vacuously.
ASSUME /\ Len(Rows) = 2
       /\ SameFinalityInputs(Rows[1], Rows[2])
       /\ Rows[1].snapshot # Rows[2].snapshot

Init == pair = Rows
Next == UNCHANGED pair
ObservedC2 == HoldingsIndependent(pair[1], pair[2])
=======================================================================
