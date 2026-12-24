--------------------------- MODULE MovingTarget ---------------------------
EXTENDS Naturals
CONSTANTS MaxGap, MaxEpoch, MaxArrival, Service, AvailableEpochs
ASSUME AvailableEpochs \subseteq 1..MaxEpoch
VARIABLES epoch, tip, verified
state == <<epoch, tip, verified>>

\* P-090 throughput lemma. Each epoch supplies between zero and MaxArrival
\* new decisions. The receiver verifies as much of its coherent missing
\* prefix as possible, up to Service decisions in each available epoch.
\* `AvailableEpochs` assumes ALL needed checked bodies and evidence can be
\* served during those epochs, as in recovery_progress's checked historical
\* handover; an unavailable epoch gives zero checked service even if nominal
\* Service > arrivals. These are synthetic premises, not runtime observations.
\* In available epochs only, gap' = Max(0, gap + arrivals - Service). A
\* positive gap then decreases by at least Service - MaxArrival when Service
\* > MaxArrival. A finite outage may be recoverable given enough later epochs.
\* No forks, invalid evidence, queues, or private signing history are modeled.
Init == /\ epoch = 0
        /\ tip \in 0..MaxGap
        /\ verified = 0
Advance ==
    /\ epoch < MaxEpoch
    /\ \E arrivals \in 0..MaxArrival :
        LET newTip == tip + arrivals
            checked == IF epoch + 1 \in AvailableEpochs THEN Service ELSE 0
        IN /\ tip' = newTip
           /\ verified' = IF verified + checked < newTip
                           THEN verified + checked ELSE newTip
    /\ epoch' = epoch + 1
Next == Advance \/ (epoch = MaxEpoch /\ UNCHANGED state)

TypeOK == /\ epoch \in 0..MaxEpoch
          /\ verified \in Nat
          /\ tip \in Nat
          /\ verified <= tip
\* With Service > MaxArrival, a positive gap shrinks on every epoch.
BoundedGap == tip - verified <= MaxGap
Drained == epoch < MaxEpoch \/ verified = tip
CapacityPremise == Service > MaxArrival
ContinuousAvailabilityPremise == AvailableEpochs = 1..MaxEpoch
=============================================================================
