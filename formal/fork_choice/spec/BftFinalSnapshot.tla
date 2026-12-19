------------------------- MODULE BftFinalSnapshot -------------------------
\* B1. The newest decided TFC names its snapshot by the parent hash of
\* its first carried PoW header. For chain-derived genesis this is h1.
\* The chain reader and the published tip must identify the same block,
\* even if it is off the best chain. Compare exact hashes.
SnapshotMatches(newestTFC, firstParent, chainSnapshot, publishedTFC, publishedSnapshot) ==
    /\ chainSnapshot = firstParent
    /\ publishedTFC = newestTFC
    /\ publishedSnapshot = firstParent
===========================================================================
