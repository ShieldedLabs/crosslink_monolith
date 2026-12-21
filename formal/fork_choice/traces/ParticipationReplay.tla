----------------------- MODULE ParticipationReplay -----------------------
EXTENDS Finality
CONSTANT Rows
VARIABLE row

Init == row = 1
Next == IF row = Len(Rows) THEN UNCHANGED row ELSE row' = row + 1

ObservedR1 ==
    LET r == Rows[row]
    IN ReorgBound(r.best, r.path, r.cited, r.sigma, r.fin, r.offered)

ObservedB2 ==
    LET r == Rows[row]
    IN Len(r.path) > 0 => FinalizedAncestor(r.fin, r.path)

ObservedB3 ==
    LET r == Rows[row]
    IN RetainsDecision(r.best, r, r.held, r.aggregate, r.required, r.bonds,
                       r.missing, r.queued)

ObservedB4 ==
    LET r == Rows[row]
    IN /\ StopsAtLimit(r.best, r, r.record, r.stopped, r.task, r.decided, r.before, r.fin)
       /\ RecoveryStop(r, r.record, r.boot)
       /\ NoOutputAfterStop(r.best, r, r.stopped, r.boot, r.outputs)
==========================================================================
