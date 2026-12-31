--------------------------- MODULE SeedCapacity ---------------------------
EXTENDS Naturals

\* Conditional capacity experiment for one eligible, continuously requested
\* seed key. Pending and outbound each have two synthetic slots. One place
\* per stage may be reserved, borrowed, or recalled as separate premises.
\* Each opportunity makes exactly one capacity decision. A pending seed holds
\* its place until outbound admission; no handshake or delivery is modeled.
CONSTANTS Reserve, Borrow, Recall
ASSUME /\ Reserve \in BOOLEAN
       /\ Borrow \in BOOLEAN
       /\ Recall \in BOOLEAN
       /\ Borrow => Reserve
       /\ Recall => Borrow

Capacity == 2
Bound == 4
Stages == {"Pending", "Outbound"}
VARIABLES ordinary, pendingSeed, outboundSeed, opportunities
vars == <<ordinary, pendingSeed, outboundSeed, opportunities>>

Init ==
    /\ ordinary = [s \in Stages |-> IF Reserve /\ ~Borrow THEN 1 ELSE Capacity]
    /\ pendingSeed = FALSE
    /\ outboundSeed = FALSE
    /\ opportunities = 0

Active == IF pendingSeed THEN "Outbound" ELSE "Pending"

Admit ==
    /\ opportunities < Bound
    /\ ~outboundSeed
    /\ ordinary[Active] < Capacity
    /\ pendingSeed' = (Active = "Pending")
    /\ outboundSeed' = (Active = "Outbound")
    /\ opportunities' = opportunities + 1
    /\ UNCHANGED ordinary

Reclaim ==
    /\ opportunities < Bound
    /\ ~outboundSeed
    /\ Recall
    /\ ordinary[Active] = Capacity
    /\ ordinary' = [ordinary EXCEPT ![Active] = @ - 1]
    /\ opportunities' = opportunities + 1
    /\ UNCHANGED <<pendingSeed, outboundSeed>>

Wait ==
    /\ opportunities < Bound
    /\ ~outboundSeed
    /\ ordinary[Active] = Capacity
    /\ ~Recall
    /\ opportunities' = opportunities + 1
    /\ UNCHANGED <<ordinary, pendingSeed, outboundSeed>>

AfterAdmit ==
    /\ opportunities < Bound
    /\ outboundSeed
    /\ opportunities' = opportunities + 1
    /\ UNCHANGED <<ordinary, pendingSeed, outboundSeed>>

Done == opportunities = Bound /\ UNCHANGED vars
Next == Admit \/ Reclaim \/ Wait \/ AfterAdmit \/ Done
Spec == Init /\ [][Next]_vars

TypeOK ==
    /\ ordinary \in [Stages -> 0..Capacity]
    /\ pendingSeed \in BOOLEAN
    /\ outboundSeed \in BOOLEAN
    /\ opportunities \in 0..Bound
    /\ ordinary["Pending"] + (IF pendingSeed THEN 1 ELSE 0) <= Capacity
    /\ ordinary["Outbound"] + (IF outboundSeed THEN 1 ELSE 0) <= Capacity
    /\ ~(pendingSeed /\ outboundSeed)

SeedWithinBound == opportunities = Bound => outboundSeed
ReservedWithinTwo == opportunities = 2 => outboundSeed
=============================================================================
