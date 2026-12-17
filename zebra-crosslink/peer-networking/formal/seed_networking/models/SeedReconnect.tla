--------------------------- MODULE SeedReconnect ---------------------------
(*
    Reconnecting to a seed:
        Follow A through one disconnect from B, until either side establishes
        a live, authenticated connection.
    Entities:
        A is our node. B is a configured seed. A knows B's address and
        intends to reconnect.
    Basic assumptions:
        A keeps running and has room to dial. B keeps the same identity and
        address. A has at most one current outbound handshake with B.
    Retry deadline:
        A has 90 seconds from noticing the disconnect to send the first
        packet of a fresh handshake. Each fresh send starts the clock over.
        Queueing a dial or repeating an old packet leaves the clock running.
        A keeps trying even if B never answers.
    Recovery:
        If B stays available and willing, and repeated chances to deliver a
        packet and finish a handshake eventually succeed, A and B eventually
        connect. B can also call A back. A accepts an authenticated callback.
    Packet loss and delay:
        B can receive a delayed packet while the attempt is current. A lost
        packet stays lost when B comes back online.
    Example policy:
        A queues a retry after 89 seconds and allows one more second for the
        transport to send it. The deadline applies to starting the handshake.
        Completing it can take longer.
*)

EXTENDS DeadlineClock

(*
    RetryAfter:
        Seconds after a fresh send before A queues another dial.
    MaxDispatchDelay:
        Maximum seconds a dial can spend in the local queue.
    SuppressHungRetry:
        When TRUE, A waits for a failure report before retrying an outstanding
        dial. HungDial.cfg uses this switch to demonstrate a missed deadline.
*)
CONSTANTS RetryAfter, MaxDispatchDelay, SuppressHungRetry
ASSUME /\ RetryAfter \in Nat \ {0}
       /\ MaxDispatchDelay \in Nat
       /\ SuppressHungRetry \in BOOLEAN

VARIABLES phase, age, queuedFor, packet, reachable

(*
    phase:
        tells us whether A is queued to send, dialling, waiting after a reported
        failure, or connected.
    age:
        uses the clock from DeadlineClock. The policy advances it in whole
        seconds, so age[1] counts seconds while disconnected.
    queuedFor:
        counts seconds the current dial has waited.
    packet:
        tracks the first packet of the current attempt.
    reachable:
        whether B is available and willing.
    vars:
        groups these five values into one snapshot.
*)
vars == <<phase, age, queuedFor, packet, reachable>>

(*
    Init:
        A state predicate. Can this snapshot be the start? A has queued its
        first dial, both clocks read zero, and no packet has been sent. B can
        start online or offline.
*)
Init ==
    /\ phase = "queued"
    /\ age = AfterEvent(Off, "Disconnected")
    /\ queuedFor = 0
    /\ packet = "none"
    /\ reachable \in BOOLEAN

(*
    Tick:
        An action. One second passes while A is disconnected. Time spent in
        the queue counts toward the deadline. Once the queue allowance is used
        up, A must send or connect before another second can pass.
        At RetryAfter, A queues another dial even if the old one is still
        outstanding, unless SuppressHungRetry is TRUE. The clock stops
        counting at MaxGap + 1 because that already shows a missed deadline.
*)
Tick ==
    /\ phase # "connected"
    /\ phase # "queued" \/ queuedFor < MaxDispatchDelay
    /\ age' = IF age[1] < MaxGap + 1 THEN Elapse(age, Zero, <<1, 0>>) ELSE age
    /\ queuedFor' = IF phase = "queued" THEN queuedFor + 1 ELSE 0
    /\ phase' = IF age[1] + 1 >= RetryAfter
                   /\ (phase = "waiting" \/ (phase = "dialling" /\ ~SuppressHungRetry))
                THEN "queued" ELSE phase
    /\ UNCHANGED <<packet, reachable>>

(*
    SendFresh:
        An action. A sends the first packet of a queued handshake, replacing
        the previous attempt. Both clocks reset. The packet is now in flight.
*)
SendFresh ==
    /\ phase = "queued"
    /\ phase' = "dialling"
    /\ age' = AfterEvent(age, "SendFresh")
    /\ queuedFor' = 0
    /\ packet' = "inFlight"
    /\ UNCHANGED reachable

