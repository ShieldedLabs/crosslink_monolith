------------------------------ MODULE Batch ------------------------------
EXTENDS Finality
CONSTANT Fault
VARIABLES chain, citations, sigma, markers

\* Start with an initialized marker. Extend one branch by up to four
\* blocks. Project valid TFC extension onto ordered snapshot positions.
Blocks == <<"G", "A", "B", "C", "D", "E", "F">>
Active == [prior |-> "-", path |-> <<>>, confirmed |-> <<>>, limit |-> 0]

Init ==
    /\ chain = SubSeq(Blocks, 1, 3)
    /\ citations = <<>>
    /\ sigma \in 0..4
    /\ markers \in {<<"G">>, <<"A">>, <<"B">>}

Allowed(c) ==
    IF Len(citations) = 0 THEN TRUE
    ELSE LET prev == citations[Len(citations)]
         IN IF prev = "-" THEN TRUE
            ELSE IF c = "-" THEN Fault = "Null"
            ELSE Fault = "Regress" \/
                 \E i \in 1..Len(chain) : chain[i] = c /\ Contains(SubSeq(chain, 1, i), prev)

Next ==
    IF chain = Blocks THEN UNCHANGED <<chain, citations, sigma, markers>>
    ELSE LET n == Len(chain)
         IN /\ chain' = Append(chain, Blocks[n + 1])
            /\ UNCHANGED sigma
            /\ \E c \in {"-"} \cup {chain[k] : k \in 1..n} :
                 /\ Allowed(c)
                 /\ citations' = Append(citations, c)
                 /\ \E k \in 1..n :
                      /\ LocalFinality(chain[n], chain', c, sigma,
                                       markers[Len(markers)], chain[k], Active)
                      /\ markers' = Append(markers, chain[k])

L4 == Len(citations) >= 2 => BatchEquivalent(chain, citations, sigma, markers)
==========================================================================
