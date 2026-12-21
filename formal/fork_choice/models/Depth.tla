------------------------------ MODULE Depth ------------------------------
EXTENDS Finality, TLC

\* A 249-block incumbent above genesis and an alternative tip at height
\* 250. The work comparison is an independent input. #79 does not yet
\* specify what to do with a preferred chain beyond rollback capacity.
VARIABLES forkHeight, finHeight, preferred, evidence
Init == /\ forkHeight \in {99, 100, 120, 149, 150, 151, 180}
        /\ finHeight \in {100, 180}
        /\ preferred \in BOOLEAN
        /\ evidence \in {"shared", "missing", "decided", "confirmed"}
Next == UNCHANGED <<forkHeight, finHeight, preferred, evidence>>

Old == [i \in 1..250 |-> ToString(i)]
Other == [i \in 1..251 |-> IF i <= forkHeight + 1 THEN Old[i] ELSE ToString(i + 1000)]
Shared == SubSeq(Old, 1, 101)
Side == SubSeq(Other, 1, forkHeight + 2)

\* Compute expectations by counting replacements. The production
\* predicates instead compare ancestor identities at the rollback floor.
DepthBoundary ==
    LET deep == 249 - forkHeight > 99
        keep == deep \/ finHeight > forkHeight \/ ~preferred
        selected == IF keep THEN Old[250] ELSE Other[251]
        bft == [limit |-> 99, prior |-> "-",
                path |-> CASE evidence = "decided" -> Side
                           [] evidence = "missing" -> <<>>
                           [] OTHER -> Shared,
                confirmed |-> IF evidence = "confirmed" THEN Side ELSE <<>>]
    IN /\ BestChain(Old, Other, preferred, Old[finHeight + 1], 99, selected)
       /\ BeyondLimit(Old, Other, 99) = deep
       /\ CanFollowBFT(Old, bft) =
            ~(deep /\ evidence \in {"decided", "confirmed"})
===========================================================================
