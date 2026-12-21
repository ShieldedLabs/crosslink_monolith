---------------------------- MODULE History ----------------------------
EXTENDS DecisionHistory

\* A fixed durable target. Include a roster replacement and a repeated
\* roster so a comparison of just the final membership cannot suffice.
Entry(id, power) == [tfc |-> id, snapshot |-> id + 1, roster |-> <<power>>]
Live == <<Entry(1, 2), Entry(2, 3), Entry(3, 3)>>
VARIABLES restored, stopped, suspended, task, output
vars == <<restored, stopped, suspended, task, output>>

Init == /\ restored = <<>>
        /\ stopped \in BOOLEAN
        /\ suspended = ~stopped
        /\ task = FALSE /\ output = FALSE

\* Read one height. A missing snapshot waits. Corrupt records, invalid
\* replacements and well-signed decisions for the wrong TFC cannot advance.
Read ==
    LET i == Len(restored) + 1
    IN /\ i <= Len(Live)
       /\ \E available, authenticated, original \in BOOLEAN :
            IF original /\ (stopped \/ (available /\ authenticated)) THEN
                /\ restored' = Append(restored, IF stopped /\ ~available
                                                THEN [Live[i] EXCEPT !.roster = <<>>]
                                                ELSE Live[i])
                /\ suspended' = (~stopped /\ i < Len(Live))
                /\ UNCHANGED <<stopped, task, output>>
            ELSE UNCHANGED vars

Start == /\ ~suspended /\ ~stopped /\ ~task
         /\ task' = TRUE
         /\ UNCHANGED <<restored, stopped, suspended, output>>
Send == /\ task /\ output' = TRUE
        /\ UNCHANGED <<restored, stopped, suspended, task>>

Next == Read \/ Start \/ Send \/ UNCHANGED vars
Rebuild == RecoverySafe(Live, restored, stopped, suspended, task, output)
========================================================================
