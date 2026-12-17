---------------------------- MODULE SeedDeadline ----------------------------
EXTENDS Integers, Sequences

\* One seed, ordered observations. Each timestamp is <<seconds, nanoseconds>>.
\* Disconnected is an observed loss. SendFresh is the first packet of a NEW
\* handshake. End marks the end of observation, including any final silence.
MaxGap == 90
Starts == {"Disconnected", "SendFresh"}
Stops == {"InboundAuthenticated", "OutboundAuthenticated"}

\* Exactly 90 seconds is on time. One nanosecond more is late.
OnTime(start, finish) ==
    LET seconds == finish[1] - start[1]
    IN seconds < MaxGap \/ (seconds = MaxGap /\ finish[2] <= start[2])

\* Keep only events that can start or stop a budget, plus End.
\* Queueing, failure and retransmission cannot reset the deadline.
MeetsSeedDeadline(rows) ==
    LET marks == SelectSeq(rows, LAMBDA r : r.event \in Starts \cup Stops \cup {"End"})
    IN  /\ Len(marks) >= 2
        /\ marks[1].event = "Disconnected"
        /\ marks[Len(marks)].event = "End"
        /\ \A i \in 1..(Len(marks) - 1) :
            LET a == marks[i]
                b == marks[i + 1]
            IN IF a.event \in Starts
               THEN /\ b.event # "Disconnected"
                    /\ OnTime(a.at, b.at)
               ELSE /\ a.event \in Stops
                    /\ b.event \in {"Disconnected", "End"}
=============================================================================
