------------------------------ MODULE Reorg ------------------------------
EXTENDS Finality
CONSTANT Fault
VARIABLES phase, best, cited, fin, offered

\* A is decided but not yet locally final. The fork is at H.
Path == <<"G", "H", "A">>
Other == <<"G", "H", "B", "Y", "Z", "W">>
Return == <<"G", "H", "A", "X", "P", "Q", "R">>
Sigma == 1

\* The host tries the block one confirmation behind the tip. A successor
\* must strictly extend A. The faulty host compares heights alone.
Offer(chain) ==
    LET n == Len(chain) - Sigma
    IN IF n > Len(Path) /\ (Fault = "Offer" \/ Contains(SubSeq(chain, 1, n-1), "A"))
       THEN chain[n] ELSE "-"

Init ==
    /\ phase = "Before"
    /\ best = <<"G", "H", "A", "X", "P">>
    /\ cited = "-"
    /\ fin \in {"G", "H"}
    /\ offered = Offer(best)

Switch(stage, chain, citations) ==
    /\ phase' = stage
    /\ best' = chain
    /\ cited' \in citations
    /\ offered' = Offer(chain)
    /\ IF Fault = "Marker" /\ stage = "Away" THEN fin' = "B"
       ELSE LET bft == [prior |-> "-", path |-> Path, confirmed |-> <<>>, limit |-> 10]
            IN /\ fin' \in {"G", "H", "A", "B"}
               /\ LocalFinality(best[Len(best)], chain, cited', Sigma, fin, fin', bft)

Next ==
    CASE phase = "Before" ->
            Switch("Away", Other, IF Fault = "Citation" THEN {"B"} ELSE {"-", "G", "H"})
      [] phase = "Away" -> Switch("Back", Return, {"-", "A"})
      [] OTHER -> UNCHANGED <<phase, best, cited, fin, offered>>

R1 == ReorgBound(best, Path, cited, Sigma, fin, offered)
==========================================================================
