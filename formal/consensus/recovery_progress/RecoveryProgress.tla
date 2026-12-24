------------------------- MODULE RecoveryProgress -------------------------
EXTENDS Naturals

CONSTANTS Target, LiveEnd, HistoricalStart, ExactBound,
          ContinuityMatches, HistoryCapable, PrivateAvailable,
          RosterCorrect, LocksRestored, Halted, GuardHandover,
          UseSuffixHandover, UseSyncShortcut, UseCertShortcut, OmitReadyGate,
          Service, MaxArrival,
          SeatCount, RotationStart, HonestSeats, AvailableSeats, OverlapRounds
ASSUME /\ Target \in Nat \ {0}
       /\ LiveEnd \in 0..Target
       /\ HistoricalStart \in 1..Target
       /\ ExactBound \subseteq 1..Target
       /\ OmitReadyGate \in {"none", "roster", "locks", "private", "halt"}
       /\ Service \in Nat /\ MaxArrival \in Nat
       /\ SeatCount \in Nat \ {0} /\ RotationStart \in Nat
       /\ HonestSeats \subseteq 1..SeatCount
       /\ AvailableSeats \subseteq 1..SeatCount
       /\ OverlapRounds \subseteq 0..(SeatCount - 1)

Slots == 1..Target
VARIABLES body, cert, verified, mode, interrupted, liveOn, historyOn,
          historicalChecked,
          privateRestored, syncFlag, voted, unsafeVote, badBodyUsed, badCertUsed
state == <<body, cert, verified, mode, interrupted, liveOn, historyOn,
           historicalChecked,
           privateRestored, syncFlag, voted, unsafeVote, badBodyUsed, badCertUsed>>

\* One fixed target. Source coverage and fair delivery are assumptions about
\* reachable holders, not observations of node service. A "valid" body means
\* its exact commitment was checked. An "exact" certificate matches a bound
\* identity; "sufficient" evidence works only where no identity is bound.
Available(i) == (liveOn /\ i <= LiveEnd) \/
                (historyOn /\ i \in historicalChecked)
CertOK(i) == cert[i] = "exact" \/
             (i \notin ExactBound /\ cert[i] = "sufficient")
\* Service is an assumed guaranteed count of verified recoveries per epoch,
\* not a measured runtime rate. Positive service suffices for a fixed target;
\* Service > MaxArrival is separately required to drain a moving target.
FixedService == Service > 0
MovingCapacity == Service > MaxArrival
\* Visiting an honest seat is insufficient if that proposer is not reachable
\* during the overlapping rounds. Availability is an independent premise.
RotationOverlap == \E r \in OverlapRounds :
                     ((RotationStart + r) % SeatCount) + 1
                         \in HonestSeats \cap AvailableSeats
\* These four independent premises gate voting AFTER public verification.
\* OmitReadyGate is a test-only mutation: controls omit exactly one gate.
Ready == /\ mode = "active" /\ verified = Target
         /\ privateRestored /\ RosterCorrect /\ LocksRestored /\ ~Halted
VoteReady == /\ mode = "active" /\ verified = Target
             /\ (OmitReadyGate = "private" \/ privateRestored)
             /\ (OmitReadyGate = "roster" \/ RosterCorrect)
             /\ (OmitReadyGate = "locks" \/ LocksRestored)
             /\ (OmitReadyGate = "halt" \/ ~Halted)

Init == /\ body = [i \in Slots |-> "missing"]
        /\ cert = [i \in Slots |-> "missing"]
        /\ verified = 0 /\ mode = "active" /\ interrupted = FALSE
        /\ liveOn = TRUE /\ historyOn = FALSE /\ historicalChecked = {}
        /\ privateRestored = FALSE /\ syncFlag = FALSE
        /\ voted = FALSE /\ unsafeVote = FALSE
        /\ badBodyUsed = {} /\ badCertUsed = {}

StartHistory == /\ HistoryCapable /\ liveOn /\ ~historyOn
                /\ historyOn' = TRUE
                /\ UNCHANGED <<body, cert, verified, mode, interrupted, liveOn,
                                historicalChecked, privateRestored, syncFlag, voted, unsafeVote,
                                badBodyUsed, badCertUsed>>
