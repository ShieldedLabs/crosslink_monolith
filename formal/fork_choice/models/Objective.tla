------------------------- MODULE Objective -------------------------
EXTENDS Finality
CONSTANT Fault
VARIABLES left, right, snapshot, citation

\* The same TFC and PoW block are evaluated with two different local
\* markers. X is a sibling of A. Node-local best chains may differ.
Init == /\ left \in {"-", "G", "A"}
        /\ right \in {"-", "G", "A"} \ {left}
        /\ snapshot \in {"A", "X"}
        /\ citation \in {"-", "G", "A"}
Next == UNCHANGED <<left, right, snapshot, citation>>

\* Each path supplies a different voter. A slash excludes X's voter.
RosterView(marker) ==
    LET voter == IF Fault = "Roster" THEN marker ELSE snapshot
        active == IF voter = "X" THEN <<>> ELSE <<voter>>
    IN [kind |-> "Roster", input |-> snapshot, fin |-> marker,
        snapshot |-> snapshot, stakes |-> <<voter>>, eligible |-> active, voters |-> active]

\* The bond unbonded at genesis. Its parent is G-A-B, sigma is 1.
\* The withdrawal gate must use the parent's citation. Also model
\* a redelegate of a bond created at A and a fixed subsidy.
BlockView(marker) ==
    LET cited == IF Fault = "Withdrawal" THEN marker ELSE citation
        ready == IF cited = "-" THEN FALSE ELSE Candidate(<<"G","A","B">>, cited, 1) > 1
    IN [kind |-> "Block", input |-> <<"B", citation>>, fin |-> marker,
        rewards |-> IF Fault = "Rewards" /\ marker = "-" THEN 0 ELSE 10,
        actions |-> Fault # "Actions" \/ marker = "A", withdrawals |-> ready]

S2 == /\ ConsensusIndependent(RosterView(left), RosterView(right))
      /\ ConsensusIndependent(BlockView(left), BlockView(right))
====================================================================
