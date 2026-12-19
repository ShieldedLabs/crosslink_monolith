--------------------------- MODULE StorageReplay ---------------------------
EXTENDS DurableFinality, Sequences, Naturals
CONSTANTS Rows, ProcessOnly
VARIABLES row, durable, committed

\* The first disk read establishes the starting point of the capture.
Init ==
    /\ row = 1
    /\ durable = Rows[1].marker
    /\ committed = Rows[1].marker

\* A write acknowledged without a sync survives a process exit, but it
\* provides no durability guarantee against a machine failure. Never
\* reset the expected marker to what the next process happens to read.
Next ==
    IF row = Len(Rows) THEN UNCHANGED <<row, durable, committed>>
    ELSE LET r == Rows[row]
         IN /\ row' = row + 1
            /\ committed' = IF r.event \in {"Synced", "Written"} THEN r.marker ELSE committed
            /\ durable' = IF r.event = "Synced" \/ (ProcessOnly /\ r.event = "Written")
                          THEN r.marker ELSE durable

ObservedL2 ==
    LET r == Rows[row]
    IN /\ (r.event \in {"Cache", "Notify"} => StoredBeforeReport(durable, r.marker))
       /\ (r.event = "Load" => KeptAcrossRestart(committed, r.marker))
============================================================================
