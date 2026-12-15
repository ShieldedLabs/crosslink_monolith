------------------------------ MODULE NodeTrace -----------------------------
(*
    Production observations for one seed:
        The base consumer selects peers from its latest snapshot. Both
        consumers submit requests to the same queue. STP accepts commands,
        but does not report when it sends a fresh handshake packet.

    Scope:
        Check the selection and queue boundaries. Also measure a separate
        90-second budget for handing commands to STP after a loss. This is
        a diagnostic only. A handoff cannot establish NET-S001.
*)
EXTENDS SeedDeadline, Sequences

CONSTANT Rows
VARIABLES row, session, oweRequest, queued, age
vars == <<row, session, oweRequest, queued, age>>

(*
    Init:
        A has not yet observed a live session. Startup is outside the retry
        budget. Each state is just before the event at this row.
*)
Init ==
    /\ row = 1
    /\ session = "startup"
    /\ oweRequest = FALSE
    /\ queued = FALSE
    /\ age = Off

current == Rows[row]
event == current.event

(*
    HandoffClock:
        Start timing at the transport's first observation of loss. Only
        successful command admission renews this diagnostic budget. Either
        direction of authentication ends it.
*)
HandoffClock ==
    CASE event = "Disconnected" -> Zero
      [] event = "Authenticated" -> Off
      [] event = "HandedOff" /\ session = "lost" -> Zero
      [] OTHER -> age

Next ==
    IF row = Len(Rows) THEN UNCHANGED vars
    ELSE /\ row' = row + 1
         /\ session' = CASE event = "Authenticated" -> "live"
                         [] event = "Disconnected" -> "lost"
                         [] OTHER -> session
         /\ oweRequest' = CASE event = "Selection" -> current.requested
                            [] event = "BaseRequested" -> FALSE
                            [] OTHER -> oweRequest
         /\ queued' = CASE event = "Queued" -> TRUE
                        [] event \in {"HandedOff", "DialFailed", "Authenticated"} -> FALSE
                        [] OTHER -> queued
         /\ age' = Elapse(HandoffClock, current.at, Rows[row + 1].at)

(*
    SelectionMatchesSnapshot:
        Does reconnect_seeds append the configured seed exactly when it
        is absent from the snapshot passed to that call? A newer transport
        event can race the call, so compare to the caller's actual input.
*)
SelectionMatchesSnapshot ==
    event = "Selection" => (current.requested = ~current.live)

(*
    BaseSubmission:
        A positive decision must reach the base consumer's transport call
        before another decision or the end of this run. BFT cannot satisfy it.
*)
BaseSubmission == event \in {"Selection", "End"} => ~oweRequest

(*
    QueueBeforeHandoff:
        A command accepted by the STP control ring needs an observed local
        queue entry, even if a different consumer services it later.
*)
QueueBeforeHandoff == event = "HandedOff" => queued

SessionTransitions ==
    /\ (event = "Disconnected" => session = "live")
    /\ (event = "Authenticated" => session # "live")

(*
    SelectionCoverage:
        Refuse to call a trace successful if the selection hook never ran.
*)
SelectionCoverage ==
    event = "End" => (\E i \in 1..row : Rows[i].event = "Selection")

HandoffDeadline == WithinDeadline(age)
=============================================================================
