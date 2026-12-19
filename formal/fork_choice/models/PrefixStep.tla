----------------------------- MODULE PrefixStep -----------------------------
EXTENDS Finality
CONSTANT Fault
VARIABLES previous, path, best, before, cited, sigma, stopped, fin

\* Check the induction step over every prefix of two possible histories.
\* G is the roster block. At activation fin and the genesis snapshot are G.
Branches == {<<"G","H","A","X">>, <<"G","H","B","Y">>}
Prefixes(p) == {SubSeq(p, 1, i) : i \in 1..Len(p)}
Paths == UNION {Prefixes(p) : p \in Branches}
Blocks(p) == {p[i] : i \in 1..Len(p)}

Init ==
    /\ path \in Paths
    /\ previous \in Prefixes(path)                 \* Linearity and agreement
    /\ before \in Blocks(previous)                 \* induction hypothesis
    /\ best \in {p \in Paths : Contains(p, before)} \* F2
    /\ cited \in {"-"} \cup (Blocks(best) \cap Blocks(path))
    /\ sigma \in 0..4
    /\ stopped \in BOOLEAN
    /\ fin \in Blocks(best)
    /\ CASE Fault = "Sibling" /\ path = <<"G","H","B">> /\ best = <<"G","H","A">>
                -> fin = "A"
          [] Fault = "Beyond" /\ path = <<"G","H">> /\ best = <<"G","H","A">>
                -> fin = "A"
          [] OTHER ->
               \* Abstract any previous stop by its recorded block. This
               \* induction step ranges over both outcomes of B4.
               LET bft == [prior |-> IF stopped THEN "conflict" ELSE "-",
                           path |-> path, confirmed |-> <<>>, limit |-> Len(best)]
               IN LocalFinality("-", best, cited, sigma, before, fin, bft)

\* Each initial state is an entire step. An unchanged tip is covered by
\* the no-citation case, which also preserves the marker.
Next == UNCHANGED <<previous, path, best, before, cited, sigma, stopped, fin>>
B2 == FinalizedAncestor(fin, path)
=============================================================================
