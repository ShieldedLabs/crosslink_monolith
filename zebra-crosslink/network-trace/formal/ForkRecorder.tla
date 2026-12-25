------------------------------- MODULE ForkRecorder ----------------------------
EXTENDS Naturals, Sequences

CONSTANTS Capacity, Offers, CheckSeal, CheckDrain
VARIABLES accepted, queued, active, written, phase, end

vars == <<accepted, queued, active, written, phase, end>>

Init ==
    /\ accepted = <<>>
    /\ queued = <<>>
    /\ active = 0
    /\ written = <<>>
    /\ phase = "open"
    /\ end = FALSE

Offer ==
    /\ phase = "open"
    /\ Len(accepted) < Offers
    /\ IF Len(queued) = Capacity
          THEN /\ phase' = "lost"
               /\ UNCHANGED <<accepted, queued>>
          ELSE LET row == Len(accepted) + 1 IN
               /\ accepted' = Append(accepted, row)
               /\ queued' = Append(queued, row)
               /\ UNCHANGED phase
    /\ UNCHANGED <<active, written, end>>

Seal ==
    /\ phase = "open"
    /\ phase' = "sealed"
    /\ UNCHANGED <<accepted, queued, active, written, end>>

Abandon ==
    /\ phase = "open"
    /\ phase' = "lost"
    /\ UNCHANGED <<accepted, queued, active, written, end>>

Take ==
    /\ phase \in {"open", "sealed", "lost"}
    /\ active = 0
    /\ queued # <<>>
    /\ active' = Head(queued)
    /\ queued' = Tail(queued)
    /\ UNCHANGED <<accepted, written, phase, end>>

Write ==
    /\ active # 0
    /\ phase \in {"open", "sealed", "lost"}
    /\ written' = Append(written, active)
    /\ active' = 0
    /\ UNCHANGED <<accepted, queued, phase, end>>

Fail ==
    /\ phase \in {"open", "sealed", "lost"}
    /\ \/ active # 0
       \/ (phase = "sealed" /\ queued = <<>>)
    /\ phase' = "failed"
    /\ queued' = <<>>
    /\ active' = 0
    /\ UNCHANGED <<accepted, written, end>>

Finish ==
    /\ IF CheckSeal THEN phase = "sealed" ELSE phase \in {"sealed", "lost"}
    /\ IF CheckDrain THEN active = 0 /\ queued = <<>> ELSE TRUE
    /\ end' = TRUE
    /\ UNCHANGED <<accepted, queued, active, written, phase>>

Next == ~end /\ (Offer \/ Seal \/ Abandon \/ Take \/ Write \/ Fail \/ Finish)
Spec == Init /\ [][Next]_vars

BoundedAndOrdered ==
    /\ Len(queued) <= Capacity
    /\ written = SubSeq(accepted, 1, Len(written))
    /\ phase # "failed" =>
           accepted = written \o (IF active = 0 THEN <<>> ELSE <<active>>) \o queued

Completed == end => phase = "sealed" /\ written = accepted

=============================================================================
