----------------------- MODULE ParticipationReplay -----------------------
EXTENDS Finality
CONSTANT Rows
VARIABLE row

Init == row = 1
Next == IF row = Len(Rows) THEN UNCHANGED row ELSE row' = row + 1

ObservedB2 ==
    LET r == Rows[row]
    IN Len(r.path) > 0 => FinalizedAncestor(r.fin, r.path)

ObservedB3 ==
    LET r == Rows[row]
    IN RetainsDecision(r.stopped, r.path, r.held, r.aggregate, r.required, r.bonds,
                       r.missing, r.queued)

ObservedB4 ==
    LET r == Rows[row]
    IN /\ StopsAtLimit(r.best, r.target, r.limit, r.prior, r.record, r.stopped,
                       r.task, r.decided, r.before, r.fin)
       /\ (r.commit /\ ~r.stopped /\ r.before # "-" =>
              LocalFinality(r.oldTip, r.best, r.cited, r.sigma, r.before, r.fin))
==========================================================================