(*
    LosePacket:
        An action. The network drops the packet in flight. A receives no
        failure report, so its phase and clocks stay the same.
*)
LosePacket ==
    /\ packet = "inFlight"
    /\ packet' = "none"
    /\ UNCHANGED <<phase, age, queuedFor, reachable>>

(*
    DeliverPacket:
        An action. A packet still in flight reaches B while B is available.
        Authentication can now complete.
*)
DeliverPacket ==
    /\ packet = "inFlight" /\ reachable
    /\ packet' = "delivered"
    /\ UNCHANGED <<phase, age, queuedFor, reachable>>

(*
    DialFailed:
        An action. A learns that its dial failed and waits for the retry
        timer. The deadline clock keeps its current value.
*)
DialFailed ==
    /\ phase = "dialling"
    /\ phase' = "waiting"
    /\ packet' = "none"
    /\ UNCHANGED <<age, queuedFor, reachable>>

(*
    BecomeReachable:
        An action. B comes online and stays available for the rest of this
        episode. The current packet keeps its previous status.
*)
BecomeReachable ==
    /\ ~reachable
    /\ reachable' = TRUE
    /\ UNCHANGED <<phase, age, queuedFor, packet>>

(*
    Authenticate:
        The action shared by both ways of connecting. Mark the connection
        live and clear the packet and queue timer. The episode ends here.
*)
Authenticate(event) ==
    /\ reachable
    /\ phase' = "connected"
    /\ packet' = "none"
    /\ queuedFor' = 0
    /\ age' = AfterEvent(age, event)
    /\ UNCHANGED reachable

(*
    OutboundAuthenticated:
        An action. A started the handshake. B can finish it after receiving
        the first packet of the current attempt.
*)
OutboundAuthenticated == packet = "delivered" /\ Authenticate("OutboundAuthenticated")

(*
    InboundAuthenticated:
        An action. B called back. A accepts the authenticated connection
        from any disconnected phase.
*)
InboundAuthenticated == phase # "connected" /\ Authenticate("InboundAuthenticated")

(*
    Done:
        An action. Once connected, the model can stay in the same state.
*)
Done == phase = "connected" /\ UNCHANGED vars

(*
    Next:
        An action describing the allowed steps. A pair of snapshots satisfies
        Next if any one of the actions listed below allows that change.
*)
Next == Tick \/ SendFresh \/ LosePacket \/ DeliverPacket \/ DialFailed
        \/ BecomeReachable \/ OutboundAuthenticated \/ InboundAuthenticated \/ Done

(*
    Spec:
        Describes a whole run. Start in Init. At each step, take an allowed
        Next action or keep the same snapshot. Weak fairness (WF) means that
        a tick or fresh send that stays possible eventually takes place.
*)
Spec == Init /\ [][Next]_vars /\ WF_vars(Tick) /\ WF_vars(SendFresh)

(*
    RetryDeadline:
        A state predicate. Is the deadline clock still within the limit?
        The TLC configuration says INVARIANT RetryDeadline. That tells TLC
        to check this question in every reachable state, including the initial
        states. With MaxGap = 90, an age of 90 passes and 91 fails.
*)
RetryDeadline == WithinDeadline(age)

(*
    TransportProgress:
        An assumption about a whole run. Strong fairness (SF) means that if
        opportunities to deliver a packet keep recurring, they cannot all be
        missed forever. The same applies to finishing a delivered handshake.
        B can stay silent for the entire run.
*)
TransportProgress == SF_vars(DeliverPacket) /\ SF_vars(OutboundAuthenticated)

(*
    Recovery:
        A property of a whole run. Read => as “if ... then” and ~> as
        “whenever ... eventually ...”. Under TransportProgress, whenever B is
        available, A and B are already connected or eventually become so.
*)
Recovery == TransportProgress => (reachable ~> (phase = "connected"))
=============================================================================
