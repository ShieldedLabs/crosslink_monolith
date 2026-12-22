--------------------------- MODULE BlockStatus ---------------------------
EXTENDS Finality
CONSTANT Fault
VARIABLES best, depth, query, answer

\* Each position below is a height plus one. The branches share G and H.
\* "?" represents a block the node has never seen.
Left == <<"G", "H", "A", "X">>
Right == <<"G", "H", "B", "Y">>
Position(q) == CASE q = "G" -> 1
                 [] q = "H" -> 2
                 [] q \in {"A", "B"} -> 3
                 [] q \in {"X", "Y"} -> 4
                 [] OTHER -> 5

\* Model the reader's best-chain lookup followed by its height test.
\* Mixed lets the reader retain the old branch through a reorganization.
Classify(chain, n, q) ==
    LET lookup == IF Fault = "Mixed" /\ chain = Right THEN Left ELSE chain
        onChain == Position(q) <= Len(lookup) /\ lookup[Position(q)] = q
        deep == IF Fault = "Strict" THEN Position(q) < n ELSE Position(q) <= n
    IN IF ~onChain /\ Fault # "HeightOnly" THEN "CantBeFinalized"
       ELSE IF deep THEN "Finalized" ELSE "NotYetFinalized"

Init ==
    /\ best \in {Left, Right}
    /\ depth \in 0..Len(best)
    /\ query \in {"G", "H", "A", "B", "X", "Y", "?"}
    /\ answer = Classify(best, depth, query)

Next == UNCHANGED <<best, depth, query, answer>>
S1 == ReportsFinal(query, SubSeq(best, 1, depth), answer)
===========================================================================
