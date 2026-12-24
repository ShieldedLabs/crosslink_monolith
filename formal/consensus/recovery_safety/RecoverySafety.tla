-------------------------- MODULE RecoverySafety --------------------------
EXTENDS Naturals
CONSTANT Fault
VARIABLES image, admitted, recordsLost, signed, conflict, stopped,
          stopRecorded, durableFin, reportedFin
vars == <<image, admitted, recordsLost, signed, conflict, stopped,
          stopRecorded, durableFin, reportedFin>>

\* Synthetic images: `stale` is internally well-formed but older than the
\* trusted committed high-water mark (2). Total loss removes trust in that
\* witness as well; it does not magically authorize an old key to resume.
Generation(i) == CASE i \in {"latest", "wrong-scope", "bad-slots"} -> 2
                      [] i = "stale" -> 1
                      [] OTHER -> 0
ScopeOK(i) == i \in {"latest", "stale", "bad-slots"}
SlotsOK(i) == i \in {"latest", "stale", "wrong-scope"}
SafeImage(i) ==
    /\ Generation(i) >= 2 /\ ScopeOK(i) /\ SlotsOK(i)
    /\ ~recordsLost

Init ==
    /\ image = "missing" /\ admitted = FALSE /\ recordsLost = FALSE
    /\ signed = FALSE /\ conflict = FALSE /\ stopped = FALSE
    /\ stopRecorded = FALSE /\ durableFin = "G" /\ reportedFin = "-"

SelectImage ==
    /\ image' \in {"latest", "stale", "missing", "wrong-scope", "bad-slots"}
    /\ image' # image /\ admitted' = FALSE /\ signed' = FALSE
    /\ reportedFin' = "-"
    /\ UNCHANGED <<recordsLost, conflict, stopped, stopRecorded, durableFin>>
Admit ==
    /\ ~admitted
    /\ (SafeImage(image) \/
        (Fault = "stale" /\ image = "stale" /\ ~recordsLost) \/
        (Fault = "missing" /\ image = "missing" /\ ~recordsLost) \/
        (Fault = "scope" /\ image = "wrong-scope" /\ ~recordsLost) \/
        (Fault = "slots" /\ image = "bad-slots" /\ ~recordsLost) \/
        (Fault = "loss" /\ image = "latest" /\ recordsLost))
    /\ admitted' = TRUE /\ signed' = FALSE /\ reportedFin' = "-"
    /\ UNCHANGED <<image, recordsLost, conflict, stopped, stopRecorded, durableFin>>
Sign ==
    /\ admitted
    /\ ((~recordsLost /\ ~stopped /\ ~conflict) \/
        (Fault = "loss" /\ recordsLost) \/
        (Fault = "stop" /\ stopped))
    /\ signed' = TRUE /\ reportedFin' = "-"
    /\ UNCHANGED <<image, admitted, recordsLost, conflict, stopped,
                    stopRecorded, durableFin>>
LoseAllRecords ==
    /\ ~recordsLost /\ recordsLost' = TRUE /\ admitted' = FALSE
    /\ signed' = FALSE /\ reportedFin' = "-"
    /\ UNCHANGED <<image, conflict, stopped, stopRecorded, durableFin>>
IrreversibleConflict ==
    /\ ~conflict /\ conflict' = TRUE /\ stopped' = TRUE
    /\ stopRecorded' = TRUE /\ signed' = FALSE /\ reportedFin' = "-"
    /\ UNCHANGED <<image, admitted, recordsLost, durableFin>>
Restart ==
    /\ stopped' = IF Fault = "stop-record" THEN FALSE ELSE stopRecorded
    /\ signed' = FALSE /\ reportedFin' = "-"
    /\ UNCHANGED <<image, admitted, recordsLost, conflict, stopRecorded, durableFin>>
CommitMarker ==
    /\ ~conflict /\ durableFin = "G" /\ durableFin' = "A"
    /\ signed' = FALSE /\ reportedFin' = "-"
    /\ UNCHANGED <<image, admitted, recordsLost, conflict, stopped, stopRecorded>>
ReportMarker ==
    /\ reportedFin' = IF Fault = "marker" THEN "B" ELSE durableFin
    /\ signed' = FALSE
    /\ UNCHANGED <<image, admitted, recordsLost, conflict, stopped,
                    stopRecorded, durableFin>>
Next == SelectImage \/ Admit \/ Sign \/ LoseAllRecords \/
        IrreversibleConflict \/ Restart \/ CommitMarker \/ ReportMarker

AdmissionSafe == admitted => SafeImage(image)
SigningSafe == signed => admitted /\ SafeImage(image) /\ ~conflict /\ ~stopped
StopSafe == conflict => stopped /\ stopRecorded
MarkerSafe == reportedFin = "-" \/ reportedFin = durableFin
\* Negative invariants establish non-vacuity of the normal positive paths.
NeverAdmitted == ~admitted
NeverSigned == ~signed
NeverStopped == ~stopped
NeverReported == reportedFin = "-"
=========================================================================
