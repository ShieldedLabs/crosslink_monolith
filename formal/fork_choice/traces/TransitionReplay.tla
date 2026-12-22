------------------------ MODULE TransitionReplay ------------------------
EXTENDS Finality
CONSTANT Rows
VARIABLE row

Init == row = 1
Next == IF row = Len(Rows) THEN UNCHANGED row ELSE row' = row + 1

\* Ranks preserve cumulative work and ties. Equal work keeps the
\* incumbent in this capture policy. The ZIP delegates ties to Zcash.
ObservedF2 ==
    LET r == Rows[row]
    IN BestChain(r.old, r.incoming, r.newWork > r.oldWork, r.before, r.limit, r.selected)

ObservedL4 ==
    LET r == Rows[row]
    IN BatchEquivalent(r.chain, r.citations, r.sigma, r.markers)

ObservedL1 ==
    LET r == Rows[row]
    IN LocalFinality(r.oldTip, r.chain, r.snapshot, r.sigma, r.before, r.after, r)
==========================================================================
