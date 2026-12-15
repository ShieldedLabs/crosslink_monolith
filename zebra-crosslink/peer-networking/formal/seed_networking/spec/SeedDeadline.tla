---------------------------- MODULE SeedDeadline ----------------------------
(*
    NET-S001:
        After A loses its authenticated session with seed B, A has 90 seconds
        to send the first packet of a fresh handshake. Each fresh send renews
        the deadline. Authentication in either direction ends the obligation.
        A can retry as early and as often as it likes.

    Clock:
        A pair <<whole seconds, remaining nanoseconds>> measures elapsed time.
        The empty tuple means A is connected and the clock is off. Both the
        reference policy and the trace checker use these same clock rules.
*)
EXTENDS Integers

MaxGap == 90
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

(*
    WithinDeadline:
        Exactly 90 seconds is on time. One nanosecond later is too late,
        even if the next event would reset or stop the clock.
*)
WithinDeadline(age) ==
    IF age = Off THEN TRUE
    ELSE age[1] < MaxGap \/ age = <<MaxGap, 0>>
=============================================================================
