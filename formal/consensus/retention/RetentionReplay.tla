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

LiveAllocations ==
    LET r == ObservationsByIndex[index]
    IN r.event = "Body" /\ r.site # "Fixture" =>
        LiveBodyAllocation(r.site, r.roles, r.intent, r.published, r.result)

RetainedReferences ==
    LET r == ObservationsByIndex[index]
    IN r.event \notin {"Body", "Certificate"} =>
        /\ ReferenceIntegrity(r)
        /\ r.event \in {"Write", "Copy"} => SlotState(r.bodies[r.written]) = "Reserved"
        /\ r.event = "Install" => SlotState(r.bodies[r.written]) = "Complete"
==========================================================================
