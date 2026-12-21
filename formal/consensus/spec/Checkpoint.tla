--------------------------- MODULE Checkpoint ---------------------------

\* P-066. Compare whole signing images as seen by a caller after recovery.
\* On the first write, "old" means no image exists yet.
AtomicCheckpoint(old, proposed, confirmed, recovered) ==
    IF confirmed THEN recovered = proposed
                 ELSE recovered \in {old, proposed}

=========================================================================
