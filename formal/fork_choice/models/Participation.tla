-------------------------- MODULE Participation --------------------------
EXTENDS Finality
CONSTANT Fault
VARIABLES phase, best, path, fin, stopped, task, record, held, aggregate,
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
    /\ stopped = FALSE /\ task = TRUE /\ record = "-"
    /\ held = TRUE /\ aggregate = TRUE /\ bonds = <<"bond">>
    /\ queued = FALSE /\ prior = "-" /\ before = "G"
    /\ confirmed = <<>> /\ decided = FALSE /\ outputs = <<>>

\* Simulate a completed step. Each event supplies the next chain, decision
\* path and citation. A delayed decision can be waiting for a missing block.
Step(kind, chain, snapshots, citation, drop) ==
    LET off == stopped \/ drop
        restart == kind = "Restart"
        lost == off /\ snapshots = Right
        advance == (citation # "-" /\ fin = "G") \/ citation = "B"
    IN /\ phase' = kind /\ best' = chain /\ path' = snapshots
       /\ prior' = record /\ before' = fin
       /\ confirmed' = IF kind = "Conflict" THEN Right ELSE <<>>
       /\ decided' = (kind \in {"Common", "Decision", "Fetched"} \/ (Fault = "Resume" /\ restart))
       /\ stopped' = CASE Fault = "StopWaiting" /\ kind = "Need" -> TRUE
                       [] Fault = "Premature" /\ kind = "Boundary" -> TRUE
                       [] Fault = "Continue" /\ drop -> FALSE
                       [] OTHER -> off
       \* A queued vote may reach transport before the stop, or be abandoned.
       /\ CASE Fault = "LateSign" /\ drop -> outputs' = <<"Stop","Precommit">>
            [] Fault = "LateSend" /\ restart -> outputs' = <<"Stop","Handoff">>
            [] drop -> outputs' \in {<<"Stop">>, <<"Prevote","Stop">>,
                                     <<"Prevote","Handoff","Stop">>}
            [] restart -> outputs' = <<"Stop">>
            [] OTHER -> outputs' = <<>>
       /\ task' = (~off \/ (Fault = "Task" /\ drop))
       /\ record' = IF Fault = "LostRecord" /\ restart THEN "-"
                    ELSE IF drop THEN "B" ELSE record
       /\ fin' = CASE Fault = "Thaw" /\ kind = "Mine" -> "H"
                    [] ~off /\ advance -> citation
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
      [] phase = "Need" -> Step("Conflict", Over, Common, "-", TRUE)
      [] phase \in {"Drop", "Conflict"} -> Step("Restart", best, path, "-", FALSE)
      [] phase = "Restart" -> Step("Mine", Append(best, "A4"), path, "H", FALSE)
      [] OTHER -> UNCHANGED <<phase, best, path, fin, stopped, task, record, held,
                              aggregate, bonds, queued, prior, before, confirmed, decided, outputs>>

Evidence == [path |-> path, confirmed |-> confirmed, prior |-> prior, limit |-> Limit]

B3 == RetainsDecision(best, Evidence, held, aggregate, <<"bond">>, bonds, phase \in {"Need", "Wait"}, queued)
B4 == /\ StopsAtLimit(best, Evidence, record, stopped, task, decided, before, fin)
      /\ NoOutputAfterStop(best, Evidence, phase = "Restart", outputs)
========================================================================
