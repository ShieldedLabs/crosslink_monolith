---------------------------- MODULE Reads -----------------------------
EXTENDS Citation

\* Siblings A and B carry different certificates for the same TFC.
\* A's child repeats its pointer. C cites a different TFC.
Paths == [A |-> <<"G", "A">>, B |-> <<"G", "B">>,
          C |-> <<"G", "A", "C">>, D |-> <<"G", "A", "D">>, G |-> <<"G">>]
Pointers == [G |-> "-", A |-> "q1", B |-> "q2", C |-> "q3", D |-> "q1"]
VARIABLES block, available, known, sigma
Init == /\ block \in DOMAIN Paths
        /\ available \in BOOLEAN
        /\ known \in BOOLEAN
        /\ sigma \in 0..3
Next == UNCHANGED <<block, available, known, sigma>>

Read ==
    LET id == IF available THEN Pointers[block] ELSE "?"
        raw == IF id = "-" THEN "-" ELSE IF id = "?" \/ ~known THEN "?"
               ELSE IF id = "q3" THEN "A" ELSE "G"
        result == IF raw = "A" /\ sigma > 1 THEN "G" ELSE raw
    IN /\ ExactCitation(block, Pointers[block], available, block, id)
       /\ CitationCandidate(Paths[block], id, raw, sigma, raw, result)
======================================================================
