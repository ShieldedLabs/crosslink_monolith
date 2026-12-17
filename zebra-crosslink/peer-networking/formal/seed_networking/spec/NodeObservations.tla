------------------------- MODULE NodeObservations -------------------------
EXTENDS SeedDeadline

\* One seed. Rows starts with Start and finishes with End in timestamp order.
\* Prior returns the last matching row strictly before now, or Start if none.
CONSTANT Rows
VARIABLE row
now == Rows[row]
Prior(events) ==
    LET matches == SelectSeq(SubSeq(Rows, 1, row - 1), LAMBDA r : r.event \in events)
    IN IF Len(matches) = 0 THEN Rows[1] ELSE matches[Len(matches)]

\* C01. While lost, allow 90 s through the current row, even at End.
\* OnTime is shared with SeedDeadline. HandedOff means command acceptance only.
HandoffDeadline ==
    Prior({"Disconnected", "Authenticated"}).event = "Disconnected" =>
        OnTime(Prior({"Disconnected", "HandedOff"}).at, now.at)

\* C02. Compare selection to the caller's snapshot, which can be stale.
SelectionMatchesSnapshot ==
    now.event = "Selection" => (now.requested = ~now.live)

\* C03. Only a base request discharges a positive selection before the next decision or End.
BaseSubmission ==
    LET last == Prior({"Selection", "BaseRequested"})
    IN now.event \in {"Selection", "End"} /\ last.event = "Selection" => ~last.requested

\* C04. A queue entry can be consumed or cleared only once.
QueueBeforeHandoff ==
    now.event = "HandedOff" =>
        Prior({"Queued", "HandedOff", "DialFailed", "Authenticated"}).event = "Queued"

\* C05. A session may be lost only while live and authenticated only while absent.
SessionTransitions ==
    LET live == Prior({"Disconnected", "Authenticated"}).event = "Authenticated"
    IN /\ now.event = "Disconnected" => live
       /\ now.event = "Authenticated" => ~live

\* C06. At least one selection must have been observed before the trace ends.
SelectionCoverage ==
    now.event = "End" => Prior({"Selection"}).event = "Selection"
=============================================================================
