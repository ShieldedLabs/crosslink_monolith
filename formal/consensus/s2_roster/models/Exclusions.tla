-------------------------- MODULE Exclusions --------------------------
EXTENDS Roster
VARIABLES height, snapshot
vars == <<height, snapshot>>

\* Two overlapping forks exclude B. A PoW-only rule names C.
Rule(k, h, a, p) == [key |-> k, start |-> h, activation |-> a, powOnly |-> p]
Rules == {Rule("A", 2, 10, FALSE), Rule("B", 2, 10, FALSE),
          Rule("C", 0, 15, TRUE), Rule("B", 3, 20, FALSE)}
A == [key |-> "A", power |-> 30]
B == [key |-> "B", power |-> 20]
C == [key |-> "C", power |-> 10]
Stakes == <<A, B, C>>

\* Rows are BFT heights. Columns are the previous TFC's PoW snapshot heights.
Snapshots == <<9, 10, 11, 19, 20, 21>>
All == <<Stakes, Stakes, Stakes, Stakes, Stakes, Stakes>>
First == << <<C>>, Stakes, Stakes, Stakes, Stakes, Stakes >>
Both == << <<C>>, <<A,C>>, <<A,C>>, <<A,C>>, Stakes, Stakes >>
Answers == <<All, First, Both, Both>>

Init == /\ height \in DOMAIN Answers
        /\ snapshot \in DOMAIN Snapshots
Next == UNCHANGED vars
Spec == Init /\ [][Next]_vars
ExclusionWindows ==
    SlashEligible(height, Snapshots[snapshot], Rules, Stakes, Answers[height][snapshot])
===========================================================================