\* This abstract step assumes historical storage has retained and checked
\* the committed body bytes AND required evidence for this decision. Checking
\* a receiver's current suffix alone would leave earlier decisions unavailable
\* to a different receiver that starts recovering after the live source retires.
CheckHistorical(i) == /\ historyOn /\ i >= HistoricalStart
                      /\ i \notin historicalChecked
                      /\ historicalChecked' = historicalChecked \cup {i}
                      /\ UNCHANGED <<body, cert, verified, mode, interrupted,
                                      liveOn, historyOn, privateRestored, syncFlag,
                                      voted, unsafeVote, badBodyUsed, badCertUsed>>
RetireLive == /\ liveOn /\ historyOn
              /\ (GuardHandover =>
                    IF UseSuffixHandover
                    THEN \A i \in (verified + 1)..LiveEnd :
                             i \in historicalChecked
                    ELSE \A i \in 1..LiveEnd : i \in historicalChecked)
              /\ liveOn' = FALSE
              /\ UNCHANGED <<body, cert, verified, mode, interrupted, historyOn,
                              historicalChecked,
                              privateRestored, syncFlag, voted, unsafeVote,
                              badBodyUsed, badCertUsed>>

ReceiveBody(i) == /\ mode = "active" /\ Available(i) /\ FixedService
                  /\ body[i] # "valid"
                  /\ body' = [body EXCEPT ![i] = "valid"]
                  /\ UNCHANGED <<cert, verified, mode, interrupted, liveOn,
                                  historyOn, historicalChecked, privateRestored, syncFlag, voted,
                                  unsafeVote, badBodyUsed, badCertUsed>>
ReceiveBadBody(i) == /\ mode = "active" /\ Available(i)
                     /\ body[i] # "valid" /\ i \notin badBodyUsed
                     /\ body' = [body EXCEPT ![i] = "invalid"]
                     /\ badBodyUsed' = badBodyUsed \cup {i}
                     /\ UNCHANGED <<cert, verified, mode, interrupted, liveOn,
                                     historyOn, historicalChecked, privateRestored, syncFlag, voted,
                                     unsafeVote, badCertUsed>>
ReceiveCert(i) == /\ mode = "active" /\ Available(i)
                  /\ FixedService /\ ~CertOK(i)
                  /\ cert' = [cert EXCEPT ![i] =
                                IF i \in ExactBound THEN "exact" ELSE "sufficient"]
                  /\ UNCHANGED <<body, verified, mode, interrupted, liveOn,
                                  historyOn, historicalChecked, privateRestored, syncFlag, voted,
                                  unsafeVote, badBodyUsed, badCertUsed>>
ReceiveBadCert(i) == /\ mode = "active" /\ Available(i) /\ ~CertOK(i)
                     /\ i \notin badCertUsed
                     /\ cert' = [cert EXCEPT ![i] =
                                   IF i \in ExactBound THEN "sufficient"
                                   ELSE "invalid"]
                     /\ badCertUsed' = badCertUsed \cup {i}
                     /\ UNCHANGED <<body, verified, mode, interrupted, liveOn,
                                     historyOn, historicalChecked, privateRestored, syncFlag, voted,
                                     unsafeVote, badBodyUsed>>

Verify == /\ mode = "active" /\ verified < Target
          /\ body[verified + 1] = "valid"
          /\ (IF UseCertShortcut
              THEN cert[verified + 1] \in {"exact", "sufficient"}
              ELSE CertOK(verified + 1))
          /\ verified' = verified + 1
          /\ UNCHANGED <<body, cert, mode, interrupted, liveOn, historyOn,
                          historicalChecked,
                          privateRestored, syncFlag, voted, unsafeVote,
                          badBodyUsed, badCertUsed>>
Interrupt == /\ mode = "active" /\ ~interrupted
             /\ mode' = "stopped" /\ interrupted' = TRUE
             /\ privateRestored' = FALSE /\ syncFlag' = FALSE
             /\ body' = IF verified < Target
                         THEN [body EXCEPT ![verified + 1] = "missing"]
                         ELSE body
             /\ cert' = IF verified < Target
                         THEN [cert EXCEPT ![verified + 1] = "missing"]
                         ELSE cert
             /\ UNCHANGED <<verified, liveOn, historyOn, historicalChecked, voted, unsafeVote,
                             badBodyUsed, badCertUsed>>
