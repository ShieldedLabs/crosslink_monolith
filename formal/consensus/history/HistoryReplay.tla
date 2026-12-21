------------------------ MODULE HistoryReplay -------------------------
EXTENDS DecisionHistory
CONSTANT Rows
VARIABLE pos

Init == pos = 1
Next == IF pos = Len(Rows) THEN UNCHANGED pos ELSE pos' = pos + 1

ObservedRecovery ==
    LET r == Rows[pos]
    IN RecoverySafe(r.live, r.restored, r.stopped, r.suspended, r.task, r.output)
=======================================================================
