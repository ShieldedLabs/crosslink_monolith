--------------------------- MODULE Withdrawal ---------------------------
EXTENDS Staking
VARIABLES position, sigma, unbonded, reported
vars == <<position, sigma, unbonded, reported>>

\* 0 represents no citation. Try every parent citation, unbond height,
\* burial depth and observed candidate, including genesis and no value.
Parent == <<"G", "A", "B", "C", "D">>
Cited == IF position = 0 THEN "-" ELSE Parent[position]
Height == IF reported = 0 THEN <<>> ELSE <<reported - 1>>

Init == /\ position \in 0..5 /\ sigma \in 0..5 /\ unbonded \in 0..4
        /\ reported \in 0..5
Next == UNCHANGED vars

\* Independent test: snapshot and depth must both clear the unbond.
\* At least one of them must be tight for a positive candidate.
Boundary ==
    LET h == IF sigma < 4 THEN 5 - sigma ELSE 1
        exact == /\ reported <= position /\ reported <= h
                 /\ (reported = position \/ reported = h)
        enough == position > unbonded + 1 /\ 4 > unbonded + sigma
    IN /\ (ParentFinality(Parent, Cited, sigma) = Height) = exact
       /\ WithdrawalAllowed(Parent, Cited, sigma, unbonded) = enough
==========================================================================
