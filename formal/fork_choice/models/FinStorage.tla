----------------------------- MODULE FinStorage -----------------------------
EXTENDS DurableFinality

\* One writer. A and B are successive L1 advances. Storage atomically
\* commits a whole marker or leaves the old row intact. A crash during
\* a write is represented by restarting on either side of that step.
CONSTANT Fault
VARIABLES disk, committed, event, marker

Init ==
    /\ disk = "-"
    /\ committed = "-"
    /\ event = "Load"
    /\ marker = "-"

\* A successful sync makes the row durable before the caller can report.
\* Async models a permitted loss of an unflushed write on machine failure.
Write ==
    /\ (event \in {"Notify", "Failed"} \/ (event = "Load" /\ marker = "-"))
    /\ committed # "B"
    /\ marker' = IF committed = "-" THEN "A" ELSE "B"
    /\ \/ /\ event' = "Failed"
          /\ UNCHANGED <<committed, disk>>
       \/ /\ event' = IF Fault = "Early" THEN "Cache" ELSE "Write"
          /\ committed' = IF Fault = "Early" THEN committed ELSE marker'
          /\ disk' = IF Fault \in {"Early", "Async"} THEN disk ELSE marker'

\* The cache and the watch channel are separate ways to observe fin.
Publish ==
    /\ \/ /\ \/ event = "Write"
             \/ event = "Load" /\ marker # "-"
             \/ event = "Failed" /\ Fault = "IgnoreError"
          /\ event' = "Cache"
       \/ /\ event = "Cache"
          /\ event' = "Notify"
    /\ marker' = IF Fault = "WrongHash" /\ event' = "Notify" THEN "Sibling" ELSE marker
    /\ UNCHANGED <<disk, committed>>

\* The process can stop at any boundary, including before either report.
Restart ==
    /\ event' = "Load"
    /\ marker' = IF Fault = "Forget" THEN "-" ELSE disk
    /\ UNCHANGED <<disk, committed>>

Next == Write \/ Publish \/ Restart

L2 ==
    /\ (event \in {"Cache", "Notify"} => StoredBeforeReport(disk, marker))
    /\ (event = "Load" => KeptAcrossRestart(committed, marker))
=============================================================================
