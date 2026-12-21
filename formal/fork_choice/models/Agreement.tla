---------------------------- MODULE Agreement ----------------------------
EXTENDS Finality
CONSTANT Fault
VARIABLES left, right, views

\* The siblings at one BFT height name A and B. Each node sees its own
\* snapshot, receives its TFC, then adds two blocks citing that TFC.
\* At depth one the snapshot is still shallow. At depth two it is confirmed.
Sigma == 2
Common == <<"G", "H", "I">>
Left == <<"G", "H", "I", "A", "X", "Z">>
Right == <<"G", "H", "I", "B", "Y", "W">>
Active == [prior |-> "-", path |-> <<>>, confirmed |-> <<>>, limit |-> 0]
Start == [step |-> 0, best |-> Common, fin |-> "G"]

Init ==
    /\ left = Start /\ right = Start
    /\ views = {[best |-> Common, finalized |-> <<"G">>]}

Advance(node, next, branch) ==
    LET step == node.step + 1
        best == SubSeq(branch, 1, IF step <= 2 THEN 4 ELSE step + 2)
        snapshot == branch[4]
        cited == IF step >= 3 THEN snapshot ELSE "-"
        depth == IF Fault = "Shallow" THEN Sigma - 1 ELSE Sigma
    IN \E i \in 1..Len(best) :
            /\ IF step = 2 /\ Fault = "CopyDecision" THEN best[i] = snapshot
               ELSE LocalFinality(node.best[Len(node.best)], best, cited, depth,
                                  node.fin, best[i], Active)
            /\ next = [step |-> step, best |-> best, fin |-> best[i]]
            /\ views' = views \cup {[best |-> best, finalized |-> SubSeq(best, 1, i)]}

Next ==
    \/ /\ left.step < 4 /\ Advance(left, left', Left) /\ UNCHANGED right
    \/ /\ right.step < 4 /\ Advance(right, right', Right) /\ UNCHANGED left
    \/ UNCHANGED <<left, right, views>>

C3 == PowProtectsFinality(views, Sigma)
==========================================================================
