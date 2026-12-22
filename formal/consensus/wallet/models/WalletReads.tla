--------------------------- MODULE WalletReads ---------------------------
EXTENDS Wallet
CONSTANT SplitRead
VARIABLES change, first, lookup, last, occurrences

\* The writer can update fin before it publishes the new selected chain.
\* Exercise a reorg with the marker on the new fork, a common-prefix
\* advance, no marker change, and extension without a reorg.
Old == <<"G","A","C">>
New == <<"G","B","D","E">>
Moves == { [best |-> New, fin |-> "B"], [best |-> New, fin |-> "G"],
           [best |-> New, fin |-> "-"], [best |-> Append(Old,"E"), fin |-> "C"] }

At(i) == [best |-> IF i < 3 THEN Old ELSE change.best,
          fin |-> IF i = 1 THEN "-" ELSE change.fin]
Usable(v) == v.fin = "-" \/ FinalizedPrefix(v.best, v.fin)

\* Enumerate the order of the marker reads around the inclusion lookup.
\* A request that retries or returns a service error makes no assertion.
Init ==
    /\ change \in Moves
    /\ first \in 1..3
    /\ lookup \in first..3
    /\ last \in lookup..3
    /\ occurrences \in {<<>>, <<"G">>, <<"A">>, <<"C">>, <<"B">>, <<"A","D">>}
Next == UNCHANGED <<change, first, lookup, last, occurrences>>

Read == [best |-> At(lookup).best, fin |-> At(last).fin]
During == SelectSeq([i \in 1..(last-first+1) |-> At(first+i-1)], Usable)
Returns == SplitRead \/ (At(first).fin = At(last).fin /\ Usable(Read))

\* With a split read, an A-only transaction and a marker on B at
\* the same height can produce a false final classification.
Coherent ==
    (Returns /\ ContainingBlock(Read.best, occurrences) # "-")
    => OneMoment(During, Read.best[Len(Read.best)], Read.fin)

\* Check the actual height comparison against membership in a real
\* finalized prefix. An equal-height sibling cannot authorize the answer.
NoFalseFinal ==
    LET b == ContainingBlock(Read.best, occurrences)
        h == IF b = "G" THEN 0 ELSE IF b \in {"A","B"} THEN 1 ELSE 2
        m == IF Read.fin = "G" THEN 0 ELSE IF Read.fin = "B" THEN 1 ELSE 2
        final == b # "-" /\ Read.fin # "-" /\ h <= m
    IN (Returns /\ final)
       => \E i \in 1..Len(During) : MayCallFinal(During[i], b, TRUE)
===========================================================================