Restart == /\ mode = "stopped" /\ ContinuityMatches
           /\ mode' = "active"
           /\ UNCHANGED <<body, cert, verified, interrupted, liveOn, historyOn,
                           historicalChecked,
                           privateRestored, syncFlag, voted, unsafeVote,
                           badBodyUsed, badCertUsed>>
MarkDiverged == /\ mode = "stopped" /\ ~ContinuityMatches
                /\ mode' = "diverged"
                /\ UNCHANGED <<body, cert, verified, interrupted, liveOn,
                                historyOn, historicalChecked, privateRestored, syncFlag, voted,
                                unsafeVote, badBodyUsed, badCertUsed>>
RestorePrivate == /\ mode = "active" /\ PrivateAvailable
                  /\ ~privateRestored
                  /\ privateRestored' = TRUE
                  /\ UNCHANGED <<body, cert, verified, mode, interrupted,
                                  liveOn, historyOn, historicalChecked, syncFlag, voted, unsafeVote,
                                  badBodyUsed, badCertUsed>>
SetSyncFlag == /\ mode = "active" /\ ~syncFlag
               /\ syncFlag' = TRUE
               /\ UNCHANGED <<body, cert, verified, mode, interrupted,
                               liveOn, historyOn, historicalChecked, privateRestored, voted,
                               unsafeVote, badBodyUsed, badCertUsed>>
Vote == /\ ~voted
        /\ RotationOverlap
        /\ (IF UseSyncShortcut THEN syncFlag ELSE VoteReady)
        /\ voted' = TRUE /\ unsafeVote' = ~Ready
        /\ UNCHANGED <<body, cert, verified, mode, interrupted,
                        liveOn, historyOn, historicalChecked, privateRestored, syncFlag,
                        badBodyUsed, badCertUsed>>
\* Always allow idle time; weak fairness, not a deadlock, must expose
\* failed progress when service or an overlapping honest turn is absent.
Idle == UNCHANGED state

Next == StartHistory \/ RetireLive \/ Verify \/ Interrupt \/ Restart \/
        MarkDiverged \/ RestorePrivate \/ SetSyncFlag \/ Vote \/ Idle \/
        (\E i \in Slots : CheckHistorical(i) \/ ReceiveBody(i) \/ ReceiveBadBody(i) \/
                         ReceiveCert(i) \/ ReceiveBadCert(i))
FairRecovery == WF_state(StartHistory) /\ WF_state(RetireLive)
        /\ WF_state(Restart) /\ WF_state(MarkDiverged)
        /\ WF_state(RestorePrivate) /\ WF_state(Verify) /\ WF_state(Vote)
        /\ \A i \in Slots : WF_state(CheckHistorical(i)) /\
                             WF_state(ReceiveBody(i)) /\ WF_state(ReceiveCert(i))
Spec == Init /\ [][Next]_state /\ FairRecovery

TypeOK == /\ body \in [Slots -> {"missing", "invalid", "valid"}]
          /\ cert \in [Slots -> {"missing", "invalid", "sufficient", "exact"}]
          /\ verified \in 0..Target
          /\ mode \in {"active", "stopped", "diverged"}
          /\ historicalChecked \subseteq HistoricalStart..Target
          /\ badBodyUsed \subseteq Slots /\ badCertUsed \subseteq Slots
CoherentPrefix == \A i \in 1..verified : body[i] = "valid" /\ CertOK(i)
Gapless == \A i \in (verified + 1)..Target : Available(i)
HistoricalHandover == ~liveOn =>
                      (\A i \in 1..LiveEnd : i \in historicalChecked)
\* Conditional composition hooks; no premise is established by node measurements.
MovingCapacityPremise == MovingCapacity
RotationPremise == RotationOverlap
NoUnsafeVote == ~unsafeVote
\* In missing-gate fixtures, every fair run must still check the public prefix
\* and reach a state in which voting is not authorized; this is not merely a
\* safety assertion on traces that never complete verification.
EventuallyVerifiedButNotReady == <> (verified = Target /\ ~Ready /\ ~voted)
NoDivergedVote == mode = "diverged" => ~Ready
EventuallyVerified == <> (verified = Target)
EventuallyVoted == <> voted
EventuallyDiverged == <> (mode = "diverged")
EventuallyRetired == <> ~liveOn
=============================================================================
