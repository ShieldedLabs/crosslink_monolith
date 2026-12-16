---------------------------- MODULE DeadlineClock ----------------------------
\* Incremental clock used by the finite policy model and trace diagnostics.
\* The independent statement of NET-S001 is in spec/SeedDeadline.tla.
EXTENDS SeedDeadline

Billion == 1000000000
Off == <<>>
Zero == <<0, 0>>

(*
    AfterEvent:
        Apply the event only after checking the time just before it. Asking
        to dial, reporting failure or resending the same packet changes nothing.
*)
AfterEvent(age, event) ==
    CASE event \in {"Disconnected", "SendFresh"} -> Zero
      [] event \in {"InboundAuthenticated", "OutboundAuthenticated"} -> Off
      [] OTHER -> age

(*
    Elapse:
        Advance an active clock between two ordered timestamps. Split seconds
        and nanoseconds so TLC can use small integers without rounding time.
*)
Elapse(age, earlier, later) ==
    IF age = Off THEN Off
    ELSE LET ns == age[2] + later[2] - earlier[2]
             seconds == age[1] + (later[1] - earlier[1])
         IN IF ns < 0 THEN <<seconds - 1, ns + Billion>>
            ELSE IF ns >= Billion THEN <<seconds + 1, ns - Billion>>
            ELSE <<seconds, ns>>

WithinDeadline(age) == IF age = Off THEN TRUE ELSE OnTime(Zero, age)
=============================================================================
