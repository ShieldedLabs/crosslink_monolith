------------------------------- MODULE Pull --------------------------------
EXTENDS RoundProgress, Voting

\* One height, four equal seats. Seat 1 is behind. Seat 2 can supply either
\* entry votes for round 2 or three precommits for round 1. A bare entry from
\* seat 2 alone cannot witness round 2. Every frame is processed separately.
CONSTANT Fault
ASSUME Target = 2
VARIABLES bridge, phase, delay, failures, wire, timer, beat
state == <<bridge, phase, delay, failures, wire, round, timer, beat>>
Weights == <<1, 1, 1, 1>>
Entry(i) == [signer |-> i, round |-> 2, phase |-> "E"]
Precommit(i) == [signer |-> i, round |-> 1, phase |-> "C"]
Frame ==
    IF Fault = "Bare" THEN <<Entry(2)>>
    ELSE IF bridge = "Jump" THEN <<Entry(2), Entry(3), Entry(4)>>
    ELSE <<Entry(2), Precommit(2), Precommit(3), Precommit(4)>>

Init ==
    /\ bridge \in {"Jump", "Timeout"}
    /\ phase = "Idle" /\ delay = 0 /\ failures = 0
    /\ wire = "Empty" /\ round = 0 /\ timer = 0 /\ beat = FALSE

\* One tick per lease. Expiry clears the nomination. A retry after k failures
\* waits 2^min(k,6) ticks. The counter saturates because larger counts give
\* identical behaviour with one source. A fresh lease permits one new offer.
Status ==
    /\ round = 0 /\ phase = "Idle" /\ delay = 0
    /\ phase' = "Selected"
    /\ UNCHANGED <<bridge, delay, failures, wire, round, timer, beat>>

Request ==
    /\ phase = "Selected" /\ phase' = "Requested"
    /\ UNCHANGED <<bridge, delay, failures, wire, round, timer, beat>>

Offer ==
    /\ phase = "Requested" /\ wire = "Empty"
    /\ phase' = "Served" /\ wire' = "Sent"
    /\ UNCHANGED <<bridge, delay, failures, round, timer, beat>>

\* The slot can hold a late response even after the nomination has expired.
Deliver ==
    /\ wire = "Sent" /\ wire' = "Ready"
    /\ UNCHANGED <<bridge, phase, delay, failures, round, timer, beat>>

Lose ==
    /\ wire # "Empty" /\ wire' = "Empty"
    /\ UNCHANGED <<bridge, phase, delay, failures, round, timer, beat>>

\* Apply rule 11, then check the precommits at the resulting round (rule 9).
\* Only one complete reply is needed. Stop requesting once the gap is bridged.
Process ==
    /\ wire = "Ready" /\ wire' = "Empty"
    /\ round' \in 0..2
    /\ WeightedPacketJump(Weights, 1, round, Frame, round')
    /\ timer' = IF Quorum(Weights, Signers({v \in Ballots(Frame) :
                       v.phase = "C" /\ v.round = round'})) THEN 2 ELSE 0
    /\ phase' = IF round' > round THEN "Idle" ELSE phase
    /\ UNCHANGED <<bridge, delay, failures, beat>>

\* Ticks also represent routine contact, including status heartbeats and
\* repeated bare entries. None adds another seat. Rule 10 uses online time.
Tick ==
    /\ beat' = ~beat
    /\ failures' = IF phase # "Idle" /\ failures < 6 THEN failures + 1 ELSE failures
    /\ delay' = IF phase # "Idle" THEN 2 ^ failures'
                ELSE IF delay > 0 THEN delay - 1 ELSE 0
    /\ phase' = "Idle"
    /\ timer' = IF timer > 0 /\ Fault # "Timer" THEN timer - 1 ELSE timer
    /\ round' = IF timer = 1 /\ timer' = 0 THEN round + 1 ELSE round
    /\ UNCHANGED <<bridge, wire>>

Next == Status \/ Request \/ Offer \/ Deliver \/ Process \/ Lose \/ Tick

\* A negative control can remove one service assumption or corrupt the
\* responder or timer. Fairness refers to opportunities, never to the goal.
Spec ==
    /\ Init /\ [][Next]_state
    /\ WF_state(Tick)
    \* An undelivered packet cannot occupy the only slot forever.
    /\ WF_state(Lose)
    /\ SF_state(Status /\ Fault # "Status")
    /\ SF_state(Request /\ Fault # "Request")
    /\ SF_state(Offer /\ Fault # "Offer")
    /\ SF_state(Deliver /\ Fault # "Deliver")
    /\ SF_state(Process /\ Fault # "Process")

Progress == CatchesUp

=============================================================================
