------------------------ MODULE DecisionIndependence ------------------------
\* F2 and L1. A new BFT decision arrives on its own. The eligible PoW
\* chains and all other fork-choice inputs stay the same during this step.
\* Compare exact PoW block hashes. "-" means no local finalized block yet.
DecisionOnly(bestBefore, finBefore, bestAfter, finAfter) ==
    /\ bestAfter = bestBefore
    /\ finAfter = finBefore
=============================================================================
