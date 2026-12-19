---------------------------- MODULE BestChain ----------------------------
EXTENDS Sequences, Naturals

\* F2. Both paths start at the same root. Each item is a block hash.
\* An eligible arrival must contain the old fin, when one exists.
\* The separate reorganization limit protects the prefix through the
\* block "limit" steps behind the incumbent tip.
Contains(path, block) ==
    \E i \in 1..Len(path) : path[i] = block

\* The strict work comparison models the node's tie policy. F2 delegates
\* that policy to Zcash fork choice. Ranks must preserve order and equality.
\* Check both directions. Keeping the old tip forever must fail too.
BestChain(old, incoming, oldWork, newWork, fin, limit, selected) ==
    LET allowed == Len(old) <= limit \/ Contains(incoming, old[Len(old) - limit])
        switch == /\ newWork > oldWork
                  /\ fin = "-" \/ Contains(incoming, fin)
                  /\ allowed
    IN selected = IF switch THEN incoming[Len(incoming)] ELSE old[Len(old)]
===========================================================================
