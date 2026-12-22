------------------------- MODULE CheckpointReplay ------------------------
EXTENDS Checkpoint

\* One independent crash per row. Equal image IDs mean byte-for-byte equality.
\* Include the simulator case and step in a counterexample.
CONSTANT Cases
VARIABLES index, row
Init == /\ index \in DOMAIN Cases
        /\ row = Cases[index]
Next == UNCHANGED <<index, row>>

RestoredCheckpoint ==
    AtomicCheckpoint(row.old, row.proposed, row.confirmed, row.recovered)
==========================================================================
