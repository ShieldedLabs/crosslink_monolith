------------------------ MODULE CitationReplay ------------------------
EXTENDS Citation
CONSTANT Rows
VARIABLE pos
Init == pos = 1
Next == IF pos = Len(Rows) THEN UNCHANGED pos ELSE pos' = pos + 1

ObservedCitation ==
    LET r == Rows[pos]
    IN /\ ExactCitation(r.block, r.bound, r.available, r.owner, r.pointer)
       /\ r.lookup =>
          /\ r.chain[Len(r.chain)] = r.block
          /\ CitationCandidate(r.chain, r.pointer, r.snapshot, r.sigma, r.raw, r.result)
======================================================================
