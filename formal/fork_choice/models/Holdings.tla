--------------------------- MODULE Holdings ---------------------------
EXTENDS Finality
CONSTANT Fault
VARIABLES before, cited, sigma, stopped, leftFin, rightFin

\* Both tips cite a shared ancestor TFC or have a null pointer.
\* The two newer sibling TFCs have snapshots A and B respectively.
Best == <<"G", "H", "A", "B", "X", "Y">>
Update(held, result) ==
    LET bft == [prior |-> IF stopped THEN "H" ELSE "-",
                path |-> SubSeq(Best, 1, IF held = "A" THEN 3 ELSE 4),
                confirmed |-> <<>>, limit |-> 6]
        target == IF Fault = "Latest" THEN held ELSE cited
    IN LocalFinality("X", Best, target, sigma, before, result, bft)

Init ==
    /\ before \in {"G", "H"}
    /\ cited \in {"-", "G", "H"}
    /\ sigma \in 1..5
    /\ stopped \in BOOLEAN
    /\ leftFin \in {"G", "H", "A", "B"}
    /\ rightFin \in {"G", "H", "A", "B"}
    /\ Update("A", leftFin) /\ Update("B", rightFin)

Next == UNCHANGED <<before, cited, sigma, stopped, leftFin, rightFin>>

View(result) ==
    [before |-> before, oldTip |-> "X", best |-> Best, cited |-> cited,
     sigma |-> sigma, stopped |-> stopped, fin |-> result]

C2 == HoldingsIndependent(View(leftFin), View(rightFin))
=======================================================================
