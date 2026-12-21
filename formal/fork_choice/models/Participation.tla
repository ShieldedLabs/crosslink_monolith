-------------------------- MODULE Participation --------------------------
EXTENDS Finality
CONSTANT Fault
VARIABLES phase, best, path, fin, stopped, suspended, wasSuspended, task, record, pending, failed, held, aggregate,
          bonds, queued, prior, before, confirmed, decided, outputs

\* G and H are common. The BFT decisions name G, H, then B.
\* A and B are siblings. Replacing two blocks is possible, three is not.
Common == <<"G","H">>
Right == Append(Common, "B")
Left == Append(Common, "A")
Edge == Append(Left, "A2")
Over == Append(Edge, "A3")
Limit == 2

Init ==
    /\ phase = "Start" /\ best = Left /\ path = <<"G">> /\ fin = "G"
    /\ stopped = FALSE /\ suspended = FALSE /\ wasSuspended = FALSE /\ task = TRUE
    /\ record = "-" /\ pending = "-" /\ failed = "-"
    /\ held = TRUE /\ aggregate = TRUE /\ bonds = <<"bond">>
    /\ queued = FALSE /\ prior = "-" /\ before = "G"
    /\ confirmed = <<>> /\ decided = FALSE /\ outputs = <<>>

\* Simulate a completed step. Each event supplies the next chain, decision
\* path and citation. A delayed decision can be waiting for a missing block.
Step(kind, chain, snapshots, citation, drop) ==
    LET restart == kind \in {"Restart", "Unflushed"}
        reopen == Fault = "Reopen" /\ restart /\ failed # "-"
                  /\ (record = "-" \/ kind = "Unflushed")
        quarantine == restart /\ (record = "-" \/ kind = "Unflushed")
                      /\ failed # "-" /\ Fault # "Reopen"
                      /\ ((pending # "-" /\ Fault # "LosePending")
                          \/ (chain = Edge /\ snapshots = Right /\ Fault # "IgnoreEdge"))
        off == (stopped \/ drop) /\ ~reopen /\ ~quarantine
        lost == off /\ snapshots = Right
        advance == (citation # "-" /\ fin = "G") \/ citation = "B"
    IN /\ phase' = kind /\ best' = chain /\ path' = snapshots
       /\ prior' = IF record # "-" THEN record ELSE failed
       /\ pending' = IF kind = "Need" THEN "B"
                      ELSE IF Fault = "LosePending" /\ restart THEN "-"
                      ELSE pending
       /\ wasSuspended' = suspended
       /\ suspended' = (quarantine \/ (suspended /\ ~restart /\ ~drop))
       /\ before' = fin
       /\ confirmed' = IF kind \in {"Conflict", "Abort"} THEN Right ELSE <<>>
       /\ decided' = (kind \in {"Common", "Decision", "Fetched"} \/ (Fault = "Resume" /\ restart))
       /\ stopped' = CASE Fault = "StopWaiting" /\ kind = "Need" -> TRUE
                       [] Fault = "Premature" /\ kind = "Boundary" -> TRUE
                       [] Fault = "Continue" /\ drop -> FALSE
                       [] OTHER -> off
       \* A queued vote may reach transport before the stop, or be abandoned.
       /\ CASE Fault = "LateSign" /\ drop -> outputs' = <<"Stop","Precommit">>
            [] Fault = "LateSend" /\ restart -> outputs' = <<"Stop","Handoff">>
            [] drop /\ suspended -> outputs' = <<"Stop">>
            [] drop -> outputs' \in {<<"Stop">>, <<"Prevote","Stop">>,
                                     <<"Prevote","Handoff","Stop">>}
            [] restart /\ quarantine -> outputs' = <<>>
            [] restart /\ ~reopen -> outputs' = <<"Stop">>
            [] OTHER -> outputs' = <<>>
       /\ task' = ((~off /\ ~suspended') \/ (Fault = "Task" /\ drop))
       \* A successful synced write permits the drop. Either error outcome
       \* aborts before the irreversible commit. Reopen deliberately models
       \* the old behavior of continuing after a missing marker.
       /\ IF drop THEN
              \E result \in
                  (IF kind = "Abort" THEN {<<"B","B">>, <<"-","B">>}
                   ELSE IF Fault = "Reopen"
                        THEN {<<"B","-">>, <<"-","B">>}
                        ELSE {<<"B","-">>}) :
                  record' = result[1] /\ failed' = result[2]
          ELSE /\ record' = IF kind = "Unflushed" \/ (Fault = "LostRecord" /\ restart)
                           THEN "-" ELSE record
               /\ failed' = IF restart /\ record' # "-" THEN "-" ELSE failed
       /\ fin' = CASE Fault = "Thaw" /\ kind = "Mine" -> "H"
                    [] ~off /\ ~(quarantine \/ (suspended /\ ~restart)) /\ advance -> citation
                    [] OTHER -> fin
       /\ held' = (~lost /\ ~(Fault = "Evict" /\ kind = "Boundary"))
       /\ aggregate' = (held' /\ ~(Fault = "Aggregate" /\ kind = "Boundary"))
       /\ bonds' = IF ~held' \/ (Fault = "Bond" /\ kind = "Boundary")
                   THEN <<>> ELSE <<"bond">>
       /\ queued' = (kind \in {"Need", "Wait"} /\ Fault # "SkipFetch")

