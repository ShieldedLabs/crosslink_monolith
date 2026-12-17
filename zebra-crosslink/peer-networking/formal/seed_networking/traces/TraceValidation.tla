-------------------------- MODULE TraceValidation --------------------------
(*
    Replay one finite observation of A and B:
        Rows is a sequence of timestamped events. The first row reports the
        disconnect. The last row marks the end of observation, even if A
        stayed silent. There is no scheduling or delivery assumption here.
*)
EXTENDS DeadlineClock

CONSTANT Rows
VARIABLES row, age

(*
    Init:
        Start immediately before the first disconnect, with the clock off.
        Each state represents the instant just before processing its row.
*)
Init == row = 1 /\ age = Off

(*
    Next:
        Process this event and charge all the time until the next one.
        At End, stay put. The final state still gets checked.
*)
Next ==
    IF row = Len(Rows) THEN UNCHANGED <<row, age>>
    ELSE /\ row' = row + 1
         /\ age' = Elapse(AfterEvent(age, Rows[row].event),
                          Rows[row].at, Rows[row + 1].at)

(*
    ValidEpisode:
        Only a live session can be lost. In particular a repeated disconnect
        cannot keep restarting the clock while B is still offline.
*)
ValidEpisode ==
    LET event == Rows[row].event
    IN IF event = "End" THEN TRUE
       ELSE (event = "Disconnected") = (age = Off)

(*
    RetryDeadline:
        A late send or callback cannot undo an earlier missed deadline.
        This checks the observed prefix only. Recovery needs a separate model.
*)
RetryDeadline == WithinDeadline(age)

\* At the first missed deadline or at End, compare the independent statement
\* with the running clock. Keep the row and age for a useful counterexample.
\* ValidEpisode rejects malformed observations before this comparison.
SpecAgreement ==
    IF row = Len(Rows) THEN MeetsSeedDeadline(Rows) = RetryDeadline
    ELSE IF ~RetryDeadline
         THEN LET stop == [event |-> "End", at |-> Rows[row].at]
              IN ~MeetsSeedDeadline(SubSeq(Rows, 1, row - 1) \o <<stop>>)
         ELSE TRUE
=============================================================================
