--------------------------- MODULE ServicePipeline ---------------------------
EXTENDS Naturals
\* Bounded functional contract: two continuously eligible peers, two classes,
\* target second in its FIFO, retained until completion. Admission has a separate
\* two-tick premise. Each selection costs 1..2 work ticks. No transport/time claim.
\* Busy queues refill; the target's rank is decremented only on its class's turn.
CONSTANTS AdmitWithinBound, AllowStall, TargetClass
ASSUME /\ AdmitWithinBound \in BOOLEAN /\ AllowStall \in BOOLEAN
       /\ TargetClass \in {"Nonbulk", "Bulk"}
Peers == {1,2}
Classes == {"Nonbulk", "Bulk"}
AdmissionBound == 2
MaxWork == 2
\* Eight selections suffice for rank two under peer/class alternation.
\* With an externally established gap <= G per tick, the conditional elapsed
\* bound is CompletionBound * G. Stuttering is allowed, so this is not an
\* unconditional eventual-completion theorem. No production gap G is supplied.
CompletionBound == AdmissionBound + 8 * MaxWork
VARIABLES tick, admitted, cursor, control, rank, selected, completed, remaining
vars == <<tick, admitted, cursor, control, rank, selected, completed, remaining>>
Init == /\ tick = 0 /\ admitted = FALSE /\ cursor \in Peers
        /\ control \in [Peers -> BOOLEAN] /\ rank = 2
        /\ selected = FALSE /\ completed = FALSE /\ remaining = 0
Admit == /\ ~admitted /\ tick < AdmissionBound
         /\ admitted' = TRUE /\ tick' = tick + 1
         /\ UNCHANGED <<cursor,control,rank,selected,completed,remaining>>
Await == /\ ~admitted /\ tick < CompletionBound
         /\ (~AdmitWithinBound \/ tick + 1 < AdmissionBound)
         /\ tick' = tick + 1
         /\ UNCHANGED <<admitted,cursor,control,rank,selected,completed,remaining>>
Select ==
 /\ admitted /\ remaining = 0 /\ tick < CompletionBound
 /\ \E work \in 1..MaxWork :
     LET cls == IF control[cursor] THEN "Nonbulk" ELSE "Bulk"
         targetTurn == cursor = 1 /\ cls = TargetClass /\ rank > 0
         target == targetTurn /\ rank = 1
     IN /\ rank' = IF targetTurn THEN rank - 1 ELSE rank
        /\ selected' = (selected \/ target)
        /\ completed' = (completed \/ (target /\ work = 1))
        /\ remaining' = work - 1
        /\ cursor' = 3 - cursor
        /\ control' = [control EXCEPT ![cursor] = ~@]
        /\ tick' = tick + 1 /\ UNCHANGED admitted
Work == /\ remaining > 0 /\ tick < CompletionBound
        /\ remaining' = remaining - 1
        /\ completed' = (completed \/ selected)
        /\ tick' = tick + 1
        /\ UNCHANGED <<admitted,cursor,control,rank,selected>>
Stall == /\ AllowStall /\ admitted /\ tick < CompletionBound
         /\ tick' = tick + 1
         /\ UNCHANGED <<admitted,cursor,control,rank,selected,completed,remaining>>
Stop == tick = CompletionBound /\ UNCHANGED vars
Next == Admit \/ Await \/ Select \/ Work \/ Stall \/ Stop
Spec == Init /\ [][Next]_vars
TypeOK == /\ tick \in 0..CompletionBound /\ admitted \in BOOLEAN
          /\ cursor \in Peers /\ control \in [Peers -> BOOLEAN]
          /\ rank \in 0..2 /\ selected \in BOOLEAN /\ completed \in BOOLEAN
          /\ remaining \in 0..(MaxWork - 1)
CompletionRequiresSelection == completed => (admitted /\ selected)
AdmissionWithinBound == tick >= AdmissionBound => admitted
CompletedWithinBound == tick = CompletionBound => completed
\* Negative controls distinguish selection, completion, and the tight turn bound.
SelectionIsCompletion == selected => completed
CompletedOneTickEarlier == tick = CompletionBound - 1 => completed
=============================================================================
