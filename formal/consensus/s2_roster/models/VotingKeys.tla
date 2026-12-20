-------------------------- MODULE VotingKeys --------------------------
EXTENDS Roster
VARIABLES height, scope
vars == <<height, scope>>

\* A holds a bootstrap key. B first obtains a hot key in the TFC at height 1.
\* C is present in the stake data but never has a hot key.
Stakes == <<[key |-> "A", power |-> 10], [key |-> "B", power |-> 20],
            [key |-> "C", power |-> 30]>>
Bootstrap == [A |-> "a0"]
Rotations == { [height |-> 1, cold |-> "B", hot |-> "b1"],
               [height |-> 2, cold |-> "A", hot |-> "a1"],
               [height |-> 3, cold |-> "A", hot |-> "a2"] }
After == <<Bootstrap, [A |-> "a0", B |-> "b1"], [A |-> "a1", B |-> "b1"],
           [A |-> "a2", B |-> "b1"]>>

Init == /\ height \in 1..4
        /\ scope \in {"bootstrap", "rotations"}
Next == UNCHANGED vars
Spec == Init /\ [][Next]_vars
HotKeyTiming ==
    LET bootstrapOnly == scope = "bootstrap"
        keys == KeysAt(height, Bootstrap, IF bootstrapOnly THEN {} ELSE Rotations)
        eligible == IF bootstrapOnly \/ height = 1 THEN <<Stakes[1]>> ELSE SubSeq(Stakes, 1, 2)
    IN /\ keys = (IF bootstrapOnly THEN Bootstrap ELSE After[height])
       /\ WithVotingKeys(Stakes, keys, eligible)
===========================================================================
