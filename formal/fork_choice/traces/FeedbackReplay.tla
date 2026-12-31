------------------------ MODULE FeedbackReplay ------------------------
EXTENDS Finality, DecisionIndependence
CONSTANT Rows
VARIABLE row
Init == row = 1
Next == IF row = Len(Rows) THEN UNCHANGED row ELSE row' = row + 1

ObservedFeedback ==
    LET r == Rows[row]
    IN CASE r.kind = 1 ->
                /\ BestChain(r.old, r.incoming, r.prefer, r.before, r.limit, r.selected)
                /\ FinalizedPrefix(r.chain, r.fin)
                /\ LocalFinality(r.old[Len(r.old)], r.chain, r.snapshot,
                                 r.sigma, r.before, r.fin, r)
         [] r.kind = 2 ->
                /\ r.builtOn = r.tip /\ r.signedOn = r.tip
                /\ FreshConstruction(r.previous, r.position, r.height, r.sigma, 40)
         [] r.kind = 3 -> ValueVote(r.chain, r.snapshot, r.sigma)
         [] r.kind = 4 -> DecisionOnly(r.bestBefore, r.finBefore, r.bestAfter, r.finAfter)
         [] OTHER -> FALSE
==========================================================================
