------------------------- MODULE RetentionReplay -------------------------
EXTENDS Retention
CONSTANT ObservationsByIndex
VARIABLE index
Init == index \in DOMAIN ObservationsByIndex
Next == UNCHANGED index

AllocationResults ==
    LET r == ObservationsByIndex[index]
    IN r.event \in {"Body", "Certificate"} =>
        PoolBound(r.event, r.roles, r.intent, r.published, r.result)

RetainedReferences ==
    LET r == ObservationsByIndex[index]
    IN r.event \in {"Commit", "Restore"} => ReferenceIntegrity(r)
==========================================================================
