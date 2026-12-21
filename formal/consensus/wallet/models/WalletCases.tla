--------------------------- MODULE WalletCases ---------------------------
EXTENDS Wallet
VARIABLES marker, query, checkpoint, stamp, window

\* A compact independent truth table. A and B are siblings, X is unknown.
Path == <<"G","A","C">>
Ids == {"G","A","C","B","X"}
Depth == [G |-> 3, A |-> 2, C |-> 1, B |-> 0, X |-> 0]
Covered == [G |-> {"G"}, A |-> {"G","A"}, C |-> {"G","A","C"}]
Prefix == IF marker = "-" THEN {} ELSE Covered[marker]
View == [best |-> Path, fin |-> marker]

Init ==
    /\ marker \in {"-","G","A","C"}
    /\ query \in Ids
    /\ checkpoint \in Ids
    /\ stamp \in 7..13
    /\ window \in 0..2
Next == UNCHANGED <<marker, query, checkpoint, stamp, window>>

Class == IF query \in Prefix THEN "Final"
         ELSE IF Depth[query] > 0 THEN "Confirmed" ELSE "OffBest"
CorrectViews ==
    /\ BlockStatus(View, query) = Class
    /\ TxStatus(View, <<"B", query>>) = (IF Depth[query] = 0 THEN "NoBlock" ELSE Class)
    /\ TxStatus(View, <<>>) = "NoBlock"
    /\ Confirmations(Path, query) = Depth[query]
    /\ WalletTip(View, TRUE, marker)
    /\ WalletTip(View, FALSE, "C")
    /\ ReportsFinal(query, SubSeq(Path, 1, Position(Path, marker)),
                    IF Class = "Final" THEN "Finalized" ELSE Class)

Presentation ==
    /\ MayCallFinal(View, query, TRUE) = (Class = "Final")
    /\ WalletDisplay(Class, TRUE, Depth[query], Depth[query]) = (Class = "Final")
    /\ WalletDisplay(Class, FALSE, Depth[query], Depth[query])
    /\ ~WalletDisplay(Class, FALSE, Depth[query]+1, Depth[query])

\* A checkpoint at a suitable height on the wrong fork does not count.
\* Advancing the clock can revoke permission to disclose, without
\* changing the node's own finality.
Recency ==
    LET allowed == checkpoint \in Prefix /\ stamp \in (10-window)..(10+window)
    IN /\ Disclosure(View, checkpoint, stamp, 10, window, TRUE) = allowed
       /\ Disclosure(View, checkpoint, stamp, 10, window, FALSE)
       /\ ~Disclosure(View, checkpoint, stamp, 16, window, TRUE)
===========================================================================