Next ==
    CASE phase = "Start" -> Step("Common", Left, Common, "-", FALSE)
      [] phase = "Common" ->
          \/ Step("Decision", Left, Right, "-", FALSE)
          \/ Step("Need", Over, Common, "-", FALSE)
          \/ Step("Wait", Left, Common, "-", FALSE)
      [] phase = "Wait" -> Step("Fetched", Left, Right, "-", FALSE)
      [] phase \in {"Decision", "Fetched"} ->
          \E cite \in {"-", "H"} : Step("Boundary", Edge, Right, cite, FALSE)
      [] phase = "Boundary" ->
          \/ Step("Switch", Append(Right, "B2"), Right, "B", FALSE)
          \/ Step("Drop", Over, Right, "H", TRUE)
          \/ Step("Abort", Over, Right, "H", TRUE)
      [] phase = "Need" -> Step("Conflict", Over, Common, "-", TRUE)
                           \/ Step("Abort", Over, Common, "-", TRUE)
      [] phase \in {"Drop", "Conflict"} ->
          \/ Step("Restart", best, path, "-", FALSE)
          \/ /\ Fault = "Reopen" /\ record = "-" /\ path = Right
             /\ Step("Restart", best, Common, "-", FALSE)
          \* Visible before the crash, lost on restart. Only an unacknowledged
          \* stop write is uncertain. Earlier durable data survives.
          \/ /\ Fault = "Reopen" /\ record # "-" /\ failed # "-"
             /\ Step("Unflushed", best, Common, "-", FALSE)
      \* The depth commit was interrupted. The last reversible fork
      \* survives. The missing-block case retains its parked TFC instead.
      [] phase = "Abort" ->
          \E kind \in (IF record = "-" THEN {"Restart"} ELSE {"Restart", "Unflushed"}) :
              IF pending = "-"
              THEN Step(kind, Edge, Right, "-", FALSE)
              ELSE Step(kind, best, Common, "-", FALSE)
      [] phase \in {"Restart", "Unflushed"} ->
          IF suspended THEN Step("Retry", Over, path, "H", TRUE)
          ELSE Step("Mine", Append(best, "A4"), path, "H", FALSE)
      [] phase = "Retry" -> Step("Restart", best, path, "-", FALSE)
      [] OTHER -> UNCHANGED <<phase, best, path, fin, stopped, suspended, wasSuspended, task, record, pending, failed, held,
                              aggregate, bonds, queued, prior, before, confirmed, decided, outputs>>

Evidence == [path |-> path, confirmed |-> confirmed, prior |-> prior,
             failed |-> failed, pending |-> pending, suspended |-> suspended,
             wasSuspended |-> wasSuspended, limit |-> Limit]

B3 == RetainsDecision(best, Evidence, held, aggregate, <<"bond">>, bonds, phase \in {"Need", "Wait"}, queued)
B4 == /\ StopsAtLimit(best, Evidence, record, stopped, task, decided, before, fin)
      /\ RecoveryStop(Evidence, record, phase \in {"Restart", "Unflushed"})
      /\ NoOutputAfterStop(best, Evidence, stopped, phase \in {"Restart", "Unflushed"}, outputs)
========================================================================
