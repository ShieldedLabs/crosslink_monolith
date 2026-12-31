------------------------ MODULE DecisionIndependence ------------------------
EXTENDS Naturals, Sequences
\* F2 and L1. A new BFT decision arrives on its own. The eligible PoW
\* chains and all other fork-choice inputs stay the same during this step.
\* Compare exact PoW block hashes. "-" means no local finalized block yet.
DecisionOnly(bestBefore, finBefore, bestAfter, finAfter) ==
    /\ bestAfter = bestBefore
    /\ finAfter = finBefore

\* ## Branch feedback. Observed fresh proposal policy in the regtest fixture
\* Positions count from zero on the same best chain. This is the observed
\* 40-block construction cap, not an additional validity or signing rule.
\* A signature does not imply another subjective check at signing time.
FreshConstruction(previous, position, height, sigma, cap) ==
    /\ previous < position
    /\ position = IF previous + cap < height - sigma
                  THEN previous + cap ELSE height - sigma

\* Each value prevote and precommit needs its own current confirmed view.
\* A suffix starting at the candidate suffices for non-genesis snapshots.
ValueVote(chain, snapshot, sigma) ==
    /\ Len(chain) > sigma
    /\ chain[1] = snapshot

===========================================================================
