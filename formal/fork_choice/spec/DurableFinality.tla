-------------------------- MODULE DurableFinality --------------------------
\* Rule L2. A marker identifies the exact block (height and hash).
\* "-" means that no block has been finalized yet.
\*
\* What a reader can see in the cache or a notification must already
\* be on durable storage. A pending write is insufficient.
StoredBeforeReport(durable, reported) ==
    /\ reported # "-"
    /\ reported = durable

\* Restart must read back the last committed marker, even if the node
\* crashed after committing it but before reporting it.
KeptAcrossRestart(committed, restored) ==
    restored = committed
============================================================================
