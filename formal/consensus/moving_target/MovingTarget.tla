--------------------------- MODULE MovingTarget ---------------------------
EXTENDS Naturals
CONSTANTS MaxGap, MaxEpoch, MaxArrival, Service
VARIABLES epoch, tip, verified
state == <<epoch, tip, verified>>

\* P-090 throughput lemma. Each epoch supplies between zero and MaxArrival
\* new decisions. The receiver verifies as much of its coherent missing
\* prefix as possible, up to Service decisions in that same epoch. `Service`
\* is an assumption about actual guaranteed service, not a property of the
\* current runtime. This abstraction does not model forks, unavailable bodies,
\* invalid evidence or the private signing history needed to resume voting.
\* Gap recurrence: gap' = Max(0, gap + arrivals - Service). Thus a positive
\* gap decreases by at least Service - MaxArrival when Service > MaxArrival.
\* TLC checks one bounded instance and two failures of that premise.
Init == /\ epoch = 0
        /\ tip \in 0..MaxGap
        /\ verified = 0
Advance ==
    /\ epoch < MaxEpoch
    /\ \E arrivals \in 0..MaxArrival :
        LET newTip == tip + arrivals
        IN /\ tip' = newTip
           /\ verified' = IF verified + Service < newTip
                           THEN verified + Service ELSE newTip
    /\ epoch' = epoch + 1
Next == Advance \/ (epoch = MaxEpoch /\ UNCHANGED state)

TypeOK == /\ epoch \in 0..MaxEpoch
          /\ verified \in Nat
          /\ tip \in Nat
          /\ verified <= tip
\* With Service > MaxArrival, a positive gap shrinks on every epoch.
BoundedGap == tip - verified <= MaxGap
Drained == epoch < MaxEpoch \/ verified = tip
=============================================================================
