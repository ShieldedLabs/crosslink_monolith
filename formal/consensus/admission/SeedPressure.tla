--------------------------- MODULE SeedPressure ---------------------------
EXTENDS Naturals, Sequences

\* Conditional capacity schedule, not a transport policy. Two independent
\* synthetic stages each hold four size units. One continuously requested
\* seed needs SeedUnits at each stage. Whole ordinary records have size 1 or
\* 2. A class minimum preserves one ordinary unit before ordinary service.
\* A decision either admits, reclaims one whole tail, waits, or (after seed
\* admission) serves one ordinary record. No arrivals or handshakes occur.
CONSTANTS Reserve, Borrow, Recall, SeedUnits
ASSUME /\ SeedUnits \in 1..4
       /\ Reserve \in BOOLEAN
       /\ Borrow \in BOOLEAN
       /\ Recall \in BOOLEAN
       /\ Borrow => Reserve
       /\ Recall => Borrow

Capacity == 4
SeedSize == SeedUnits
OrdinaryMin == 1
SeedBound == 6
OrdinaryBound == 7
Stages == {"Pending", "Outbound"}
RECURSIVE Units(_)
Units(q) == IF Len(q) = 0 THEN 0 ELSE Head(q) + Units(Tail(q))

\* Start with a class-minimum-preserving free seed place or a borrowed one.
ReservedQueues == {<<2>>, <<1, 1>>}
FullQueues == {<<2, 2>>, <<1, 2, 1>>, <<1, 1, 1, 1>>}

VARIABLES ordinary, pendingSeed, outboundSeed, ordinaryServed, opportunities
vars == <<ordinary, pendingSeed, outboundSeed, ordinaryServed, opportunities>>

Init ==
    /\ ordinary \in [Stages -> IF Reserve /\ ~Borrow
                              THEN ReservedQueues ELSE FullQueues]
    /\ pendingSeed = FALSE
    /\ outboundSeed = FALSE
    /\ ordinaryServed = FALSE
    /\ opportunities = 0

Active == IF pendingSeed THEN "Outbound" ELSE "Pending"
Free(s) == Capacity - Units(ordinary[s]) -
    (IF (s = "Pending" /\ pendingSeed) \/ (s = "Outbound" /\ outboundSeed)
     THEN SeedSize ELSE 0)

AdmitSeed ==
    /\ opportunities < OrdinaryBound
    /\ ~outboundSeed
    /\ Free(Active) >= SeedSize
    /\ pendingSeed' = (Active = "Pending")
    /\ outboundSeed' = (Active = "Outbound")
    /\ opportunities' = opportunities + 1
    /\ UNCHANGED <<ordinary, ordinaryServed>>

\* A whole-tail recall cannot violate the ordinary minimum. In particular,
\* a four-unit seed cannot coexist with one retained ordinary unit.
CanRecall(s) ==
    IF Len(ordinary[s]) = 0 THEN FALSE
    ELSE Units(ordinary[s]) - ordinary[s][Len(ordinary[s])] >= OrdinaryMin

\* One opportunity to remove one entire tail, never below the ordinary floor.
RecallOne ==
    /\ opportunities < OrdinaryBound
    /\ ~outboundSeed
    /\ Recall
    /\ Free(Active) < SeedSize
    /\ CanRecall(Active)
    /\ ordinary' = [ordinary EXCEPT ![Active] = SubSeq(@, 1, Len(@) - 1)]
    /\ opportunities' = opportunities + 1
    /\ UNCHANGED <<pendingSeed, outboundSeed, ordinaryServed>>

Wait ==
    /\ opportunities < OrdinaryBound
    /\ ~outboundSeed
    /\ Free(Active) < SeedSize
    /\ (~Recall \/ ~CanRecall(Active))
    /\ opportunities' = opportunities + 1
    /\ UNCHANGED <<ordinary, pendingSeed, outboundSeed, ordinaryServed>>

\* A separate conditional scheduling premise: the next decision after seed
\* admission processes a retained ordinary pending record. It does not prove
\* that a real dispatcher offers this turn under continuing arrivals.
ServeOrdinary ==
    /\ opportunities < OrdinaryBound
    /\ outboundSeed
    /\ ~ordinaryServed
    /\ Len(ordinary["Pending"]) > 0
    /\ ordinary' = [ordinary EXCEPT !["Pending"] = Tail(@)]
    /\ ordinaryServed' = TRUE
    /\ opportunities' = opportunities + 1
    /\ UNCHANGED <<pendingSeed, outboundSeed>>

AfterService ==
    /\ opportunities < OrdinaryBound
    /\ ordinaryServed
    /\ opportunities' = opportunities + 1
    /\ UNCHANGED <<ordinary, pendingSeed, outboundSeed, ordinaryServed>>

Done == opportunities = OrdinaryBound /\ UNCHANGED vars
Next == AdmitSeed \/ RecallOne \/ Wait \/ ServeOrdinary \/ AfterService \/ Done
Spec == Init /\ [][Next]_vars

TypeOK ==
    /\ ordinary \in [Stages -> Seq({1, 2})]
    /\ \A s \in Stages : Units(ordinary[s]) <= Capacity
    /\ pendingSeed \in BOOLEAN
    /\ outboundSeed \in BOOLEAN
    /\ ordinaryServed \in BOOLEAN
    /\ ~(pendingSeed /\ outboundSeed)
    /\ \A s \in Stages : Free(s) >= 0
    /\ opportunities \in 0..OrdinaryBound
OrdinaryRetainedUntilService ==
    ordinaryServed \/ (\A s \in Stages : Units(ordinary[s]) >= OrdinaryMin)
SeedWithinSix == opportunities = SeedBound => outboundSeed
SeedWithinFive == opportunities = SeedBound - 1 => outboundSeed
OrdinaryWithinSeven == opportunities = OrdinaryBound => ordinaryServed
=============================================================================
