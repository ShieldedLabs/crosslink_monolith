--------------------------- MODULE RepairDraft ------------------------------
EXTENDS Naturals, Sequences, FiniteSets
\* Approved draft decisions 1-5 only, not adopted wire behavior. The two
\* abstract sources are already authenticated; their evidence still needs
\* independent validation. Compatibility/activation (#6) is deliberately absent.
\* Decisions 7/8 have a separate conditional finite-service model in RepairParts.
CONSTANT Fault
VARIABLES tick, source, delay, due, pending, requests, live, historical,
          hinted, hintAt, accepted, lateAccepted, rejected
vars == <<tick, source, delay, due, pending, requests, live, historical,
          hinted, hintAt, accepted, lateAccepted, rejected>>
Cap == 4
HandoffAt == 4
Horizon == 12
Init == /\ tick = 0 /\ source = 0 /\ delay = 1 /\ due = 0
        /\ pending = {} /\ requests = <<>>
        /\ live = TRUE /\ historical = FALSE
        /\ hinted = FALSE /\ hintAt = 0
        /\ accepted = FALSE /\ lateAccepted = FALSE /\ rejected = FALSE

\* A retained object's ownership changes atomically: never discard live bytes
\* before historical service owns the same complete verified evidence.
Clock == /\ tick' = tick + 1
         /\ live' = (tick + 1 < HandoffAt)
         /\ historical' = (tick + 1 >= HandoffAt /\ Fault # "Gap")

Request == /\ ~accepted /\ tick >= due
           /\ requests' = Append(requests, [at |-> tick, peer |-> source, wait |-> delay])
           /\ pending' = pending \cup {source}
           /\ source' = IF Fault = "SameSource" THEN source ELSE 1 - source
           /\ due' = tick + delay
           /\ delay' = IF Fault = "Uncapped" THEN 2 * delay
                       ELSE IF 2 * delay > Cap THEN Cap ELSE 2 * delay
           /\ UNCHANGED <<hinted, hintAt, accepted, lateAccepted, rejected>>

\* One small unavailable hint from source zero; the finite model's one hint
\* per window is an explicit rate bound. It is not proof of missing evidence.
Unavailable == /\ 0 \in pending /\ ~hinted
               /\ hinted' = TRUE /\ hintAt' = tick
               /\ pending' = pending \ {0}
               /\ due' = IF Fault = "Suppress" THEN Horizon + 1 ELSE due
               /\ UNCHANGED <<source, delay, requests, accepted, lateAccepted, rejected>>

\* An old request may still provide relevant complete verified evidence.
\* Its source is not the next selected source; a changed lease is not rejection.
LateVerified == /\ 1 \in pending /\ source # 1 /\ tick >= HandoffAt
                /\ (live \/ historical) /\ ~accepted
                /\ pending' = pending \ {1}
                /\ accepted' = (Fault # "RejectLate")
                /\ lateAccepted' = (Fault # "RejectLate")
                /\ UNCHANGED <<source, delay, due, requests, hinted, hintAt, rejected>>

\* Irrelevant or unverified bytes consume no retained evidence place.
\* The boolean accepted slot bounds verified evidence, independent of retries.
Reject == /\ ~rejected /\ rejected' = TRUE
          /\ UNCHANGED <<source, delay, due, pending, requests, hinted, hintAt,
                         accepted, lateAccepted>>
Idle == UNCHANGED <<source, delay, due, pending, requests, hinted, hintAt,
                   accepted, lateAccepted, rejected>>
Next == \/ /\ tick < Horizon /\ Clock
            /\ (Request \/ Unavailable \/ LateVerified \/ Reject \/ Idle)
        \/ /\ tick = Horizon /\ UNCHANGED vars
Spec == Init /\ [][Next]_vars
GapFree == live \/ historical
RetryCap == delay <= Cap
Rotating == \A i \in 2..Len(requests): requests[i].peer # requests[i-1].peer
\* Hint handling itself cannot move the retry deadline into the future.
HintDoesNotSuppress ==
    IF Len(requests) = 0 THEN due = 0
    ELSE LET last == requests[Len(requests)] IN due = last.at + last.wait
BoundedState == pending \subseteq {0, 1} /\ accepted \in BOOLEAN
\* Reachability controls must fail; these prevent vacuous safety checks.
NoLateWitness == ~lateAccepted
NoHintRetryWitness == ~(hinted /\ \E i \in 1..Len(requests):
                                      requests[i].at > hintAt /\ requests[i].peer = 1)
NoHistoricalWitness == ~(historical /\ lateAccepted)
NoRejectWitness == ~rejected

=============================================================================
