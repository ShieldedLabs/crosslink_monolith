------------------------- MODULE WalletResponse -------------------------
EXTENDS Wallet
CONSTANT SplitRead
VARIABLES query, chainRead, markerRead

Old == [best |-> <<"G", "A", "C">>, fin |-> "G"]
New == [best |-> <<"G", "B", "D">>, fin |-> "B"]
At(i) == IF i = 1 THEN Old ELSE New
Queries == {"G", "A", "B", "X", "T", "U", "M"}
IsTx(q) == q \in {"T", "U", "M"}
Hits(q) == CASE q = "T" -> <<"A", "B">>
             [] q = "U" -> <<"A">>
             [] OTHER -> <<>>

\* The public reply carries identities, status and confirmation depth.
\* Include the selected occurrence of a transaction, which may differ
\* across a reorganization even when its transaction ID does not.
Output(v, q) ==
    LET b == IF IsTx(q) THEN ContainingBlock(v.best, Hits(q)) ELSE q
    IN [tip |-> v.best[Len(v.best)], fin |-> v.fin,
        block |-> b,
        status |-> IF IsTx(q) THEN TxStatus(v, Hits(q)) ELSE BlockStatus(v, b),
        depth |-> Confirmations(v.best, b)]

Init ==
    /\ query \in Queries
    /\ chainRead \in {1, 2}
    /\ markerRead \in IF SplitRead THEN {1, 2} ELSE {chainRead}
Next == UNCHANGED <<query, chainRead, markerRead>>

Reply == Output([best |-> At(chainRead).best, fin |-> At(markerRead).fin], query)
\* Both views are within this call's interval. A response must match one
\* complete view, including the transaction occurrence and depth.
CoherentResponse == \E i \in {1, 2} : Reply = Output(At(i), query)
===========================================================================
