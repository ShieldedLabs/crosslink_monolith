------------------------- MODULE SnapshotReplay -------------------------
EXTENDS BftFinalSnapshot, Sequences, Naturals
CONSTANT Rows
VARIABLE row

Init == row = 1
Next == IF row = Len(Rows) THEN UNCHANGED row ELSE row' = row + 1

ObservedB1 ==
    LET r == Rows[row]
    IN SnapshotMatches(r.tfc, r.firstParent, r.chainSnapshot, r.publishedTFC, r.publishedSnapshot)
==========================================================================
