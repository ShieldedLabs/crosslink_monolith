------------------------ MODULE TransitionReplay ------------------------
EXTENDS BestChain, LocalFinality
CONSTANT Rows
VARIABLE row

Init == row = 1
Next == IF row = Len(Rows) THEN UNCHANGED row ELSE row' = row + 1

ObservedF2 ==
    LET r == Rows[row]
    IN BestChain(r.old, r.incoming, r.oldWork, r.newWork, r.before, r.limit, r.selected)

ObservedL1 ==
    LET r == Rows[row]
    IN LocalFinality(r.oldTip, r.chain, r.snapshot, r.sigma, r.before, r.after)
==========================================================================
