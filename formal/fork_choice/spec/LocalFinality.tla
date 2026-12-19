-------------------------- MODULE LocalFinality --------------------------
EXTENDS Sequences, Naturals

\* L1 after activation. The new best chain runs from the root to the tip.
\* A valid snapshot is on this chain. Its common ancestor with the block
\* sigma steps behind the tip is the earlier of the two.
Candidate(chain, snapshot, sigma) ==
    LET cited == CHOOSE i \in 1..Len(chain) : chain[i] = snapshot
        buried == IF Len(chain) > sigma THEN Len(chain) - sigma ELSE 1
    IN IF cited <= buried THEN cited ELSE buried

\* No change of tip or no pointer means keep fin. Otherwise advance exactly
\* to the candidate if the old finalized hash is on its prefix.
LocalFinality(oldTip, chain, snapshot, sigma, before, after) ==
    IF oldTip = chain[Len(chain)] \/ snapshot = "-" THEN after = before
    ELSE LET n == Candidate(chain, snapshot, sigma)
             extends == \E i \in 1..n : chain[i] = before
         IN after = IF extends THEN chain[n] ELSE before
===========================================================================
