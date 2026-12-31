------------------------- MODULE ValidationReplay -------------------------
EXTENDS Validation
CONSTANT Rows
VARIABLE index
ReplayInit == index = 1 /\ state = 0
ReplayNext ==
    /\ UNCHANGED state
    /\ IF index = Len(Rows) THEN UNCHANGED index ELSE index' = index + 1
ObservedValidation == Allowed(Rows[index])
=============================================================================
